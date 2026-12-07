using System.Management;
using System.Text.RegularExpressions;
using RJCP.IO.Ports;

namespace SerialTool.Backends.Serial;

/// <summary>串口打开参数。</summary>
public sealed record SerialPortConfig(
    string PortName,
    int BaudRate,
    int DataBits,
    SerialParity Parity,
    SerialStopBits StopBits);

public enum SerialParity
{
    None = 0,
    Even = 1,
    Odd = 2,
    Mark = 3,
    Space = 4,
}

public enum SerialStopBits { One, OnePointFive, Two }

/// <summary>串口后端接口（参数为串口特有；Write 由基接口提供）。</summary>
public interface ISerialBackend : IBusBackend
{
    /// <summary>当前打开端口的配置（未打开时为 null）。</summary>
    SerialPortConfig? CurrentConfig { get; }

    void Open(SerialPortConfig cfg);

    /// <summary>已连接时在线修改串口通信参数（不关闭/重开端口）。</summary>
    void UpdateParameters(int baudRate, int dataBits, SerialParity parity, SerialStopBits stopBits);

    /// <summary>原子热切换端口：先开新口，成功后再接管并关闭旧口；失败保持原连接不受影响。</summary>
    void SwitchPort(SerialPortConfig cfg);

    /// <summary>RTS 输出电平。</summary>
    bool RtsEnabled { get; set; }

    /// <summary>DTR 输出电平。</summary>
    bool DtrEnabled { get; set; }

    /// <summary>输入引脚状态（CTS / DSR）。</summary>
    (bool Cts, bool Dsr) Signals { get; }
}

/// <summary>
/// UART / RS232 / RS485 后端（V1）。
/// 三种电气形态对软件透明：同一串口配置，差别仅在外部电平/接线。
/// 读取模型：独立后台线程阻塞读 + 超时轮询，事件抛出 {Timestamp, Bytes}。
/// </summary>
public sealed partial class SerialBackend : ISerialBackend
{
    [GeneratedRegex(@"\((COM\d+)\)")]
    private static partial Regex ComPortRegex();
    private sealed class PortSession
    {
        public readonly SerialPortStream Port;
        public volatile bool Running = true;
        public int Closed;
        public Thread? ReadThread;

        public PortSession(SerialPortStream port) => Port = port;
    }

    private readonly object _sync = new();
    private volatile PortSession? _session;
    private volatile SerialPortConfig? _currentConfig;

    public string Name => "Serial";
    public bool IsOpen => _session is { Port.IsOpen: true };
    public SerialPortConfig? CurrentConfig => _currentConfig;

    public event EventHandler<TimedData>? DataReceived;
    public event EventHandler<string>? ErrorOccurred;

    /// <summary>枚举系统串口（COMx），附带 WMI 友好设备名（如 "USB-SERIAL CH340"）。</summary>
    public IReadOnlyList<DeviceInfo> Scan()
    {
        using var probe = new SerialPortStream();
        var names = probe.GetPortNames();
        var friendly = LoadFriendlyNames();
        return names
            .OrderBy(ParseComOrder)
            .ThenBy(p => p, StringComparer.OrdinalIgnoreCase)
            .Select(p => friendly.TryGetValue(p, out var desc)
                ? new DeviceInfo(p, $"{p} · {desc}")
                : new DeviceInfo(p, p))
            .ToList();
    }

    private static int ParseComOrder(string portName)
    {
        if (portName.StartsWith("COM", StringComparison.OrdinalIgnoreCase) &&
            int.TryParse(portName.AsSpan(3), out var num))
            return num;
        return int.MaxValue;
    }

