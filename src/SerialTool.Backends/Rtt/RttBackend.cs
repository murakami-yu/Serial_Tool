using System.Threading.Channels;

namespace SerialTool.Backends.Rtt;

/// <summary>RTT 连接参数。Interface：0=SWD，1=JTAG；SerialNumber=null 取默认 USB 探针；
/// ResetTarget=连接后复位目标并运行（RTT-T 同款默认，防目标 halt 固件不跑）；
/// ControlBlockAddress=null 自动搜索 RAM（大 RAM 芯片首连可达数秒）。</summary>
public sealed record RttConfig(string Device, int SpeedKhz = 4000, int Interface = 0,
    int Channel = 0, uint? ControlBlockAddress = null, uint? SerialNumber = null, bool ResetTarget = true);

/// <summary>RTT 探针扫描详细结果：明确区分 DLL 未加载/架构不兼容与无探针场景。</summary>
public sealed record RttProbeScanResult(
    IReadOnlyList<DeviceInfo> Probes,
    bool DllLoaded,
    string? DiagnosticMessage);

/// <summary>SEGGER RTT 后端接口。</summary>
public interface IRttBackend : IBusBackend
{
    /// <summary>连接 J-Link 探针并启动 RTT。阻塞可达数秒（探针连接 + 控制块搜索），必须后台线程调用。
    /// 失败抛异常（消息可直接展示）。同一进程同时只支持一个 J-Link 连接。</summary>
    void Open(RttConfig cfg);

    /// <summary>带诊断信息的 USB 探针扫描（区分 DLL 缺失/架构不兼容与未插探针）。</summary>
    RttProbeScanResult ScanDetailed();
}

/// <summary>
/// SEGGER RTT 后端：经 J-Link 探针读写目标机 RAM 中的 RTT 环形缓冲（需固件已集成 SEGGER RTT）。
/// 与串口/SSH 后端同构的事件流，终端视图等上层功能复用。
/// 连接序列对齐 pylink-square（RTT-T 的底层库）：选探针→OpenEx→TIF→速度→Device（触发自动连接）
/// →未连则 Connect→复位+运行→RTT START。
/// J-Link DLL 由 <see cref="JLinkNative"/> 进程级常驻；本后端实例只持连接，Close 即 JLINKARM_Close。
/// 注意：J-Link DLL 同进程默认单连接——同时只允许一个 RttBackend 处于打开状态。
/// </summary>
public sealed class RttBackend : IRttBackend
{
    // 进程级单连接槽：DLL 对二次 Connect 的行为是静默改连目标而非报错，必须前置拦截。
    private static readonly object ActiveLock = new();
    private static RttBackend? _active;

    private volatile JLinkNative? _jlink;
    private Thread? _readThread;
    private Thread? _writeThread;
    private volatile Channel<byte[]>? _writeChannel;
    private CancellationTokenSource? _writeCts;
    private volatile bool _running;
    private int _closed; // Interlocked 幂等位：UI 关标签与读线程自关闭可能并发调 Close
    private int _writeWarned;     // 目标不读下行缓冲/写错误时每段仅告警一次
    private int _writeDropWarned; // 发送队列满丢弃时每段仅告警一次
    private int _channel;

    private const int ReadBufSize = 4096;
    private const int IdlePollMs = 10;        // 空闲轮询：RTT 目标通常毫秒级打印，10ms 聚合够低延迟也不空转
    private const int WriteQueueCapacity = 64; // 有界异步发送队列容量：防止目标不消费下行缓冲时内存无限增长
    private const int WriteTimeoutMs = 2000;  // 后台写线程判定目标持续不读下行缓冲的窗口（绝不阻塞调用线程）
    private const int WriteRetrySleepMs = 10;
    private const int JoinTimeoutMs = 1500;

    /// <summary>J-Link 原生层消息（被抑制的 DLL 弹窗文本等）。订阅方只许做字符串记录（如转运行日志）。</summary>
    public static event Action<string>? JLinkLog;

