using System.Globalization;
using System.Windows;
using System.Windows.Media;
using CommunityToolkit.Mvvm.ComponentModel;

namespace SerialTool.App.Services;

/// <summary>外观设置单例：6 套主题预设 + 52 项全量实时可调配色令牌（支持透明通道 #AARRGGBB）+ 全局字体/字号（默认 iOS 浅色，13px）。
/// 各窗口 DataContext 类型不同，通过静态单例 + Application.Resources 动态画刷整实例替换，
/// 实现五视图（调试 / 终端 / 图表 / 模板 / 工具）及全部弹窗 100% 实时级联换肤。</summary>
public sealed partial class Appearance : ObservableObject
{
    public static Appearance Instance { get; } = new();

    /// <summary>兼容别名（与 <see cref="Instance"/> 指向同一全局单例）。</summary>
    public static Appearance Current => Instance;

    // ---------- 默认色常量（与 iOS 浅色预设保持单一事实源，兼容旧版 MainViewModel 引用） ----------

    public const string DefaultMainBg = "#F2F2F7";
    public const string DefaultTerminalBg = "#F2F2F7";
    public const string DefaultChartBg = "#F2F2F7";
    public const string DefaultTemplateBg = "#F2F2F7";
    public const string DefaultToolsBg = "#F2F2F7";
    public const string DefaultTermContentBg = "#16161A";

    public const string DefaultPanel = "#FFFFFF";
    public const string DefaultButtonBg = "#EFEFF4";
    public const string DefaultBorder = "#243C3C43";
    public const string DefaultControlBorder = "#333C3C43";
    public const string DefaultSeparator = "#1A3C3C43";
    public const string DefaultText = "#1C1C1E";
    public const string DefaultMuted = "#6C6C70";
    public const string DefaultAccent = "#007AFF";
    public const string DefaultAccentFg = "#FFFFFF";
    public const string DefaultTintText = "#007AFF";
    public const string DefaultTintBg = "#1F007AFF";
    public const string DefaultHover = "#12007AFF";
    public const string DefaultSelected = "#26007AFF";

    public const string DefaultTermText = "#D6D9E0";
    public const string DefaultTermMuted = "#8E8E93";
    public const string DefaultInputBg = "#FFFFFF";
    public const string DefaultSelBg = "#FFFFFF";
    public const string DefaultSubCard = "#F7F7FA";
    public const string DefaultFill = "#1C767680";
    public const string DefaultFill2 = "#2E767680";
    public const string DefaultSegBg = "#1F767680";
    public const string DefaultSegActive = "#FFFFFF";
    public const string DefaultSwOff = "#D1D1D6";
    public const string DefaultSwOn = "#34C759";
    public const string DefaultBarBg = "#E0F9F9FB";
    public const string DefaultPopBg = "#FFFFFF";

    public const string DefaultOk = "#28A745";
    public const string DefaultErr = "#FF3B30";
    public const string DefaultWarn = "#E08200";
    public const string DefaultTx = "#007AFF";
    public const string DefaultRx = "#1C1C1E";
    public const string DefaultCmd = "#AF52DE";
    public const string DefaultTail = "#D97706";
    public const string DefaultAuto = "#FF2D55";

    public const string DefaultFilterMatchBg = "#2E007AFF";
    public const string DefaultFilterMatchRowBg = "#10007AFF";
    public const string DefaultFindMatchBg = "#42F4B317";
    public const string DefaultFindCurrentBg = "#5AEE8900";
    public const string DefaultFindCurrentBorder = "#C96900";
    public const string DefaultOkBg = "#2028A745";
    public const string DefaultDangerBg = "#1EFF3B30";
    public const string DefaultWarnBg = "#22E08200";
    public const string DefaultTermCursor = DefaultTermText;
    public const string DefaultTermTabStripBg = "#333337";
    public const string DefaultWaveRx = DefaultTx;
    public const string DefaultWaveTx = DefaultWarn;

    public const double DefaultUiFontSizeValue = 13.0;

    /// <summary>等宽字体默认链。</summary>
    public static readonly FontFamily DefaultMonoFont = new("Cascadia Mono, Consolas, Courier New");

    // ---------- 窗口背景 ----------

    [ObservableProperty] private string _mainBgHex = DefaultMainBg;
    [ObservableProperty] private string _terminalBgHex = DefaultTerminalBg;
    [ObservableProperty] private string _chartBgHex = DefaultChartBg;
    [ObservableProperty] private string _templateBgHex = DefaultTemplateBg;
    [ObservableProperty] private string _toolsBgHex = DefaultToolsBg;
    [ObservableProperty] private string _termContentBgHex = DefaultTermContentBg;

    // ---------- 控件表面与边框 ----------

    [ObservableProperty] private string _panelHex = DefaultPanel;
    [ObservableProperty] private string _inputBgHex = DefaultInputBg;
    [ObservableProperty] private string _selBgHex = DefaultSelBg;
    [ObservableProperty] private string _subCardHex = DefaultSubCard;
    [ObservableProperty] private string _buttonBgHex = DefaultButtonBg;
    [ObservableProperty] private string _borderHex = DefaultBorder;
    [ObservableProperty] private string _controlBorderHex = DefaultControlBorder;
    [ObservableProperty] private string _separatorHex = DefaultSeparator;
    [ObservableProperty] private string _fillHex = DefaultFill;
    [ObservableProperty] private string _fill2Hex = DefaultFill2;
    [ObservableProperty] private string _segBgHex = DefaultSegBg;
    [ObservableProperty] private string _segActiveHex = DefaultSegActive;
    [ObservableProperty] private string _swOffHex = DefaultSwOff;
    [ObservableProperty] private string _swOnHex = DefaultSwOn;
    [ObservableProperty] private string _barBgHex = DefaultBarBg;
    [ObservableProperty] private string _popBgHex = DefaultPopBg;

    // ---------- 文字与高亮 ----------

    [ObservableProperty] private string _textHex = DefaultText;
    [ObservableProperty] private string _mutedHex = DefaultMuted;
    [ObservableProperty] private string _termTextHex = DefaultTermText;
    [ObservableProperty] private string _termMutedHex = DefaultTermMuted;
    [ObservableProperty] private string _accentHex = DefaultAccent;
    [ObservableProperty] private string _accentFgHex = DefaultAccentFg;
    [ObservableProperty] private string _tintTextHex = DefaultTintText;
    [ObservableProperty] private string _tintBgHex = DefaultTintBg;
    [ObservableProperty] private string _hoverHex = DefaultHover;
    [ObservableProperty] private string _selectedHex = DefaultSelected;

    // ---------- 数据与状态语义色 ----------

    [ObservableProperty] private string _okHex = DefaultOk;
    [ObservableProperty] private string _errHex = DefaultErr;
    [ObservableProperty] private string _warnHex = DefaultWarn;
    [ObservableProperty] private string _txHex = DefaultTx;
    [ObservableProperty] private string _rxHex = DefaultRx;
    [ObservableProperty] private string _cmdHex = DefaultCmd;
    [ObservableProperty] private string _tailHex = DefaultTail;
    [ObservableProperty] private string _autoHex = DefaultAuto;

    // ---------- 高亮与语义浅底 ----------

    [ObservableProperty] private string _filterMatchBgHex = DefaultFilterMatchBg;
    [ObservableProperty] private string _filterMatchRowBgHex = DefaultFilterMatchRowBg;
    [ObservableProperty] private string _findMatchBgHex = DefaultFindMatchBg;
    [ObservableProperty] private string _findCurrentBgHex = DefaultFindCurrentBg;
    [ObservableProperty] private string _findCurrentBorderHex = DefaultFindCurrentBorder;
    [ObservableProperty] private string _okBgHex = DefaultOkBg;
    [ObservableProperty] private string _dangerBgHex = DefaultDangerBg;
    [ObservableProperty] private string _warnBgHex = DefaultWarnBg;

    // ---------- 终端与图表扩展 ----------

    [ObservableProperty] private string _termCursorHex = DefaultTermCursor;
    [ObservableProperty] private string _termTabStripBgHex = DefaultTermTabStripBg;
    [ObservableProperty] private string _waveRxHex = DefaultWaveRx;
    [ObservableProperty] private string _waveTxHex = DefaultWaveTx;

    // ---------- 字体与当前预设 ----------

    [ObservableProperty] private string _uiFontFamily = "";
    [ObservableProperty] private string _uiFontSize = "";
    [ObservableProperty] private string _activePresetName = "iOS 浅色";

    private bool _batchUpdating;
    private AppearancePreset? _basePreset;

    /// <summary>是否处于批量应用主题预设 / 强调色阶段（供持久化订阅方合并单次落盘）。</summary>
    public bool IsBatchUpdating => _batchUpdating;

    /// <summary>是否处于 HSV 拖动实时预览阶段（仅实时预览画刷，暂停落盘与高频日志）。</summary>
    public bool IsLivePreviewing { get; private set; }

    /// <summary>批量主题 / 强调色更新完成后触发（合并为一次落盘与重绘）。</summary>
    public event Action? BatchCommitted;

    /// <summary>HSV 实时拖动预览结束后触发（提交一次落盘）。</summary>
    public event Action? LivePreviewCommitted;

    /// <summary>开始 HSV 拖动实时预览，暂停持久化写盘与高频日志。</summary>
    public void BeginLivePreview() => IsLivePreviewing = true;

    /// <summary>结束 HSV 拖动实时预览，若此前处于预览态则触发单次持久化提交。</summary>
    public void EndLivePreview()
    {
        if (!IsLivePreviewing) return;
        IsLivePreviewing = false;
        LivePreviewCommitted?.Invoke();
    }

    /// <summary>当前作为「单项默认 / 恢复默认」基准的预设。</summary>
    public AppearancePreset BasePreset => _basePreset ??= Presets[0];

    /// <summary>当前主题是否为深色底（由 MainBgHex 相对亮度判断）。</summary>
    public bool IsDarkTheme
    {
        get
        {
            var c = ParseColorOrDefault(MainBgHex, Colors.White);
            var luma = 0.299 * c.R + 0.587 * c.G + 0.114 * c.B;
            return luma < 128;
        }
    }

    private Appearance() { }

    partial void OnBorderHexChanged(string value)
    {
        if (_batchUpdating) return;
        if (string.Equals(value, BasePreset.Border, StringComparison.OrdinalIgnoreCase))
        {
            _batchUpdating = true;
            try
            {
                ControlBorderHex = BasePreset.ControlBorder;
                SeparatorHex = BasePreset.Separator;
            }
            finally
            {
                _batchUpdating = false;
            }
            return;
        }

        if (TryParseColor(value, out _))
        {
            _batchUpdating = true;
            try
            {
                ControlBorderHex = ComputeDerivedControlBorder(value);
                SeparatorHex = ComputeDerivedSeparator(value);
            }
            finally
            {
                _batchUpdating = false;
            }
        }
    }

