using System.Collections.Concurrent;
using System.Collections.ObjectModel;
using System.Collections.Specialized;
using System.Diagnostics;
using System.IO;
using System.Text;
using System.Text.Json;
using System.Windows;
using System.Windows.Media;
using System.Windows.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SerialTool.App.Services;
using SerialTool.Core;
using SerialTool.Core.Framing;
using SerialTool.Backends;
using SerialTool.Backends.Serial;
using SerialTool.Backends.Ssh;
using SerialTool.Backends.Tcp;

namespace SerialTool.App.ViewModels;

/// <summary>接收区渲染分段语义类型（供视图差异化着色与系统分隔行展示）。</summary>
public enum RxSegKind
{
    Rx,
    Tx,
    AutoReply,
    FrameOk,
    FrameErr,
    SystemInfo,
    SystemError,
}

/// <summary>接收/发送/系统分隔的一行记录。</summary>
/// <param name="Ts">时间戳。</param>
/// <param name="Bytes">原始字节（系统分隔行为空数组）。</param>
/// <param name="IsTx">true = 本机发送（显示 →）。</param>
/// <param name="Frame">解析出的帧（原始数据行为 null）。</param>
/// <param name="Tag">方向前缀覆盖（如自动应答回显 "⇄ "）；空用默认方向箭头。</param>
/// <param name="IsSystem">true = 连接/热切换系统分隔行。</param>
/// <param name="IsError">系统分隔行是否为错误样式。</param>
/// <param name="SystemText">系统分隔行正文。</param>
public sealed record RxItem(
    DateTime Ts,
    byte[] Bytes,
    bool IsTx,
    ParsedFrame? Frame = null,
    string? Tag = null,
    bool IsSystem = false,
    bool IsError = false,
    string SystemText = "");

/// <summary>接收框渲染指令（事件驱动，视图直接操作文本以保留滚动位置）。</summary>
public enum RxRenderKind
{
    /// <summary>追加新内容（不重置滚动）。</summary>
    Append,

    /// <summary>清空。</summary>
    Clear,

    /// <summary>全量重绘（显示模式/过滤/配色切换），视图恢复原滚动位置。</summary>
    Full,
}

/// <summary>接收区渲染分段（同方向原始行可合并减少着色开销；帧/应答/系统分隔行保留元信息便于精细着色）。</summary>
public sealed record RxSeg(
    string Text,
    bool IsTx,
    RxSegKind Kind = RxSegKind.Rx,
    ParsedFrame? Frame = null,
    DateTime Timestamp = default,
    string? Tag = null);

public sealed record RxRender(RxRenderKind Kind, IReadOnlyList<RxSeg> Segments);

/// <summary>波形跳变点：时刻 + 新电平（逻辑分析仪式逐位重建）。</summary>
public sealed record WavePt(double T, double Y);

/// <summary>主发送区历史记录条目（去重并置顶，保留文本/HEX 模式）。</summary>
public sealed record SendHistoryItem(string Content, bool IsHex)
{
    public string ModeBadge => IsHex ? "HEX" : "TXT";

    public string Preview
    {
        get
        {
            var single = Content.Replace("\r\n", "↵ ").Replace("\n", "↵ ").Replace("\r", "↵ ");
            return single.Length > 120 ? single[..120] + "…" : single;
        }
    }
}

/// <summary>主窗口视图模型：端口管理 + 全配置热切换 + SSCOM 超时分帧 + 波形物理重解码 + 26 令牌外观持久化。</summary>
public partial class MainViewModel : ObservableObject, IDisposable
{
    private const int MaxLines = 2000;            // 行缓冲上限（超出丢弃最旧行）
    private const int FlushIntervalMs = 50;       // 未启用超时分帧时的 UI 刷新周期
    private const int FastFlushIntervalMs = 16;   // 启用超时分帧时的高频轮询周期（确保 20ms 及时刷出）
    private const int CyclicTickMs = 50;          // 循环发送调度粒度（也是最小周期）
    private const int MaxWavePoints = 60_000;     // 波形物理边沿上限（超出丢最旧一半）
    private const int WaveTrimKeep = 30_000;
    private const int MaxSendHistory = 50;        // 发送历史条数上限
    private const int TcpNominalBaud = 115200;    // TCP/SSH 无物理波特率，按标称值编码位宽
    private const int MinCustomBaud = 50;
    private const int MaxCustomBaud = 12_000_000;

    /// <summary>左侧「会话配置」5 张可拖拽卡片的默认顺序。</summary>
    public static readonly string[] DefaultSidebarCardOrder = { "conn", "pins", "rxcfg", "parse", "log" };

    private readonly DispatcherTimer _cyclicTimer;
    private readonly DispatcherTimer _flushTimer;
    private readonly DispatcherTimer _hotHintTimer;

    // 物理 UART 电平边沿波形：RX/TX 双通道（读/写线程写入、UI 线程拉快照并按 WaveDecodeBaud 重解码）
    private readonly object _waveLock = new();
    private readonly List<WaveEdge> _rxEdges = new();
    private readonly List<WaveEdge> _txEdges = new();
    private int _rxPrevLevel = 1; // 空闲高电平
    private int _txPrevLevel = 1;
    private double _rxLastEndSec;
    private double _txLastEndSec;
    private DateTime _waveStart = DateTime.Now;

    // SSCOM 超时分帧聚合器（读线程 Feed / UI 线程 FlushIfDue）
    private readonly object _rxAsmLock = new();
    private readonly RxTimeoutAssembler _rxAssembler = new();

    // 字段曲线：读线程写点 / UI 线程拉快照
    private const int MaxPlotPoints = 20_000;
    private const int PlotTrimKeep = 10_000;
    private readonly object _plotLock = new();

    private readonly SerialBackend _serialBackend = new();
    private readonly TcpBackend _tcpBackend = new();
    private readonly SshBackend _sshBackend = new();

    /// <summary>SSH 已知主机库（TOFU）：Config/known_hosts.json（只读目录自动回落 LocalAppData）。</summary>
    private readonly KnownHostsStore _knownHosts =
        new(ConfigStorage.GetPath("known_hosts.json"));

    // 终端网格最近尺寸（SSH 初始 PTY 与 resize 通知用；未开过终端按 80×24）
    private int _termCols = 80, _termRows = 24;

    /// <summary>当前活动连接（串口 / TCP / SSH），未连接为 null。</summary>
    private volatile IBusBackend? _active;

    /// <summary>当前连接的人类可读描述（如 "COM3 @ 115200 8N1"），运行日志与热切换分隔行引用。</summary>
    private string _activeDesc = string.Empty;

    // 记录当前活跃串口端口 ID（volatile 供 ReadLoop 线程在 OnBackendError 时无竞态读取）
    private volatile string? _activeSerialPortId;

    // 记录当前活跃 TCP/SSH 端点快照，避免失焦未改参数时误触发重连
    private (string Host, int Port, int TimeoutMs)? _activeTcpEndpoint;
    private (string Host, int Port, string User, int AuthIndex, string KeyPath, string Password, string Passphrase)? _activeSshEndpoint;

    private readonly SessionLogger _logger = new();
    private readonly ConcurrentQueue<RxItem> _rxQueue = new();
    private readonly List<RxItem> _lines = new();
    private long _pendingRxBytes;
    private DateTime _lastStatsUpdate = DateTime.MinValue;

    // 重入与初始化保护标记
    private bool _loadingSettings;
    private bool _loadingFrames;
    private bool _suppressHotSwitch;
    private bool _syncingBaud;
    private bool _syncingColors;
    private bool _clearingFilter;
    private bool _filterAutoEnabled;
    private bool _applyingHistory;
    private bool _customLogPathPending;
    private string? _savedPortName;
    private string? _pendingReconnectPortId;
    private string? _startupConfigWarning;
    private int _historyCursor = -1;
    private string _historyDraft = string.Empty;
    private bool _historyDraftHex = true;

    // 状态栏统计：近 5 秒 RX 速率滑动窗口 + 连接起始时刻（UI 线程访问）
    private const int RateWindowSec = 5;
    private readonly Queue<(DateTime T, long Bytes)> _rateWindow = new();
    private DateTime? _connectedSince;

    [ObservableProperty]
    private ObservableCollection<DeviceInfo> _portItems = new();

    [ObservableProperty]
    private DeviceInfo? _selectedDevice;

    /// <summary>连接方式：0 = 串口，1 = TCP，2 = SSH。</summary>
    [ObservableProperty]
    private int _connTypeIndex;

    [ObservableProperty]
    private string _tcpHost = "192.168.1.100";

    [ObservableProperty]
    private int _tcpPort = 8899;

    /// <summary>TCP 连接超时毫秒数（持久化，200 ~ 30000）。</summary>
    [ObservableProperty]
    private int _tcpTimeoutMs = 3000;

    public bool IsSerial => ConnTypeIndex == 0;
    public bool IsTcp => ConnTypeIndex == 1;
    public bool IsSsh => ConnTypeIndex == 2;

    // ---------- SSH 连接参数（凭据不持久化，其余入 ui_settings.json） ----------

    [ObservableProperty]
    private string _sshHost = "192.168.1.100";

    [ObservableProperty]
    private int _sshPort = 22;

    [ObservableProperty]
    private string _sshUser = "root";

    /// <summary>认证方式：0 = 密码，1 = 私钥文件。</summary>
    [ObservableProperty]
    private int _sshAuthIndex;

    [ObservableProperty]
    private string _sshKeyPath = "";

    /// <summary>登录密码（PasswordBox 回写，不持久化不落盘）。</summary>
    public string SshPassword { get; set; } = "";

    /// <summary>私钥口令（PasswordBox 回写，不持久化不落盘）。</summary>
    public string SshKeyPassphrase { get; set; } = "";

    /// <summary>SSH 认证明细行可见性：仅在 SSH 模式下按认证方式二选一。</summary>
    public bool IsSshPasswordAuth => IsSsh && SshAuthIndex != 1;
    public bool IsSshKeyAuth => IsSsh && SshAuthIndex == 1;

    // ---------- 波特率与串口参数（6 档常用预设 + 内联自定义，无弹窗） ----------

    /// <summary>生效波特率数值（50 ~ 12,000,000；与 BaudText、SelectedBaudItem 双向同步）。</summary>
    [ObservableProperty]
    private int _baudRate = 115200;

    /// <summary>生效波特率文本（持久化到 Config/ui_settings.json）。</summary>
    [ObservableProperty]
    private string _baudText = "115200";

    /// <summary>兼容旧版 ComboBox 选中项（指向 6 档预设之一，自定义值时为 null）。</summary>
    [ObservableProperty]
    private string? _selectedBaudItem = "115200";

    /// <summary>解析波特率输入：合法正整数返回值；非法返回 0。</summary>
    public int SelectedBaud =>
        BaudRate > 0 ? BaudRate : (int.TryParse(BaudText.Trim(), out var b) && b > 0 ? b : 0);

    [ObservableProperty]
    private int _selectedDataBits = 8;

    [ObservableProperty]
    private int _selectedStopBitsIndex;

    [ObservableProperty]
    private int _selectedParityIndex;

    /// <summary>串口异常拔线/复位后，端口重现时自动重连（默认关闭；用户手动断开绝不触发）。</summary>
    [ObservableProperty]
    private bool _autoReconnect;