    static RttBackend()
    {
        // 静态构造早于任何 EnsureLoaded：hook 抑制的弹窗消息从此不再丢失
        JLinkNative.Log += msg => JLinkLog?.Invoke(msg);
    }

    public string Name => "RTT";
    public bool IsOpen => _running;

    public event EventHandler<TimedData>? DataReceived;
    public event EventHandler<string>? ErrorOccurred;

    /// <summary>枚举 USB 上的 J-Link 探针。未装 J-Link 软件/无探针返回空列表（不抛）。
    /// 单探针时 UI 会把 S/N 预填进连接框；多探针按 S/N 选择。</summary>
    public IReadOnlyList<DeviceInfo> Scan() => ScanDetailed().Probes;

    /// <summary>带诊断信息的 USB 探针扫描：精确区分缺少/32 位 J-Link DLL、DLL 已就绪但未插探针与已检测到探针。</summary>
    public RttProbeScanResult ScanDetailed()
    {
        if (!JLinkNative.TryLoad(out var jlink, out var err) || jlink is null)
        {
            var diag = string.IsNullOrWhiteSpace(err)
                ? "未找到可用的 64 位 SEGGER J-Link DLL（请安装 J-Link 软件或将 JLink_x64.dll 放入程序目录）"
                : err;
            return new RttProbeScanResult(Array.Empty<DeviceInfo>(), DllLoaded: false, DiagnosticMessage: diag);
        }

        List<uint> sns;
        lock (jlink.Gate)
            sns = jlink.EnumUsbSerialNumbers();

        var probes = sns.Select(sn => new DeviceInfo(sn.ToString(), $"J-Link S/N {sn}")).ToList();
        var msg = probes.Count switch
        {
            0 => $"J-Link DLL {jlink.VersionString} 已就绪，但未检测到 USB 探针（请检查探针连接或驱动）",
            1 => $"已检测到 {probes[0].DisplayName}（J-Link DLL {jlink.VersionString}）",
            _ => $"已检测到 {probes.Count} 个 J-Link 探针（J-Link DLL {jlink.VersionString}）",
        };
        return new RttProbeScanResult(probes, DllLoaded: true, DiagnosticMessage: msg);
    }