    /// <summary>由卡片边框色派生控件外框色（供「边框 / 分割」联动及旧版无 ControlBorder 字段配置迁移使用）。</summary>
    public string ComputeDerivedControlBorder(string borderHex)
    {
        if (!TryParseColor(borderHex, out var b)) return BasePreset.ControlBorder;
        return b.A < 255
            ? FormatColor(Color.FromArgb((byte)Math.Min(255, b.A + 18), b.R, b.G, b.B))
            : FormatColor(IsDarkTheme ? Lighten(b, 0.16) : Darken(b, 0.14));
    }

    /// <summary>由卡片边框色派生分割线色（供「边框 / 分割」联动及旧版无 Separator 字段配置迁移使用）。</summary>
    public string ComputeDerivedSeparator(string borderHex)
    {
        if (!TryParseColor(borderHex, out var b)) return BasePreset.Separator;
        return b.A < 255
            ? FormatColor(Color.FromArgb((byte)Math.Max(14, b.A - 10), b.R, b.G, b.B))
            : FormatColor(IsDarkTheme ? Darken(b, 0.18) : Lighten(b, 0.42));
    }

    // ---------- 6 套内置主题预设（精确对应 ui-mockup.html v32） ----------

    public static AppearancePreset[] Presets { get; } =
    {
        new(
            Name: "iOS 浅色",
            Badge: "推荐",
            MainBg: DefaultMainBg, TerminalBg: DefaultTerminalBg, ChartBg: DefaultChartBg, TemplateBg: DefaultTemplateBg, ToolsBg: DefaultToolsBg,
            TermContentBg: DefaultTermContentBg, TermText: DefaultTermText, TermMuted: DefaultTermMuted,
            Panel: DefaultPanel, InputBg: DefaultInputBg, SelBg: DefaultSelBg, SubCard: DefaultSubCard,
            ButtonBg: DefaultButtonBg, Border: DefaultBorder, ControlBorder: DefaultControlBorder, Separator: DefaultSeparator,
            Fill: DefaultFill, Fill2: DefaultFill2, SegBg: DefaultSegBg, SegActive: DefaultSegActive,
            SwOff: DefaultSwOff, SwOn: DefaultSwOn, BarBg: DefaultBarBg, PopBg: DefaultPopBg,
            Text: DefaultText, Muted: DefaultMuted, Accent: DefaultAccent, AccentFg: DefaultAccentFg,
            TintText: DefaultTintText, TintBg: DefaultTintBg, Hover: DefaultHover, Selected: DefaultSelected,
            Ok: DefaultOk, Err: DefaultErr, Warn: DefaultWarn, Tx: DefaultTx, Rx: DefaultRx,
            Cmd: DefaultCmd, Tail: DefaultTail, Auto: DefaultAuto),

        new(
            Name: "iOS 深色",
            Badge: "新",
            MainBg: "#111114", TerminalBg: "#111114", ChartBg: "#111114", TemplateBg: "#111114", ToolsBg: "#111114",
            TermContentBg: "#0E0E11", TermText: "#E2E5EC", TermMuted: "#8E8E93",
            Panel: "#1C1C1F", InputBg: "#252529", SelBg: "#252529", SubCard: "#242428",
            ButtonBg: "#2C2C30", Border: "#1CFFFFFF", ControlBorder: "#2EFFFFFF", Separator: "#14FFFFFF",
            Fill: "#3D787880", Fill2: "#57787880", SegBg: "#3D767680", SegActive: "#3A3A3E",
            SwOff: "#39393D", SwOn: "#30D158", BarBg: "#E01C1C1F", PopBg: "#222226",
            Text: "#F5F5F7", Muted: "#98989F", Accent: "#0A84FF", AccentFg: "#FFFFFF",
            TintText: "#66B8FF", TintBg: "#380A84FF", Hover: "#10FFFFFF", Selected: "#470A84FF",
            Ok: "#30D158", Err: "#FF5449", Warn: "#FF9F0A", Tx: "#5AC8FA", Rx: "#F2F2F7",
            Cmd: "#C878FF", Tail: "#FFB340", Auto: "#FF5C8D"),

        new(
            Name: "经典浅色",
            Badge: "",
            MainBg: "#F4F4F4", TerminalBg: "#F4F4F4", ChartBg: "#F4F4F4", TemplateBg: "#F4F4F4", ToolsBg: "#F4F4F4",
            TermContentBg: "#1E1E1E", TermText: "#D4D4D4", TermMuted: "#8A8A8A",
            Panel: "#FFFFFF", InputBg: "#FFFFFF", SelBg: "#FFFFFF", SubCard: "#F7F7F7",
            ButtonBg: "#F0F0F0", Border: "#D4D4D4", ControlBorder: "#BCBCBC", Separator: "#E5E5E5",
            Fill: "#ECECEE", Fill2: "#E0E2E6", SegBg: "#E6E7EA", SegActive: "#FFFFFF",
            SwOff: "#CCCCCC", SwOn: "#34C759", BarBg: "#F6F6F6", PopBg: "#FFFFFF",
            Text: "#1E1E1E", Muted: "#5A5A5A", Accent: "#0078D7", AccentFg: "#FFFFFF",
            TintText: "#0078D7", TintBg: "#210078D7", Hover: "#E8F2FC", Selected: "#CFE4FA",
            Ok: "#2E7D32", Err: "#C62828", Warn: "#C87A00", Tx: "#0078D7", Rx: "#1E1E1E",
            Cmd: "#8E24AA", Tail: "#B35900", Auto: "#AD1457"),

        new(
            Name: "深色夜间",
            Badge: "",
            MainBg: "#232326", TerminalBg: "#232326", ChartBg: "#232326", TemplateBg: "#232326", ToolsBg: "#232326",
            TermContentBg: "#1E1E1E", TermText: "#DCDCDC", TermMuted: "#909098",
            Panel: "#2D2D30", InputBg: "#252529", SelBg: "#252529", SubCard: "#26262A",
            ButtonBg: "#3E3E42", Border: "#424248", ControlBorder: "#56565E", Separator: "#38383E",
            Fill: "#3A3A40", Fill2: "#484850", SegBg: "#36363C", SegActive: "#4E4E56",
            SwOff: "#4A4A52", SwOn: "#30D158", BarBg: "#2A2A2E", PopBg: "#2E2E33",
            Text: "#E8E8E8", Muted: "#A0A0A8", Accent: "#0A84FF", AccentFg: "#FFFFFF",
            TintText: "#58A6FF", TintBg: "#380A84FF", Hover: "#38414C", Selected: "#264F78",
            Ok: "#4EC97A", Err: "#F14C4C", Warn: "#E5A50A", Tx: "#58A6FF", Rx: "#E8E8E8",
            Cmd: "#C586C0", Tail: "#CE9178", Auto: "#F48FB1"),

        new(
            Name: "护眼绿",
            Badge: "",
            MainBg: "#E6F2E6", TerminalBg: "#E6F2E6", ChartBg: "#E6F2E6", TemplateBg: "#E6F2E6", ToolsBg: "#E6F2E6",
            TermContentBg: "#1E1E1E", TermText: "#D8E2D8", TermMuted: "#8CA08E",
            Panel: "#F4FBF4", InputBg: "#F8FDF8", SelBg: "#F8FDF8", SubCard: "#EBF6EB",
            ButtonBg: "#DCECDC", Border: "#B2D4B5", ControlBorder: "#8EBC93", Separator: "#D0E6D2",
            Fill: "#DFEFDF", Fill2: "#CFE5D0", SegBg: "#D8EAD9", SegActive: "#F7FDF7",
            SwOff: "#B8D4BA", SwOn: "#28A745", BarBg: "#EDF7ED", PopBg: "#F4FBF4",
            Text: "#1C361E", Muted: "#537356", Accent: "#28A745", AccentFg: "#FFFFFF",
            TintText: "#1F883D", TintBg: "#2428A745", Hover: "#D5ECD6", Selected: "#BEE0C0",
            Ok: "#1E7B3C", Err: "#C92A2A", Warn: "#C27D00", Tx: "#1F6FB2", Rx: "#1C361E",
            Cmd: "#7B3FA0", Tail: "#9A5B00", Auto: "#A4336B"),

        new(
            Name: "高对比",
            Badge: "",
            MainBg: "#000000", TerminalBg: "#000000", ChartBg: "#000000", TemplateBg: "#000000", ToolsBg: "#000000",
            TermContentBg: "#000000", TermText: "#FFFFFF", TermMuted: "#C8C8C8",
            Panel: "#0A0A0A", InputBg: "#000000", SelBg: "#000000", SubCard: "#121212",
            ButtonBg: "#1A1A1A", Border: "#FFFFFF", ControlBorder: "#FFFFFF", Separator: "#666666",
            Fill: "#1F1F1F", Fill2: "#333333", SegBg: "#1A1A1A", SegActive: "#005A9E",
            SwOff: "#444444", SwOn: "#30D158", BarBg: "#000000", PopBg: "#0A0A0A",
            Text: "#FFFFFF", Muted: "#D0D0D0", Accent: "#0A95FF", AccentFg: "#FFFFFF",
            TintText: "#66C2FF", TintBg: "#520A95FF", Hover: "#1F3A52", Selected: "#005A9E",
            Ok: "#3FF23F", Err: "#FF5C5C", Warn: "#FFD700", Tx: "#4FC3FF", Rx: "#FFFFFF",
            Cmd: "#FF7BFF", Tail: "#FFB86B", Auto: "#FF8AD8"),
    };

    /// <summary>外观面板 8 色强调色环。</summary>
    public static (string Name, string Hex)[] AccentSwatches { get; } =
    {
        ("系统蓝", "#007AFF"), ("靛紫", "#5856D6"), ("紫罗兰", "#AF52DE"), ("玫红", "#FF2D55"),
        ("珊瑚橙", "#FF9500"), ("翡翠绿", "#34C759"), ("青碧", "#00A6D6"), ("石墨", "#636366"),
    };

    /// <summary>精细调色 & 快捷取色 8 色常用色环。</summary>
    public static (string Name, string Hex)[] QuickSwatches { get; } =
    {
        ("系统蓝", "#007AFF"), ("天青", "#00A6D6"), ("紫罗兰", "#AF52DE"), ("玫红", "#FF2D55"),
        ("琥珀橙", "#FF9500"), ("翡翠绿", "#34C759"), ("墨黑", "#1C1C1E"), ("纯白", "#FFFFFF"),
    };