    /// <summary>WMI 查询 PnP 设备名，提取 COM 口 → 设备描述映射（如 "USB-SERIAL CH340 (COM3)"）。
    /// WMI 不可用时返回空映射，仅显示 COM 号。</summary>
    private static IReadOnlyDictionary<string, string> LoadFriendlyNames()
    {
        var map = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        try
        {
            using var searcher = new ManagementObjectSearcher(
                "SELECT Name FROM Win32_PnPEntity WHERE Name LIKE '%(COM%'");
            using var results = searcher.Get();
            foreach (var obj in results)
            {
                using (obj)
                {
                    var name = obj["Name"] as string;
                    if (string.IsNullOrEmpty(name)) continue;
                    var m = ComPortRegex().Match(name);
                    if (!m.Success) continue;
                    var desc = name.Replace(m.Value, "").Trim();
                    map[m.Groups[1].Value] = desc.Length > 0 ? desc : name;
                }
            }
        }
        catch
        {
            // WMI 异常（权限/服务不可用）时静默降级
        }
        return map;
    }

    public void Open(SerialPortConfig cfg)
    {
        ArgumentNullException.ThrowIfNull(cfg);
        Close();

        var port = CreateAndOpenPort(cfg);
        var session = new PortSession(port);
        var thread = CreateReadThread(session, cfg.PortName);
        session.ReadThread = thread;

        lock (_sync)
        {
            _session = session;
            _currentConfig = cfg;
        }
        thread.Start();
    }

    /// <summary>
    /// 已连接时实时下发串口参数（波特率/数据位/校验/停止位），不关闭或重开端口。
    /// 若端口未打开则静默返回。
    /// </summary>
    public void UpdateParameters(int baudRate, int dataBits, SerialParity parity, SerialStopBits stopBits)
    {
        lock (_sync)
        {
            var session = _session;
            if (session is not { Port.IsOpen: true }) return;
            var p = session.Port;

            var oldBaud = p.BaudRate;
            var oldData = p.DataBits;
            var oldParity = p.Parity;
            var oldStop = p.StopBits;
            var nextParity = MapParity(parity);
            var nextStop = MapStopBits(stopBits);

            try
            {
                if (p.BaudRate != baudRate) p.BaudRate = baudRate;
                if (p.DataBits != dataBits) p.DataBits = dataBits;
                if (p.Parity != nextParity) p.Parity = nextParity;
                if (p.StopBits != nextStop) p.StopBits = nextStop;
                _currentConfig = new SerialPortConfig(p.PortName, baudRate, dataBits, parity, stopBits);
            }
            catch
            {
                // 任一参数被驱动拒绝时尝试恢复旧参数，避免半变更状态
                try
                {
                    if (p.IsOpen)
                    {
                        if (p.BaudRate != oldBaud) p.BaudRate = oldBaud;
                        if (p.DataBits != oldData) p.DataBits = oldData;
                        if (p.Parity != oldParity) p.Parity = oldParity;
                        if (p.StopBits != oldStop) p.StopBits = oldStop;
                    }
                }
                catch { /* 恢复失败忽略，外层抛出原始异常 */ }
                throw;
            }
        }
    }