    public void Open(RttConfig cfg)
    {
        ArgumentNullException.ThrowIfNull(cfg);
        Validate(cfg);
        Close(); // 复用实例重开：复位幂等位与残留状态

        lock (ActiveLock)
        {
            if (_active is not null && !ReferenceEquals(_active, this))
                throw new InvalidOperationException("同一进程同时只支持一个 J-Link 连接：请先关闭现有 RTT 会话");
            _active = this;
        }

        JLinkNative? jlink = null;
        bool dllOpened = false;
        try
        {
            jlink = JLinkNative.EnsureLoaded(); // 未装 J-Link 软件 → DllNotFoundException（纳入 try 确保异常时释放 _active 槽位）
            lock (jlink.Gate)
            {
                // 探针前置检查（RTT Viewer 同款策略）：**无探针绝不进 OpenEx**——
                // J-Link DLL 在 GUI 进程里 OpenEx 失败路径会尝试弹错误框，无消息泵线程上无限阻塞
                // （2026-10-07 实测：无探针时 WPF/GUI-python 挂死、控制台秒回错误串；有探针则正常）。
                // 前置枚举把该场景转为毫秒级明确报错。
                var online = jlink.EnumUsbSerialNumbers();
                if (online.Count == 0)
                    throw new InvalidOperationException(
                        "未检测到 USB 上的 J-Link 探针：请检查探针连接/驱动（可在 SEGGER J-Link Control Panel 中确认）");
                if (cfg.SerialNumber is { } want && !online.Contains(want))
                    throw new InvalidOperationException(
                        $"未找到 S/N {want} 的 J-Link 探针（当前在线：{string.Join("、", online)}）");

                // 序列对齐 pylink（RTT-T 底层库）——顺序有讲究：
                // 'Device =' 命令会触发自动连接，必须先设好接口与速度，否则用默认接口连错目标
                jlink.OpenProbe(cfg.SerialNumber); // 选探针（S/N 或默认 USB0）+ JLINKARM_OpenEx（日志回调接 JLinkLog）
                dllOpened = true;

                if (!jlink.TifSelect(cfg.Interface == 1))
                    throw new InvalidOperationException($"设置调试接口失败（{(cfg.Interface == 1 ? "JTAG" : "SWD")} 不受探针/目标支持）");
                jlink.SetSpeed(cfg.SpeedKhz);

                // 器件名校验（软警告）：小众/国产芯片（如国民技术 N32WB031）不在 J-Link 器件库属常态，
                // 错配近似器件照样能连+RTT（用户 RTT-T 实测：N32WB031 配 nRF52840_xxAA 正常工作）——
                // 不拦截，仅留痕；真连不上时 DLL 会给出真实错误。
                if (jlink.DeviceSupported(cfg.Device) == false)
                    JLinkLog?.Invoke($"器件名 {cfg.Device} 不在 J-Link 器件库，仍将尝试连接" +
                                     "（小众芯片可选用近似型号，如 nRF52840_xxAA / STM32F103C8）");
                Exec(jlink, $"Device = {cfg.Device}", $"器件名 {cfg.Device} 设置失败");

                if (!jlink.IsConnected())
                {
                    // ExecCommand 错误常延迟到这里才暴露（弱语义）：器件名/接口错多报 -261 找不到 CPU
                    var ret = jlink.Connect();
                    if (ret < 0)
                        throw new InvalidOperationException(
                            $"J-Link 连接目标失败（{Describe(ret)}）：请检查器件名/接口/接线/目标供电");
                }

                // 复位+运行（RTT-T「每次连接复位 MCU」）：连接调试常令目标 halt，不跑固件 RTT 控制块就无人初始化
                if (cfg.ResetTarget)
                    jlink.ResetAndRun();

                var ret2 = StartRtt(jlink, cfg);
                if (ret2 < 0)
                {
                    var msg = ret2 == -2
                        ? "RTT 控制块未找到：确认固件已初始化 SEGGER RTT 且控制块未被链接器裁剪（--gc-sections/LTO），或在连接时手动指定控制块地址"
                        : $"启动 RTT 失败（{Describe(ret2)}）";
                    try { jlink.RttStop(); } catch { /* 清理路径失败忽略 */ }
                    throw new InvalidOperationException(msg);
                }
            }
        }
        catch
        {
            if (dllOpened && jlink is not null)
                jlink.CloseDll();
            ReleaseSlot();
            throw;
        }

        var writeChannel = Channel.CreateBounded<byte[]>(new BoundedChannelOptions(WriteQueueCapacity)
        {
            SingleReader = true,
            SingleWriter = false,
            FullMode = BoundedChannelFullMode.Wait,
        });
        var writeCts = new CancellationTokenSource();

        _jlink = jlink;
        _channel = cfg.Channel;
        _writeChannel = writeChannel;
        _writeCts = writeCts;
        _writeWarned = 0;
        _writeDropWarned = 0;
        _closed = 0;
        _running = true;

        _writeThread = new Thread(() => WriteLoop(jlink, writeChannel.Reader, writeCts.Token))
        {
            IsBackground = true,
            Name = $"RttWrite:{cfg.Device}",
        };
        _writeThread.Start();

        _readThread = new Thread(ReadLoop)
        {
            IsBackground = true,
            Name = $"RttRead:{cfg.Device}",
        };
        _readThread.Start();
    }

    public void Write(ReadOnlySpan<byte> data)
    {
        var ch = _writeChannel;
        if (!_running || _jlink is null || ch is null)
            throw new InvalidOperationException("RTT 未连接");
        if (data.IsEmpty)
            return;

        // 非阻塞入队：绝不在调用线程（含 WPF UI 线程）执行 Thread.Sleep 退避；
        // 目标固件长期不消费 RTT 下行缓冲时由后台写线程异步退避与丢弃，队列满则快速丢弃并温和告警一次。
        var arr = data.ToArray();
        if (!ch.Writer.TryWrite(arr))
        {
            if (Interlocked.Exchange(ref _writeDropWarned, 1) == 0)
                JLinkLog?.Invoke("RTT 发送队列已满（目标机持续未读取下行缓冲），已丢弃溢出数据");
        }
    }