    /// <summary>精细调色 6 分类 × 52 项全量令牌定义（视图 / 控件 / 文字 / 高亮 / 数据 / 终端，覆盖全应用所有可见元素，全量实时可调）。</summary>
    public static PaletteCategory[] PaletteCategories { get; } =
    {
        new("win", "视图", new[]
        {
            new PaletteTokenItem(nameof(MainBgHex), "调试视图背景"),
            new PaletteTokenItem(nameof(TerminalBgHex), "终端视图背景"),
            new PaletteTokenItem(nameof(ChartBgHex), "图表视图背景"),
            new PaletteTokenItem(nameof(TemplateBgHex), "模板视图背景"),
            new PaletteTokenItem(nameof(ToolsBgHex), "工具视图背景"),
            new PaletteTokenItem(nameof(BarBgHex), "顶部 / 状态栏"),
            new PaletteTokenItem(nameof(PopBgHex), "弹层 / 菜单底"),
        }),
        new("ctrl", "控件", new[]
        {
            new PaletteTokenItem(nameof(PanelHex), "面板 / 卡片"),
            new PaletteTokenItem(nameof(SubCardHex), "次级卡片"),
            new PaletteTokenItem(nameof(InputBgHex), "输入框底色"),
            new PaletteTokenItem(nameof(SelBgHex), "下拉框底色"),
            new PaletteTokenItem(nameof(ButtonBgHex), "按钮底色"),
            new PaletteTokenItem(nameof(BorderHex), "边框"),
            new PaletteTokenItem(nameof(ControlBorderHex), "控件外框"),
            new PaletteTokenItem(nameof(SeparatorHex), "分割 / 网格线"),
            new PaletteTokenItem(nameof(FillHex), "柔底 / 胶囊"),
            new PaletteTokenItem(nameof(Fill2Hex), "滚动条 / 悬停"),
            new PaletteTokenItem(nameof(SegBgHex), "分段底槽"),
            new PaletteTokenItem(nameof(SegActiveHex), "分段选中"),
            new PaletteTokenItem(nameof(SwOnHex), "开关开启"),
            new PaletteTokenItem(nameof(SwOffHex), "开关关闭"),
        }),
        new("text", "文字", new[]
        {
            new PaletteTokenItem(nameof(TextHex), "正文文字"),
            new PaletteTokenItem(nameof(MutedHex), "次要文字"),
            new PaletteTokenItem(nameof(AccentHex), "强调色"),
            new PaletteTokenItem(nameof(AccentFgHex), "高亮按钮字"),
            new PaletteTokenItem(nameof(TintTextHex), "浅底高亮字"),
            new PaletteTokenItem(nameof(TintBgHex), "浅底胶囊底"),
            new PaletteTokenItem(nameof(HoverHex), "悬停高亮"),
            new PaletteTokenItem(nameof(SelectedHex), "选中高亮"),
        }),
        new("hl", "高亮", new[]
        {
            new PaletteTokenItem(nameof(FilterMatchBgHex), "筛选词高亮"),
            new PaletteTokenItem(nameof(FilterMatchRowBgHex), "筛选命中行"),
            new PaletteTokenItem(nameof(FindMatchBgHex), "查找命中底"),
            new PaletteTokenItem(nameof(FindCurrentBgHex), "查找当前底"),
            new PaletteTokenItem(nameof(FindCurrentBorderHex), "查找当前框"),
            new PaletteTokenItem(nameof(OkBgHex), "成功浅底"),
            new PaletteTokenItem(nameof(DangerBgHex), "错误行 / 浅底"),
            new PaletteTokenItem(nameof(WarnBgHex), "警告浅底"),
        }),
        new("data", "数据", new[]
        {
            new PaletteTokenItem(nameof(TxHex), "发送行 TX"),
            new PaletteTokenItem(nameof(RxHex), "接收行 RX"),
            new PaletteTokenItem(nameof(AutoHex), "自动应答"),
            new PaletteTokenItem(nameof(CmdHex), "命令字节"),
            new PaletteTokenItem(nameof(TailHex), "校验字节"),
            new PaletteTokenItem(nameof(OkHex), "连接 / 通过"),
            new PaletteTokenItem(nameof(WarnHex), "警告色"),
            new PaletteTokenItem(nameof(ErrHex), "错误 / 断开"),
            new PaletteTokenItem(nameof(WaveRxHex), "时序 RX 波"),
            new PaletteTokenItem(nameof(WaveTxHex), "时序 TX 波"),
        }),
        new("term", "终端", new[]
        {
            new PaletteTokenItem(nameof(TermContentBgHex), "终端内容底"),
            new PaletteTokenItem(nameof(TermTextHex), "终端正文"),
            new PaletteTokenItem(nameof(TermMutedHex), "终端弱化字"),
            new PaletteTokenItem(nameof(TermCursorHex), "终端光标"),
            new PaletteTokenItem(nameof(TermTabStripBgHex), "终端标签栏"),
        }),
    };

    /// <summary>整套应用预设主题。</summary>
    public void ApplyPreset(AppearancePreset p)
    {
        _basePreset = p;
        _batchUpdating = true;
        try
        {
            CopyPresetFields(p);
        }
        finally
        {
            _batchUpdating = false;
        }

        if (Application.Current is not null)
            ApplyAllToApplication(Application.Current);

        BatchCommitted?.Invoke();
    }

    /// <summary>在批量静默保护下还原持久化外观配置（抑制 OnBorderHexChanged 等单属性联动覆盖，结束后一次性刷新全局资源，不触发写盘事件）。
    /// 末尾 12 个可选参数对应 v1.7.4 新增令牌，传入 null 时自动按当前基色与预设派生，100% 兼容旧版 ui_settings.json。</summary>
    public void RestoreBatch(
        string? basePresetName,
        Action<Appearance> restoreAction,
        string? filterMatchBgHex = null,
        string? filterMatchRowBgHex = null,
        string? findMatchBgHex = null,
        string? findCurrentBgHex = null,
        string? findCurrentBorderHex = null,
        string? okBgHex = null,
        string? dangerBgHex = null,
        string? warnBgHex = null,
        string? termCursorHex = null,
        string? termTabStripBgHex = null,
        string? waveRxHex = null,
        string? waveTxHex = null,
        string? toolsBgHex = null)
    {
        _batchUpdating = true;
        try
        {
            if (!string.IsNullOrWhiteSpace(basePresetName))
            {
                var p = Presets.FirstOrDefault(x => string.Equals(x.Name, basePresetName, StringComparison.OrdinalIgnoreCase));
                if (p is not null)
                {
                    _basePreset = p;
                    CopyPresetFields(p);
                }
            }

            var preTemplateBg = TemplateBgHex;
            var preToolsBg = ToolsBgHex;
            var preFilterMatchBg = FilterMatchBgHex;
            var preFilterMatchRowBg = FilterMatchRowBgHex;
            var preFindMatchBg = FindMatchBgHex;
            var preFindCurrentBg = FindCurrentBgHex;
            var preFindCurrentBorder = FindCurrentBorderHex;
            var preOkBg = OkBgHex;
            var preDangerBg = DangerBgHex;
            var preWarnBg = WarnBgHex;
            var preTermCursor = TermCursorHex;
            var preTermTabStripBg = TermTabStripBgHex;
            var preWaveRx = WaveRxHex;
            var preWaveTx = WaveTxHex;

            restoreAction(this);

            // 旧版配置未保存 12 项新令牌时，按还原后的基色实时派生（若回调内已显式写入则尊重回调值）
            var derived = ComputeCurrentDerivedDefaults();
            if (string.Equals(FilterMatchBgHex, preFilterMatchBg, StringComparison.OrdinalIgnoreCase))
                FilterMatchBgHex = derived.FilterMatchBg;
            if (string.Equals(FilterMatchRowBgHex, preFilterMatchRowBg, StringComparison.OrdinalIgnoreCase))
                FilterMatchRowBgHex = derived.FilterMatchRowBg;
            if (string.Equals(FindMatchBgHex, preFindMatchBg, StringComparison.OrdinalIgnoreCase))
                FindMatchBgHex = derived.FindMatchBg;
            if (string.Equals(FindCurrentBgHex, preFindCurrentBg, StringComparison.OrdinalIgnoreCase))
                FindCurrentBgHex = derived.FindCurrentBg;
            if (string.Equals(FindCurrentBorderHex, preFindCurrentBorder, StringComparison.OrdinalIgnoreCase))
                FindCurrentBorderHex = derived.FindCurrentBorder;
            if (string.Equals(OkBgHex, preOkBg, StringComparison.OrdinalIgnoreCase))
                OkBgHex = derived.OkBg;
            if (string.Equals(DangerBgHex, preDangerBg, StringComparison.OrdinalIgnoreCase))
                DangerBgHex = derived.DangerBg;
            if (string.Equals(WarnBgHex, preWarnBg, StringComparison.OrdinalIgnoreCase))
                WarnBgHex = derived.WarnBg;
            if (string.Equals(TermCursorHex, preTermCursor, StringComparison.OrdinalIgnoreCase))
                TermCursorHex = derived.TermCursor;
            if (string.Equals(TermTabStripBgHex, preTermTabStripBg, StringComparison.OrdinalIgnoreCase))
                TermTabStripBgHex = derived.TermTabStripBg;
            if (string.Equals(WaveRxHex, preWaveRx, StringComparison.OrdinalIgnoreCase))
                WaveRxHex = derived.WaveRx;
            if (string.Equals(WaveTxHex, preWaveTx, StringComparison.OrdinalIgnoreCase))
                WaveTxHex = derived.WaveTx;

            if (TryParseColor(filterMatchBgHex, out _)) FilterMatchBgHex = filterMatchBgHex!;
            if (TryParseColor(filterMatchRowBgHex, out _)) FilterMatchRowBgHex = filterMatchRowBgHex!;
            if (TryParseColor(findMatchBgHex, out _)) FindMatchBgHex = findMatchBgHex!;
            if (TryParseColor(findCurrentBgHex, out _)) FindCurrentBgHex = findCurrentBgHex!;
            if (TryParseColor(findCurrentBorderHex, out _)) FindCurrentBorderHex = findCurrentBorderHex!;
            if (TryParseColor(okBgHex, out _)) OkBgHex = okBgHex!;
            if (TryParseColor(dangerBgHex, out _)) DangerBgHex = dangerBgHex!;
            if (TryParseColor(warnBgHex, out _)) WarnBgHex = warnBgHex!;
            if (TryParseColor(termCursorHex, out _)) TermCursorHex = termCursorHex!;
            if (TryParseColor(termTabStripBgHex, out _)) TermTabStripBgHex = termTabStripBgHex!;
            if (TryParseColor(waveRxHex, out _)) WaveRxHex = waveRxHex!;
            if (TryParseColor(waveTxHex, out _)) WaveTxHex = waveTxHex!;

            // 旧版配置缺省 ToolsBg 时：显式改过 TemplateBg 则自动继承 TemplateBg，否则沿用基准预设默认色
            if (TryParseColor(toolsBgHex, out _))
                ToolsBgHex = toolsBgHex!;
            else if (string.Equals(ToolsBgHex, preToolsBg, StringComparison.OrdinalIgnoreCase)
                && !string.Equals(TemplateBgHex, preTemplateBg, StringComparison.OrdinalIgnoreCase))
                ToolsBgHex = TemplateBgHex;
        }
        finally
        {
            _batchUpdating = false;
        }

        if (Application.Current is not null)
            ApplyAllToApplication(Application.Current);
    }