    // ---------- 连接状态与热切换提示 ----------

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsPortClosed))]
    [NotifyPropertyChangedFor(nameof(CanSendNow))]
    private bool _isPortOpen;

    /// <summary>是否正在连接或热切换中。</summary>
    [ObservableProperty]
    private bool _isBusyConnecting;

    /// <summary>连接状态胶囊文案：未连接 / 连接中 / 切换中 / 已连接。</summary>
    [ObservableProperty]
    private string _connPillText = "未连接";

    /// <summary>连接配置卡片底部的实时热切换反馈文案。</summary>
    [ObservableProperty]
    private string _hotHintText = string.Empty;

    [ObservableProperty]
    private bool _hotHintIsError;

    [ObservableProperty]
    private bool _hotHintIsBusy;

    [ObservableProperty]
    private bool _autoScroll = true;

    /// <summary>右侧多帧面板是否显示（持久化到 Config/ui_settings.json）。</summary>
    [ObservableProperty]
    private bool _showFramesPanel = true;

    /// <summary>左侧会话配置侧栏是否折叠（持久化）。</summary>
    [ObservableProperty]
    private bool _sidebarCollapsed;

    /// <summary>左侧会话配置 5 张卡片顺序（持久化）。</summary>
    [ObservableProperty]
    private string[] _sidebarCardOrder = DefaultSidebarCardOrder.ToArray();

    /// <summary>图表窗口是否打开（独立顶层窗口，持久化；首次启动默认关闭）。</summary>
    [ObservableProperty]
    private bool _showWavePanel;

    /// <summary>终端窗口是否打开（VT100/xterm 终端仿真独立窗口，持久化；默认关闭）。</summary>
    [ObservableProperty]
    private bool _showTerminalPanel;

    // ---------- SSCOM 接收超时分帧 & 行数统计 ----------

    /// <summary>SSCOM 风格超时分帧毫秒数（0 = 关闭分帧即时显示，1~5000 = 空闲超时合帧；默认 20 ms，持久化）。</summary>
    [ObservableProperty]
    private int _rxTimeoutMs = 20;

    [ObservableProperty]
    private int _rxLineCount;

    [ObservableProperty]
    private string _rxLineCountText = "0 行";

    [ObservableProperty]
    private bool _hasRxLines;

    /// <summary>当前过滤后的可见行数。</summary>
    [ObservableProperty]
    private int _filteredRxCount;

    /// <summary>存在历史数据但过滤无命中结果（用于显示「无匹配过滤结果」空态与清除按钮）。</summary>
    [ObservableProperty]
    private bool _isFilterNoMatch;

    // ---------- 接收区 TX/RX 行颜色（与 Appearance.Instance.TxHex/RxHex 双向同步） ----------

    public const string DefaultTxColor = Services.Appearance.DefaultTx;
    public const string DefaultRxColor = Services.Appearance.DefaultRx;

    /// <summary>发送行颜色（HEX 字符串，与 Appearance.Instance.TxHex 双向同步）。</summary>
    [ObservableProperty]
    private string _txColorHex = DefaultTxColor;

    /// <summary>接收行颜色（HEX 字符串，与 Appearance.Instance.RxHex 双向同步）。</summary>
    [ObservableProperty]
    private string _rxColorHex = DefaultRxColor;

    /// <summary>发送行渲染画刷（冻结缓存，追加时按引用共享）。</summary>
    public SolidColorBrush TxBrush { get; private set; } = MakeBrush(DefaultTxColor, DefaultTxColor);

    /// <summary>接收行渲染画刷（冻结缓存）。</summary>
    public SolidColorBrush RxBrush { get; private set; } = MakeBrush(DefaultRxColor, DefaultRxColor);

    partial void OnTxColorHexChanged(string value)
    {
        TxBrush = MakeBrush(value, DefaultTxColor);
        if (!_syncingColors && IsValidHex(value) &&
            !string.Equals(Services.Appearance.Instance.TxHex, value, StringComparison.OrdinalIgnoreCase))
        {
            _syncingColors = true;
            try { Services.Appearance.Instance.TxHex = value; }
            finally { _syncingColors = false; }
        }
        if (!_loadingSettings && !Services.Appearance.Instance.IsBatchUpdating && !Services.Appearance.Instance.IsLivePreviewing)
        {
            AppLog.Info($"发送行颜色变更：{value}");
            SaveUiSettings();
        }
    }

    partial void OnRxColorHexChanged(string value)
    {
        RxBrush = MakeBrush(value, DefaultRxColor);
        if (!_syncingColors && IsValidHex(value) &&
            !string.Equals(Services.Appearance.Instance.RxHex, value, StringComparison.OrdinalIgnoreCase))
        {
            _syncingColors = true;
            try { Services.Appearance.Instance.RxHex = value; }
            finally { _syncingColors = false; }
        }
        if (!_loadingSettings && !Services.Appearance.Instance.IsBatchUpdating && !Services.Appearance.Instance.IsLivePreviewing)
        {
            AppLog.Info($"接收行颜色变更：{value}");
            SaveUiSettings();
        }
    }

    private static SolidColorBrush MakeBrush(string hex, string fallback)
    {
        SolidColorBrush b;
        try
        {
            b = new SolidColorBrush((Color)ColorConverter.ConvertFromString(hex));
        }
        catch
        {
            b = new SolidColorBrush((Color)ColorConverter.ConvertFromString(fallback));
        }
        b.Freeze();
        return b;
    }

    private static bool IsValidHex(string? hex)
    {
        if (string.IsNullOrWhiteSpace(hex)) return false;
        try
        {
            ColorConverter.ConvertFromString(hex.Trim());
            return true;
        }
        catch
        {
            return false;
        }
    }

    private static bool IsKnownFont(string name)
        => Fonts.SystemFontFamilies.Any(f => string.Equals(f.Source, name, StringComparison.OrdinalIgnoreCase));

    private static bool IsValidFontSize(string text)
        => double.TryParse(text.Trim(), out var v) && v is >= 6 and <= 72;

    // ---------- 时序图配置（手动解码波特率 + HEX/文本统一格式） ----------

    /// <summary>时序图是否跟随最新（持久化；取消后可自由缩放平移）。</summary>
    [ObservableProperty]
    private bool _waveFollow = true;

    /// <summary>时序图手动解码波特率（默认 115200，可独立于主串口波特率以排查错配帧错误）。</summary>
    [ObservableProperty]
    private int _waveDecodeBaud = 115200;

    /// <summary>时序图字节显示格式（true = HEX，false = 文本；同步波形标签、悬停与解析栏）。</summary>
    [ObservableProperty]
    private bool _waveHexMode = true;

    /// <summary>解码波特率与主串口波特率不一致时显示「同步 xxx」按钮。</summary>
    [ObservableProperty]
    private bool _waveBaudDiffersFromMain;

    [ObservableProperty]
    private string _waveSyncButtonText = string.Empty;

    // ---------- 帧解析 ----------

    [ObservableProperty]
    private bool _parseEnabled;

    [ObservableProperty]
    private FrameTemplate? _selectedTemplate;

    [ObservableProperty]
    private long _frameOkCount;

    [ObservableProperty]
    private long _frameErrCount;

    /// <summary>协议模板列表（持久化到 Config/frame_templates.json）。</summary>
    public ObservableCollection<FrameTemplate> Templates { get; } = new();

    /// <summary>模板启用状态或内容变化通知（供主窗仲裁胶囊与模板编辑器刷新）。</summary>
    public event EventHandler? TemplatesChanged;

    private MultiFrameParser? _parser;

    // ---------- 主发送区 ----------

    [ObservableProperty]
    private string _txInput = string.Empty;

    [ObservableProperty]
    private bool _txHexMode = true;

    /// <summary>文本发送自动追加行尾：0=无, 1=LF (\n), 2=CR (\r), 3=CRLF (\r\n)（持久化）。</summary>
    [ObservableProperty]
    private int _txLineEndingIndex;

    public IReadOnlyList<string> LineEndingOptions { get; } = new[] { "无", "LF", "CR", "CRLF" };

    /// <summary>最近 50 条主发送历史（去重置顶，区分文本/HEX）。</summary>
    public ObservableCollection<SendHistoryItem> SendHistory { get; } = new();

    public bool HasSendHistory => SendHistory.Count > 0;

    /// <summary>当前是否处于通过快捷键浏览历史报文的状态。</summary>
    public bool IsBrowsingHistory => _historyCursor >= 0;

    /// <summary>发送栏字节数/格式校验提示（如 "6 字节 (HEX)" / "HEX 格式错误"）。</summary>
    [ObservableProperty]
    private string _txInfoText = "0 字节";

    /// <summary>当前发送输入是否非空且格式合法。</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSendNow))]
    private bool _isTxValid;

    /// <summary>HEX 模式下当前输入是否存在非法字符或奇数位。</summary>
    [ObservableProperty]
    private bool _isTxInvalidHex;

    /// <summary>AGY 发送键就绪态：已连接且输入有效。</summary>
    public bool CanSendNow => IsPortOpen && IsTxValid;

    /// <summary>主发送区定时发送开关（持久化；勾选后按 TxPeriodMs 周期自动重发输入框内容）。</summary>
    [ObservableProperty]
    private bool _txCyclic;

    /// <summary>主发送区定时发送周期 ms（持久化；实际周期不小于循环调度粒度 50ms）。</summary>
    [ObservableProperty]
    private int _txPeriodMs = 1000;

    private DateTime _txNextDue;

    [ObservableProperty]
    private bool _showHex = true;

    [ObservableProperty]
    private bool _showTimestamp = true;

    [ObservableProperty]
    private string _statusText = "就绪";

    [ObservableProperty]
    private long _rxCount;

    [ObservableProperty]
    private long _txCount;

    [ObservableProperty]
    private bool _logEnabled;

    [ObservableProperty]
    private string _logFilePath = DefaultLogPath();

    /// <summary>接收区过滤词：HEX 子串（忽略分隔/大小写）或显示文本子串。</summary>
    [ObservableProperty]
    private string _rxFilterText = string.Empty;

    /// <summary>过滤开关：只影响接收区视图，数据缓冲与日志文件始终全量。</summary>
    [ObservableProperty]
    private bool _filterEnabled;

    /// <summary>近 5 秒 RX 实测速率（状态栏文本，如 "4.2 kB/s"）。</summary>
    [ObservableProperty]
    private string _rxRateText = "0 B/s";

    /// <summary>本次连接时长 hh:mm:ss（未连接为空）。</summary>
    [ObservableProperty]
    private string _elapsedText = string.Empty;

    // ---------- 控制引脚（RTS/DTR 输出，CTS/DSR 输入指示；仅串口模式） ----------

    [ObservableProperty]
    private bool _rtsOn;

    [ObservableProperty]
    private bool _dtrOn;

    [ObservableProperty]
    private bool _ctsOn;

    [ObservableProperty]
    private bool _dsrOn;

    /// <summary>引脚控制是否可用：串口模式且已连接。</summary>
    public bool CanControlPins => IsPortOpen && IsSerial;

    partial void OnRtsOnChanged(bool value) => _serialBackend.RtsEnabled = value;

    partial void OnDtrOnChanged(bool value) => _serialBackend.DtrEnabled = value;

    public bool IsPortClosed => !IsPortOpen;

    /// <summary>接收框渲染事件：视图订阅后直接操作文本（追加保留滚动位置）。</summary>
    public event EventHandler<RxRender>? RxRendered;

    /// <summary>波形刷新事件：视图订阅后拉取快照更新曲线与底部解码字节流。</summary>
    public event EventHandler? WaveRendered;

    /// <summary>字段曲线刷新事件：视图订阅后拉取快照。</summary>
    public event EventHandler? FieldPlotsRendered;

    /// <summary>6 档常用波特率预设（自定义波特率通过内联输入框即时应用，无弹窗）。</summary>
    public ObservableCollection<string> BaudRates { get; } = new()
    {
        "4800", "9600", "19200", "38400", "57600", "115200",
    };

    public IReadOnlyList<int> DataBitsOptions { get; } = new[] { 8, 7, 6, 5 };
    public IReadOnlyList<string> StopBitsOptions { get; } = new[] { "1", "1.5", "2" };
    public IReadOnlyList<string> ParityOptions { get; } = new[] { "无", "偶", "奇", "标记", "空格" };

    /// <summary>多帧发送列表（持久化到 Config/send_frames.json）。</summary>
    public ObservableCollection<SendFrameViewModel> SendFrames { get; } = new();

    [ObservableProperty]
    private SendFrameViewModel? _selectedFrame;

    // ---------- 字段曲线 ----------

    public ObservableCollection<FieldPlotViewModel> FieldPlots { get; } = new();

    [ObservableProperty]
    private FieldPlotViewModel? _selectedPlot;

    // ---------- 自动应答 ----------

    public ObservableCollection<AutoReplyViewModel> AutoReplies { get; } = new();

    [ObservableProperty]
    private AutoReplyViewModel? _selectedReply;

    /// <summary>当前已启用的自动应答规则数（驱动右侧「自动应答」页签蓝色计数角标）。</summary>
    [ObservableProperty]
    private int _activeReplyCount;

    private readonly List<(DateTime Due, byte[] Bytes, string Label)> _pendingReplies = new();

    public MainViewModel()
    {
        _serialBackend.DataReceived += OnDataReceived;
        _serialBackend.ErrorOccurred += OnBackendError;
        _tcpBackend.DataReceived += OnDataReceived;
        _tcpBackend.ErrorOccurred += OnBackendError;
        _sshBackend.DataReceived += OnDataReceived;
        _sshBackend.ErrorOccurred += OnBackendError;
        _sshBackend.HostKeyVerifying += OnSshHostKeyVerifying;

        _flushTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(RxTimeoutMs > 0 ? FastFlushIntervalMs : FlushIntervalMs),
        };
        _flushTimer.Tick += FlushRx;
        _flushTimer.Start();

        _cyclicTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(CyclicTickMs),
        };
        _cyclicTimer.Tick += CyclicTick;
        _cyclicTimer.Start();

        _hotHintTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(3500),
        };
        _hotHintTimer.Tick += (_, _) =>
        {
            _hotHintTimer.Stop();
            if (!HotHintIsBusy)
            {
                HotHintText = string.Empty;
                HotHintIsError = false;
            }
        };

        SendFrames.CollectionChanged += OnSendFramesChanged;
        FieldPlots.CollectionChanged += OnFieldPlotsChanged;

        try { Directory.CreateDirectory(System.IO.Path.GetDirectoryName(LogFilePath)!); }
        catch { /* 目录创建失败时打开按钮会提示 */ }

        LoadUiSettings();

        // 外观单例变化：同步 TX/RX 配色、刷新接收区帧色并按批次/实时预览合并持久化
        Services.Appearance.Instance.PropertyChanged += OnAppearancePropertyChanged;
        Services.Appearance.Instance.BatchCommitted += OnAppearanceCommitted;
        Services.Appearance.Instance.LivePreviewCommitted += OnAppearanceCommitted;

        SyncBaudSelection();
        UpdateWaveBaudHint();
        UpdateTxValidation();
        UpdateRxLineStats();
        LoadTemplates();
        _ = LoadPortsAsync();
        LoadFrames();
        LoadPlots();
        LoadReplies();
        if (!string.IsNullOrWhiteSpace(_startupConfigWarning))
            StatusText = _startupConfigWarning;
    }

    private void OnAppearancePropertyChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs a)
    {
        var ap = Services.Appearance.Instance;
        if (_loadingSettings || ap.IsBatchUpdating) return;

        if (a.PropertyName == nameof(Services.Appearance.TxHex) && !_syncingColors)
        {
            _syncingColors = true;
            try { TxColorHex = ap.TxHex; }
            finally { _syncingColors = false; }
        }
        else if (a.PropertyName == nameof(Services.Appearance.RxHex) && !_syncingColors)
        {
            _syncingColors = true;
            try { RxColorHex = ap.RxHex; }
            finally { _syncingColors = false; }
        }
        else if (a.PropertyName is nameof(Services.Appearance.AutoHex)
                 or nameof(Services.Appearance.CmdHex)
                 or nameof(Services.Appearance.TailHex)
                 or nameof(Services.Appearance.OkHex)
                 or nameof(Services.Appearance.ErrHex)
                 or nameof(Services.Appearance.MutedHex))
        {
            RxRendered?.Invoke(this, new RxRender(RxRenderKind.Full, BuildFullSegs()));
        }

        if (ap.IsLivePreviewing) return;

        SaveUiSettings();
        var v = a.PropertyName is null ? null
            : ap.GetType().GetProperty(a.PropertyName)?.GetValue(ap)?.ToString();
        AppLog.Info($"外观变更：{a.PropertyName} = {v}");
    }

    private void OnAppearanceCommitted()
    {
        var ap = Services.Appearance.Instance;
        if (_loadingSettings || ap.IsBatchUpdating || ap.IsLivePreviewing) return;

        _syncingColors = true;
        try
        {
            TxColorHex = ap.TxHex;
            RxColorHex = ap.RxHex;
        }
        finally { _syncingColors = false; }

        RxRendered?.Invoke(this, new RxRender(RxRenderKind.Full, BuildFullSegs()));
        SaveUiSettings();
        AppLog.Info($"外观配置已保存（预设：{ap.ActivePresetName}）");
    }

    private void ReportCorruptConfig(string displayName, string? backupPath)
    {
        var bakHint = string.IsNullOrEmpty(backupPath)
            ? string.Empty
            : $"（已备份为 {System.IO.Path.GetFileName(backupPath)}）";
        var msg = $"{displayName}配置损坏，已恢复默认值{bakHint}";
        _startupConfigWarning = msg;
        StatusText = msg;
    }

    // ---------- 帧解析联动 ----------

    partial void OnParseEnabledChanged(bool value)
    {
        AppLog.Info($"帧解析：{(value ? "开启" : "关闭")}");
        if (value) FlushAssemblerIntoQueue();
        RebuildParser();
    }

    partial void OnSelectedTemplateChanged(FrameTemplate? value) => RebuildParser();

    /// <summary>点击主窗仲裁胶囊切换单个模板的启用状态，并立即保存与重建解析器。</summary>
    [RelayCommand]
    private void ToggleTemplateEnabled(FrameTemplate? template)
    {
        if (template is null) return;
        template.Enabled = !template.Enabled;
        SaveTemplates();
        RebuildParser();
        NotifyTemplatesChanged();
        var activeCount = Templates.Count(t => t.Enabled);
        StatusText = $"模板「{template.Name}」已{(template.Enabled ? "加入" : "移出")}并行仲裁（当前 {activeCount} 个启用）";
    }

    /// <summary>通知外部视图模板列表或单个模板元数据发生更新。</summary>
    public void NotifyTemplatesChanged() => TemplatesChanged?.Invoke(this, EventArgs.Empty);

    /// <summary>按启用模板集合重建多模板解析器（编辑器保存后亦调用）。</summary>
    public void RebuildParser()
    {
        if (_parser != null)
            _parser.FrameEmitted -= OnFrameEmitted;
        _parser = null;
        if (!ParseEnabled) return;

        var active = Templates.Where(t => t.Enabled).ToList();
        if (active.Count == 0)
        {
            StatusText = "没有启用的模板（在模板编辑器中勾选\"启用\"）";
            return;
        }
        try
        {
            _parser = new MultiFrameParser(active);
            _parser.FrameEmitted += OnFrameEmitted;
            AppLog.Info($"帧解析仲裁就绪：{active.Count} 个模板（{string.Join("、", active.Select(t => t.Name))}）");
            StatusText = $"帧解析开启: {active.Count} 个模板并行仲裁";
        }
        catch (Exception ex)
        {
            ParseEnabled = false;
            AppLog.Warn($"帧解析器构建失败（已自动关闭解析）：{string.Join("、", active.Select(t => t.Name))}", ex);
            StatusText = $"解析器构建失败: {ex.Message}";
        }
    }

    private void OnFrameEmitted(ParsedFrame frame)
    {
        _rxQueue.Enqueue(new RxItem(frame.Ts, frame.Raw, IsTx: false, frame));
        if (!frame.Ok) return;

        lock (_plotLock)
        {
            if (FieldPlots.Count == 0) return;
            var t = (frame.Ts - _waveStart).TotalSeconds;
            foreach (var p in FieldPlots)
            {
                if (!p.Enabled) continue;
                var v = FieldPlotEvaluator.Evaluate(p.Snapshot, frame);
                if (v is not { } y) continue;
                p.Pts.Add(new PlotPt(t, y));
                if (p.Pts.Count > MaxPlotPoints)
                    p.Pts.RemoveRange(0, p.Pts.Count - PlotTrimKeep);
            }
        }
    }

    /// <summary>曲线快照（兼容旧版 4 元组签名）。</summary>
    public (string Name, string Unit, double[] Xs, double[] Ys)[] FieldPlotSnapshot()
    {
        lock (_plotLock)
        {
            var list = new (string, string, double[], double[])[FieldPlots.Count];
            for (var i = 0; i < FieldPlots.Count; i++)
            {
                var p = FieldPlots[i];
                var xs = new double[p.Pts.Count];
                var ys = new double[p.Pts.Count];
                for (var j = 0; j < p.Pts.Count; j++)
                {
                    xs[j] = p.Pts[j].T;
                    ys[j] = p.Pts[j].Y;
                }
                list[i] = (p.Name, p.Unit, xs, ys);
            }
            return list;
        }
    }

    /// <summary>曲线快照增强版（含每条曲线颜色与启用状态，供 v32 图表窗渲染）。</summary>
    public (string Name, string Unit, string ColorHex, bool Enabled, double[] Xs, double[] Ys)[] FieldPlotSeriesSnapshot()
    {
        lock (_plotLock)
        {
            var list = new (string, string, string, bool, double[], double[])[FieldPlots.Count];
            for (var i = 0; i < FieldPlots.Count; i++)
            {
                var p = FieldPlots[i];
                var xs = new double[p.Pts.Count];
                var ys = new double[p.Pts.Count];
                for (var j = 0; j < p.Pts.Count; j++)
                {
                    xs[j] = p.Pts[j].T;
                    ys[j] = p.Pts[j].Y;
                }
                var color = IsValidHex(p.ColorHex)
                    ? p.ColorHex
                    : FieldPlotViewModel.DefaultPalette[i % FieldPlotViewModel.DefaultPalette.Length];
                list[i] = (p.Name, p.Unit, color, p.Enabled, xs, ys);
            }
            return list;
        }
    }

    /// <summary>切换到统一主窗内的「模板」协议工作室视图（原地页签切换，不弹出独立窗口）。</summary>
    [RelayCommand]
    private void OpenTemplateEditor()
    {
        AppLog.Info("切换到模板编辑器视图");
        WindowCoordinator.Instance.NavigateTo(AppWindowKind.Template, AppWindowKind.Debug);
    }

    // ---------- 模板持久化 ----------

    private static string TemplatesPath => ConfigStorage.GetPath("frame_templates.json");

    private void LoadTemplates()
    {
        var readPath = ConfigStorage.ResolveReadPath("frame_templates.json");
        try
        {
            if (File.Exists(readPath))
            {
                using var doc = JsonDocument.Parse(File.ReadAllText(readPath));
                if (doc.RootElement.ValueKind == JsonValueKind.Array)
                {
                    foreach (var el in doc.RootElement.EnumerateArray())
                    {
                        FrameTemplate? t = null;
                        try
                        {
                            t = FrameTemplate.MigrateV1(el) ?? el.Deserialize<FrameTemplate>();
                        }
                        catch
                        {
                            // 单项损坏跳过
                        }
                        if (t is null) continue;
                        try { t.Validate(); } catch { continue; }
                        Templates.Add(t);
                    }
                }
                else
                {
                    var bak = ConfigStorage.BackupCorrupt(readPath);
                    AppLog.Warn($"模板配置格式非法，已备份至 {bak ?? "（未备份）"}：{readPath}");
                    ReportCorruptConfig("协议模板", bak);
                }
            }
        }
        catch (Exception ex)
        {
            var bak = ConfigStorage.BackupCorrupt(readPath);
            AppLog.Warn($"模板配置加载失败，已备份至 {bak ?? "（未备份）"} 并使用默认模板：{readPath}", ex);
            ReportCorruptConfig("协议模板", bak);
        }
        if (Templates.Count == 0)
        {
            foreach (var t in FrameTemplate.DefaultPresets())
                Templates.Add(t);
            SaveTemplates();
        }
        SelectedTemplate = Templates[0];
        NotifyTemplatesChanged();
    }

    /// <summary>保存模板列表（编辑窗口调用）。</summary>
    public void SaveTemplates()
    {
        try
        {
            ConfigStorage.WriteJsonAtomic(TemplatesPath, Templates.ToList());
        }
        catch (Exception ex)
        {
            AppLog.Warn($"模板保存失败：{TemplatesPath}", ex);
            StatusText = $"模板保存失败: {ex.Message}";
        }
    }

    // ---------- 连接方式与全配置热切换 ----------

    partial void OnSshAuthIndexChanged(int value)
    {
        OnPropertyChanged(nameof(IsSshPasswordAuth));
        OnPropertyChanged(nameof(IsSshKeyAuth));
        if (!_loadingSettings) SaveUiSettings();
        if (!_loadingSettings && !_suppressHotSwitch && IsPortOpen && IsSsh && !IsBusyConnecting)
        {
            if (value == 0 || !string.IsNullOrWhiteSpace(SshKeyPath))
                _ = CommitHotEndpointAsync();
        }
    }

    partial void OnSshHostChanged(string value)
    {
        if (!_loadingSettings) SaveUiSettings();
        TogglePortCommand.NotifyCanExecuteChanged();
    }

    partial void OnSshPortChanged(int value)
    {
        if (!_loadingSettings) SaveUiSettings();
        TogglePortCommand.NotifyCanExecuteChanged();
    }

    partial void OnSshUserChanged(string value)
    {
        if (!_loadingSettings) SaveUiSettings();
        TogglePortCommand.NotifyCanExecuteChanged();
    }

    partial void OnSshKeyPathChanged(string value)
    {
        if (!_loadingSettings) SaveUiSettings();
    }

    partial void OnTcpHostChanged(string value)
    {
        if (!_loadingSettings) SaveUiSettings();
        TogglePortCommand.NotifyCanExecuteChanged();
    }

    partial void OnTcpPortChanged(int value)
    {
        if (!_loadingSettings) SaveUiSettings();
        TogglePortCommand.NotifyCanExecuteChanged();
    }

    partial void OnTcpTimeoutMsChanged(int value)
    {
        if (value is < 200 or > 30000)
        {
            TcpTimeoutMs = Math.Clamp(value, 200, 30000);
            return;
        }
        if (!_loadingSettings) SaveUiSettings();
    }

    partial void OnAutoReconnectChanged(bool value)
    {
        if (!value)
            _pendingReconnectPortId = null;
        if (!_loadingSettings)
        {
            AppLog.Info($"串口断线自动重连：{(value ? "开启" : "关闭")}");
            SaveUiSettings();
        }
    }

    partial void OnConnTypeIndexChanged(int oldValue, int newValue)
    {
        AppLog.Info($"切换连接方式 → {ModeName(newValue)}");
        OnPropertyChanged(nameof(IsSerial));
        OnPropertyChanged(nameof(IsTcp));
        OnPropertyChanged(nameof(IsSsh));
        OnPropertyChanged(nameof(IsSshPasswordAuth));
        OnPropertyChanged(nameof(IsSshKeyAuth));
        OnPropertyChanged(nameof(CanControlPins));
        TogglePortCommand.NotifyCanExecuteChanged();
        if (!_loadingSettings) SaveUiSettings();

        if (!_loadingSettings && !_suppressHotSwitch && IsPortOpen)
            _ = HotSwitchModeAsync(oldValue, newValue);
    }

    partial void OnSelectedDeviceChanged(DeviceInfo? oldValue, DeviceInfo? newValue)
    {
        TogglePortCommand.NotifyCanExecuteChanged();
        if (newValue is not null)
            _savedPortName = newValue.Id;
        if (!_loadingSettings && !_suppressHotSwitch && newValue is not null)
            SaveUiSettings();
        if (_loadingSettings || _suppressHotSwitch || !IsPortOpen || !IsSerial || newValue is null)
            return;

        var curPort = _serialBackend.CurrentConfig?.PortName;
        if (string.Equals(newValue.Id, curPort, StringComparison.OrdinalIgnoreCase))
            return;

        _ = HotSwitchSerialPortAsync(oldValue, newValue);
    }

    partial void OnSelectedDataBitsChanged(int oldValue, int newValue)
    {
        if (!_loadingSettings) SaveUiSettings();
        if (!_loadingSettings && !_suppressHotSwitch && IsPortOpen && IsSerial)
            ApplySerialParamsLive(revert: () => SelectedDataBits = oldValue);
    }

    partial void OnSelectedStopBitsIndexChanged(int oldValue, int newValue)
    {
        if (!_loadingSettings) SaveUiSettings();
        if (!_loadingSettings && !_suppressHotSwitch && IsPortOpen && IsSerial)
            ApplySerialParamsLive(revert: () => SelectedStopBitsIndex = oldValue);
    }

    partial void OnSelectedParityIndexChanged(int oldValue, int newValue)
    {
        if (!_loadingSettings) SaveUiSettings();
        if (!_loadingSettings && !_suppressHotSwitch && IsPortOpen && IsSerial)
            ApplySerialParamsLive(revert: () => SelectedParityIndex = oldValue);
    }

    partial void OnIsBusyConnectingChanged(bool value)
    {
        TogglePortCommand.NotifyCanExecuteChanged();
        UpdateConnPill();
    }

    private void UpdateConnPill()
    {
        if (IsBusyConnecting)
            ConnPillText = IsPortOpen ? "切换中" : "连接中";
        else
            ConnPillText = IsPortOpen ? "已连接" : "未连接";
    }

    private void ShowHotHint(string text, bool isError = false, bool isBusy = false, int autoClearMs = 3500)
    {
        _hotHintTimer.Stop();
        HotHintText = text;
        HotHintIsError = isError;
        HotHintIsBusy = isBusy;
        if (!isBusy && !string.IsNullOrEmpty(text) && autoClearMs > 0)
        {
            _hotHintTimer.Interval = TimeSpan.FromMilliseconds(autoClearMs);
            _hotHintTimer.Start();
        }
    }

    /// <summary>向接收区注入一条系统分隔行（记录连接/热切换事件，线程安全）。</summary>
    public void EmitSystemLine(string text, bool isError = false)
    {
        if (string.IsNullOrWhiteSpace(text)) return;
        _rxQueue.Enqueue(new RxItem(
            DateTime.Now, Array.Empty<byte>(), IsTx: false,
            IsSystem: true, IsError: isError, SystemText: text));
    }

    /// <summary>已连接时在 串口 / TCP / SSH 之间直接热切换，并向接收区写入系统分隔行。</summary>
    private async Task HotSwitchModeAsync(int oldMode, int newMode)
    {
        if (IsBusyConnecting) return;
        _pendingReconnectPortId = null;
        var fromDesc = string.IsNullOrEmpty(_activeDesc) ? ModeName(oldMode) : _activeDesc;

        IsBusyConnecting = true;
        ConnPillText = "切换中";
        ShowHotHint($"正在从 {ModeName(oldMode)} 热切换到 {ModeName(newMode)}…", isBusy: true);

        FlushAssemblerIntoQueue();
        var oldBackend = _active;
        _active = null;
        _activeSerialPortId = null;
        _activeTcpEndpoint = null;
        _activeSshEndpoint = null;
        if (oldBackend is not null)
        {
            try { await Task.Run(oldBackend.Close); }
            catch { /* 忽略旧连接关闭异常 */ }
        }

        string targetDesc = BuildCurrentTargetDesc();
        try
        {
            var opened = await OpenCurrentModeBackendAsync();
            _active = opened;
            _activeDesc = targetDesc;
            IsPortOpen = true;
            _connectedSince = DateTime.Now;
            if (IsSerial)
            {
                RtsOn = _serialBackend.RtsEnabled;
                DtrOn = _serialBackend.DtrEnabled;
            }
            else
            {
                RtsOn = false; DtrOn = false; CtsOn = false; DsrOn = false;
            }
            AppLog.Info($"连接方式热切换成功：{fromDesc} → {targetDesc}");
            EmitSystemLine($"已从 {fromDesc} 热切换到 {targetDesc}");
            ShowHotHint($"已热切换到 {targetDesc}");
            StatusText = $"已热切换到 {targetDesc}";
        }
        catch (Exception ex)
        {
            _active = null;
            _activeSerialPortId = null;
            _activeTcpEndpoint = null;
            _activeSshEndpoint = null;
            IsPortOpen = false;
            OnLinkClosed();
            AppLog.Warn($"连接方式热切换失败：{fromDesc} → {targetDesc}", ex);
            EmitSystemLine($"从 {fromDesc} 热切换到 {targetDesc} 失败：{ex.Message}", isError: true);
            ShowHotHint($"切换失败：{ex.Message}", isError: true);
            StatusText = $"热切换失败: {ex.Message}";
        }
        finally
        {
            IsBusyConnecting = false;
            UpdateConnPill();
        }
    }

    /// <summary>串口已连接时原子热切换 COM 口：先开新口，失败回退下拉并保持原连接不断开。</summary>
    private async Task HotSwitchSerialPortAsync(DeviceInfo? prevDevice, DeviceInfo nextDevice)
    {
        if (IsBusyConnecting) return;
        _pendingReconnectPortId = null;

        var oldCfg = _serialBackend.CurrentConfig;
        var fromPort = oldCfg?.PortName ?? prevDevice?.Id ?? "原端口";
        var baud = SelectedBaud;
        if (baud <= 0)
        {
            RollbackDevice(prevDevice, fromPort);
            ShowHotHint("波特率非法，无法切换端口", isError: true);
            return;
        }

        var cfg = new SerialPortConfig(
            nextDevice.Id, baud, SelectedDataBits,
            (SerialParity)SelectedParityIndex,
            (SerialStopBits)SelectedStopBitsIndex);
        var paramStr = FormatSerialParams(baud, SelectedDataBits, SelectedParityIndex, SelectedStopBitsIndex);

        IsBusyConnecting = true;
        ConnPillText = "切换中";
        ShowHotHint($"正在热切换到 {nextDevice.Id}…", isBusy: true);

        try
        {
            FlushAssemblerIntoQueue();
            await Task.Run(() =>
            {
                _serialBackend.SwitchPort(cfg);
                _activeSerialPortId = cfg.PortName;
            });
            _active = _serialBackend;
            _activeDesc = $"串口 {nextDevice.Id} @ {paramStr}";
            IsPortOpen = true;
            RtsOn = _serialBackend.RtsEnabled;
            DtrOn = _serialBackend.DtrEnabled;
            AppLog.Info($"串口原子热切换成功：{fromPort} → {nextDevice.Id} @ {paramStr}");
            EmitSystemLine($"已从 {fromPort} 立即热切换到 {nextDevice.Id} @ {paramStr}");
            ShowHotHint($"已热切换到 {nextDevice.Id}");
            StatusText = $"已热切换到 {nextDevice.Id} @ {baud}";
        }
        catch (Exception ex)
        {
            RollbackDevice(prevDevice, fromPort);
            AppLog.Warn($"串口热切换失败（{fromPort} → {nextDevice.Id}），保持原连接", ex);
            EmitSystemLine($"切换到 {nextDevice.Id} 失败：{ex.Message}，仍保持 {fromPort}", isError: true);
            ShowHotHint($"切换到 {nextDevice.Id} 失败，仍保持 {fromPort}", isError: true);
            StatusText = $"热切换失败（保持 {fromPort}）: {ex.Message}";
        }
        finally
        {
            IsBusyConnecting = false;
            UpdateConnPill();
        }
    }

    private void RollbackDevice(DeviceInfo? prevDevice, string fromPort)
    {
        _suppressHotSwitch = true;
        try
        {
            SelectedDevice = prevDevice
                ?? PortItems.FirstOrDefault(p => string.Equals(p.Id, fromPort, StringComparison.OrdinalIgnoreCase));
        }
        finally
        {
            _suppressHotSwitch = false;
        }
    }

    /// <summary>串口已连接时在线热更新波特率/数据位/校验/停止位，不关闭或重开端口。</summary>
    private void ApplySerialParamsLive(Action revert)
    {
        if (IsBusyConnecting) return;
        var oldCfg = _serialBackend.CurrentConfig;
        var baud = SelectedBaud;
        if (baud <= 0 || oldCfg is null) return;

        var oldStr = FormatSerialParams(oldCfg.BaudRate, oldCfg.DataBits, (int)oldCfg.Parity, (int)oldCfg.StopBits);
        var newStr = FormatSerialParams(baud, SelectedDataBits, SelectedParityIndex, SelectedStopBitsIndex);
        if (oldStr == newStr) return;

        try
        {
            _serialBackend.UpdateParameters(
                baud, SelectedDataBits,
                (SerialParity)SelectedParityIndex,
                (SerialStopBits)SelectedStopBitsIndex);
            var portName = oldCfg.PortName;
            _activeDesc = $"串口 {portName} @ {newStr}";
            AppLog.Info($"串口参数热更新：{portName} {oldStr} → {newStr}");
            EmitSystemLine($"{portName} 参数已即时更新：{oldStr} → {newStr}（端口保持打开）");
            ShowHotHint($"参数已实时更新：{newStr}");
            StatusText = $"{portName} 参数已更新：{newStr}";
        }
        catch (Exception ex)
        {
            _suppressHotSwitch = true;
            try { revert(); }
            finally { _suppressHotSwitch = false; }
            AppLog.Warn($"串口参数热更新失败（保持 {oldStr}）", ex);
            EmitSystemLine($"参数更新失败：{ex.Message}（仍保持 {oldStr}）", isError: true);
            ShowHotHint($"参数更新失败：{ex.Message}", isError: true);
            StatusText = $"参数更新失败: {ex.Message}";
        }
    }

    /// <summary>TCP / SSH 已连接时回车或失焦触发端点热切换（参数未变化时静默跳过）。</summary>
    [RelayCommand]
    private async Task CommitHotEndpointAsync()
    {
        if (!IsPortOpen || IsSerial || IsBusyConnecting) return;

        if (IsTcp)
        {
            var nextEp = (TcpHost.Trim(), TcpPort, TcpTimeoutMs);
            if (_activeTcpEndpoint == nextEp) return;
            if (string.IsNullOrWhiteSpace(nextEp.Item1) || nextEp.TcpPort is <= 0 or > 65535)
            {
                ShowHotHint("TCP 地址或端口无效", isError: true);
                return;
            }
        }
        else if (IsSsh)
        {
            var nextEp = (SshHost.Trim(), SshPort, SshUser.Trim(), SshAuthIndex, SshKeyPath, SshPassword, SshKeyPassphrase);
            if (_activeSshEndpoint == nextEp) return;
            if (string.IsNullOrWhiteSpace(nextEp.Item1) || nextEp.SshPort is <= 0 or > 65535 || string.IsNullOrWhiteSpace(nextEp.Item3))
            {
                ShowHotHint("SSH 主机、端口或用户名无效", isError: true);
                return;
            }
        }

        var fromDesc = _activeDesc;
        var targetDesc = BuildCurrentTargetDesc();

        IsBusyConnecting = true;
        ConnPillText = "切换中";
        ShowHotHint($"正在热切换到 {targetDesc}…", isBusy: true);

        FlushAssemblerIntoQueue();
        var oldBackend = _active;
        _active = null;
        if (oldBackend is not null)
        {
            try { await Task.Run(oldBackend.Close); }
            catch { /* ignore */ }
        }

        try
        {
            var opened = await OpenCurrentModeBackendAsync();
            _active = opened;
            _activeDesc = targetDesc;
            IsPortOpen = true;
            _connectedSince = DateTime.Now;
            AppLog.Info($"端点热切换成功：{fromDesc} → {targetDesc}");
            EmitSystemLine($"已从 {fromDesc} 热切换到 {targetDesc}");
            ShowHotHint($"已热切换到 {targetDesc}");
            StatusText = $"已热切换到 {targetDesc}";
        }
        catch (Exception ex)
        {
            _active = null;
            _activeSerialPortId = null;
            _activeTcpEndpoint = null;
            _activeSshEndpoint = null;
            IsPortOpen = false;
            OnLinkClosed();
            AppLog.Warn($"端点热切换失败：{fromDesc} → {targetDesc}", ex);
            EmitSystemLine($"热切换到 {targetDesc} 失败：{ex.Message}", isError: true);
            ShowHotHint($"切换失败：{ex.Message}", isError: true);
            StatusText = $"热切换失败: {ex.Message}";
        }
        finally
        {
            IsBusyConnecting = false;
            UpdateConnPill();
        }
    }

    private string BuildCurrentTargetDesc()
    {
        if (IsSerial)
            return $"串口 {SelectedDevice?.Id ?? "未选"} @ {FormatSerialParams(SelectedBaud, SelectedDataBits, SelectedParityIndex, SelectedStopBitsIndex)}";
        if (IsTcp)
            return $"TCP {TcpHost.Trim()}:{TcpPort}";
        return $"SSH {SshUser.Trim()}@{SshHost.Trim()}:{SshPort}（{(SshAuthIndex == 1 ? "私钥" : "密码")}认证）";
    }

    private async Task<IBusBackend> OpenCurrentModeBackendAsync()
    {
        if (IsSerial)
        {
            if (SelectedDevice is null)
                throw new InvalidOperationException("未选择串口设备");
            var baud = SelectedBaud;
            if (baud <= 0)
                throw new InvalidOperationException($"波特率非法 \"{BaudText.Trim()}\"");
            var cfg = new SerialPortConfig(
                SelectedDevice.Id, baud, SelectedDataBits,
                (SerialParity)SelectedParityIndex,
                (SerialStopBits)SelectedStopBitsIndex);
            await Task.Run(() => _serialBackend.Open(cfg));
            _activeSerialPortId = cfg.PortName;
            _activeTcpEndpoint = null;
            _activeSshEndpoint = null;
            return _serialBackend;
        }
        if (IsTcp)
        {
            var host = TcpHost.Trim();
            if (string.IsNullOrWhiteSpace(host) || TcpPort is <= 0 or > 65535)
                throw new InvalidOperationException("TCP 地址或端口非法");
            var cfg = new TcpConfig(host, TcpPort, TcpTimeoutMs);
            await Task.Run(() => _tcpBackend.Open(cfg));
            _activeSerialPortId = null;
            _activeTcpEndpoint = (host, TcpPort, TcpTimeoutMs);
            _activeSshEndpoint = null;
            return _tcpBackend;
        }
        else
        {
            var host = SshHost.Trim();
            var user = SshUser.Trim();
            if (string.IsNullOrWhiteSpace(host) || SshPort is <= 0 or > 65535 || string.IsNullOrWhiteSpace(user))
                throw new InvalidOperationException("SSH 主机、端口或用户名非法");
            var cfg = new SshConfig(host, SshPort, user,
                SshAuthIndex == 0 ? SshPassword : null,
                SshAuthIndex == 1 ? SshKeyPath : null,
                SshAuthIndex == 1 ? SshKeyPassphrase : null,
                _termCols, _termRows);
            await Task.Run(() => _sshBackend.Open(cfg));
            _activeSerialPortId = null;
            _activeTcpEndpoint = null;
            _activeSshEndpoint = (host, SshPort, user, SshAuthIndex, SshKeyPath, SshPassword, SshKeyPassphrase);
            return _sshBackend;
        }
    }

    private static string ModeName(int idx) => idx switch
    {
        0 => "串口",
        1 => "TCP",
        2 => "SSH",
        _ => "未知",
    };

    private static string FormatSerialParams(int baud, int dataBits, int parityIndex, int stopBitsIndex)
    {
        var p = parityIndex switch
        {
            1 => "E",
            2 => "O",
            3 => "M",
            4 => "S",
            _ => "N",
        };
        var s = stopBitsIndex switch
        {
            1 => "1.5",
            2 => "2",
            _ => "1",
        };
        return $"{baud} {dataBits}{p}{s}";
    }

    private static string DefaultLogPath()
        => System.IO.Path.Combine(ConfigStorage.DefaultLogsDir,
            $"serial_{DateTime.Now:yyyyMMdd_HHmmss}.log");

    private string BuildLogTargetToken()
    {
        var raw = IsSerial
            ? (SelectedDevice?.Id ?? "serial")
            : IsTcp
                ? $"tcp_{TcpHost.Trim()}_{TcpPort}"
                : $"ssh_{SshHost.Trim()}_{SshPort}";
        var invalid = System.IO.Path.GetInvalidFileNameChars();
        var sb = new StringBuilder(raw.Length);
        foreach (var ch in raw)
        {
            if (Array.IndexOf(invalid, ch) >= 0 || char.IsWhiteSpace(ch) || ch == ':')
                sb.Append('_');
            else
                sb.Append(ch);
        }
        var token = sb.ToString().Trim('_');
        return string.IsNullOrEmpty(token) ? "session" : token;
    }

    private string BuildFreshLogPath(string? preferredDir = null)
    {
        var dir = !string.IsNullOrWhiteSpace(preferredDir)
            ? preferredDir
            : ConfigStorage.DefaultLogsDir;
        var stamp = DateTime.Now.ToString("yyyyMMdd_HHmmss");
        var target = BuildLogTargetToken();
        var path = System.IO.Path.Combine(dir, $"{target}_{stamp}.log");
        if (File.Exists(path))
            path = System.IO.Path.Combine(dir, $"{target}_{stamp}_{DateTime.Now:fff}.log");
        return path;
    }

    // ---------- 命令 ----------

    [RelayCommand]
    private async Task RefreshPorts() => await RefreshPortsCoreAsync(silent: false, isStartup: false);

    private async Task LoadPortsAsync() => await RefreshPortsCoreAsync(silent: false, isStartup: true);

    /// <summary>响应 Windows WM_DEVICECHANGE 热插拔事件：静默刷新串口列表，并在满足条件时触发串口自动重连。</summary>
    public async Task HandleDeviceChangeAsync() => await RefreshPortsCoreAsync(silent: true, isStartup: false);

    private async Task RefreshPortsCoreAsync(bool silent, bool isStartup)
    {
        IReadOnlyList<DeviceInfo> items;
        try
        {
            items = await Task.Run(_serialBackend.Scan);
        }
        catch (Exception ex)
        {
            AppLog.Warn("串口扫描失败", ex);
            if (!silent)
                StatusText = $"串口扫描失败: {ex.Message}";
            return;
        }

        var prevId = _activeSerialPortId ?? SelectedDevice?.Id ?? _serialBackend.CurrentConfig?.PortName ?? _pendingReconnectPortId ?? _savedPortName;
        var listChanged = items.Count != PortItems.Count ||
                          !items.Select(d => (d.Id, d.DisplayName))
                                .SequenceEqual(PortItems.Select(d => (d.Id, d.DisplayName)));

        if (listChanged || PortItems.Count == 0)
        {
            _suppressHotSwitch = true;
            try
            {
                PortItems = new ObservableCollection<DeviceInfo>(items);
                var matched = prevId is not null
                    ? items.FirstOrDefault(d => string.Equals(d.Id, prevId, StringComparison.OrdinalIgnoreCase))
                    : null;
                SelectedDevice = matched ?? items.FirstOrDefault();
            }
            finally
            {
                _suppressHotSwitch = false;
            }
        }

        if (!silent)
        {
            AppLog.Info(items.Count > 0
                ? $"串口扫描：发现 {items.Count} 个（{string.Join(", ", items.Select(d => d.Id))}）"
                : "串口扫描：未发现串口");
            if (!(isStartup && !string.IsNullOrWhiteSpace(_startupConfigWarning)))
            {
                StatusText = items.Count > 0
                    ? $"发现 {items.Count} 个串口"
                    : "未发现串口（插入设备后将自动刷新）";
            }
        }
        else if (listChanged)
        {
            AppLog.Info(items.Count > 0
                ? $"热插拔刷新：当前 {items.Count} 个串口（{string.Join(", ", items.Select(d => d.Id))}）"
                : "热插拔刷新：当前无可用串口");
        }

        // 串口异常拔线后端口重现：仅当开启「断线自动重连」且存在待重连目标时自动重连
        if (!IsPortOpen && !IsBusyConnecting && IsSerial && AutoReconnect && !string.IsNullOrWhiteSpace(_pendingReconnectPortId))
        {
            var reconnectTarget = items.FirstOrDefault(d =>
                string.Equals(d.Id, _pendingReconnectPortId, StringComparison.OrdinalIgnoreCase));
            if (reconnectTarget is not null)
                await AutoReconnectSerialAsync(reconnectTarget);
        }
    }

    private async Task AutoReconnectSerialAsync(DeviceInfo target)
    {
        if (IsPortOpen || IsBusyConnecting || !IsSerial || !AutoReconnect)
            return;

        var portId = target.Id;
        _pendingReconnectPortId = null;
        _suppressHotSwitch = true;
        try { SelectedDevice = target; }
        finally { _suppressHotSwitch = false; }

        var targetDesc = BuildCurrentTargetDesc();
        IsBusyConnecting = true;
        ConnPillText = "连接中";
        ShowHotHint($"检测到 {portId} 重现，正在自动重连…", isBusy: true, autoClearMs: 0);
        StatusText = $"检测到 {portId} 重现，正在自动重连…";

        try
        {
            IBusBackend opened;
            try
            {
                opened = await OpenCurrentModeBackendAsync();
            }
            catch
            {
                // USB-CDC 刚枚举就绪时驱动可能短暂占用，等待 600ms 兜底重试一次
                await Task.Delay(600);
                if (!AutoReconnect || !IsSerial) return;
                opened = await OpenCurrentModeBackendAsync();
            }

            _active = opened;
            _activeDesc = targetDesc;
            IsPortOpen = true;
            _connectedSince = DateTime.Now;
            RtsOn = _serialBackend.RtsEnabled;
            DtrOn = _serialBackend.DtrEnabled;
            AppLog.Info($"串口自动重连成功：{targetDesc}");
            EmitSystemLine($"检测到 {portId} 重现，已自动重连（{FormatSerialParams(SelectedBaud, SelectedDataBits, SelectedParityIndex, SelectedStopBitsIndex)}）");
            ShowHotHint($"已自动重连 {portId}");
            StatusText = $"已自动重连 {portId} @ {SelectedBaud}";
        }
        catch (Exception ex)
        {
            AppLog.Warn($"串口自动重连失败：{targetDesc}", ex);
            if (AutoReconnect)
                _pendingReconnectPortId = portId;
            ShowHotHint($"自动重连 {portId} 失败：{ex.Message}", isError: true);
            StatusText = $"自动重连失败: {ex.Message}";
        }
        finally
        {
            IsBusyConnecting = false;
            UpdateConnPill();
        }
    }

    [RelayCommand(CanExecute = nameof(CanTogglePort))]
    private async Task TogglePortAsync()
    {
        // 手动连接或手动断开一律清除待自动重连目标（用户手动断开绝不触发自动重连）
        _pendingReconnectPortId = null;

        if (IsPortOpen)
        {
            AppLog.Info($"用户断开 {_activeDesc}");
            FlushAssemblerIntoQueue();
            var closing = _active;
            _active = null;
            _activeSerialPortId = null;
            _activeTcpEndpoint = null;
            _activeSshEndpoint = null;
            if (closing is not null)
            {
                try { await Task.Run(closing.Close); }
                catch { /* ignore */ }
            }
            IsPortOpen = false;
            OnLinkClosed();
            UpdateConnPill();
            ShowHotHint(string.Empty);
            StatusText = "已断开";
            return;
        }

        var targetDesc = BuildCurrentTargetDesc();
        IsBusyConnecting = true;
        ConnPillText = "连接中";
        StatusText = $"{targetDesc} 连接中…";
        try
        {
            var opened = await OpenCurrentModeBackendAsync();
            _active = opened;
            _activeDesc = targetDesc;
            AppLog.Info($"连接成功：{targetDesc}");
            IsPortOpen = true;
            _connectedSince = DateTime.Now;
            if (IsSerial)
            {
                RtsOn = _serialBackend.RtsEnabled;
                DtrOn = _serialBackend.DtrEnabled;
                StatusText = $"已打开 {SelectedDevice!.Id} @ {SelectedBaud}";
            }
            else if (IsTcp)
            {
                StatusText = $"TCP {TcpHost.Trim()}:{TcpPort} 已连接";
            }
            else
            {
                StatusText = $"SSH {SshUser.Trim()}@{SshHost.Trim()}:{SshPort} 已连接";
            }
            ShowHotHint(string.Empty);
        }
        catch (Exception ex)
        {
            AppLog.Warn($"连接失败：{targetDesc}", ex);
            StatusText = $"连接失败: {ex.Message}";
            ShowHotHint($"连接失败：{ex.Message}", isError: true);
        }
        finally
        {
            IsBusyConnecting = false;
            UpdateConnPill();
        }
    }

    private void OnLinkClosed()
    {
        _connectedSince = null;
        _rateWindow.Clear();
        RxRateText = "0 B/s";
        ElapsedText = string.Empty;
        RtsOn = false;
        DtrOn = false;
        CtsOn = false;
        DsrOn = false;
    }

    private bool CanTogglePort()
        => !IsBusyConnecting && (IsPortOpen
           || (IsSerial
               ? SelectedDevice is not null
               : IsTcp
                   ? !string.IsNullOrWhiteSpace(TcpHost) && TcpPort is > 0 and <= 65535
                   : !string.IsNullOrWhiteSpace(SshHost) && SshPort is > 0 and <= 65535
                     && !string.IsNullOrWhiteSpace(SshUser)));

    // ---------- 发送、行尾、转义与发送历史 ----------

    private string CurrentLineEndingString() => TxLineEndingIndex switch
    {
        1 => "\n",
        2 => "\r",
        3 => "\r\n",
        _ => string.Empty,
    };

    private string CurrentLineEndingLabel() => TxLineEndingIndex switch
    {
        1 => "+LF",
        2 => "+CR",
        3 => "+CRLF",
        _ => string.Empty,
    };

    /// <summary>单遍解析多帧文本模式常用转义序列：\r、\n、\t、\\。</summary>
    public static string UnescapeText(string text)
    {
        if (string.IsNullOrEmpty(text) || !text.Contains('\\'))
            return text;
        var sb = new StringBuilder(text.Length);
        for (var i = 0; i < text.Length; i++)
        {
            if (text[i] == '\\' && i + 1 < text.Length)
            {
                switch (text[i + 1])
                {
                    case 'r': sb.Append('\r'); i++; continue;
                    case 'n': sb.Append('\n'); i++; continue;
                    case 't': sb.Append('\t'); i++; continue;
                    case '\\': sb.Append('\\'); i++; continue;
                }
            }
            sb.Append(text[i]);
        }
        return sb.ToString();
    }

    partial void OnTxLineEndingIndexChanged(int value)
    {
        if (value is < 0 or > 3)
        {
            TxLineEndingIndex = Math.Clamp(value, 0, 3);
            return;
        }
        UpdateTxValidation();
        if (!_loadingSettings)
            SaveUiSettings();
    }

    private void RecordSendHistory(string content, bool isHex)
    {
        if (string.IsNullOrEmpty(content)) return;
        for (var i = SendHistory.Count - 1; i >= 0; i--)
        {
            if (SendHistory[i].IsHex == isHex && string.Equals(SendHistory[i].Content, content, StringComparison.Ordinal))
                SendHistory.RemoveAt(i);
        }
        SendHistory.Insert(0, new SendHistoryItem(content, isHex));
        while (SendHistory.Count > MaxSendHistory)
            SendHistory.RemoveAt(SendHistory.Count - 1);
        _historyCursor = -1;
        OnPropertyChanged(nameof(HasSendHistory));
        SaveUiSettings();
    }

    /// <summary>主发送框历史导航：delta &gt; 0 向上（更早），delta &lt; 0 向下（更新/回到草稿）。</summary>
    public bool NavigateHistory(int delta)
    {
        if (SendHistory.Count == 0) return false;
        if (delta > 0)
        {
            if (_historyCursor < 0)
            {
                _historyDraft = TxInput;
                _historyDraftHex = TxHexMode;
                _historyCursor = 0;
            }
            else if (_historyCursor + 1 < SendHistory.Count)
            {
                _historyCursor++;
            }
            ApplyHistoryCore(SendHistory[_historyCursor].Content, SendHistory[_historyCursor].IsHex);
            return true;
        }

        if (delta < 0)
        {
            if (_historyCursor < 0) return false;
            _historyCursor--;
            if (_historyCursor < 0)
                ApplyHistoryCore(_historyDraft, _historyDraftHex);
            else
                ApplyHistoryCore(SendHistory[_historyCursor].Content, SendHistory[_historyCursor].IsHex);
            return true;
        }
        return false;
    }

    private void ApplyHistoryCore(string content, bool isHex)
    {
        _applyingHistory = true;
        try
        {
            TxHexMode = isHex;
            TxInput = content;
        }
        finally
        {
            _applyingHistory = false;
        }
    }

    [RelayCommand]
    private void ApplyHistoryItem(SendHistoryItem? item)
    {
        if (item is null) return;
        _historyCursor = -1;
        ApplyHistoryCore(item.Content, item.IsHex);
    }

    [RelayCommand]
    private void ClearSendHistory()
    {
        if (SendHistory.Count == 0) return;
        SendHistory.Clear();
        _historyCursor = -1;
        OnPropertyChanged(nameof(HasSendHistory));
        SaveUiSettings();
    }

    private void UpdateTxValidation()
    {
        var text = TxInput ?? string.Empty;
        if (TxHexMode)
        {
            if (string.IsNullOrWhiteSpace(text))
            {
                TxInfoText = "0 字节";
                IsTxValid = false;
                IsTxInvalidHex = false;
            }
            else if (Hex.TryParse(text, out var bytes, out var err))
            {
                TxInfoText = $"{bytes.Length} 字节 (HEX)";
                IsTxValid = bytes.Length > 0;
                IsTxInvalidHex = false;
            }
            else
            {
                TxInfoText = string.IsNullOrWhiteSpace(err) ? "HEX 格式错误" : err;
                IsTxValid = false;
                IsTxInvalidHex = true;
            }
        }
        else
        {
            var textCount = Encoding.UTF8.GetByteCount(text);
            var le = CurrentLineEndingString();
            var total = textCount > 0 ? textCount + le.Length : 0;
            var leHint = le.Length > 0 ? $" ({CurrentLineEndingLabel()})" : string.Empty;
            TxInfoText = textCount > 0 ? $"{total} 字节 (UTF-8){leHint}" : "0 字节";
            IsTxValid = textCount > 0;
            IsTxInvalidHex = false;
        }
        OnPropertyChanged(nameof(CanSendNow));
        SendCommand.NotifyCanExecuteChanged();
    }

    [RelayCommand(CanExecute = nameof(CanSend))]
    private void Send() => SendMain(silent: false);

    private bool SendMain(bool silent)
    {
        var text = TxInput;
        if (TxHexMode)
        {
            if (!Hex.TryParse(text, out var bytes, out var err))
            {
                if (!silent) StatusText = string.IsNullOrWhiteSpace(err) ? "HEX 格式错误：需要偶数个合法十六进制字符" : err;
                return false;
            }
            if (bytes.Length == 0) return false;
            if (!WriteBytes(bytes, silent: silent)) return false;
            if (!silent) RecordSendHistory(text, isHex: true);
        }
        else
        {
            if (string.IsNullOrEmpty(text)) return false;
            var payload = text + CurrentLineEndingString();
            var bytes = Encoding.UTF8.GetBytes(payload);
            if (bytes.Length == 0) return false;
            if (!WriteBytes(bytes, silent: silent)) return false;
            if (!silent) RecordSendHistory(text, isHex: false);
        }
        return true;
    }

    private bool CanSend() => CanSendNow;

    public event EventHandler<SshHostKeyChallenge>? HostKeyChallenge;

    private void OnSshHostKeyVerifying(object? sender, SshHostKeyChallenge e)
    {
        var d = Application.Current?.Dispatcher;
        if (d is null || d.CheckAccess())
            VerifyHostKey(e);
        else
            d.Invoke(() => VerifyHostKey(e));
    }

    public bool VerifyHostKey(SshHostKeyChallenge e)
    {
        var result = _knownHosts.Verify(e.Host, e.Port, e.Algorithm, e.FingerprintSha256);
        if (result == KnownHostResult.Trusted)
        {
            e.Accepted = true;
            return true;
        }
        e.Changed = result == KnownHostResult.Changed;
        AppLog.Warn($"SSH 主机指纹待裁决：{e.Host}:{e.Port} {e.Algorithm} " +
                    $"{(e.Changed ? "【指纹变更】" : "【首次连接】")} SHA256={e.FingerprintSha256}");
        HostKeyChallenge?.Invoke(this, e);
        if (e.Accepted)
        {
            _knownHosts.Trust(e.Host, e.Port, e.Algorithm, e.FingerprintSha256);
            AppLog.Info($"SSH 主机指纹已信任：{e.Host}:{e.Port} {e.Algorithm}");
        }
        else
        {
            AppLog.Warn($"SSH 主机指纹被拒绝：{e.Host}:{e.Port} {e.Algorithm}");
        }
        return e.Accepted;
    }

    public void NotifyTerminalResized(int cols, int rows)
    {
        _termCols = cols;
        _termRows = rows;
        if (ReferenceEquals(_active, _sshBackend) && _sshBackend.IsOpen)
            _sshBackend.ResizeTerminal(cols, rows);
    }

    public void SendTerminalBytes(byte[] bytes)
    {
        if (bytes.Length == 0 || _active is null) return;
        try
        {
            _active.Write(bytes);
        }
        catch (Exception ex)
        {
            AppLog.Warn($"终端发送失败（{bytes.Length} 字节）", ex);
            StatusText = $"发送失败: {ex.Message}";
            return;
        }
        AppendWaveEdges(_txEdges, bytes, DateTime.Now, ref _txPrevLevel, ref _txLastEndSec);
        TxCount += bytes.Length;
    }

    private bool WriteBytes(byte[] bytes, string? label = null, bool silent = false, string? tag = null)
    {
        if (bytes.Length == 0) return false;
        if (_active is null)
        {
            StatusText = "连接未打开";
            return false;
        }
        try
        {
            _active.Write(bytes);
        }
        catch (Exception ex)
        {
            AppLog.Warn($"发送失败（{bytes.Length} 字节{(label is null ? "" : $"，{label}")}）", ex);
            StatusText = $"发送失败: {ex.Message}";
            return false;
        }
        _rxQueue.Enqueue(new RxItem(DateTime.Now, bytes, IsTx: true, Tag: tag));
        AppendWaveEdges(_txEdges, bytes, DateTime.Now, ref _txPrevLevel, ref _txLastEndSec);
        TxCount += bytes.Length;
        if (!silent)
        {
            AppLog.Info(label is null ? $"手动发送 {bytes.Length} 字节" : $"发送{label}（{bytes.Length} 字节）");
            StatusText = label is null ? $"已发送 {bytes.Length} 字节" : $"已发送 {label}（{bytes.Length} 字节）";
        }
        return true;
    }

    // ---------- 多帧发送 ----------

    internal void SendFrame(SendFrameViewModel frame)
    {
        if (!IsPortOpen)
        {
            StatusText = "请先打开连接";
            return;
        }
        if (frame.IsHex)
        {
            if (!Hex.TryParse(frame.Content, out var bytes, out var err))
            {
                StatusText = $"帧 #{frame.Index} {(string.IsNullOrWhiteSpace(err) ? "HEX 格式错误" : err)}";
                return;
            }
            if (bytes.Length == 0) return;
            WriteBytes(bytes, $"帧 #{frame.Index}");
        }
        else
        {
            if (string.IsNullOrEmpty(frame.Content)) return;
            var payload = UnescapeText(frame.Content) + CurrentLineEndingString();
            WriteBytes(Encoding.UTF8.GetBytes(payload), $"帧 #{frame.Index}");
        }
    }

    private void CyclicTick(object? sender, EventArgs e)
    {
        if (!IsPortOpen) return;
        var now = DateTime.Now;

        if (TxCyclic && now >= _txNextDue)
        {
            _txNextDue = now.AddMilliseconds(Math.Max(TxPeriodMs, CyclicTickMs));
            SendMain(silent: true);
        }

        foreach (var f in SendFrames)
        {
            if (!f.IsCyclic) continue;
            var period = Math.Max(f.PeriodMs, CyclicTickMs);
            if (now < f.NextDue) continue;
            f.NextDue = now.AddMilliseconds(period);
            if (f.IsHex)
            {
                if (!Hex.TryParse(f.Content, out var bytes) || bytes.Length == 0) continue;
                WriteBytes(bytes, $"帧 #{f.Index}", silent: true);
            }
            else
            {
                if (string.IsNullOrEmpty(f.Content)) continue;
                var payload = UnescapeText(f.Content) + CurrentLineEndingString();
                var bytes = Encoding.UTF8.GetBytes(payload);
                if (bytes.Length > 0) WriteBytes(bytes, $"帧 #{f.Index}", silent: true);
            }
        }
    }

    [RelayCommand]
    private void AddFrame()
    {
        var frame = new SendFrameViewModel(this) { PeriodMs = 1000 };
        frame.PropertyChanged += OnFramePropertyChanged;
        SendFrames.Add(frame);
        if (!_seeding) AppLog.Info($"新增发送帧 #{frame.Index}（共 {SendFrames.Count} 条）");
    }

    private bool _seeding;

    [RelayCommand(CanExecute = nameof(CanRemoveFrame))]
    private void RemoveSelectedFrame()
    {
        if (SelectedFrame is null) return;
        RemoveFrame(SelectedFrame);
    }

    [RelayCommand]
    private void RemoveFrame(SendFrameViewModel? frame)
    {
        if (frame is null) return;
        AppLog.Info($"删除发送帧 #{frame.Index}（剩 {SendFrames.Count - 1} 条）");
        frame.PropertyChanged -= OnFramePropertyChanged;
        SendFrames.Remove(frame);
    }

    private bool CanRemoveFrame() => SelectedFrame is not null;

    [RelayCommand]
    private void ClearFrames()
    {
        AppLog.Info($"清空发送帧列表（原 {SendFrames.Count} 条）");
        foreach (var f in SendFrames)
            f.PropertyChanged -= OnFramePropertyChanged;
        SendFrames.Clear();
    }

    private void OnSendFramesChanged(object? sender, NotifyCollectionChangedEventArgs e)
    {
        if (_loadingFrames) return;
        for (var i = 0; i < SendFrames.Count; i++)
            SendFrames[i].Index = i + 1;
        SaveFrames();
    }

    private void OnFramePropertyChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs e)
    {
        if (_loadingFrames) return;
        if (e.PropertyName is nameof(SendFrameViewModel.Content)
            or nameof(SendFrameViewModel.Note)
            or nameof(SendFrameViewModel.IsHex)
            or nameof(SendFrameViewModel.PeriodMs)
            or nameof(SendFrameViewModel.IsCyclic))
            SaveFrames();
    }

    // ---------- 帧配置持久化 ----------

    private sealed record FrameDto(string Content, string Note, bool IsHex, int PeriodMs, bool IsCyclic);

    private static string FramesConfigPath => ConfigStorage.GetPath("send_frames.json");

    private void LoadFrames()
    {
        var readPath = ConfigStorage.ResolveReadPath("send_frames.json");
        _loadingFrames = true;
        var needSaveSeed = false;
        try
        {
            if (File.Exists(readPath))
            {
                var dto = JsonSerializer.Deserialize<List<FrameDto>>(File.ReadAllText(readPath));
                if (dto is not null)
                {
                    foreach (var d in dto)
                    {
                        var frame = new SendFrameViewModel(this)
                        {
                            Content = d.Content ?? string.Empty,
                            Note = d.Note ?? string.Empty,
                            IsHex = d.IsHex,
                            PeriodMs = d.PeriodMs,
                            IsCyclic = d.IsCyclic,
                        };
                        frame.PropertyChanged += OnFramePropertyChanged;
                        SendFrames.Add(frame);
                    }
                }
                else
                {
                    var bak = ConfigStorage.BackupCorrupt(readPath);
                    AppLog.Warn($"帧配置为空对象，已备份至 {bak ?? "（未备份）"}：{readPath}");
                    ReportCorruptConfig("多帧发送", bak);
                }
            }
        }
        catch (Exception ex)
        {
            var bak = ConfigStorage.BackupCorrupt(readPath);
            AppLog.Warn($"帧配置加载失败，已备份至 {bak ?? "（未备份）"} 并回退默认空帧：{readPath}", ex);
            ReportCorruptConfig("多帧发送", bak);
        }
        finally
        {
            if (SendFrames.Count == 0)
            {
                _seeding = true;
                for (var i = 0; i < 8; i++)
                    AddFrame();
                _seeding = false;
                needSaveSeed = true;
            }
            for (var i = 0; i < SendFrames.Count; i++)
                SendFrames[i].Index = i + 1;
            _loadingFrames = false;
        }
        if (needSaveSeed)
            SaveFrames();
    }

    private void SaveFrames()
    {
        if (_loadingFrames) return;
        try
        {
            var dto = SendFrames.Select(f => new FrameDto(f.Content, f.Note, f.IsHex, f.PeriodMs, f.IsCyclic)).ToList();
            ConfigStorage.WriteJsonAtomic(FramesConfigPath, dto);
        }
        catch (Exception ex)
        {
            AppLog.Warn($"帧配置保存失败：{FramesConfigPath}", ex);
            StatusText = $"帧配置保存失败: {ex.Message}";
        }
    }

    // ---------- 字段曲线配置持久化 ----------

    private sealed record PlotDto(
        bool Enabled, string Name, string Template, string CommandHex,
        int Offset, int Width, bool BigEndian, bool Signed, double Scale, string Unit,
        string? ColorHex = null);

    private static string PlotsConfigPath => ConfigStorage.GetPath("field_plots.json");

    private void LoadPlots()
    {
        var readPath = ConfigStorage.ResolveReadPath("field_plots.json");
        try
        {
            if (File.Exists(readPath))
            {
                var dto = JsonSerializer.Deserialize<List<PlotDto>>(File.ReadAllText(readPath));
                if (dto is not null)
                {
                    for (var i = 0; i < dto.Count; i++)
                        AddPlotCore(MapPlot(dto[i], i));
                }
                else
                {
                    var bak = ConfigStorage.BackupCorrupt(readPath);
                    AppLog.Warn($"曲线配置格式非法，已备份至 {bak ?? "（未备份）"}：{readPath}");
                    ReportCorruptConfig("字段曲线", bak);
                }
            }
        }
        catch (Exception ex)
        {
            var bak = ConfigStorage.BackupCorrupt(readPath);
            AppLog.Warn($"曲线配置加载失败，已备份至 {bak ?? "（未备份）"} 并回退默认样例：{readPath}", ex);
            ReportCorruptConfig("字段曲线", bak);
        }
        if (FieldPlots.Count == 0)
        {
            AddPlotCore(MapPlot(new PlotDto(true, "temp", "AA55 传感器遥测帧", "81", 0, 2, true, true, 0.01, "°C", FieldPlotViewModel.DefaultPalette[0]), 0));
            SavePlots();
        }
    }

    private static FieldPlotViewModel MapPlot(PlotDto d, int idx) => new()
    {
        Enabled = d.Enabled,
        Name = d.Name ?? $"curve{idx + 1}",
        ColorHex = IsValidHex(d.ColorHex)
            ? d.ColorHex!
            : FieldPlotViewModel.DefaultPalette[idx % FieldPlotViewModel.DefaultPalette.Length],
        Template = d.Template ?? string.Empty,
        CommandHex = d.CommandHex ?? string.Empty,
        Offset = d.Offset,
        Width = d.Width,
        BigEndian = d.BigEndian,
        Signed = d.Signed,
        Scale = d.Scale,
        Unit = d.Unit ?? string.Empty,
    };

    private void SavePlots()
    {
        try
        {
            var dto = FieldPlots.Select(p => new PlotDto(
                p.Enabled, p.Name, p.Template, p.CommandHex,
                p.Offset, p.Width, p.BigEndian, p.Signed, p.Scale, p.Unit, p.ColorHex)).ToList();
            ConfigStorage.WriteJsonAtomic(PlotsConfigPath, dto);
        }
        catch (Exception ex)
        {
            AppLog.Warn($"曲线配置保存失败：{PlotsConfigPath}", ex);
            StatusText = $"曲线配置保存失败: {ex.Message}";
        }
    }

    private void AddPlotCore(FieldPlotViewModel plot)
    {
        plot.ConfigChanged += OnPlotConfigChanged;
        plot.VisualChanged += OnPlotVisualChanged;
        lock (_plotLock)
        {
            FieldPlots.Add(plot);
        }
    }

    [RelayCommand]
    private void AddPlot()
    {
        var n = FieldPlots.Count + 1;
        var color = FieldPlotViewModel.DefaultPalette[(n - 1) % FieldPlotViewModel.DefaultPalette.Length];
        AddPlotCore(new FieldPlotViewModel { Name = $"curve{n}", ColorHex = color });
        SelectedPlot = FieldPlots[^1];
        SavePlots();
        AppLog.Info($"新增字段曲线 curve{n}（共 {FieldPlots.Count} 条）");
    }

    [RelayCommand(CanExecute = nameof(CanRemovePlot))]
    private void RemoveSelectedPlot()
    {
        if (SelectedPlot is null) return;
        RemovePlot(SelectedPlot);
    }

    [RelayCommand]
    private void RemovePlot(FieldPlotViewModel? plot)
    {
        if (plot is null) return;
        AppLog.Info($"删除字段曲线 {plot.Name}（剩 {FieldPlots.Count - 1} 条）");
        plot.ConfigChanged -= OnPlotConfigChanged;
        plot.VisualChanged -= OnPlotVisualChanged;
        lock (_plotLock)
        {
            FieldPlots.Remove(plot);
        }
        SavePlots();
        FieldPlotsRendered?.Invoke(this, EventArgs.Empty);
    }

    private bool CanRemovePlot() => SelectedPlot is not null;

    [RelayCommand]
    private void ClearPlots()
    {
        AppLog.Info($"清空字段曲线（原 {FieldPlots.Count} 条）");
        foreach (var p in FieldPlots)
        {
            p.ConfigChanged -= OnPlotConfigChanged;
            p.VisualChanged -= OnPlotVisualChanged;
        }
        lock (_plotLock)
        {
            FieldPlots.Clear();
        }
        SavePlots();
        FieldPlotsRendered?.Invoke(this, EventArgs.Empty);
    }

    private void OnFieldPlotsChanged(object? sender, NotifyCollectionChangedEventArgs e)
        => OnPropertyChanged(nameof(CanRemovePlot));

    private void OnPlotConfigChanged(FieldPlotViewModel p)
    {
        lock (_plotLock)
        {
            p.Pts.Clear();
        }
        SavePlots();
        FieldPlotsRendered?.Invoke(this, EventArgs.Empty);
    }

    private void OnPlotVisualChanged(FieldPlotViewModel p)
    {
        SavePlots();
        FieldPlotsRendered?.Invoke(this, EventArgs.Empty);
    }

    // ---------- 自动应答持久化 ----------

    private sealed record ReplyDto(
        bool Enabled, string Name, string Template, string CommandHex,
        string MatchHex, string ReplyHex, int DelayMs, bool Once);

    private static string RepliesConfigPath => ConfigStorage.GetPath("auto_reply.json");

    private void LoadReplies()
    {
        var readPath = ConfigStorage.ResolveReadPath("auto_reply.json");
        try
        {
            if (File.Exists(readPath))
            {
                var dto = JsonSerializer.Deserialize<List<ReplyDto>>(File.ReadAllText(readPath));
                if (dto is not null)
                {
                    foreach (var d in dto)
                    {
                        var r = new AutoReplyViewModel
                        {
                            Enabled = d.Enabled,
                            Name = d.Name ?? "reply",
                            Template = d.Template ?? string.Empty,
                            CommandHex = d.CommandHex ?? string.Empty,
                            MatchHex = d.MatchHex ?? string.Empty,
                            ReplyHex = d.ReplyHex ?? string.Empty,
                            DelayMs = d.DelayMs,
                            Once = d.Once,
                        };
                        AddReplyCore(r);
                        AutoReplies.Add(r);
                    }
                }
                else
                {
                    var bak = ConfigStorage.BackupCorrupt(readPath);
                    AppLog.Warn($"应答配置格式非法，已备份至 {bak ?? "（未备份）"}：{readPath}");
                    ReportCorruptConfig("自动应答", bak);
                }
            }
        }
        catch (Exception ex)
        {
            var bak = ConfigStorage.BackupCorrupt(readPath);
            AppLog.Warn($"应答配置加载失败，已备份至 {bak ?? "（未备份）"} 并回退空规则：{readPath}", ex);
            ReportCorruptConfig("自动应答", bak);
        }
        if (AutoReplies.Count == 0)
        {
            for (var i = 0; i < 2; i++)
            {
                var r = new AutoReplyViewModel { Name = $"reply{i + 1}" };
                AddReplyCore(r);
                AutoReplies.Add(r);
            }
            SaveReplies();
        }
        UpdateActiveReplyCount();
    }

    private void SaveReplies()
    {
        try
        {
            var dto = AutoReplies.Select(r => new ReplyDto(
                r.Enabled, r.Name, r.Template, r.CommandHex,
                r.MatchHex, r.ReplyHex, r.DelayMs, r.Once)).ToList();
            ConfigStorage.WriteJsonAtomic(RepliesConfigPath, dto);
        }
        catch (Exception ex)
        {
            AppLog.Warn($"应答配置保存失败：{RepliesConfigPath}", ex);
            StatusText = $"应答配置保存失败: {ex.Message}";
        }
    }

    private void AddReplyCore(AutoReplyViewModel rule) => rule.ConfigChanged += OnReplyConfigChanged;

    private void UpdateActiveReplyCount() => ActiveReplyCount = AutoReplies.Count(r => r.Enabled);

    [RelayCommand]
    private void AddReply()
    {
        var r = new AutoReplyViewModel { Name = $"reply{AutoReplies.Count + 1}" };
        AddReplyCore(r);
        AutoReplies.Add(r);
        SelectedReply = r;
        UpdateActiveReplyCount();
        SaveReplies();
        AppLog.Info($"新增应答规则 {r.Name}（共 {AutoReplies.Count} 条）");
    }

    [RelayCommand(CanExecute = nameof(CanRemoveReply))]
    private void RemoveSelectedReply()
    {
        if (SelectedReply is null) return;
        RemoveReply(SelectedReply);
    }

    [RelayCommand]
    private void RemoveReply(AutoReplyViewModel? rule)
    {
        if (rule is null) return;
        AppLog.Info($"删除应答规则 {rule.Name}（剩 {AutoReplies.Count - 1} 条）");
        rule.ConfigChanged -= OnReplyConfigChanged;
        AutoReplies.Remove(rule);
        UpdateActiveReplyCount();
        SaveReplies();
    }

    private bool CanRemoveReply() => SelectedReply is not null;

    [RelayCommand]
    private void ClearReplies()
    {
        AppLog.Info($"清空应答规则（原 {AutoReplies.Count} 条）");
        foreach (var r in AutoReplies)
            r.ConfigChanged -= OnReplyConfigChanged;
        AutoReplies.Clear();
        UpdateActiveReplyCount();
        SaveReplies();
    }

    private void OnReplyConfigChanged(AutoReplyViewModel r)
    {
        UpdateActiveReplyCount();
        SaveReplies();
        if (!r.Enabled) return;
        var bad = !Hex.TryParse(r.CommandHex, out _)
                  || !Hex.TryParse(r.MatchHex, out _)
                  || !Hex.TryParse(r.ReplyHex, out var rep)
                  || rep.Length == 0;
        if (bad)
            StatusText = $"应答规则[{r.Name}] HEX 非法或回复为空，该规则不生效";
    }

    // ---------- UI 设置持久化（兼容旧版 ui_settings.json + 全量 28 令牌 + 连接/显示/历史完整恢复） ----------

    private sealed record SendHistoryDto(string Content, bool IsHex);

    private sealed class UiSettings
    {
        public int? ConnTypeIndex { get; set; }
        public string? SelectedPortName { get; set; }
        public int? DataBits { get; set; }
        public int? StopBitsIndex { get; set; }
        public int? ParityIndex { get; set; }
        public string? TcpHost { get; set; }
        public int? TcpPort { get; set; }
        public bool? ShowHex { get; set; }
        public bool? TxHexMode { get; set; }
        public int? TxLineEndingIndex { get; set; }
        public bool? AutoReconnect { get; set; }
        public List<SendHistoryDto>? SendHistory { get; set; }

        public bool ShowFramesPanel { get; set; } = true;
        public bool ShowWavePanel { get; set; }
        public bool WaveFollow { get; set; } = true;
        public int? WaveDecodeBaud { get; set; }
        public bool? WaveHexMode { get; set; }
        public string? TxColor { get; set; }
        public string? RxColor { get; set; }
        public string? Baud { get; set; }
        public bool TxCyclic { get; set; }
        public int TxPeriodMs { get; set; } = 1000;
        public bool ShowTerminalPanel { get; set; }
        public int? RxTimeoutMs { get; set; }
        public int? TcpTimeoutMs { get; set; }
        public bool SidebarCollapsed { get; set; }
        public string[]? SidebarCardOrder { get; set; }
        public string? SshHost { get; set; }
        public int SshPort { get; set; } = 22;
        public string? SshUser { get; set; }
        public int SshAuthIndex { get; set; }
        public string? SshKeyPath { get; set; }

        // 26+ 配色令牌 + 预设名 + 字体
        public string? ActivePresetName { get; set; }
        public string? MainBg { get; set; }
        public string? TerminalBg { get; set; }
        public string? ChartBg { get; set; }
        public string? TemplateBg { get; set; }
        public string? TermContentBg { get; set; }
        public string? TermText { get; set; }
        public string? TermMuted { get; set; }
        public string? Panel { get; set; }
        public string? InputBg { get; set; }
        public string? SelBg { get; set; }
        public string? SubCard { get; set; }
        public string? ButtonBg { get; set; }
        public string? Border { get; set; }
        public string? ControlBorder { get; set; }
        public string? Separator { get; set; }
        public string? Fill { get; set; }
        public string? Fill2 { get; set; }
        public string? SegBg { get; set; }
        public string? SegActive { get; set; }
        public string? SwOff { get; set; }
        public string? SwOn { get; set; }
        public string? BarBg { get; set; }
        public string? PopBg { get; set; }
        public string? Text { get; set; }
        public string? Muted { get; set; }
        public string? Accent { get; set; }
        public string? AccentFg { get; set; }
        public string? TintText { get; set; }
        public string? TintBg { get; set; }
        public string? Hover { get; set; }
        public string? Selected { get; set; }
        public string? Ok { get; set; }
        public string? Err { get; set; }
        public string? Warn { get; set; }
        public string? Tx { get; set; }
        public string? Rx { get; set; }
        public string? Cmd { get; set; }
        public string? Tail { get; set; }
        public string? Auto { get; set; }
        public string? UiFontFamily { get; set; }
        public string? UiFontSize { get; set; }
    }

    private static string UiSettingsPath => ConfigStorage.GetPath("ui_settings.json");

    private void LoadUiSettings()
    {
        var readPath = ConfigStorage.ResolveReadPath("ui_settings.json");
        _loadingSettings = true;
        try
        {
            if (File.Exists(readPath))
            {
                var s = JsonSerializer.Deserialize<UiSettings>(File.ReadAllText(readPath));
                if (s is not null)
                {
                    if (s.ConnTypeIndex is >= 0 and <= 2)
                        ConnTypeIndex = s.ConnTypeIndex.Value;
                    if (!string.IsNullOrWhiteSpace(s.SelectedPortName))
                        _savedPortName = s.SelectedPortName.Trim();
                    if (s.DataBits is >= 5 and <= 8)
                        SelectedDataBits = s.DataBits.Value;
                    if (s.StopBitsIndex is >= 0 and <= 2)
                        SelectedStopBitsIndex = s.StopBitsIndex.Value;
                    if (s.ParityIndex is >= 0 and <= 4)
                        SelectedParityIndex = s.ParityIndex.Value;
                    if (!string.IsNullOrWhiteSpace(s.TcpHost))
                        TcpHost = s.TcpHost.Trim();
                    if (s.TcpPort is > 0 and <= 65535)
                        TcpPort = s.TcpPort.Value;
                    if (s.ShowHex.HasValue)
                        ShowHex = s.ShowHex.Value;
                    if (s.TxHexMode.HasValue)
                        TxHexMode = s.TxHexMode.Value;
                    if (s.TxLineEndingIndex is >= 0 and <= 3)
                        TxLineEndingIndex = s.TxLineEndingIndex.Value;
                    if (s.AutoReconnect.HasValue)
                        AutoReconnect = s.AutoReconnect.Value;

                    if (s.SendHistory is { Count: > 0 })
                    {
                        SendHistory.Clear();
                        foreach (var item in s.SendHistory.Take(MaxSendHistory))
                        {
                            if (!string.IsNullOrEmpty(item.Content))
                                SendHistory.Add(new SendHistoryItem(item.Content, item.IsHex));
                        }
                        OnPropertyChanged(nameof(HasSendHistory));
                    }

                    ShowFramesPanel = s.ShowFramesPanel;
                    ShowWavePanel = s.ShowWavePanel;
                    ShowTerminalPanel = s.ShowTerminalPanel;
                    WaveFollow = s.WaveFollow;
                    if (s.WaveDecodeBaud is >= MinCustomBaud and <= MaxCustomBaud)
                        WaveDecodeBaud = s.WaveDecodeBaud.Value;
                    if (s.WaveHexMode.HasValue)
                        WaveHexMode = s.WaveHexMode.Value;

                    if (s.RxTimeoutMs is >= 0 and <= 5000)
                        RxTimeoutMs = s.RxTimeoutMs.Value;
                    if (s.TcpTimeoutMs is >= 200 and <= 30000)
                        TcpTimeoutMs = s.TcpTimeoutMs.Value;

                    SidebarCollapsed = s.SidebarCollapsed;
                    if (s.SidebarCardOrder is { Length: > 0 })
                        SidebarCardOrder = NormalizeSidebarOrder(s.SidebarCardOrder);

                    if (s.Baud is { } bd && int.TryParse(bd.Trim(), out var bv) && bv is >= MinCustomBaud and <= MaxCustomBaud)
                    {
                        _syncingBaud = true;
                        try
                        {
                            BaudRate = bv;
                            BaudText = bv.ToString();
                            SelectedBaudItem = BaudRates.Contains(BaudText) ? BaudText : null;
                        }
                        finally { _syncingBaud = false; }
                    }

                    TxCyclic = s.TxCyclic;
                    if (s.TxPeriodMs > 0) TxPeriodMs = s.TxPeriodMs;

                    if (!string.IsNullOrWhiteSpace(s.SshHost)) SshHost = s.SshHost;
                    if (s.SshPort is > 0 and <= 65535) SshPort = s.SshPort;
                    if (!string.IsNullOrWhiteSpace(s.SshUser)) SshUser = s.SshUser;
                    if (s.SshAuthIndex is 0 or 1) SshAuthIndex = s.SshAuthIndex;
                    SshKeyPath = s.SshKeyPath ?? "";

                    // 28 令牌外观加载：先按 ActivePresetName 设定基准预设，再叠加逐项自定义色（兼容旧版配置）
                    var ap = Services.Appearance.Instance;
                    if (!string.IsNullOrWhiteSpace(s.ActivePresetName))
                        ap.ApplyPresetByName(s.ActivePresetName);

                    if (IsValidHex(s.MainBg)) ap.MainBgHex = s.MainBg!;
                    if (IsValidHex(s.TerminalBg)) ap.TerminalBgHex = s.TerminalBg!;
                    if (IsValidHex(s.ChartBg)) ap.ChartBgHex = s.ChartBg!;
                    if (IsValidHex(s.TemplateBg)) ap.TemplateBgHex = s.TemplateBg!;
                    if (IsValidHex(s.TermContentBg)) ap.TermContentBgHex = s.TermContentBg!;
                    if (IsValidHex(s.TermText)) ap.TermTextHex = s.TermText!;
                    if (IsValidHex(s.TermMuted)) ap.TermMutedHex = s.TermMuted!;

                    if (IsValidHex(s.Panel)) ap.PanelHex = s.Panel!;
                    if (IsValidHex(s.InputBg)) ap.InputBgHex = s.InputBg!;
                    if (IsValidHex(s.SelBg)) ap.SelBgHex = s.SelBg!;
                    if (IsValidHex(s.SubCard)) ap.SubCardHex = s.SubCard!;
                    if (IsValidHex(s.ButtonBg)) ap.ButtonBgHex = s.ButtonBg!;
                    if (IsValidHex(s.Border)) ap.BorderHex = s.Border!;
                    if (IsValidHex(s.ControlBorder)) ap.ControlBorderHex = s.ControlBorder!;
                    if (IsValidHex(s.Separator)) ap.SeparatorHex = s.Separator!;
                    if (IsValidHex(s.Fill)) ap.FillHex = s.Fill!;
                    if (IsValidHex(s.Fill2)) ap.Fill2Hex = s.Fill2!;
                    if (IsValidHex(s.SegBg)) ap.SegBgHex = s.SegBg!;
                    if (IsValidHex(s.SegActive)) ap.SegActiveHex = s.SegActive!;
                    if (IsValidHex(s.SwOff)) ap.SwOffHex = s.SwOff!;
                    if (IsValidHex(s.SwOn)) ap.SwOnHex = s.SwOn!;
                    if (IsValidHex(s.BarBg)) ap.BarBgHex = s.BarBg!;
                    if (IsValidHex(s.PopBg)) ap.PopBgHex = s.PopBg!;

                    if (IsValidHex(s.Text)) ap.TextHex = s.Text!;
                    if (IsValidHex(s.Muted)) ap.MutedHex = s.Muted!;
                    if (IsValidHex(s.Accent)) ap.AccentHex = s.Accent!;
                    if (IsValidHex(s.AccentFg)) ap.AccentFgHex = s.AccentFg!;
                    if (IsValidHex(s.TintText)) ap.TintTextHex = s.TintText!;
                    if (IsValidHex(s.TintBg)) ap.TintBgHex = s.TintBg!;
                    if (IsValidHex(s.Hover)) ap.HoverHex = s.Hover!;
                    if (IsValidHex(s.Selected)) ap.SelectedHex = s.Selected!;

                    if (IsValidHex(s.Ok)) ap.OkHex = s.Ok!;
                    if (IsValidHex(s.Err)) ap.ErrHex = s.Err!;
                    if (IsValidHex(s.Warn)) ap.WarnHex = s.Warn!;
                    if (IsValidHex(s.Cmd)) ap.CmdHex = s.Cmd!;
                    if (IsValidHex(s.Tail)) ap.TailHex = s.Tail!;
                    if (IsValidHex(s.Auto)) ap.AutoHex = s.Auto!;

                    var txHex = IsValidHex(s.Tx) ? s.Tx! : (IsValidHex(s.TxColor) ? s.TxColor! : ap.TxHex);
                    var rxHex = IsValidHex(s.Rx) ? s.Rx! : (IsValidHex(s.RxColor) ? s.RxColor! : ap.RxHex);
                    ap.TxHex = txHex;
                    ap.RxHex = rxHex;

                    _syncingColors = true;
                    try
                    {
                        TxColorHex = txHex;
                        RxColorHex = rxHex;
                    }
                    finally { _syncingColors = false; }

                    if (!string.IsNullOrWhiteSpace(s.UiFontFamily) && IsKnownFont(s.UiFontFamily.Trim()))
                        ap.UiFontFamily = s.UiFontFamily.Trim();
                    if (!string.IsNullOrWhiteSpace(s.UiFontSize) && IsValidFontSize(s.UiFontSize))
                        ap.UiFontSize = s.UiFontSize.Trim();

                    if (Application.Current is not null)
                        ap.ApplyAllToApplication(Application.Current);
                }
                else
                {
                    var bak = ConfigStorage.BackupCorrupt(readPath);
                    AppLog.Warn($"UI 设置格式非法，已备份至 {bak ?? "（未备份）"}：{readPath}");
                    ReportCorruptConfig("界面与连接设置", bak);
                }
            }
        }
        catch (Exception ex)
        {
            var bak = ConfigStorage.BackupCorrupt(readPath);
            AppLog.Warn($"UI 设置加载失败，已备份至 {bak ?? "（未备份）"} 并使用默认值：{readPath}", ex);
            ReportCorruptConfig("界面与连接设置", bak);
        }
        finally
        {
            _loadingSettings = false;
        }
    }

    private void SaveUiSettings()
    {
        if (_loadingSettings) return;
        try
        {
            var ap = Services.Appearance.Instance;
            var payload = new UiSettings
            {
                ConnTypeIndex = ConnTypeIndex,
                SelectedPortName = SelectedDevice?.Id ?? _savedPortName,
                DataBits = SelectedDataBits,
                StopBitsIndex = SelectedStopBitsIndex,
                ParityIndex = SelectedParityIndex,
                TcpHost = TcpHost,
                TcpPort = TcpPort,
                ShowHex = ShowHex,
                TxHexMode = TxHexMode,
                TxLineEndingIndex = TxLineEndingIndex,
                AutoReconnect = AutoReconnect,
                SendHistory = SendHistory.Take(MaxSendHistory).Select(h => new SendHistoryDto(h.Content, h.IsHex)).ToList(),

                ShowFramesPanel = ShowFramesPanel,
                ShowWavePanel = ShowWavePanel,
                WaveFollow = WaveFollow,
                WaveDecodeBaud = WaveDecodeBaud,
                WaveHexMode = WaveHexMode,
                TxColor = TxColorHex,
                RxColor = RxColorHex,
                Baud = BaudText,
                TxCyclic = TxCyclic,
                TxPeriodMs = TxPeriodMs,
                ShowTerminalPanel = ShowTerminalPanel,
                RxTimeoutMs = RxTimeoutMs,
                TcpTimeoutMs = TcpTimeoutMs,
                SidebarCollapsed = SidebarCollapsed,
                SidebarCardOrder = SidebarCardOrder,
                SshHost = SshHost,
                SshPort = SshPort,
                SshUser = SshUser,
                SshAuthIndex = SshAuthIndex,
                SshKeyPath = SshKeyPath,

                ActivePresetName = ap.ActivePresetName,
                MainBg = ap.MainBgHex,
                TerminalBg = ap.TerminalBgHex,
                ChartBg = ap.ChartBgHex,
                TemplateBg = ap.TemplateBgHex,
                TermContentBg = ap.TermContentBgHex,
                TermText = ap.TermTextHex,
                TermMuted = ap.TermMutedHex,
                Panel = ap.PanelHex,
                InputBg = ap.InputBgHex,
                SelBg = ap.SelBgHex,
                SubCard = ap.SubCardHex,
                ButtonBg = ap.ButtonBgHex,
                Border = ap.BorderHex,
                ControlBorder = ap.ControlBorderHex,
                Separator = ap.SeparatorHex,
                Fill = ap.FillHex,
                Fill2 = ap.Fill2Hex,
                SegBg = ap.SegBgHex,
                SegActive = ap.SegActiveHex,
                SwOff = ap.SwOffHex,
                SwOn = ap.SwOnHex,
                BarBg = ap.BarBgHex,
                PopBg = ap.PopBgHex,
                Text = ap.TextHex,
                Muted = ap.MutedHex,
                Accent = ap.AccentHex,
                AccentFg = ap.AccentFgHex,
                TintText = ap.TintTextHex,
                TintBg = ap.TintBgHex,
                Hover = ap.HoverHex,
                Selected = ap.SelectedHex,
                Ok = ap.OkHex,
                Err = ap.ErrHex,
                Warn = ap.WarnHex,
                Tx = ap.TxHex,
                Rx = ap.RxHex,
                Cmd = ap.CmdHex,
                Tail = ap.TailHex,
                Auto = ap.AutoHex,
                UiFontFamily = ap.UiFontFamily,
                UiFontSize = ap.UiFontSize,
            };
            ConfigStorage.WriteJsonAtomic(UiSettingsPath, payload);
        }
        catch (Exception ex)
        {
            AppLog.Warn($"UI 设置保存失败：{UiSettingsPath}", ex);
        }
    }

    /// <summary>更新左侧会话配置卡片顺序并持久化（自动补全缺失项并去重）。</summary>
    public void SetSidebarCardOrder(IEnumerable<string> order)
    {
        SidebarCardOrder = NormalizeSidebarOrder(order);
        SaveUiSettings();
    }

    private static string[] NormalizeSidebarOrder(IEnumerable<string> raw)
    {
        var result = new List<string>(DefaultSidebarCardOrder.Length);
        foreach (var id in raw)
        {
            if (DefaultSidebarCardOrder.Contains(id) && !result.Contains(id))
                result.Add(id);
        }
        foreach (var def in DefaultSidebarCardOrder)
        {
            if (!result.Contains(def))
                result.Add(def);
        }
        return result.ToArray();
    }

    partial void OnSidebarCollapsedChanged(bool value) => SaveUiSettings();

    partial void OnShowFramesPanelChanged(bool value)
    {
        if (!_loadingSettings)
        {
            AppLog.Info($"多帧面板：{(value ? "显示" : "隐藏")}");
            SaveUiSettings();
        }
    }

    partial void OnTxCyclicChanged(bool value)
    {
        if (_loadingSettings) return;
        AppLog.Info(value ? $"主发送区定时发送开启（周期 {Math.Max(TxPeriodMs, CyclicTickMs)} ms）" : "主发送区定时发送关闭");
        if (value)
        {
            _txNextDue = DateTime.Now.AddMilliseconds(Math.Max(TxPeriodMs, CyclicTickMs));
            if (!IsPortOpen)
                StatusText = "定时发送已开启：连接未打开，将在连接后按周期发送";
            else if (!SendMain(silent: false))
                StatusText = "定时发送已开启：当前内容为空或 HEX 非法，修正后下周期自动发送";
        }
        SaveUiSettings();
    }

    partial void OnTxPeriodMsChanged(int value) => SaveUiSettings();

    partial void OnShowWavePanelChanged(bool value)
    {
        if (!_loadingSettings)
        {
            AppLog.Info($"波形窗口：{(value ? "打开" : "关闭")}");
            SaveUiSettings();
        }
    }

    partial void OnShowTerminalPanelChanged(bool value)
    {
        if (!_loadingSettings)
        {
            AppLog.Info($"终端窗口：{(value ? "打开" : "关闭")}");
            SaveUiSettings();
        }
    }

    partial void OnWaveFollowChanged(bool value) => SaveUiSettings();

    partial void OnWaveDecodeBaudChanged(int value)
    {
        if (value is < MinCustomBaud or > MaxCustomBaud) return;
        UpdateWaveBaudHint();
        SaveUiSettings();
        WaveRendered?.Invoke(this, EventArgs.Empty);
    }

    partial void OnWaveHexModeChanged(bool value)
    {
        SaveUiSettings();
        WaveRendered?.Invoke(this, EventArgs.Empty);
    }

    partial void OnRxTimeoutMsChanged(int value)
    {
        if (value is < 0 or > 5000)
        {
            RxTimeoutMs = Math.Clamp(value, 0, 5000);
            return;
        }
        _flushTimer.Interval = TimeSpan.FromMilliseconds(value > 0 ? FastFlushIntervalMs : FlushIntervalMs);
        if (value <= 0)
        {
            FlushAssemblerIntoQueue();
            if (!_loadingSettings) StatusText = "超时分帧：已关闭（0 ms）";
        }
        else if (!_loadingSettings)
        {
            StatusText = $"超时分帧：{value} ms";
        }
        SaveUiSettings();
    }

    /// <summary>应用波特率（50 ~ 12,000,000）：更新 BaudRate/BaudText/持久化/波形同步提示；
    /// 若当前串口已连接则实时下发不重开端口并写入 RX 系统分隔行。</summary>
    public bool ApplyBaudRate(int baud)
    {
        if (baud is < MinCustomBaud or > MaxCustomBaud)
            return false;

        var oldBaud = SelectedBaud;
        var text = baud.ToString();
        _syncingBaud = true;
        try
        {
            BaudRate = baud;
            BaudText = text;
            SelectedBaudItem = BaudRates.Contains(text) ? text : null;
        }
        finally
        {
            _syncingBaud = false;
        }

        OnPropertyChanged(nameof(SelectedBaud));
        UpdateWaveBaudHint();
        SaveUiSettings();

        if (!_loadingSettings && !_suppressHotSwitch && IsPortOpen && IsSerial && oldBaud != baud)
        {
            ApplySerialParamsLive(revert: () =>
            {
                if (oldBaud > 0)
                {
                    _syncingBaud = true;
                    try
                    {
                        BaudRate = oldBaud;
                        BaudText = oldBaud.ToString();
                        SelectedBaudItem = BaudRates.Contains(BaudText) ? BaudText : null;
                    }
                    finally { _syncingBaud = false; }
                    OnPropertyChanged(nameof(SelectedBaud));
                    UpdateWaveBaudHint();
                }
            });
        }
        return true;
    }

    partial void OnBaudRateChanged(int oldValue, int newValue)
    {
        if (_syncingBaud) return;
        if (newValue is < MinCustomBaud or > MaxCustomBaud)
        {
            _syncingBaud = true;
            try { BaudRate = oldValue; }
            finally { _syncingBaud = false; }
            return;
        }
        var text = newValue.ToString();
        _syncingBaud = true;
        try
        {
            BaudText = text;
            SelectedBaudItem = BaudRates.Contains(text) ? text : null;
        }
        finally { _syncingBaud = false; }

        OnPropertyChanged(nameof(SelectedBaud));
        UpdateWaveBaudHint();
        SaveUiSettings();

        if (!_loadingSettings && !_suppressHotSwitch && IsPortOpen && IsSerial && oldValue != newValue)
        {
            ApplySerialParamsLive(revert: () =>
            {
                _syncingBaud = true;
                try
                {
                    BaudRate = oldValue;
                    BaudText = oldValue.ToString();
                    SelectedBaudItem = BaudRates.Contains(BaudText) ? BaudText : null;
                }
                finally { _syncingBaud = false; }
                OnPropertyChanged(nameof(SelectedBaud));
                UpdateWaveBaudHint();
            });
        }
    }

    partial void OnBaudTextChanged(string value)
    {
        if (_syncingBaud) return;
        if (int.TryParse(value.Trim(), out var b) && b is >= MinCustomBaud and <= MaxCustomBaud)
        {
            ApplyBaudRate(b);
            return;
        }
        OnPropertyChanged(nameof(SelectedBaud));
        SaveUiSettings();
    }

    partial void OnSelectedBaudItemChanged(string? value)
    {
        if (_syncingBaud || string.IsNullOrWhiteSpace(value)) return;
        if (int.TryParse(value.Trim(), out var b))
            ApplyBaudRate(b);
    }

    private void SyncBaudSelection()
    {
        var b = SelectedBaud;
        if (b is < MinCustomBaud or > MaxCustomBaud) return;
        _syncingBaud = true;
        try
        {
            BaudRate = b;
            BaudText = b.ToString();
            SelectedBaudItem = BaudRates.Contains(BaudText) ? BaudText : null;
        }
        finally { _syncingBaud = false; }
    }

    [RelayCommand]
    private void ClearTx() => TxInput = string.Empty;

    [RelayCommand]
    private void ClearRx()
    {
        AppLog.Info($"清空接收区（原 {_lines.Count} 行）");
        lock (_rxAsmLock)
            _rxAssembler.Clear();
        _lines.Clear();
        RxCount = 0;
        TxCount = 0;
        FrameOkCount = 0;
        FrameErrCount = 0;
        _parser?.Reset();
        _rateWindow.Clear();
        RxRateText = "0 B/s";
        lock (_plotLock)
        {
            foreach (var p in FieldPlots)
                p.Pts.Clear();
        }
        lock (_waveLock)
        {
            _rxEdges.Clear();
            _txEdges.Clear();
            _rxPrevLevel = 1;
            _txPrevLevel = 1;
            _rxLastEndSec = 0;
            _txLastEndSec = 0;
        }
        _waveStart = DateTime.Now;
        UpdateRxLineStats();
        RxRendered?.Invoke(this, new RxRender(RxRenderKind.Clear, Array.Empty<RxSeg>()));
        WaveRendered?.Invoke(this, EventArgs.Empty);
        FieldPlotsRendered?.Invoke(this, EventArgs.Empty);
    }

    /// <summary>仅清空图表采样数据（时序图物理边沿 + 字段曲线点集），保留全部曲线配置与调试接收区。</summary>
    [RelayCommand]
    private void ClearChartData()
    {
        AppLog.Info("清空图表采样数据（保留曲线配置）");
        lock (_plotLock)
        {
            foreach (var p in FieldPlots)
                p.Pts.Clear();
        }
        lock (_waveLock)
        {
            _rxEdges.Clear();
            _txEdges.Clear();
            _rxPrevLevel = 1;
            _txPrevLevel = 1;
            _rxLastEndSec = 0;
            _txLastEndSec = 0;
        }
        _waveStart = DateTime.Now;
        StatusText = "已清空图表采样数据（曲线配置已保留）";
        WaveRendered?.Invoke(this, EventArgs.Empty);
        FieldPlotsRendered?.Invoke(this, EventArgs.Empty);
    }

    // ---------- 日志 ----------

    [RelayCommand]
    private void BrowseLog()
    {
        var dlg = new Microsoft.Win32.SaveFileDialog
        {
            Title = "选择日志保存位置",
            Filter = "日志文件 (*.log)|*.log|文本文件 (*.txt)|*.txt|所有文件 (*.*)|*.*",
            FileName = System.IO.Path.GetFileName(LogFilePath),
        };
        if (dlg.ShowDialog() != true) return;

        LogFilePath = dlg.FileName;
        _customLogPathPending = true;
        AppLog.Info($"会话数据日志路径变更：{LogFilePath}");
        if (LogEnabled)
        {
            _customLogPathPending = false;
            StartLogging();
            StatusText = $"日志写入中: {LogFilePath}";
        }
    }

    [RelayCommand]
    private void OpenLogFolder()
    {
        try
        {
            var dir = System.IO.Path.GetDirectoryName(LogFilePath);
            if (File.Exists(LogFilePath))
            {
                Process.Start(new ProcessStartInfo("explorer.exe", $"/select,\"{LogFilePath}\"")
                { UseShellExecute = true });
            }
            else if (!string.IsNullOrEmpty(dir) && Directory.Exists(dir))
            {
                Process.Start(new ProcessStartInfo("explorer.exe", $"\"{dir}\"")
                { UseShellExecute = true });
                StatusText = "日志目录已打开（勾选\"记录日志\"后开始生成日志文件）";
            }
            else
            {
                StatusText = $"日志目录不存在: {dir}";
            }
        }
        catch (Exception ex)
        {
            StatusText = $"打开目录失败: {ex.Message}";
        }
    }

    private void StartLogging()
    {
        try
        {
            _logger.Open(LogFilePath, append: false);
            _logger.WriteLine($"===== Serial Tool 会话 {DateTime.Now:yyyy-MM-dd HH:mm:ss} | {BuildCurrentTargetDesc()} =====");
            // 始终从全量未过滤缓冲 _lines 倾倒历史，确保与视图过滤状态彻底解耦
            foreach (var item in _lines)
                _logger.WriteLine(FormatLine(item));
            AppLog.Info($"会话数据日志开启：{LogFilePath}");
        }
        catch (Exception ex)
        {
            AppLog.Warn($"会话数据日志开启失败：{LogFilePath}", ex);
            LogEnabled = false;
            StatusText = $"日志开启失败: {ex.Message}";
        }
    }

    public Func<string>? CaptureRxText { get; set; }

    // ---------- 数据流 ----------

    public event EventHandler<byte[]>? RawRxTap;

    private void OnDataReceived(object? sender, TimedData e)
    {
        RawRxTap?.Invoke(this, e.Bytes);
        Interlocked.Add(ref _pendingRxBytes, e.Bytes.Length);
        AppendWaveEdges(_rxEdges, e.Bytes, e.Timestamp, ref _rxPrevLevel, ref _rxLastEndSec);

        if (_parser != null)
        {
            try
            {
                _parser.Feed(e.Bytes);
            }
            catch (Exception ex)
            {
                AppLog.Error("帧解析器异常（已自动关闭解析，转为原始显示）", ex);
                _parser.FrameEmitted -= OnFrameEmitted;
                _parser = null;
                _rxQueue.Enqueue(new RxItem(e.Timestamp, e.Bytes, IsTx: false));
            }
            return;
        }

        RxPacket? pkt;
        lock (_rxAsmLock)
            pkt = _rxAssembler.Feed(e.Timestamp, e.Bytes, RxTimeoutMs);
        if (pkt is not null)
            _rxQueue.Enqueue(new RxItem(pkt.Timestamp, pkt.Bytes, IsTx: false));
    }

    private void FlushAssemblerIntoQueue()
    {
        RxPacket? pending;
        lock (_rxAsmLock)
            pending = _rxAssembler.FlushAll();
        if (pending is not null)
            _rxQueue.Enqueue(new RxItem(pending.Timestamp, pending.Bytes, IsTx: false));
    }

    private void FlushRx(object? sender, EventArgs e)
    {
        var now = DateTime.Now;
        if ((now - _lastStatsUpdate).TotalMilliseconds >= FlushIntervalMs)
        {
            _lastStatsUpdate = now;
            UpdateStats();
        }
        ProcessDueReplies();

        if (_parser is null)
        {
            RxPacket? due;
            lock (_rxAsmLock)
                due = _rxAssembler.FlushIfDue(now, RxTimeoutMs);
            if (due is not null)
                _rxQueue.Enqueue(new RxItem(due.Timestamp, due.Bytes, IsTx: false));
        }

        if (_rxQueue.IsEmpty) return;

        var newItems = new List<RxItem>();
        while (_rxQueue.TryDequeue(out var item))
        {
            _lines.Add(item);
            newItems.Add(item);
        }
        while (_lines.Count > MaxLines)
            _lines.RemoveAt(0);

        long ok = 0, err = 0;
        foreach (var item in newItems)
        {
            if (item.Frame is null) continue;
            if (item.Frame.Ok) ok++; else err++;
        }
        if (ok > 0) FrameOkCount += ok;
        if (err > 0) FrameErrCount += err;

        if (AutoReplies.Count > 0)
        {
            foreach (var item in newItems)
            {
                if (item.Frame is not { Ok: true } f) continue;
                MatchAutoReply(f);
            }
        }

        var segs = new SegBuilder();
        foreach (var item in newItems)
        {
            var line = FormatLine(item);
            if (_logger.IsActive)
                _logger.WriteLine(line);
            if (PassFilter(item))
                segs.Add(line, item);
        }

        UpdateRxLineStats();
        RxRendered?.Invoke(this, new RxRender(RxRenderKind.Append, segs.ToList()));
        WaveRendered?.Invoke(this, EventArgs.Empty);
        FieldPlotsRendered?.Invoke(this, EventArgs.Empty);
    }

    partial void OnRxFilterTextChanged(string value)
    {
        if (!_clearingFilter && !string.IsNullOrWhiteSpace(value) && !FilterEnabled)
        {
            _filterAutoEnabled = true;
            FilterEnabled = true;
        }
    }

    /// <summary>清空过滤词并复位过滤开关（仅触发一次全量恢复渲染）。</summary>
    [RelayCommand]
    public void ClearFilter()
    {
        var wasFiltering = FilterEnabled;
        _clearingFilter = true;
        try
        {
            FilterEnabled = false;
            RxFilterText = string.Empty;
        }
        finally
        {
            _clearingFilter = false;
            _filterAutoEnabled = false;
        }
        if (!wasFiltering)
            UpdateRxLineStats();
    }

    private void UpdateRxLineStats()
    {
        var total = _lines.Count;
        RxLineCount = total;
        HasRxLines = total > 0;
        if (FilterEnabled && !string.IsNullOrWhiteSpace(RxFilterText))
        {
            var vis = 0;
            foreach (var it in _lines)
                if (PassFilter(it)) vis++;
            FilteredRxCount = vis;
            IsFilterNoMatch = total > 0 && vis == 0;
            RxLineCountText = $"{vis} / {total} 行";
        }
        else
        {
            FilteredRxCount = total;
            IsFilterNoMatch = false;
            RxLineCountText = $"{total} 行";
        }
    }

    /// <summary>分段合并器：连续普通 RX/TX 行合并；帧/应答/系统分隔行保留独立语义段便于富着色。</summary>
    private sealed class SegBuilder
    {
        private readonly List<RxSeg> _segs = new();
        private StringBuilder? _cur;
        private bool _curTx;
        private RxSegKind _curKind;

        public void Add(string line, RxItem item)
        {
            var kind = ResolveKind(item);
            bool mergeable = kind is RxSegKind.Rx or RxSegKind.Tx && item.Frame is null && item.Tag is null;

            if (!mergeable)
            {
                Flush();
                _segs.Add(new RxSeg(line + '\n', item.IsTx, kind, item.Frame, item.Ts, item.Tag));
                return;
            }

            if (_cur is null || _curKind != kind || _curTx != item.IsTx)
            {
                Flush();
                _cur = new StringBuilder(line.Length + 1);
                _curTx = item.IsTx;
                _curKind = kind;
            }
            _cur.Append(line).Append('\n');
        }

        public List<RxSeg> ToList()
        {
            Flush();
            return _segs;
        }

        private void Flush()
        {
            if (_cur is null) return;
            _segs.Add(new RxSeg(_cur.ToString(), _curTx, _curKind));
            _cur = null;
        }

        private static RxSegKind ResolveKind(RxItem item)
        {
            if (item.IsSystem)
                return item.IsError ? RxSegKind.SystemError : RxSegKind.SystemInfo;
            if (item.Frame is { } f)
                return f.Ok ? RxSegKind.FrameOk : RxSegKind.FrameErr;
            if (item.IsTx && item.Tag == "⇄ ")
                return RxSegKind.AutoReply;
            return item.IsTx ? RxSegKind.Tx : RxSegKind.Rx;
        }
    }

    // ---------- 状态栏统计 ----------

    private void UpdateStats()
    {
        var pending = Interlocked.Exchange(ref _pendingRxBytes, 0);
        if (pending > 0)
        {
            RxCount += pending;
            _rateWindow.Enqueue((DateTime.Now, pending));
        }

        var now = DateTime.Now;
        while (_rateWindow.Count > 0 && _rateWindow.Peek().T < now.AddSeconds(-RateWindowSec))
            _rateWindow.Dequeue();

        var rate = 0.0;
        if (_rateWindow.Count > 0)
        {
            var bytes = 0L;
            foreach (var w in _rateWindow) bytes += w.Bytes;
            var span = Math.Max(1.0, (now - _rateWindow.Peek().T).TotalSeconds);
            rate = bytes / span;
        }
        RxRateText = rate < 1024
            ? $"{rate:F0} B/s"
            : $"{rate / 1024:F1} kB/s";

        ElapsedText = _connectedSince is { } t
            ? (now - t).ToString(@"hh\:mm\:ss")
            : string.Empty;

        if (IsPortOpen && IsSerial)
        {
            var sig = _serialBackend.Signals;
            CtsOn = sig.Cts;
            DsrOn = sig.Dsr;
        }
    }

    private bool PassFilter(RxItem it)
    {
        if (!FilterEnabled || string.IsNullOrWhiteSpace(RxFilterText))
            return true;
        if (it.IsSystem)
            return it.SystemText.Contains(RxFilterText.Trim(), StringComparison.OrdinalIgnoreCase);
        return RxFilter.IsMatch(RxFilterText, it.Bytes);
    }

    // ---------- 自动应答调度 ----------

    private void MatchAutoReply(ParsedFrame f)
    {
        foreach (var r in AutoReplies)
        {
            if (!r.Enabled || !AutoReplyMatcher.IsMatch(r.Snapshot, f)) continue;
            if (!Hex.TryParse(r.ReplyHex, out var bytes) || bytes.Length == 0) return;
            r.HitCount++;
            if (r.Once)
                r.Enabled = false;
            AppLog.Info($"自动应答命中[{r.Name}]（第 {r.HitCount} 次）：待发 {bytes.Length} 字节，延迟 {Math.Max(0, r.DelayMs)} ms");
            _pendingReplies.Add((DateTime.Now.AddMilliseconds(Math.Max(0, r.DelayMs)),
                bytes, $"应答[{r.Name}]"));
            return;
        }
    }

    private void ProcessDueReplies()
    {
        if (_pendingReplies.Count == 0) return;
        var now = DateTime.Now;
        for (var i = _pendingReplies.Count - 1; i >= 0; i--)
        {
            if (_pendingReplies[i].Due > now) continue;
            var r = _pendingReplies[i];
            _pendingReplies.RemoveAt(i);
            WriteBytes(r.Bytes, r.Label, silent: true, tag: "⇄ ");
        }
    }

    // ---------- 物理 UART 电平边沿波形与重解码 ----------

    private void AppendWaveEdges(List<WaveEdge> edges, byte[] data, DateTime t0, ref int prevLevel, ref double lastEndSec)
    {
        if (data.Length == 0) return;
        var actualBaud = IsSerial ? Math.Max(SelectedBaud, MinCustomBaud) : TcpNominalBaud;
        var t = (t0 - _waveStart).TotalSeconds;
        lock (_waveLock)
        {
            if (edges.Count > 0 && t < lastEndSec)
                t = lastEndSec;
            lastEndSec = UartWaveDecoder.EncodeBytes(data, t, actualBaud, ref prevLevel, edges, gapBits: 0.25);
            if (edges.Count > MaxWavePoints)
                edges.RemoveRange(0, edges.Count - WaveTrimKeep);
        }
    }

    /// <summary>RX 波形快照（兼容旧版图窗）。</summary>
    public (double[] Xs, double[] Ys, double Prev) RxWaveSnapshot()
    {
        lock (_waveLock)
        {
            var xs = new double[_rxEdges.Count];
            var ys = new double[_rxEdges.Count];
            for (var i = 0; i < _rxEdges.Count; i++) { xs[i] = _rxEdges[i].TimeSec; ys[i] = _rxEdges[i].Level; }
            return (xs, ys, _rxPrevLevel);
        }
    }

    /// <summary>TX 波形快照（兼容旧版图窗）。</summary>
    public (double[] Xs, double[] Ys, double Prev) TxWaveSnapshot()
    {
        lock (_waveLock)
        {
            var xs = new double[_txEdges.Count];
            var ys = new double[_txEdges.Count];
            for (var i = 0; i < _txEdges.Count; i++) { xs[i] = _txEdges[i].TimeSec; ys[i] = _txEdges[i].Level; }
            return (xs, ys, _txPrevLevel);
        }
    }

    /// <summary>获取 RX/TX 物理边沿快照，并按当前 <see cref="WaveDecodeBaud"/> 执行 UART 8N1 实时重解码。</summary>
    public (List<WaveEdge> RxEdges, List<WaveEdge> TxEdges, List<DecodedByte> RxDecoded, List<DecodedByte> TxDecoded) WaveDecodeSnapshot()
    {
        List<WaveEdge> rxCopy;
        List<WaveEdge> txCopy;
        lock (_waveLock)
        {
            rxCopy = new List<WaveEdge>(_rxEdges);
            txCopy = new List<WaveEdge>(_txEdges);
        }
        var decodeBaud = Math.Clamp(WaveDecodeBaud, MinCustomBaud, MaxCustomBaud);
        var rxDec = UartWaveDecoder.Decode(rxCopy, decodeBaud);
        var txDec = UartWaveDecoder.Decode(txCopy, decodeBaud);
        return (rxCopy, txCopy, rxDec, txDec);
    }

    private void UpdateWaveBaudHint()
    {
        var mainBaud = SelectedBaud > 0 ? SelectedBaud : 115200;
        WaveBaudDiffersFromMain = WaveDecodeBaud != mainBaud;
        WaveSyncButtonText = WaveBaudDiffersFromMain ? $"同步 {mainBaud}" : string.Empty;
    }

    /// <summary>按当前解码波特率重新解析物理波形并刷新图表窗。</summary>
    [RelayCommand]
    private void RedecodeWave()
    {
        UpdateWaveBaudHint();
        WaveRendered?.Invoke(this, EventArgs.Empty);
        StatusText = $"时序图已按 {WaveDecodeBaud} bps 重新解析";
    }

    /// <summary>将时序图解码波特率同步为主串口当前波特率并立即重新解析。</summary>
    [RelayCommand]
    private void SyncWaveBaudToMain()
    {
        var mainBaud = SelectedBaud > 0 ? SelectedBaud : 115200;
        WaveDecodeBaud = mainBaud;
        UpdateWaveBaudHint();
        WaveRendered?.Invoke(this, EventArgs.Empty);
        StatusText = $"解码波特率已同步为主串口 {mainBaud} bps";
    }

    // ---------- 接收行格式化 ----------

    private string FormatLine(RxItem item)
    {
        if (item.IsSystem)
        {
            var ts = ShowTimestamp ? $"[{item.Ts:HH:mm:ss.fff}] " : string.Empty;
            return item.IsError
                ? $"{ts}⚠ {item.SystemText}"
                : $"{ts}─── {item.SystemText} ───";
        }
        if (item.Frame is { } f)
            return FormatFrameLine(item.Ts, f);

        var sb = new StringBuilder(48 + item.Bytes.Length * 3);
        if (ShowTimestamp)
            sb.Append('[').Append(item.Ts.ToString("HH:mm:ss.fff")).Append("] ");
        sb.Append(item.Tag ?? (item.IsTx ? "→ " : "← "));
        sb.Append(ShowHex ? Hex.Encode(item.Bytes) : TextDecode.ToDisplay(item.Bytes));
        return sb.ToString();
    }

    private string FormatFrameLine(DateTime ts, ParsedFrame f)
    {
        var sb = new StringBuilder(64 + f.Raw.Length * 3);
        if (ShowTimestamp)
            sb.Append('[').Append(ts.ToString("HH:mm:ss.fff")).Append("] ");
        sb.Append(f.Ok ? "✓ " : "✗ ");
        if (f.TemplateName.Length > 0)
            sb.Append('[').Append(f.TemplateName).Append("] ");

        var headLen = f.CommandOffset >= 0 ? f.CommandOffset : f.PayloadOffset;
        sb.Append(Hex.Encode(f.Raw.AsSpan(0, headLen)));
        if (f.CommandOffset >= 0)
            sb.Append(" |").Append(Hex.Encode(f.Raw.AsSpan(f.CommandOffset, f.PayloadOffset - f.CommandOffset))).Append('|');
        sb.Append(' ').Append(Hex.Encode(f.Raw.AsSpan(f.PayloadOffset, f.PayloadLength)));
        var tail = Hex.Encode(f.Raw.AsSpan(f.PayloadOffset + f.PayloadLength));
        if (tail.Length > 0)
            sb.Append(" | ").Append(tail);
        if (!f.Ok)
            sb.Append("   ← ").Append(f.Error);
        return sb.ToString();
    }

    private IReadOnlyList<RxSeg> BuildFullSegs()
    {
        var segs = new SegBuilder();
        foreach (var item in _lines)
            if (PassFilter(item))
                segs.Add(FormatLine(item), item);
        return segs.ToList();
    }

    private void OnBackendError(object? sender, string msg)
    {
        // 热切换过程中旧后端若产生残余异常事件，忽略非当前活跃后端
        if (!ReferenceEquals(sender, _active)) return;
        var failed = sender as IBusBackend;
        var wasSerial = ReferenceEquals(sender, _serialBackend);
        var lostPort = wasSerial
            ? (_activeSerialPortId ?? _serialBackend.CurrentConfig?.PortName ?? SelectedDevice?.Id)
            : null;

        AppLog.Error($"后端错误中断（{failed?.Name ?? "未知"}，{_activeDesc}）：{msg}");

        // 后台安全释放已失效连接句柄（规避拔线后 Windows 残留僵尸 COM 口）
        if (failed is not null)
            _ = Task.Run(() => { try { failed.Close(); } catch { /* 忽略已断句柄关闭异常 */ } });

        Dispatch(() =>
        {
            if (!ReferenceEquals(sender, _active)) return;
            FlushAssemblerIntoQueue();
            _active = null;
            _activeSerialPortId = null;
            _activeTcpEndpoint = null;
            _activeSshEndpoint = null;
            IsPortOpen = false;
            OnLinkClosed();
            UpdateConnPill();
            EmitSystemLine(msg, isError: true);

            if (wasSerial && AutoReconnect && !string.IsNullOrWhiteSpace(lostPort))
            {
                _pendingReconnectPortId = lostPort;
                ShowHotHint($"等待 {lostPort} 重现自动重连…", isBusy: true, autoClearMs: 0);
                StatusText = $"{msg}（等待 {lostPort} 重现后自动重连…）";
            }
            else
            {
                _pendingReconnectPortId = null;
                StatusText = msg;
            }
        });
    }

    private static void Dispatch(Action action)
        => Application.Current?.Dispatcher.BeginInvoke(action);

    // ---------- 命令状态联动 ----------

    protected override void OnPropertyChanged(System.ComponentModel.PropertyChangedEventArgs e)
    {
        base.OnPropertyChanged(e);
        switch (e.PropertyName)
        {
            case nameof(IsPortOpen):
                TogglePortCommand.NotifyCanExecuteChanged();
                SendCommand.NotifyCanExecuteChanged();
                OnPropertyChanged(nameof(CanControlPins));
                OnPropertyChanged(nameof(CanSendNow));
                UpdateConnPill();
                break;
            case nameof(SelectedDevice) or nameof(TcpHost) or nameof(TcpPort):
                TogglePortCommand.NotifyCanExecuteChanged();
                break;
            case nameof(TxInput):
                if (!_applyingHistory)
                    _historyCursor = -1;
                UpdateTxValidation();
                break;
            case nameof(TxHexMode):
                UpdateTxValidation();
                if (!_loadingSettings) SaveUiSettings();
                break;
            case nameof(SelectedFrame):
                RemoveSelectedFrameCommand.NotifyCanExecuteChanged();
                break;
            case nameof(SelectedPlot):
                RemoveSelectedPlotCommand.NotifyCanExecuteChanged();
                break;
            case nameof(SelectedReply):
                RemoveSelectedReplyCommand.NotifyCanExecuteChanged();
                break;
            case nameof(RxFilterText):
                if (_filterAutoEnabled)
                {
                    _filterAutoEnabled = false;
                    break;
                }
                if (!FilterEnabled) break;
                UpdateRxLineStats();
                RxRendered?.Invoke(this, new RxRender(RxRenderKind.Full, BuildFullSegs()));
                break;
            case nameof(ShowHex):
                if (!_loadingSettings) SaveUiSettings();
                UpdateRxLineStats();
                RxRendered?.Invoke(this, new RxRender(RxRenderKind.Full, BuildFullSegs()));
                break;
            case nameof(ShowTimestamp) or nameof(FilterEnabled) or nameof(TxColorHex) or nameof(RxColorHex):
                UpdateRxLineStats();
                RxRendered?.Invoke(this, new RxRender(RxRenderKind.Full, BuildFullSegs()));
                break;
            case nameof(LogEnabled):
                if (LogEnabled)
                {
                    if (!_customLogPathPending)
                        LogFilePath = BuildFreshLogPath(System.IO.Path.GetDirectoryName(LogFilePath));
                    _customLogPathPending = false;
                    StartLogging();
                    if (LogEnabled)
                        StatusText = $"日志写入中: {LogFilePath}";
                }
                else
                {
                    _logger.Close();
                    AppLog.Info("会话数据日志停止");
                    StatusText = "日志已停止";
                }
                break;
        }
    }

    public void Dispose()
    {
        Services.Appearance.Instance.PropertyChanged -= OnAppearancePropertyChanged;
        Services.Appearance.Instance.BatchCommitted -= OnAppearanceCommitted;
        Services.Appearance.Instance.LivePreviewCommitted -= OnAppearanceCommitted;
        _flushTimer.Stop();
        _cyclicTimer.Stop();
        _hotHintTimer.Stop();
        var active = _active;
        _active = null;
        _activeSerialPortId = null;
        try { active?.Close(); } catch { /* 退出期忽略 */ }
        _serialBackend.Dispose();
        _tcpBackend.Dispose();
        _sshBackend.Dispose();
        _logger.Dispose();
    }
}