    public void Close()
    {
        if (Interlocked.Exchange(ref _closed, 1) == 1)
            return; // 幂等：UI 关标签 / 读线程自关闭 / Dispose 可能并发
        _running = false;

        var ch = _writeChannel;
        _writeChannel = null;
        ch?.Writer.TryComplete();

        var cts = _writeCts;
        _writeCts = null;
        if (cts is not null)
        {
            try { cts.Cancel(); } catch { }
        }

        var wt = _writeThread;
        if (wt is not null && !ReferenceEquals(wt, Thread.CurrentThread))
            wt.Join(JoinTimeoutMs);
        _writeThread = null;

        if (cts is not null && (wt is null || !wt.IsAlive))
        {
            try { cts.Dispose(); } catch { }
        }

        var t = _readThread;
        if (t is not null && !ReferenceEquals(t, Thread.CurrentThread))
            t.Join(JoinTimeoutMs); // 读线程自己调 Close（探针拔出自恢复）时跳过 Join
        _readThread = null;

        lock (ActiveLock)
        {
            if (ReferenceEquals(_active, this))
                _active = null;
        }
        var jlink = _jlink;
        if (jlink is not null)
        {
            // Join 超时兜底：极端 USB 卡死时 Teardown 在 Gate 上排队等读返回（正常毫秒级）。
            // 不引入 TryEnter 放弃路径——跳过 JLINK_Close 会泄漏探针占用，比短暂阻塞更糟。
            lock (jlink.Gate)
            {
                try { jlink.RttStop(); } catch { }
                jlink.CloseDll();
            }
        }
        _jlink = null;
    }

    public void Dispose() => Close();

    private void WriteLoop(JLinkNative jlink, ChannelReader<byte[]> reader, CancellationToken ct)
    {
        try
        {
            while (!ct.IsCancellationRequested && _running)
            {
                if (!reader.WaitToReadAsync(ct).AsTask().GetAwaiter().GetResult())
                    break;

                while (reader.TryRead(out var arr))
                {
                    if (ct.IsCancellationRequested || !_running)
                        return;

                    if (!WriteChunkWithTimeout(jlink, arr, ct))
                    {
                        // 目标持续未消费下行缓冲：排空积压队列，避免后台连续重复超时
                        while (reader.TryRead(out _)) { }
                        break;
                    }
                }
            }
        }
        catch (OperationCanceledException)
        {
            // Close() 正常取消退出
        }
        catch (Exception ex)
        {
            if (_running && Interlocked.Exchange(ref _writeWarned, 1) == 0)
                JLinkLog?.Invoke($"RTT 后台发送异常：{ex.Message}");
        }
    }

    private bool WriteChunkWithTimeout(JLinkNative jlink, byte[] arr, CancellationToken ct)
    {
        var deadline = Environment.TickCount64 + WriteTimeoutMs;
        var sent = 0;
        while (sent < arr.Length)
        {
            if (ct.IsCancellationRequested || !_running)
                return false;

            int n;
            lock (jlink.Gate)
            {
                if (!_running)
                    return false;
                unsafe { fixed (byte* p = &arr[sent]) n = jlink.RttWrite(_channel, p, arr.Length - sent); }
            }

            if (n < 0)
            {
                if (_running && Interlocked.Exchange(ref _writeWarned, 1) == 0)
                    JLinkLog?.Invoke($"RTT 写入失败（{Describe(n)}）");
                return false;
            }
            if (n > 0)
            {
                sent += n;
                Volatile.Write(ref _writeWarned, 0);
                Volatile.Write(ref _writeDropWarned, 0);
                continue; // 部分写：推进后立即续写
            }

            // n == 0：目标机下行缓冲满（目标不读输入是常态故障而非偶发）——在后台线程可取消退避重试
            if (Environment.TickCount64 > deadline)
            {
                if (Interlocked.Exchange(ref _writeWarned, 1) == 0)
                    JLinkLog?.Invoke("RTT 写入超时：目标机持续未读取下行缓冲（固件未消费 RTT 输入？），已丢弃本次待发数据");
                return false;
            }
            if (ct.WaitHandle.WaitOne(WriteRetrySleepMs))
                return false; // Close() 已取消
        }
        return true;
    }