    private void CopyPresetFields(AppearancePreset p)
    {
        MainBgHex = p.MainBg;
        TerminalBgHex = p.TerminalBg;
        ChartBgHex = p.ChartBg;
        TemplateBgHex = p.TemplateBg;
        ToolsBgHex = p.ToolsBg;
        TermContentBgHex = p.TermContentBg;
        TermTextHex = p.TermText;
        TermMutedHex = p.TermMuted;

        PanelHex = p.Panel;
        InputBgHex = p.InputBg;
        SelBgHex = p.SelBg;
        SubCardHex = p.SubCard;
        ButtonBgHex = p.ButtonBg;
        BorderHex = p.Border;
        ControlBorderHex = p.ControlBorder;
        SeparatorHex = p.Separator;
        FillHex = p.Fill;
        Fill2Hex = p.Fill2;
        SegBgHex = p.SegBg;
        SegActiveHex = p.SegActive;
        SwOffHex = p.SwOff;
        SwOnHex = p.SwOn;
        BarBgHex = p.BarBg;
        PopBgHex = p.PopBg;

        TextHex = p.Text;
        MutedHex = p.Muted;
        AccentHex = p.Accent;
        AccentFgHex = p.AccentFg;
        TintTextHex = p.TintText;
        TintBgHex = p.TintBg;
        HoverHex = p.Hover;
        SelectedHex = p.Selected;

        OkHex = p.Ok;
        ErrHex = p.Err;
        WarnHex = p.Warn;
        TxHex = p.Tx;
        RxHex = p.Rx;
        CmdHex = p.Cmd;
        TailHex = p.Tail;
        AutoHex = p.Auto;

        var d = ComputePresetDerivedTokens(p);
        FilterMatchBgHex = d.FilterMatchBg;
        FilterMatchRowBgHex = d.FilterMatchRowBg;
        FindMatchBgHex = d.FindMatchBg;
        FindCurrentBgHex = d.FindCurrentBg;
        FindCurrentBorderHex = d.FindCurrentBorder;
        OkBgHex = d.OkBg;
        DangerBgHex = d.DangerBg;
        WarnBgHex = d.WarnBg;
        TermCursorHex = d.TermCursor;
        TermTabStripBgHex = d.TermTabStripBg;
        WaveRxHex = d.WaveRx;
        WaveTxHex = d.WaveTx;

        ActivePresetName = p.Name;
    }

    /// <summary>按预设名查找并应用（忽略旧版后缀差异）。</summary>
    public bool ApplyPresetByName(string? name)
    {
        if (string.IsNullOrWhiteSpace(name)) return false;
        var p = Presets.FirstOrDefault(x => string.Equals(x.Name, name, StringComparison.OrdinalIgnoreCase));
        if (p is null) return false;
        ApplyPreset(p);
        return true;
    }

    /// <summary>一键切换强调色：同步联动 AccentHex、TintTextHex、TintBgHex、HoverHex、SelectedHex、TxHex 与筛选高亮色，兼顾深浅底可读性。</summary>
    public void ApplyAccent(string accentHex)
    {
        if (!TryParseColor(accentHex, out var c)) return;
        var hex = FormatRgb(c);
        var dark = IsDarkTheme;
        var tintText = dark ? Lighten(c, 0.32) : c;
        var tintBg = Color.FromArgb(dark ? (byte)0x3A : (byte)0x20, c.R, c.G, c.B);
        var txColor = dark ? Lighten(c, 0.28) : c;

        var panelBg = ParseColorOrDefault(PanelHex, Colors.White);
        var fillColor = ParseColorOrDefault(FillHex, dark ? Color.FromArgb(0x3D, 0x78, 0x78, 0x80) : Color.FromArgb(0x1C, 0x76, 0x76, 0x80));
        var textColor = ParseColorOrDefault(TextHex, dark ? Colors.White : Color.FromRgb(0x1C, 0x1C, 0x1E));
        var warnColor = ParseColorOrDefault(WarnHex, Color.FromRgb(224, 130, 0));
        var hl = ComputeHighlightPalette(panelBg, fillColor, textColor, c, warnColor, dark, IsHighContrastTheme(ActivePresetName, panelBg, textColor));

        _batchUpdating = true;
        try
        {
            AccentHex = hex;
            TintTextHex = FormatRgb(tintText);
            TintBgHex = FormatColor(tintBg);
            TxHex = FormatRgb(txColor);
            HoverHex = FormatColor(Color.FromArgb(dark ? (byte)0x18 : (byte)0x14, c.R, c.G, c.B));
            SelectedHex = FormatColor(Color.FromArgb(dark ? (byte)0x47 : (byte)0x26, c.R, c.G, c.B));
            FilterMatchBgHex = FormatColor(hl.FilterMatchBg);
            FilterMatchRowBgHex = FormatColor(hl.FilterMatchRowBg);
        }
        finally
        {
            _batchUpdating = false;
        }

        if (Application.Current is not null)
            ApplyAllToApplication(Application.Current);

        BatchCommitted?.Invoke();
    }

    /// <summary>单项恢复为当前基准预设的默认色。</summary>
    public void ResetToken(string propName)
    {
        var def = GetPresetTokenHex(BasePreset, propName);
        if (def is not null)
            SetTokenHex(propName, def);
    }

    /// <summary>整套恢复当前基准预设的默认配色。</summary>
    public void ResetCurrentTheme() => ApplyPreset(BasePreset);

    /// <summary>读取指定属性名对应的当前色值。</summary>
    public string GetTokenHex(string propName) => propName switch
    {
        nameof(MainBgHex) => MainBgHex,
        nameof(TerminalBgHex) => TerminalBgHex,
        nameof(ChartBgHex) => ChartBgHex,
        nameof(TemplateBgHex) => TemplateBgHex,
        nameof(ToolsBgHex) => ToolsBgHex,
        nameof(TermContentBgHex) => TermContentBgHex,
        nameof(PanelHex) => PanelHex,
        nameof(InputBgHex) => InputBgHex,
        nameof(SelBgHex) => SelBgHex,
        nameof(SubCardHex) => SubCardHex,
        nameof(ButtonBgHex) => ButtonBgHex,
        nameof(BorderHex) => BorderHex,
        nameof(ControlBorderHex) => ControlBorderHex,
        nameof(SeparatorHex) => SeparatorHex,
        nameof(FillHex) => FillHex,
        nameof(Fill2Hex) => Fill2Hex,
        nameof(SegBgHex) => SegBgHex,
        nameof(SegActiveHex) => SegActiveHex,
        nameof(SwOffHex) => SwOffHex,
        nameof(SwOnHex) => SwOnHex,
        nameof(BarBgHex) => BarBgHex,
        nameof(PopBgHex) => PopBgHex,
        nameof(TextHex) => TextHex,
        nameof(MutedHex) => MutedHex,
        nameof(TermTextHex) => TermTextHex,
        nameof(TermMutedHex) => TermMutedHex,
        nameof(AccentHex) => AccentHex,
        nameof(AccentFgHex) => AccentFgHex,
        nameof(TintTextHex) => TintTextHex,
        nameof(TintBgHex) => TintBgHex,
        nameof(HoverHex) => HoverHex,
        nameof(SelectedHex) => SelectedHex,
        nameof(OkHex) => OkHex,
        nameof(ErrHex) => ErrHex,
        nameof(WarnHex) => WarnHex,
        nameof(TxHex) => TxHex,
        nameof(RxHex) => RxHex,
        nameof(CmdHex) => CmdHex,
        nameof(TailHex) => TailHex,
        nameof(AutoHex) => AutoHex,
        nameof(FilterMatchBgHex) => FilterMatchBgHex,
        nameof(FilterMatchRowBgHex) => FilterMatchRowBgHex,
        nameof(FindMatchBgHex) => FindMatchBgHex,
        nameof(FindCurrentBgHex) => FindCurrentBgHex,
        nameof(FindCurrentBorderHex) => FindCurrentBorderHex,
        nameof(OkBgHex) => OkBgHex,
        nameof(DangerBgHex) => DangerBgHex,
        nameof(WarnBgHex) => WarnBgHex,
        nameof(TermCursorHex) => TermCursorHex,
        nameof(TermTabStripBgHex) => TermTabStripBgHex,
        nameof(WaveRxHex) => WaveRxHex,
        nameof(WaveTxHex) => WaveTxHex,
        _ => DefaultAccent,
    };

    /// <summary>写入指定属性名对应的色值。</summary>
    public void SetTokenHex(string propName, string hex)
    {
        if (!TryParseColor(hex, out _)) return;
        switch (propName)
        {
            case nameof(MainBgHex): MainBgHex = hex; break;
            case nameof(TerminalBgHex): TerminalBgHex = hex; break;
            case nameof(ChartBgHex): ChartBgHex = hex; break;
            case nameof(TemplateBgHex): TemplateBgHex = hex; break;
            case nameof(ToolsBgHex): ToolsBgHex = hex; break;
            case nameof(TermContentBgHex): TermContentBgHex = hex; break;
            case nameof(PanelHex): PanelHex = hex; break;
            case nameof(InputBgHex): InputBgHex = hex; break;
            case nameof(SelBgHex): SelBgHex = hex; break;
            case nameof(SubCardHex): SubCardHex = hex; break;
            case nameof(ButtonBgHex): ButtonBgHex = hex; break;
            case nameof(BorderHex): BorderHex = hex; break;
            case nameof(ControlBorderHex): ControlBorderHex = hex; break;
            case nameof(SeparatorHex): SeparatorHex = hex; break;
            case nameof(FillHex): FillHex = hex; break;
            case nameof(Fill2Hex): Fill2Hex = hex; break;
            case nameof(SegBgHex): SegBgHex = hex; break;
            case nameof(SegActiveHex): SegActiveHex = hex; break;
            case nameof(SwOffHex): SwOffHex = hex; break;
            case nameof(SwOnHex): SwOnHex = hex; break;
            case nameof(BarBgHex): BarBgHex = hex; break;
            case nameof(PopBgHex): PopBgHex = hex; break;
            case nameof(TextHex): TextHex = hex; break;
            case nameof(MutedHex): MutedHex = hex; break;
            case nameof(TermTextHex): TermTextHex = hex; break;
            case nameof(TermMutedHex): TermMutedHex = hex; break;
            case nameof(AccentHex):
                ApplyAccent(hex);
                return;
            case nameof(AccentFgHex): AccentFgHex = hex; break;
            case nameof(TintTextHex): TintTextHex = hex; break;
            case nameof(TintBgHex): TintBgHex = hex; break;
            case nameof(HoverHex): HoverHex = hex; break;
            case nameof(SelectedHex): SelectedHex = hex; break;
            case nameof(OkHex): OkHex = hex; break;
            case nameof(ErrHex): ErrHex = hex; break;
            case nameof(WarnHex): WarnHex = hex; break;
            case nameof(TxHex): TxHex = hex; break;
            case nameof(RxHex): RxHex = hex; break;
            case nameof(CmdHex): CmdHex = hex; break;
            case nameof(TailHex): TailHex = hex; break;
            case nameof(AutoHex): AutoHex = hex; break;
            case nameof(FilterMatchBgHex): FilterMatchBgHex = hex; break;
            case nameof(FilterMatchRowBgHex): FilterMatchRowBgHex = hex; break;
            case nameof(FindMatchBgHex): FindMatchBgHex = hex; break;
            case nameof(FindCurrentBgHex): FindCurrentBgHex = hex; break;
            case nameof(FindCurrentBorderHex): FindCurrentBorderHex = hex; break;
            case nameof(OkBgHex): OkBgHex = hex; break;
            case nameof(DangerBgHex): DangerBgHex = hex; break;
            case nameof(WarnBgHex): WarnBgHex = hex; break;
            case nameof(TermCursorHex): TermCursorHex = hex; break;
            case nameof(TermTabStripBgHex): TermTabStripBgHex = hex; break;
            case nameof(WaveRxHex): WaveRxHex = hex; break;
            case nameof(WaveTxHex): WaveTxHex = hex; break;
        }
    }