    /// <summary>
    /// 原子热切换端口：
    /// 1. 若目标与当前已打开端口同名，则直接在线更新参数不重开；
    /// 2. 否则先打开新端口，若打开失败（被占用/不存在等）直接抛异常，旧端口与读取线程完全不受影响；
    /// 3. 新端口打开成功后继承旧端口 RTS/DTR 电平、切换活跃会话并启动新读线程，随后安静关闭旧端口并回收旧读线程（不误触发 ErrorOccurred）。
    /// </summary>
    public void SwitchPort(SerialPortConfig cfg)
    {
        ArgumentNullException.ThrowIfNull(cfg);

        PortSession? oldSession = null;
        Thread? newThread = null;

        lock (_sync)
        {
            var cur = _session;
            if (cur is { Port.IsOpen: true } &&
                string.Equals(cur.Port.PortName, cfg.PortName, StringComparison.OrdinalIgnoreCase))
            {
                // 同端口直接在线热更新参数，避免二次打开同一 COM 口触发占用异常
                var p = cur.Port;
                var oldBaud = p.BaudRate;
                var oldData = p.DataBits;
                var oldParity = p.Parity;
                var oldStop = p.StopBits;
                var nextParity = MapParity(cfg.Parity);
                var nextStop = MapStopBits(cfg.StopBits);
                try
                {
                    if (p.BaudRate != cfg.BaudRate) p.BaudRate = cfg.BaudRate;
                    if (p.DataBits != cfg.DataBits) p.DataBits = cfg.DataBits;
                    if (p.Parity != nextParity) p.Parity = nextParity;
                    if (p.StopBits != nextStop) p.StopBits = nextStop;
                    _currentConfig = cfg;
                }
                catch
                {
                    try
                    {
                        if (p.IsOpen)
                        {
                            if (p.BaudRate != oldBaud) p.BaudRate = oldBaud;
                            if (p.DataBits != oldData) p.DataBits = oldData;
                            if (p.Parity != oldParity) p.Parity = oldParity;
                            if (p.StopBits != oldStop) p.StopBits = oldStop;
                        }
                    }
                    catch { /* ignore */ }
                    throw;
                }
                return;
            }

            bool inheritSignals = false;
            bool oldRts = false;
            bool oldDtr = false;
            if (cur is { Port.IsOpen: true })
            {
                try
                {
                    oldRts = cur.Port.RtsEnable;
                    oldDtr = cur.Port.DtrEnable;
                    inheritSignals = true;
                }
                catch { /* 忽略旧端口状态读取异常 */ }
            }

            // 先开新口：失败时直接抛异常，旧会话保持完整运行
            var newPort = CreateAndOpenPort(cfg);
            if (inheritSignals)
            {
                try
                {
                    newPort.RtsEnable = oldRts;
                    newPort.DtrEnable = oldDtr;
                }
                catch { /* 驱动不支持控制引脚时忽略 */ }
            }

            var newSession = new PortSession(newPort);
            newThread = CreateReadThread(newSession, cfg.PortName);
            newSession.ReadThread = newThread;

            // 先标记旧会话停止再原子交换，确保旧读线程不会误报 ErrorOccurred
            oldSession = cur;
            if (oldSession is not null)
                oldSession.Running = false;

            _session = newSession;
            _currentConfig = cfg;
        }

        // 锁外启动新读线程并收尾旧端口/旧线程，避免回调重入死锁
        newThread.Start();
        StopAndCloseSession(oldSession);
    }

    public void Write(ReadOnlySpan<byte> data)
    {
        var session = _session;
        if (session is not { Port.IsOpen: true })
            throw new InvalidOperationException("端口未打开");
        if (!data.IsEmpty)
            session.Port.Write(data);
    }

    // ---------- 控制引脚（RJCP：RtsEnable/DtrEnable 可写，CtsHolding/DsrHolding 只读；无 CD/RI） ----------

    /// <summary>RTS 输出电平。端口未打开或拔线失效时读取返回 false、写入静默忽略。</summary>
    public bool RtsEnabled
    {
        get
        {
            if (_session is { Port.IsOpen: true } s)
            {
                try { return s.Port.RtsEnable; }
                catch { /* 拔线/关闭瞬间的 IO 异常按低电平处理 */ }
            }
            return false;
        }
        set
        {
            if (_session is { Port.IsOpen: true } s)
            {
                try { s.Port.RtsEnable = value; }
                catch { /* 拔线/关闭瞬间的 IO 异常静默忽略，绝不向 UI 抛未捕获异常 */ }
            }
        }
    }

    /// <summary>DTR 输出电平。端口未打开或拔线失效时读取返回 false、写入静默忽略。</summary>
    public bool DtrEnabled
    {
        get
        {
            if (_session is { Port.IsOpen: true } s)
            {
                try { return s.Port.DtrEnable; }
                catch { /* 拔线/关闭瞬间的 IO 异常按低电平处理 */ }
            }
            return false;
        }
        set
        {
            if (_session is { Port.IsOpen: true } s)
            {
                try { s.Port.DtrEnable = value; }
                catch { /* 拔线/关闭瞬间的 IO 异常静默忽略，绝不向 UI 抛未捕获异常 */ }
            }
        }
    }