    private void ReadLoop()
    {
        var jlink = _jlink!;
        var buf = new byte[ReadBufSize];
        while (_running)
        {
            int n;
            lock (jlink.Gate)
            {
                if (!_running)
                    break; // 锁内二次检查：Close 抢到锁关 DLL 后不再触碰
                unsafe { fixed (byte* p = buf) n = jlink.RttRead(_channel, p, buf.Length); }
            }
            if (n > 0)
            {
                var data = new byte[n];
                Array.Copy(buf, data, n);
                DataReceived?.Invoke(this, new TimedData(DateTime.Now, data));
                continue; // 有数据立即续读排空（单批上限 4KB）
            }
            if (n < 0)
            {
                // 探针拔出/目标断电：先自关闭释放槽位与写线程，再报中断（Close 的 ReferenceEquals 分支跳过读线程 Join）
                var notify = _running;
                Close();
                if (notify)
                    ErrorOccurred?.Invoke(this, $"J-Link 连接中断（{Describe(n)}）");
                return;
            }
            Thread.Sleep(IdlePollMs);
        }
    }

    private static void Exec(JLinkNative jlink, string cmd, string errPrefix)
    {
        var ret = jlink.ExecCommand(cmd);
        if (ret < 0)
            throw new InvalidOperationException($"{errPrefix}（{Describe(ret)}）");
    }

    /// <summary>RTT START；复位过目标时 -2（控制块未找到）补一次重试——复位后固件初始化 RTT 需要片刻，
    /// 立即搜索可能扑空（pylink/RTT-T 无此场景：它们复位后同样立刻 start，靠 DLL 后台续搜；这里显式重试一次更稳）。</summary>
    private static int StartRtt(JLinkNative jlink, RttConfig cfg)
    {
        var ret = jlink.RttStart(cfg.ControlBlockAddress);
        if (ret == -2 && cfg.ResetTarget && cfg.ControlBlockAddress is null)
        {
            Thread.Sleep(300);
            ret = jlink.RttStart(cfg.ControlBlockAddress);
        }
        return ret;
    }

    private void ReleaseSlot()
    {
        lock (ActiveLock)
        {
            if (ReferenceEquals(_active, this))
                _active = null;
        }
    }

    private static void Validate(RttConfig cfg)
    {
        if (string.IsNullOrWhiteSpace(cfg.Device) || !cfg.Device.All(c => c < 128))
            throw new InvalidOperationException("器件名不能为空且须为 ASCII（如 STM32F407VG）");
        if (cfg.SpeedKhz is < 1000 or > 50000)
            throw new InvalidOperationException("接口速度须在 1000–50000 kHz 之间");
        if (cfg.Interface is not (0 or 1))
            throw new InvalidOperationException("接口须为 SWD(0) 或 JTAG(1)");
        if (cfg.Channel is < 0 or > 3)
            throw new InvalidOperationException("RTT 通道须在 0–3 之间");
    }

    /// <summary>J-Link 错误码 → 中文描述（pylink 官方错误码表）。</summary>
    internal static string Describe(int code) => code switch
    {
        -2 => "RTT 控制块未找到（-2）",
        -256 => "探针无连接（-256）",
        -258 => "DLL 未打开（-258）",
        -259 => "目标 VCC 检测失败（-259）",
        -261 => "找不到 CPU：器件名/接口/接线/供电错误（-261）",
        -1 => "通用错误（-1）",
        _ => $"J-Link 错误码 {code}",
    };
}