    public static string? GetPresetTokenHex(AppearancePreset p, string propName) => propName switch
    {
        nameof(MainBgHex) => p.MainBg,
        nameof(TerminalBgHex) => p.TerminalBg,
        nameof(ChartBgHex) => p.ChartBg,
        nameof(TemplateBgHex) => p.TemplateBg,
        nameof(ToolsBgHex) => p.ToolsBg,
        nameof(TermContentBgHex) => p.TermContentBg,
        nameof(PanelHex) => p.Panel,
        nameof(InputBgHex) => p.InputBg,
        nameof(SelBgHex) => p.SelBg,
        nameof(SubCardHex) => p.SubCard,
        nameof(ButtonBgHex) => p.ButtonBg,
        nameof(BorderHex) => p.Border,
        nameof(ControlBorderHex) => p.ControlBorder,
        nameof(SeparatorHex) => p.Separator,
        nameof(FillHex) => p.Fill,
        nameof(Fill2Hex) => p.Fill2,
        nameof(SegBgHex) => p.SegBg,
        nameof(SegActiveHex) => p.SegActive,
        nameof(SwOffHex) => p.SwOff,
        nameof(SwOnHex) => p.SwOn,
        nameof(BarBgHex) => p.BarBg,
        nameof(PopBgHex) => p.PopBg,
        nameof(TextHex) => p.Text,
        nameof(MutedHex) => p.Muted,
        nameof(TermTextHex) => p.TermText,
        nameof(TermMutedHex) => p.TermMuted,
        nameof(AccentHex) => p.Accent,
        nameof(AccentFgHex) => p.AccentFg,
        nameof(TintTextHex) => p.TintText,
        nameof(TintBgHex) => p.TintBg,
        nameof(HoverHex) => p.Hover,
        nameof(SelectedHex) => p.Selected,
        nameof(OkHex) => p.Ok,
        nameof(ErrHex) => p.Err,
        nameof(WarnHex) => p.Warn,
        nameof(TxHex) => p.Tx,
        nameof(RxHex) => p.Rx,
        nameof(CmdHex) => p.Cmd,
        nameof(TailHex) => p.Tail,
        nameof(AutoHex) => p.Auto,
        nameof(FilterMatchBgHex) => ComputePresetDerivedTokens(p).FilterMatchBg,
        nameof(FilterMatchRowBgHex) => ComputePresetDerivedTokens(p).FilterMatchRowBg,
        nameof(FindMatchBgHex) => ComputePresetDerivedTokens(p).FindMatchBg,
        nameof(FindCurrentBgHex) => ComputePresetDerivedTokens(p).FindCurrentBg,
        nameof(FindCurrentBorderHex) => ComputePresetDerivedTokens(p).FindCurrentBorder,
        nameof(OkBgHex) => ComputePresetDerivedTokens(p).OkBg,
        nameof(DangerBgHex) => ComputePresetDerivedTokens(p).DangerBg,
        nameof(WarnBgHex) => ComputePresetDerivedTokens(p).WarnBg,
        nameof(TermCursorHex) => ComputePresetDerivedTokens(p).TermCursor,
        nameof(TermTabStripBgHex) => ComputePresetDerivedTokens(p).TermTabStripBg,
        nameof(WaveRxHex) => ComputePresetDerivedTokens(p).WaveRx,
        nameof(WaveTxHex) => ComputePresetDerivedTokens(p).WaveTx,
        _ => null,
    };

    /// <summary>当前色值与某预设全 52 项令牌全等则返回该预设，否则返回 null（自定义）。</summary>
    public AppearancePreset? MatchPreset()
    {
        foreach (var p in Presets)
        {
            var d = ComputePresetDerivedTokens(p);
            if (Eq(MainBgHex, p.MainBg) && Eq(TerminalBgHex, p.TerminalBg) && Eq(ChartBgHex, p.ChartBg) &&
                Eq(TemplateBgHex, p.TemplateBg) && Eq(ToolsBgHex, p.ToolsBg) && Eq(TermContentBgHex, p.TermContentBg) &&
                Eq(PanelHex, p.Panel) && Eq(InputBgHex, p.InputBg) && Eq(SelBgHex, p.SelBg) &&
                Eq(SubCardHex, p.SubCard) && Eq(ButtonBgHex, p.ButtonBg) && Eq(BorderHex, p.Border) &&
                Eq(ControlBorderHex, p.ControlBorder) && Eq(SeparatorHex, p.Separator) &&
                Eq(FillHex, p.Fill) && Eq(Fill2Hex, p.Fill2) && Eq(SegBgHex, p.SegBg) && Eq(SegActiveHex, p.SegActive) &&
                Eq(SwOnHex, p.SwOn) && Eq(SwOffHex, p.SwOff) && Eq(BarBgHex, p.BarBg) && Eq(PopBgHex, p.PopBg) &&
                Eq(TextHex, p.Text) && Eq(MutedHex, p.Muted) &&
                Eq(TermTextHex, p.TermText) && Eq(TermMutedHex, p.TermMuted) &&
                Eq(AccentHex, p.Accent) && Eq(AccentFgHex, p.AccentFg) &&
                Eq(TintTextHex, p.TintText) && Eq(TintBgHex, p.TintBg) &&
                Eq(HoverHex, p.Hover) && Eq(SelectedHex, p.Selected) &&
                Eq(TxHex, p.Tx) && Eq(RxHex, p.Rx) && Eq(OkHex, p.Ok) && Eq(ErrHex, p.Err) && Eq(WarnHex, p.Warn) &&
                Eq(CmdHex, p.Cmd) && Eq(TailHex, p.Tail) && Eq(AutoHex, p.Auto) &&
                Eq(FilterMatchBgHex, d.FilterMatchBg) && Eq(FilterMatchRowBgHex, d.FilterMatchRowBg) &&
                Eq(FindMatchBgHex, d.FindMatchBg) && Eq(FindCurrentBgHex, d.FindCurrentBg) &&
                Eq(FindCurrentBorderHex, d.FindCurrentBorder) &&
                Eq(OkBgHex, d.OkBg) && Eq(DangerBgHex, d.DangerBg) && Eq(WarnBgHex, d.WarnBg) &&
                Eq(TermCursorHex, d.TermCursor) && Eq(TermTabStripBgHex, d.TermTabStripBg) &&
                Eq(WaveRxHex, d.WaveRx) && Eq(WaveTxHex, d.WaveTx))
                return p;
        }
        return null;

        static bool Eq(string a, string b) => string.Equals(a, b, StringComparison.OrdinalIgnoreCase);
    }

    /// <summary>将全部 52 项调色令牌及辅助派生画刷、字体资源整实例写入 Application.Resources，实时级联全部 DynamicResource。</summary>
    public void ApplyAllToApplication(Application app)
    {
        var res = app.Resources;
        SetBrush(res, "BgBrush", MainBgHex);
        SetBrush(res, "PanelBrush", PanelHex);
        SetBrush(res, "InputBgBrush", InputBgHex);
        SetBrush(res, "SelBgBrush", SelBgHex);
        SetBrush(res, "SubCardBrush", SubCardHex);
        SetBrush(res, "ButtonBgBrush", ButtonBgHex);
        SetBrush(res, "BorderBrush", BorderHex);
        SetBrush(res, "ControlBorderBrush", ControlBorderHex);
        SetBrush(res, "SeparatorBrush", SeparatorHex);
        SetBrush(res, "TextBrush", TextHex);
        SetBrush(res, "MutedBrush", MutedHex);
        SetBrush(res, "TermBgBrush", TermContentBgHex);
        SetBrush(res, "TermTextBrush", TermTextHex);
        SetBrush(res, "TermMutedBrush", TermMutedHex);
        SetBrush(res, "TermCursorBrush", TermCursorHex);
        SetBrush(res, "TermTabStripBgBrush", TermTabStripBgHex);
        SetBrush(res, "AccentBrush", AccentHex);
        SetBrush(res, "AccentFgBrush", AccentFgHex);
        SetBrush(res, "TintBgBrush", TintBgHex);
        SetBrush(res, "TintTextBrush", TintTextHex);
        SetBrush(res, "HoverBrush", HoverHex);
        SetBrush(res, "SelectedBrush", SelectedHex);
        SetBrush(res, "FillBrush", FillHex);
        SetBrush(res, "Fill2Brush", Fill2Hex);
        SetBrush(res, "SegBgBrush", SegBgHex);
        SetBrush(res, "SegActiveBrush", SegActiveHex);
        SetBrush(res, "SwOffBrush", SwOffHex);
        SetBrush(res, "SwOnBrush", SwOnHex);
        SetBrush(res, "BarBgBrush", BarBgHex);
        SetBrush(res, "PopBgBrush", PopBgHex);
        SetBrush(res, "OkBrush", OkHex);
        SetBrush(res, "DangerBrush", ErrHex);
        SetBrush(res, "WarnBrush", WarnHex);
        SetBrush(res, "TxBrush", TxHex);
        SetBrush(res, "RxBrush", RxHex);
        SetBrush(res, "CmdBrush", CmdHex);
        SetBrush(res, "TailBrush", TailHex);
        SetBrush(res, "AutoBrush", AutoHex);
        SetBrush(res, "FilterMatchBgBrush", FilterMatchBgHex);
        SetBrush(res, "FilterMatchRowBgBrush", FilterMatchRowBgHex);
        SetBrush(res, "FindMatchBgBrush", FindMatchBgHex);
        SetBrush(res, "FindCurrentBgBrush", FindCurrentBgHex);
        SetBrush(res, "FindCurrentBorderBrush", FindCurrentBorderHex);
        SetBrush(res, "OkBgBrush", OkBgHex);
        SetBrush(res, "DangerBgBrush", DangerBgHex);
        SetBrush(res, "WarnBgBrush", WarnBgHex);
        SetBrush(res, "WaveRxBrush", WaveRxHex);
        SetBrush(res, "WaveTxBrush", WaveTxHex);

        ApplyDerivedBrushes(res);
        ApplyFontsToApplication(app);
    }