    /// <summary>输入引脚状态（设备拔出等异常时返回全 false）。</summary>
    public (bool Cts, bool Dsr) Signals
    {
        get
        {
            if (_session is { Port.IsOpen: true } s)
            {
                try { return (s.Port.CtsHolding, s.Port.DsrHolding); }
                catch { /* 拔线瞬间的 IO 异常按无信号处理 */ }
            }
            return (false, false);
        }
    }

    public void Close()
    {
        PortSession? oldSession;
        lock (_sync)
        {
            oldSession = _session;
            _session = null;
            _currentConfig = null;
            if (oldSession is not null)
                oldSession.Running = false;
        }
        StopAndCloseSession(oldSession);
    }

    public void Dispose() => Close();

    private static SerialPortStream CreateAndOpenPort(SerialPortConfig cfg)
    {
        var port = new SerialPortStream(
            cfg.PortName, cfg.BaudRate, cfg.DataBits,
            MapParity(cfg.Parity), MapStopBits(cfg.StopBits))
        {
            ReadTimeout = 200,   // ms，超时轮询周期
            WriteTimeout = 3000, // ms
        };
        try
        {
            port.Open();
            return port;
        }
        catch
        {
            try { port.Dispose(); } catch { /* ignore */ }
            throw;
        }
    }

    private Thread CreateReadThread(PortSession session, string portName) => new(() => ReadLoop(session))
    {
        IsBackground = true,
        Name = $"SerialRead:{portName}",
    };

    private static void StopAndCloseSession(PortSession? session)
    {
        if (session is null) return;
        session.Running = false;
        if (Interlocked.Exchange(ref session.Closed, 1) == 0)
        {
            try { session.Port.Close(); } catch { /* 关闭异常不影响状态复位 */ }
            try { session.Port.Dispose(); } catch { /* ignore */ }
        }
        var t = session.ReadThread;
        if (t is not null && t != Thread.CurrentThread)
            t.Join(500);
        session.ReadThread = null;
    }

    /// <summary>阻塞读 + 200ms 超时轮询；端口关闭/拔出时主动释放句柄并通知。</summary>
    private void ReadLoop(PortSession session)
    {
        var port = session.Port;
        var portName = port.PortName;
        var buf = new byte[8192];
        while (session.Running)
        {
            try
            {
                var n = port.Read(buf, 0, buf.Length);
                if (n <= 0 || !session.Running) continue;
                var data = new byte[n];
                Array.Copy(buf, data, n);
                DataReceived?.Invoke(this, new TimedData(DateTime.Now, data));
            }
            catch (TimeoutException)
            {
                // 正常超时轮询
            }
            catch (Exception)
            {
                var shouldNotify = false;
                lock (_sync)
                {
                    if (session.Running && ReferenceEquals(_session, session))
                    {
                        shouldNotify = true;
                        session.Running = false;
                        _session = null;
                        _currentConfig = null;
                    }
                }
                if (shouldNotify)
                {
                    // 先释放失效的 SerialPortStream 内核句柄，防止 Windows 残留僵尸 COM 口及后续重连/复位引脚撞锁
                    StopAndCloseSession(session);
                    ErrorOccurred?.Invoke(this, $"串口读取中断（{portName} 被占用或设备已拔出）");
                }
                break;
            }
        }
    }

    private static Parity MapParity(SerialParity p) => p switch
    {
        SerialParity.Even => Parity.Even,
        SerialParity.Odd => Parity.Odd,
        SerialParity.Mark => Parity.Mark,
        SerialParity.Space => Parity.Space,
        _ => Parity.None,
    };

    private static StopBits MapStopBits(SerialStopBits s) => s switch
    {
        SerialStopBits.Two => StopBits.Two,
        SerialStopBits.OnePointFive => StopBits.One5,
        _ => StopBits.One,
    };
}