    /// <summary>按单个属性名增量更新 Application.Resources（用于单色微调时降低开销）。</summary>
    public void ApplyPropertyToApplication(Application app, string? propertyName)
    {
        if (_batchUpdating) return;
        var res = app.Resources;
        switch (propertyName)
        {
            case nameof(MainBgHex): SetBrush(res, "BgBrush", MainBgHex); ApplyDerivedBrushes(res); break;
            case nameof(PanelHex): SetBrush(res, "PanelBrush", PanelHex); ApplyDerivedBrushes(res); break;
            case nameof(InputBgHex): SetBrush(res, "InputBgBrush", InputBgHex); break;
            case nameof(SelBgHex): SetBrush(res, "SelBgBrush", SelBgHex); break;
            case nameof(SubCardHex): SetBrush(res, "SubCardBrush", SubCardHex); ApplyDerivedBrushes(res); break;
            case nameof(ButtonBgHex): SetBrush(res, "ButtonBgBrush", ButtonBgHex); break;
            case nameof(BorderHex):
                SetBrush(res, "BorderBrush", BorderHex);
                SetBrush(res, "ControlBorderBrush", ControlBorderHex);
                SetBrush(res, "SeparatorBrush", SeparatorHex);
                ApplyDerivedBrushes(res);
                break;
            case nameof(ControlBorderHex): SetBrush(res, "ControlBorderBrush", ControlBorderHex); ApplyDerivedBrushes(res); break;
            case nameof(SeparatorHex): SetBrush(res, "SeparatorBrush", SeparatorHex); break;
            case nameof(TextHex): SetBrush(res, "TextBrush", TextHex); ApplyDerivedBrushes(res); break;
            case nameof(MutedHex): SetBrush(res, "MutedBrush", MutedHex); break;
            case nameof(TermContentBgHex): SetBrush(res, "TermBgBrush", TermContentBgHex); ApplyDerivedBrushes(res); break;
            case nameof(TermTextHex): SetBrush(res, "TermTextBrush", TermTextHex); ApplyDerivedBrushes(res); break;
            case nameof(TermMutedHex): SetBrush(res, "TermMutedBrush", TermMutedHex); break;
            case nameof(AccentHex): SetBrush(res, "AccentBrush", AccentHex); ApplyDerivedBrushes(res); break;
            case nameof(AccentFgHex): SetBrush(res, "AccentFgBrush", AccentFgHex); break;
            case nameof(TintBgHex): SetBrush(res, "TintBgBrush", TintBgHex); break;
            case nameof(TintTextHex): SetBrush(res, "TintTextBrush", TintTextHex); break;
            case nameof(HoverHex): SetBrush(res, "HoverBrush", HoverHex); break;
            case nameof(SelectedHex): SetBrush(res, "SelectedBrush", SelectedHex); break;
            case nameof(FillHex): SetBrush(res, "FillBrush", FillHex); ApplyDerivedBrushes(res); break;
            case nameof(Fill2Hex): SetBrush(res, "Fill2Brush", Fill2Hex); break;
            case nameof(SegBgHex): SetBrush(res, "SegBgBrush", SegBgHex); break;
            case nameof(SegActiveHex): SetBrush(res, "SegActiveBrush", SegActiveHex); break;
            case nameof(SwOffHex): SetBrush(res, "SwOffBrush", SwOffHex); break;
            case nameof(SwOnHex): SetBrush(res, "SwOnBrush", SwOnHex); break;
            case nameof(BarBgHex): SetBrush(res, "BarBgBrush", BarBgHex); break;
            case nameof(PopBgHex): SetBrush(res, "PopBgBrush", PopBgHex); break;
            case nameof(OkHex): SetBrush(res, "OkBrush", OkHex); ApplyDerivedBrushes(res); break;
            case nameof(ErrHex): SetBrush(res, "DangerBrush", ErrHex); ApplyDerivedBrushes(res); break;
            case nameof(WarnHex): SetBrush(res, "WarnBrush", WarnHex); ApplyDerivedBrushes(res); break;
            case nameof(TxHex): SetBrush(res, "TxBrush", TxHex); break;
            case nameof(RxHex): SetBrush(res, "RxBrush", RxHex); break;
            case nameof(CmdHex): SetBrush(res, "CmdBrush", CmdHex); break;
            case nameof(TailHex): SetBrush(res, "TailBrush", TailHex); break;
            case nameof(AutoHex): SetBrush(res, "AutoBrush", AutoHex); break;
            case nameof(FilterMatchBgHex): SetBrush(res, "FilterMatchBgBrush", FilterMatchBgHex); break;
            case nameof(FilterMatchRowBgHex): SetBrush(res, "FilterMatchRowBgBrush", FilterMatchRowBgHex); break;
            case nameof(FindMatchBgHex): SetBrush(res, "FindMatchBgBrush", FindMatchBgHex); break;
            case nameof(FindCurrentBgHex): SetBrush(res, "FindCurrentBgBrush", FindCurrentBgHex); break;
            case nameof(FindCurrentBorderHex): SetBrush(res, "FindCurrentBorderBrush", FindCurrentBorderHex); break;
            case nameof(OkBgHex): SetBrush(res, "OkBgBrush", OkBgHex); ApplyDerivedBrushes(res); break;
            case nameof(DangerBgHex): SetBrush(res, "DangerBgBrush", DangerBgHex); break;
            case nameof(WarnBgHex): SetBrush(res, "WarnBgBrush", WarnBgHex); ApplyDerivedBrushes(res); break;
            case nameof(TermCursorHex): SetBrush(res, "TermCursorBrush", TermCursorHex); break;
            case nameof(TermTabStripBgHex): SetBrush(res, "TermTabStripBgBrush", TermTabStripBgHex); ApplyDerivedBrushes(res); break;
            case nameof(WaveRxHex): SetBrush(res, "WaveRxBrush", WaveRxHex); break;
            case nameof(WaveTxHex): SetBrush(res, "WaveTxBrush", WaveTxHex); break;
            case nameof(UiFontFamily):
            case nameof(UiFontSize):
                ApplyFontsToApplication(app);
                break;
            case nameof(ActivePresetName):
                ApplyDerivedBrushes(res);
                break;
        }
    }

    public void ApplyFontsToApplication(Application app)
    {
        var res = app.Resources;
        var name = UiFontFamily.Trim();
        if (name.Length > 0 && IsKnownFont(name))
        {
            var font = new FontFamily(name);
            res["UiFontFamily"] = font;
            res["MonoFont"] = font;
        }
        else
        {
            res["UiFontFamily"] = SystemFonts.MessageFontFamily;
            res["MonoFont"] = DefaultMonoFont;
        }

        if (double.TryParse(UiFontSize.Trim(), out var size) && size is >= 6 and <= 72)
            res["UiFontSize"] = size;
        else
            res["UiFontSize"] = DefaultUiFontSizeValue;
    }

    /// <summary>解析当前生效的字号（空串时返回 13.0）。</summary>
    public double EffectiveFontSize
        => double.TryParse(UiFontSize.Trim(), out var s) && s is >= 6 and <= 72 ? s : DefaultUiFontSizeValue;

    /// <summary>将含透明通道的色值与面板底色合成不透明 #RRGGBB（用于 HSV 取色器初始化）。</summary>
    public Color ResolveOpaqueColor(string hex)
    {
        var c = ParseColorOrDefault(hex, Colors.DodgerBlue);
        if (c.A == 255) return c;
        var bg = ParseColorOrDefault(PanelHex, Colors.White);
        double a = c.A / 255.0;
        return Color.FromRgb(
            (byte)Math.Clamp(Math.Round(c.R * a + bg.R * (1 - a)), 0, 255),
            (byte)Math.Clamp(Math.Round(c.G * a + bg.G * (1 - a)), 0, 255),
            (byte)Math.Clamp(Math.Round(c.B * a + bg.B * (1 - a)), 0, 255));
    }

    private void ApplyDerivedBrushes(ResourceDictionary res)
    {
        var acc = ParseColorOrDefault(AccentHex, Color.FromRgb(0, 122, 255));
        var ok = ParseColorOrDefault(OkHex, Color.FromRgb(40, 167, 69));
        var warn = ParseColorOrDefault(WarnHex, Color.FromRgb(224, 130, 0));
        var panelBg = ParseColorOrDefault(PanelHex, Colors.White);
        var dark = IsDarkTheme;

        // OkTextBrush / WarnTextBrush 基于用户当前实际的 OkBgHex / WarnBgHex 实时校准文字对比度（绝不覆盖用户自定义的浅底与高亮色）
        var okBgColor = ParseColorOrDefault(OkBgHex, Color.FromArgb(dark ? (byte)0x34 : (byte)0x20, ok.R, ok.G, ok.B));
        var okCompositedBg = BlendOver(okBgColor, panelBg);
        var okReadableFg = EnsureContrastColor(ok, okCompositedBg, minRatio: 4.8);

        var warnBgColor = ParseColorOrDefault(WarnBgHex, Color.FromArgb(dark ? (byte)0x32 : (byte)0x22, warn.R, warn.G, warn.B));
        var warnCompositedBg = BlendOver(warnBgColor, panelBg);
        var warnReadableFg = EnsureContrastColor(warn, warnCompositedBg, minRatio: 4.8);

        res["AccentGlowBrush"] = CreateFrozenBrush(Color.FromArgb(dark ? (byte)0x42 : (byte)0x2E, acc.R, acc.G, acc.B));
        res["LiveBorderBrush"] = CreateFrozenBrush(Color.FromArgb(dark ? (byte)0xB0 : (byte)0x9E, ok.R, ok.G, ok.B));
        res["LiveGlowBrush"] = CreateFrozenBrush(Color.FromArgb(dark ? (byte)0x30 : (byte)0x22, ok.R, ok.G, ok.B));
        res["OkTextBrush"] = CreateFrozenBrush(okReadableFg);
        res["WarnTextBrush"] = CreateFrozenBrush(warnReadableFg);
        res["AgyBgBrush"] = CreateFrozenBrush(dark
            ? Color.FromArgb(0x10, 255, 255, 255)
            : Color.FromArgb(0x0D, 118, 118, 128));
        res["AgyHoverBrush"] = CreateFrozenBrush(dark
            ? Color.FromArgb(0x24, 255, 255, 255)
            : Color.FromArgb(0x21, 118, 118, 128));

        // 终端标签栏交互辅助色（随用户实际 TermTabStripBgHex 与 TermTextHex 联动，不覆盖 TermTabStripBgBrush 本体）
        var termBg = ParseColorOrDefault(TermContentBgHex, Color.FromRgb(0x16, 0x16, 0x1A));
        var termFg = ParseColorOrDefault(TermTextHex, Color.FromRgb(0xD6, 0xD9, 0xE0));
        var stripBg = ParseColorOrDefault(TermTabStripBgHex, ComputeDefaultTermTabStripBg(termBg));
        var stripDark = (0.299 * stripBg.R + 0.587 * stripBg.G + 0.114 * stripBg.B) < 128;

        var tabMuted = Color.FromRgb(
            (byte)Math.Clamp(Math.Round(termFg.R * 0.72 + stripBg.R * 0.28), 0, 255),
            (byte)Math.Clamp(Math.Round(termFg.G * 0.72 + stripBg.G * 0.28), 0, 255),
            (byte)Math.Clamp(Math.Round(termFg.B * 0.72 + stripBg.B * 0.28), 0, 255));

        res["TermTabHoverBrush"] = CreateFrozenBrush(stripDark
            ? Color.FromArgb(0x18, 255, 255, 255)
            : Color.FromArgb(0x14, 0, 0, 0));
        res["TermTabPressBrush"] = CreateFrozenBrush(stripDark
            ? Color.FromArgb(0x28, 255, 255, 255)
            : Color.FromArgb(0x22, 0, 0, 0));
        res["TermTabMutedBrush"] = CreateFrozenBrush(tabMuted);
        res["TermTabDividerBrush"] = CreateFrozenBrush(Color.FromArgb(0x28, termFg.R, termFg.G, termFg.B));
        res["TermTabCloseHoverBrush"] = CreateFrozenBrush(stripDark
            ? Color.FromArgb(0x24, 255, 255, 255)
            : Color.FromArgb(0x1C, 0, 0, 0));
    }

    private readonly record struct PresetDerivedTokens(
        string FilterMatchBg,
        string FilterMatchRowBg,
        string FindMatchBg,
        string FindCurrentBg,
        string FindCurrentBorder,
        string OkBg,
        string DangerBg,
        string WarnBg,
        string TermCursor,
        string TermTabStripBg,
        string WaveRx,
        string WaveTx);

    private static Color ComputeDefaultTermTabStripBg(Color termBg)
    {
        var termDark = (0.299 * termBg.R + 0.587 * termBg.G + 0.114 * termBg.B) < 128;
        var stripBg = termDark ? Lighten(termBg, 0.125) : Darken(termBg, 0.085);
        if (termDark && stripBg.R < 34 && stripBg.G < 34 && stripBg.B < 34)
            stripBg = Color.FromRgb(0x24, 0x24, 0x24);
        return stripBg;
    }

    private static PresetDerivedTokens ComputeDerivedDefaultsCore(
        string? presetName,
        string mainBgHex,
        string panelHex,
        string fillHex,
        string textHex,
        string accentHex,
        string warnHex,
        string okHex,
        string errHex,
        string txHex,
        string termContentBgHex,
        string termTextHex)
    {
        var mainBg = ParseColorOrDefault(mainBgHex, Colors.White);
        var dark = (0.299 * mainBg.R + 0.587 * mainBg.G + 0.114 * mainBg.B) < 128;
        var panel = ParseColorOrDefault(panelHex, Colors.White);
        var fill = ParseColorOrDefault(fillHex, dark ? Color.FromArgb(0x3D, 0x78, 0x78, 0x80) : Color.FromArgb(0x1C, 0x76, 0x76, 0x80));
        var text = ParseColorOrDefault(textHex, dark ? Colors.White : Color.FromRgb(0x1C, 0x1C, 0x1E));
        var acc = ParseColorOrDefault(accentHex, Color.FromRgb(0, 122, 255));
        var warn = ParseColorOrDefault(warnHex, Color.FromRgb(224, 130, 0));
        var ok = ParseColorOrDefault(okHex, Color.FromRgb(40, 167, 69));
        var err = ParseColorOrDefault(errHex, Color.FromRgb(255, 59, 48));
        var termBg = ParseColorOrDefault(termContentBgHex, Color.FromRgb(0x16, 0x16, 0x1A));

        var hl = ComputeHighlightPalette(panel, fill, text, acc, warn, dark, IsHighContrastTheme(presetName, panel, text));
        var okBg = Color.FromArgb(dark ? (byte)0x34 : (byte)0x20, ok.R, ok.G, ok.B);
        var dangerBg = Color.FromArgb(dark ? (byte)0x34 : (byte)0x1E, err.R, err.G, err.B);
        var warnBg = Color.FromArgb(dark ? (byte)0x32 : (byte)0x22, warn.R, warn.G, warn.B);
        var stripBg = ComputeDefaultTermTabStripBg(termBg);

        return new PresetDerivedTokens(
            FilterMatchBg: FormatColor(hl.FilterMatchBg),
            FilterMatchRowBg: FormatColor(hl.FilterMatchRowBg),
            FindMatchBg: FormatColor(hl.FindMatchBg),
            FindCurrentBg: FormatColor(hl.FindCurrentBg),
            FindCurrentBorder: FormatColor(hl.FindCurrentBorder),
            OkBg: FormatColor(okBg),
            DangerBg: FormatColor(dangerBg),
            WarnBg: FormatColor(warnBg),
            TermCursor: termTextHex,
            TermTabStripBg: FormatRgb(stripBg),
            WaveRx: txHex,
            WaveTx: warnHex);
    }

    private static PresetDerivedTokens ComputePresetDerivedTokens(AppearancePreset p)
        => ComputeDerivedDefaultsCore(
            p.Name, p.MainBg, p.Panel, p.Fill, p.Text, p.Accent,
            p.Warn, p.Ok, p.Err, p.Tx, p.TermContentBg, p.TermText);

    private PresetDerivedTokens ComputeCurrentDerivedDefaults()
        => ComputeDerivedDefaultsCore(
            ActivePresetName, MainBgHex, PanelHex, FillHex, TextHex, AccentHex,
            WarnHex, OkHex, ErrHex, TxHex, TermContentBgHex, TermTextHex);

    private static void SetBrush(ResourceDictionary res, string key, string hex)
    {
        if (TryParseColor(hex, out var c))
            res[key] = CreateFrozenBrush(c);
    }

    private static SolidColorBrush CreateFrozenBrush(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }

    public static Color BlendOver(Color fg, Color opaqueBg)
    {
        if (fg.A >= 255) return Color.FromRgb(fg.R, fg.G, fg.B);
        double a = fg.A / 255.0;
        return Color.FromRgb(
            (byte)Math.Clamp(Math.Round(fg.R * a + opaqueBg.R * (1.0 - a)), 0, 255),
            (byte)Math.Clamp(Math.Round(fg.G * a + opaqueBg.G * (1.0 - a)), 0, 255),
            (byte)Math.Clamp(Math.Round(fg.B * a + opaqueBg.B * (1.0 - a)), 0, 255));
    }

    public static double RelativeLuminance(Color c)
    {
        static double Linear(byte ch)
        {
            double s = ch / 255.0;
            return s <= 0.03928 ? s / 12.92 : Math.Pow((s + 0.055) / 1.055, 2.4);
        }
        return 0.2126 * Linear(c.R) + 0.7152 * Linear(c.G) + 0.0722 * Linear(c.B);
    }

    public static double ContrastRatio(Color a, Color b)
    {
        double l1 = RelativeLuminance(a);
        double l2 = RelativeLuminance(b);
        return l1 > l2 ? (l1 + 0.05) / (l2 + 0.05) : (l2 + 0.05) / (l1 + 0.05);
    }

    /// <summary>计算接收区冷暖双层高亮的 5 项 WCAG 校准色值：
    /// 字下冷色筛选底色（<c>FilterMatchBg</c>/<c>FilterMatchRowBg</c>）与字上暖色查找叠层（<c>FindMatchBg</c>/<c>FindCurrentBg</c>/<c>FindCurrentBorder</c>）
    /// 均经 <see cref="BlendOver"/> 与 <see cref="ContrastRatio"/> 动态钳制透明度，确保全 6 套预设及双层重叠下文字对比度 >= 4.5:1（高对比 >= 7.0:1）。</summary>
    public static HighlightPalette ComputeHighlightPalette(
        Color panel,
        Color fill,
        Color text,
        Color accent,
        Color warn,
        bool isDark,
        bool isHighContrast)
    {
        var opaquePanel = Color.FromRgb(panel.R, panel.G, panel.B);
        var opaqueFill = BlendOver(fill, opaquePanel);
        var opaqueText = BlendOver(text, opaquePanel);
        var opaqueAccent = Color.FromRgb(accent.R, accent.G, accent.B);
        var opaqueWarn = Color.FromRgb(warn.R, warn.G, warn.B);

        // 保留 0.1 余量避免四舍五入边界跌破 4.5 / 7.0
        double minTextRatio = isHighContrast ? 7.0 : 4.6;

        // 1. 字下冷色筛选层（Run.Background + 高亮全部行底）
        var filterRgb = isDark ? Darken(opaqueAccent, 0.18) : opaqueAccent;
        byte filterDesiredA = isHighContrast ? (byte)0x50 : (isDark ? (byte)0x4A : (byte)0x2E);
        byte rowDesiredA = isHighContrast ? (byte)0x24 : (isDark ? (byte)0x1E : (byte)0x10);
        var filterMatchBg = ClampUnderTextAlpha(filterRgb, filterDesiredA, minAlpha: 0x0A, opaqueText, opaquePanel, minTextRatio);
        var filterMatchRowBg = ClampUnderTextAlpha(filterRgb, rowDesiredA, minAlpha: 0x06, opaqueText, opaquePanel, minTextRatio);

        var filterOverPanel = BlendOver(filterMatchBg, opaquePanel);
        var filterOverRow = BlendOver(filterMatchBg, BlendOver(filterMatchRowBg, opaquePanel));

        // 2. 字上暖色查找叠层（Adorner 覆盖绘制：先算当前焦点色，再确保非焦点色层次分明地更轻）
        var warmGold = Color.FromRgb(255, 206, 36);
        var warmOrange = Color.FromRgb(255, 146, 0);
        var findOtherRgb = isHighContrast
            ? Color.FromRgb(255, 214, 0)
            : (isDark ? MixRgb(opaqueWarn, warmGold, 0.40) : MixRgb(opaqueWarn, warmGold, 0.65));
        var findCurrentRgb = isHighContrast
            ? Color.FromRgb(255, 162, 0)
            : (isDark ? MixRgb(opaqueWarn, warmOrange, 0.35) : MixRgb(opaqueWarn, warmOrange, 0.45));

        byte findCurrentDesiredA = isHighContrast ? (byte)0x44 : (isDark ? (byte)0x4A : (byte)0x5A);
        byte findOtherDesiredA = isHighContrast ? (byte)0x30 : (isDark ? (byte)0x34 : (byte)0x42);

        var findCurrentBg = ClampOverTextAlpha(
            findCurrentRgb, findCurrentDesiredA, minAlpha: 0x0C,
            opaqueText, opaquePanel, opaqueFill, filterOverPanel, filterOverRow, minTextRatio);

        byte otherMaxA = (byte)Math.Min(findOtherDesiredA, Math.Max(0x0C, findCurrentBg.A - 14));
        var findMatchBg = ClampOverTextAlpha(
            findOtherRgb, otherMaxA, minAlpha: 0x0A,
            opaqueText, opaquePanel, opaqueFill, filterOverPanel, filterOverRow, minTextRatio);

        // 3. 当前命中 1.6px 高对比不透明描边
        var borderBase = isHighContrast
            ? Color.FromRgb(255, 215, 0)
            : (isDark ? MixRgb(opaqueWarn, Color.FromRgb(255, 179, 25), 0.40) : MixRgb(opaqueWarn, Color.FromRgb(214, 98, 0), 0.50));
        double borderMinRatio = isHighContrast ? 9.0 : (isDark ? 6.5 : 3.8);
        var findCurrentBorder = EnsureContrastColor(borderBase, opaquePanel, borderMinRatio);

        return new HighlightPalette(
            filterMatchBg,
            filterMatchRowBg,
            findMatchBg,
            findCurrentBg,
            findCurrentBorder);
    }

    private static bool IsHighContrastTheme(string? activePresetName, Color panelBg, Color textColor)
    {
        if (string.Equals(activePresetName, "高对比", StringComparison.OrdinalIgnoreCase))
            return true;
        var opaquePanel = Color.FromRgb(panelBg.R, panelBg.G, panelBg.B);
        return ContrastRatio(BlendOver(textColor, opaquePanel), opaquePanel) >= 19.0
            && RelativeLuminance(opaquePanel) < 0.01;
    }

    private static Color MixRgb(Color a, Color b, double factor)
        => Color.FromRgb(
            (byte)Math.Clamp(Math.Round(a.R + (b.R - a.R) * factor), 0, 255),
            (byte)Math.Clamp(Math.Round(a.G + (b.G - a.G) * factor), 0, 255),
            (byte)Math.Clamp(Math.Round(a.B + (b.B - a.B) * factor), 0, 255));

    private static Color ClampUnderTextAlpha(
        Color rgb,
        byte desiredAlpha,
        byte minAlpha,
        Color opaqueText,
        Color opaqueBg,
        double minRatio)
    {
        var baseRatio = ContrastRatio(opaqueText, opaqueBg);
        var target = baseRatio < minRatio ? Math.Max(1.0, baseRatio * 0.92) : minRatio;
        for (int a = desiredAlpha; a >= minAlpha; a--)
        {
            var candidate = Color.FromArgb((byte)a, rgb.R, rgb.G, rgb.B);
            if (ContrastRatio(opaqueText, BlendOver(candidate, opaqueBg)) >= target)
                return candidate;
        }
        return Color.FromArgb(minAlpha, rgb.R, rgb.G, rgb.B);
    }

    private static Color ClampOverTextAlpha(
        Color rgb,
        byte desiredAlpha,
        byte minAlpha,
        Color opaqueText,
        Color bgPanel,
        Color bgFill,
        Color bgFilter,
        Color bgRowFilter,
        double minRatio)
    {
        var targetPanel = EffectiveTarget(opaqueText, bgPanel, minRatio);
        var targetFill = EffectiveTarget(opaqueText, bgFill, minRatio);
        var targetFilter = EffectiveTarget(opaqueText, bgFilter, minRatio);
        var targetRowFilter = EffectiveTarget(opaqueText, bgRowFilter, minRatio);

        for (int a = desiredAlpha; a >= minAlpha; a--)
        {
            var candidate = Color.FromArgb((byte)a, rgb.R, rgb.G, rgb.B);
            var blendedText = BlendOver(candidate, opaqueText);
            if (ContrastRatio(blendedText, BlendOver(candidate, bgPanel)) >= targetPanel
                && ContrastRatio(blendedText, BlendOver(candidate, bgFill)) >= targetFill
                && ContrastRatio(blendedText, BlendOver(candidate, bgFilter)) >= targetFilter
                && ContrastRatio(blendedText, BlendOver(candidate, bgRowFilter)) >= targetRowFilter)
            {
                return candidate;
            }
        }
        return Color.FromArgb(minAlpha, rgb.R, rgb.G, rgb.B);

        static double EffectiveTarget(Color fg, Color bg, double req)
        {
            var baseCr = ContrastRatio(fg, bg);
            return baseCr < req ? Math.Max(1.0, baseCr * 0.90) : req;
        }
    }

    /// <summary>针对实底胶囊徽章（如终端标签 MAIN/SSH/TELNET/PS/RTT）按背景亮度动态挑选 #111827 深色或 #FFFFFF 白色前景，
    /// 并在中等亮度区间沿原色相微调背景明暗，确保在「高对比」等全部预设与任意自定义配色下对比度恒 >= <paramref name="minRatio"/>。</summary>
    public static (Color Background, Color Foreground) PickHighContrastBadgeColors(Color rawBg, double minRatio = 7.2)
    {
        var darkFg = Color.FromRgb(0x11, 0x18, 0x27);
        var whiteFg = Colors.White;
        var solidBg = Color.FromRgb(rawBg.R, rawBg.G, rawBg.B);
        var fg = RelativeLuminance(solidBg) > 0.25 ? darkFg : whiteFg;
        if (ContrastRatio(fg, solidBg) >= minRatio)
            return (solidBg, fg);

        var adjustedBg = EnsureContrastColor(solidBg, fg, minRatio);
        return (adjustedBg, fg);
    }

    public static Color PickHighContrastBadgeForeground(Color bg)
        => PickHighContrastBadgeColors(bg).Foreground;

    /// <summary>保留原色相前提下按背景明暗加深或提亮前景色，确保 WCAG 对比度不低于 <paramref name="minRatio"/>。</summary>
    public static Color EnsureContrastColor(Color fg, Color opaqueBg, double minRatio = 4.6)
    {
        var solidFg = Color.FromRgb(fg.R, fg.G, fg.B);
        if (ContrastRatio(solidFg, opaqueBg) >= minRatio)
            return solidFg;

        bool lightBg = RelativeLuminance(opaqueBg) > 0.42;
        var anchor = lightBg ? Colors.Black : Colors.White;
        double lo = 0.0, hi = 1.0;
        Color best = anchor;
        for (int i = 0; i < 14; i++)
        {
            double mid = (lo + hi) * 0.5;
            var candidate = Color.FromRgb(
                (byte)Math.Clamp(Math.Round(solidFg.R + (anchor.R - solidFg.R) * mid), 0, 255),
                (byte)Math.Clamp(Math.Round(solidFg.G + (anchor.G - solidFg.G) * mid), 0, 255),
                (byte)Math.Clamp(Math.Round(solidFg.B + (anchor.B - solidFg.B) * mid), 0, 255));
            if (ContrastRatio(candidate, opaqueBg) >= minRatio)
            {
                best = candidate;
                hi = mid;
            }
            else
            {
                lo = mid;
            }
        }
        return best;
    }

    private static HashSet<string>? _knownFontSet;

    private static bool IsKnownFont(string name)
    {
        var set = _knownFontSet;
        if (set is null)
        {
            set = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var f in Fonts.SystemFontFamilies)
                set.Add(f.Source);
            _knownFontSet = set;
        }
        return set.Contains(name);
    }

    public static bool TryParseColor(string? hex, out Color color)
    {
        if (string.IsNullOrWhiteSpace(hex))
        {
            color = default;
            return false;
        }

        var span = hex.AsSpan().Trim();
        if (span.Length > 0 && span[0] == '#')
        {
            var digits = span[1..];
            if (digits.Length == 6 &&
                uint.TryParse(digits, NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var rgb))
            {
                color = Color.FromRgb(
                    (byte)((rgb >> 16) & 0xFF),
                    (byte)((rgb >> 8) & 0xFF),
                    (byte)(rgb & 0xFF));
                return true;
            }

            if (digits.Length == 8 &&
                uint.TryParse(digits, NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var argb))
            {
                color = Color.FromArgb(
                    (byte)((argb >> 24) & 0xFF),
                    (byte)((argb >> 16) & 0xFF),
                    (byte)((argb >> 8) & 0xFF),
                    (byte)(argb & 0xFF));
                return true;
            }

            if (digits.Length == 3 &&
                uint.TryParse(digits, NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var rgb3))
            {
                color = Color.FromRgb(
                    (byte)(((rgb3 >> 8) & 0xF) * 17),
                    (byte)(((rgb3 >> 4) & 0xF) * 17),
                    (byte)((rgb3 & 0xF) * 17));
                return true;
            }

            if (digits.Length == 4 &&
                uint.TryParse(digits, NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var argb4))
            {
                color = Color.FromArgb(
                    (byte)(((argb4 >> 12) & 0xF) * 17),
                    (byte)(((argb4 >> 8) & 0xF) * 17),
                    (byte)(((argb4 >> 4) & 0xF) * 17),
                    (byte)((argb4 & 0xF) * 17));
                return true;
            }

            color = default;
            return false;
        }

        try
        {
            color = (Color)ColorConverter.ConvertFromString(span.ToString());
            return true;
        }
        catch
        {
            color = default;
            return false;
        }
    }

    public static Color ParseColorOrDefault(string? hex, Color fallback)
        => TryParseColor(hex, out var c) ? c : fallback;

    public static string FormatRgb(Color c) => $"#{c.R:X2}{c.G:X2}{c.B:X2}";

    public static string FormatColor(Color c)
        => c.A == 255 ? $"#{c.R:X2}{c.G:X2}{c.B:X2}" : $"#{c.A:X2}{c.R:X2}{c.G:X2}{c.B:X2}";

    public static Color Darken(Color c, double factor)
        => Color.FromRgb(
            (byte)Math.Clamp(Math.Round(c.R * (1 - factor)), 0, 255),
            (byte)Math.Clamp(Math.Round(c.G * (1 - factor)), 0, 255),
            (byte)Math.Clamp(Math.Round(c.B * (1 - factor)), 0, 255));

    public static Color Lighten(Color c, double factor)
        => Color.FromRgb(
            (byte)Math.Clamp(Math.Round(c.R + (255 - c.R) * factor), 0, 255),
            (byte)Math.Clamp(Math.Round(c.G + (255 - c.G) * factor), 0, 255),
            (byte)Math.Clamp(Math.Round(c.B + (255 - c.B) * factor), 0, 255));
}

/// <summary>外观预设主题：完整打包 6 套主题的全部窗口、控件、文字与数据色。</summary>
public sealed record AppearancePreset(
    string Name,
    string Badge,
    string MainBg, string TerminalBg, string ChartBg, string TemplateBg, string ToolsBg,
    string TermContentBg, string TermText, string TermMuted,
    string Panel, string InputBg, string SelBg, string SubCard,
    string ButtonBg, string Border, string ControlBorder, string Separator,
    string Fill, string Fill2, string SegBg, string SegActive,
    string SwOff, string SwOn, string BarBg, string PopBg,
    string Text, string Muted, string Accent, string AccentFg,
    string TintText, string TintBg, string Hover, string Selected,
    string Ok, string Err, string Warn, string Tx, string Rx,
    string Cmd, string Tail, string Auto);

/// <summary>精细调色分类。</summary>
public sealed record PaletteCategory(string Key, string Label, PaletteTokenItem[] Items);

/// <summary>精细调色单项。</summary>
public sealed record PaletteTokenItem(string PropertyName, string Label);

/// <summary>接收区双层高亮（字下冷色筛选 + 字上暖色查找）经 WCAG 校准后的 5 色调色板。</summary>
public readonly record struct HighlightPalette(
    Color FilterMatchBg,
    Color FilterMatchRowBg,
    Color FindMatchBg,
    Color FindCurrentBg,
    Color FindCurrentBorder);
