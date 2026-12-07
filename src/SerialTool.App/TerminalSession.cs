using System;
using System.Buffers;
using System.Collections.Generic;
using System.Text;
using System.Threading;
using System.Threading.Channels;
using System.Threading.Tasks;
using SerialTool.App.Controls;
using SerialTool.Backends;

namespace SerialTool.App;

/// <summary>终端窗中的一个会话标签：主连接会话（Backend=null，后端归 MainViewModel 管）
/// 或独立会话（自持 backend：SSH 等，关闭标签即断开）。</summary>
public sealed class TerminalSession : IDisposable
{
    /// <summary>标签标题（主连接 = "主连接 · 描述"；独立会话 = "root@192.168.1.10" 等）。</summary>
    public string Title { get; set; }

    public TerminalView View { get; }

    /// <summary>独立会话的后端；主连接会话为 null（字节流经 MainViewModel.RawRxTap 旁路）。</summary>
    public IBusBackend? Backend => _backend;

    public bool IsMain => _isMain;

    /// <summary>状态文本（标签工具提示 / 状态栏）。</summary>
    public string Status { get; set; } = "";

    /// <summary>会话是否已断开或退出（用于熄灭在线状态灯、显示原位重连横幅并拦截断线后写入）。</summary>
    public bool IsDisconnected => _isDisconnected;

    /// <summary>会话级字符编码：false = UTF-8，true = GBK (GB18030)。</summary>
    public bool UseGbkEncoding
    {
        get => View.UseGbkEncoding;
        set
        {
            if (View.UseGbkEncoding == value) return;
            View.UseGbkEncoding = value;
            lock (_logLock)
            {
                if (_logger is not null)
                    _logDecoder = View.ActiveTextEncoding.GetDecoder();
            }
            StatusChanged?.Invoke();
        }
    }

    /// <summary>连接状态变化通知（断线/退出/重连/编码切换时触发，供宿主面板刷新状态灯与状态栏）。</summary>
    public event Action? StatusChanged;

    private readonly bool _isMain;
    private readonly object _logLock = new();
    private IBusBackend? _backend;
    private volatile bool _isDisconnected;
    private Channel<byte[]>? _writeChannel;
    private int _viewDisposed;
    private int _backendDisposed;
    private int _disconnectedNotified;

    // 绑定至当前后端的委托引用（支持原位重连时干净解绑旧后端）
    private EventHandler<TimedData>? _backendDataHandler;
    private EventHandler<string>? _backendErrorHandler;
    private Action<byte[]>? _viewInputHandler;
    private Action<int, int>? _viewResizeHandler;

    // ---------- 实时日志（RTT-T「实时保存」同款）：接收字节 UTF-8 解码后原样落盘 ----------

    private Services.SessionLogger? _logger;
    private System.Text.Decoder? _logDecoder; // 跨接收包的多字节字符状态（防中文截断成乱码）

    // ---------- 时间戳（RTT-T「时间戳」同款）：每行行首注入 [HH:mm:ss.fff]，用户开关 ----------

    private volatile bool _timestamps;
    private volatile bool _tsNeedPrefix = true; // 行首状态（跨读线程/UI 线程安全可见；会话首行即注入）

    /// <summary>时间戳开关：开启后每行行首注入 [HH:mm:ss.fff]（显示/日志/导出一致）。</summary>
    public bool TimestampsEnabled
    {
        get => _timestamps;
        set => _timestamps = value;
    }

    /// <summary>标记终端已归位新行首（分帧换行、清屏或连接/断开后调用），确保下一行立即注入时间戳。</summary>
    internal void NotifyLineBreak() => _tsNeedPrefix = true;

    /// <summary>主连接字节流入口（由 MainViewModel.RawRxTap 旁路串行调用）：
    /// 全屏 TUI 备用缓冲下原样透传避免破坏界面；常规缓冲按时间戳开关在行首注入 [HH:mm:ss.fff] 后入队渲染。</summary>
    internal void FeedMainBytes(byte[] bytes)
    {
        if (bytes.Length == 0) return;
        if (View.IsAltBuffer)
        {
            _tsNeedPrefix = true;
            View.EnqueueBytes(bytes);
            return;
        }
        var transformed = TransformPacket(bytes);
        View.EnqueueBytes(transformed);
    }

    /// <summary>读线程回调：接收字节流的会话级转换（当前仅时间戳注入）。
    /// 单点转换供 显示+日志 共用，保证两者内容一致。注入只发生在行首（换行后的第一个内容字节前），
    /// 不触碰行内 ANSI 转义与多字节 UTF-8 序列。</summary>
    internal byte[] Transform(ReadOnlySpan<byte> data)
    {
        if (data.IsEmpty) return Array.Empty<byte>();
        if (!_timestamps)
        {
            _tsNeedPrefix = data[^1] is (byte)'\n' or (byte)'\r';
            return data.ToArray();
        }
        return InjectTimestamps(data);
    }

    private byte[] TransformPacket(byte[] packet)
    {
        if (packet.Length == 0) return packet;
        if (!_timestamps)
        {
            // 关闭期间以 O(1) 跟踪行尾状态：半行途中开启时不打断当前行，而在下一新行首干净注入；
            // 已处行首或经历分帧换行/清屏时，开启后下一包立即生效。
            _tsNeedPrefix = packet[^1] is (byte)'\n' or (byte)'\r';
            return packet;
        }
        if (!_tsNeedPrefix && packet.AsSpan().IndexOfAny((byte)'\n', (byte)'\r') < 0)
            return packet;
        return InjectTimestamps(packet);
    }

    private byte[] InjectTimestamps(ReadOnlySpan<byte> data)
    {
        Span<byte> prefix = stackalloc byte[15];
        var prefixBuilt = false;
        var needPrefix = _tsNeedPrefix;
        var result = new List<byte>(data.Length + 32);
        foreach (var b in data)
        {
            if (needPrefix && b != (byte)'\n' && b != (byte)'\r')
            {
                if (!prefixBuilt)
                {
                    BuildTimestampPrefix(DateTime.Now, prefix);
                    prefixBuilt = true;
                }
                for (var i = 0; i < prefix.Length; i++)
                    result.Add(prefix[i]);
                needPrefix = false;
            }
            result.Add(b);
            if (b == (byte)'\n' || b == (byte)'\r') needPrefix = true; // \r\n 只注入一次（\n 到达时仍处行首守卫）
        }
        _tsNeedPrefix = needPrefix;
        return result.ToArray();
    }

    private static void BuildTimestampPrefix(DateTime now, Span<byte> dest)
    {
        // 固定 15 字节 ASCII: "[HH:mm:ss.fff] "
        var h = now.Hour;
        var m = now.Minute;
        var s = now.Second;
        var ms = now.Millisecond;
        dest[0] = (byte)'[';
        dest[1] = (byte)('0' + h / 10);
        dest[2] = (byte)('0' + h % 10);
        dest[3] = (byte)':';
        dest[4] = (byte)('0' + m / 10);
        dest[5] = (byte)('0' + m % 10);
        dest[6] = (byte)':';
        dest[7] = (byte)('0' + s / 10);
        dest[8] = (byte)('0' + s % 10);
        dest[9] = (byte)'.';
        dest[10] = (byte)('0' + ms / 100);
        dest[11] = (byte)('0' + (ms / 10) % 10);
        dest[12] = (byte)('0' + ms % 10);
        dest[13] = (byte)']';
        dest[14] = (byte)' ';
    }

    /// <summary>实时日志是否开启。</summary>
    public bool Logging => _logger is { IsActive: true };

    /// <summary>当前日志文件路径（未开启为 null）。</summary>
    public string? LogPath => _logger?.FilePath;

    /// <summary>开启实时日志（已开则先停）。返回文件路径。
    /// 开启即倾倒当前终端全部内容（含滚回）与后续实时数据直接拼接——用户规则：
    /// 包含开启前已收到的数据，且不插入任何标记行，文件内容与终端所见完全一致。</summary>
    public string StartLogging(string path)
    {
        StopLogging();
        var logger = new Services.SessionLogger();
        logger.Open(path);
        try
        {
            var existing = View.ExportAllText(); // UI 线程调用（LogToggle 路径）
            if (existing.Length > 0)
                logger.Write(existing);
        }
        catch
        {
            // 倾倒失败不影响后续实时记录
        }
        lock (_logLock)
        {
            _logger = logger;
            _logDecoder = View.ActiveTextEncoding.GetDecoder();
        }
        return path;
    }

    /// <summary>停止实时日志（线程安全幂等；Dispose 路径亦调用）。</summary>
    public void StopLogging()
    {
        Services.SessionLogger? logger;
        lock (_logLock)
        {
            logger = _logger;
            _logger = null;
            _logDecoder = null;
        }
        try { logger?.Dispose(); } catch { }
    }

    /// <summary>读线程回调：接收字节解码后落盘（未开启静默忽略）。</summary>
    private void LogBytes(ReadOnlySpan<byte> data)
    {
        if (data.IsEmpty || _logger is null) return;
        lock (_logLock)
        {
            var logger = _logger;
            var decoder = _logDecoder;
            if (logger is null || decoder is null) return;
            char[]? rented = null;
            try
            {
                var maxChars = data.Length + 4;
                Span<char> buf = maxChars <= 512
                    ? stackalloc char[512]
                    : (rented = ArrayPool<char>.Shared.Rent(maxChars));
                var written = decoder.GetChars(data, buf, false);
                if (written > 0)
                    logger.Write(new string(buf[..written]));
            }
            catch
            {
                // 日志绝不影响收发
            }
            finally
            {
                if (rented is not null)
                    ArrayPool<char>.Shared.Return(rented);
            }
        }
    }

    private TerminalSession(string title, TerminalView view, IBusBackend? backend, bool isMain)
    {
        Title = title;
        View = view;
        _backend = backend;
        _isMain = isMain;
    }

    /// <summary>主连接会话：View 已由 MainViewModel 接线（RawRxTap/SendTerminalBytes）。</summary>
    public static TerminalSession ForMain(TerminalView view, string title)
        => new(title, view, null, isMain: true);

    /// <summary>为独立会话挂载有界异步发送队列：严格保序且绝不阻塞 UI 线程，异常安全捕获不崩溃。</summary>
    private void AttachAsyncWriter(IBusBackend backend, Action<Exception>? onWriteError = null)
    {
        var ch = Channel.CreateBounded<byte[]>(new BoundedChannelOptions(256)
        {
            SingleReader = true,
            SingleWriter = false,
            FullMode = BoundedChannelFullMode.DropWrite,
        });
        _writeChannel = ch;

        Action<byte[]> inputHandler = bytes =>
        {
            if (bytes.Length == 0 || IsDisconnected || !ReferenceEquals(_backend, backend)
                || Volatile.Read(ref _backendDisposed) != 0 || !backend.IsOpen)
                return;
            if (!ch.Writer.TryWrite(bytes))
                onWriteError?.Invoke(new InvalidOperationException("发送队列已满（对端暂未消费输入）"));
        };
        _viewInputHandler = inputHandler;
        View.InputEmitted += inputHandler;

        _ = Task.Run(async () =>
        {
            var reader = ch.Reader;
            try
            {
                while (await reader.WaitToReadAsync().ConfigureAwait(false))
                {
                    while (reader.TryRead(out var chunk))
                    {
                        if (IsDisconnected || !ReferenceEquals(_backend, backend)
                            || Volatile.Read(ref _backendDisposed) != 0 || !backend.IsOpen)
                            return;
                        try
                        {
                            backend.Write(chunk);
                        }
                        catch (Exception ex)
                        {
                            onWriteError?.Invoke(ex);
                        }
                    }
                }
            }
            catch
            {
                // 通道关闭或后台写入收尾异常绝不外泄
            }
        });
    }

    private void DetachCurrentBackend(bool disposeOldAsync)
    {
        var oldBackend = Interlocked.Exchange(ref _backend, null);
        var oldCh = Interlocked.Exchange(ref _writeChannel, null);
        oldCh?.Writer.TryComplete();

        if (_viewInputHandler is not null)
        {
            View.InputEmitted -= _viewInputHandler;
            _viewInputHandler = null;
        }
        if (_viewResizeHandler is not null)
        {
            View.Resized -= _viewResizeHandler;
            _viewResizeHandler = null;
        }
        if (oldBackend is not null)
        {
            if (_backendDataHandler is not null) oldBackend.DataReceived -= _backendDataHandler;
            if (_backendErrorHandler is not null) oldBackend.ErrorOccurred -= _backendErrorHandler;
        }
        _backendDataHandler = null;
        _backendErrorHandler = null;

        if (disposeOldAsync && oldBackend is not null)
        {
            _ = Task.Run(() =>
            {
                try { oldBackend.Close(); } catch { }
                try { oldBackend.Dispose(); } catch { }
            });
        }
    }

    private void AttachBackendCore(
        IBusBackend backend,
        string logPrefix,
        string statusPrefix,
        bool isInfoOnDisconnect,
        Action<Exception>? onWriteError,
        Action<int, int>? onResize,
        bool isReconnect)
    {
        DetachCurrentBackend(disposeOldAsync: isReconnect);

        _backend = backend;
        _isDisconnected = false;
        _tsNeedPrefix = true;
        Interlocked.Exchange(ref _disconnectedNotified, 0);
        Interlocked.Exchange(ref _backendDisposed, 0);
        Status = "";

        EventHandler<TimedData> dataHandler = (_, e) =>
        {
            if (!ReferenceEquals(_backend, backend)) return;
            byte[] t;
            if (View.IsAltBuffer)
            {
                _tsNeedPrefix = true;
                t = e.Bytes;
            }
            else
            {
                t = TransformPacket(e.Bytes);
            }
            LogBytes(t);
            View.EnqueueBytes(t);
        };
        EventHandler<string> errHandler = (_, msg) =>
        {
            if (!ReferenceEquals(_backend, backend)) return;
            MarkDisconnected(logPrefix, statusPrefix, msg, isInfo: isInfoOnDisconnect);
        };

        _backendDataHandler = dataHandler;
        _backendErrorHandler = errHandler;
        backend.DataReceived += dataHandler;
        backend.ErrorOccurred += errHandler;

        AttachAsyncWriter(backend, onWriteError);

        if (onResize is not null)
        {
            Action<int, int> resizeHandler = (cols, rows) =>
            {
                if (IsDisconnected || !ReferenceEquals(_backend, backend) || !backend.IsOpen) return;
                try { onResize(cols, rows); }
                catch { /* 断线竞态忽略 */ }
            };
            _viewResizeHandler = resizeHandler;
            View.Resized += resizeHandler;
        }

        if (isReconnect)
        {
            View.EnqueueBytes(Encoding.UTF8.GetBytes($"\r\n\x1b[32m── [已重新连接 · {DateTime.Now:HH:mm:ss}] ──\x1b[0m\r\n"));
            StatusChanged?.Invoke();
        }
    }

    /// <summary>原位重连（保留终端全部 5000 行滚回历史、日志与时间戳状态）。</summary>
    public void ReattachSsh(Backends.Ssh.SshBackend backend)
        => AttachBackendCore(backend, "独立 SSH 会话中断", "已断开", false, null, (c, r) => backend.ResizeTerminal(c, r), isReconnect: true);

    public void ReattachTelnet(Backends.Telnet.TelnetBackend backend)
        => AttachBackendCore(backend, "独立 Telnet 会话中断", "已断开", false, null, null, isReconnect: true);

    public void ReattachRtt(Backends.Rtt.RttBackend backend)
    {
        int writeWarned = 0;
        AttachBackendCore(backend, "独立 RTT 会话中断", "已断开", false, ex =>
        {
            if (Interlocked.Exchange(ref writeWarned, 1) == 0)
                Services.AppLog.Warn($"RTT 发送失败（{Title}，后续同类不再提示）：{ex.Message}");
        }, null, isReconnect: true);
    }

    public void ReattachLocal(Services.ConPtySession con)
        => AttachBackendCore(con, "本地终端会话退出", "已退出", true, null, (c, r) => con.Resize(c, r), isReconnect: true);

    /// <summary>待激活惰性本地终端会话：首次仅创建轻量视图占位，不派生 ConPTY / PowerShell 子进程。</summary>
    public static TerminalSession LazyLocal(TerminalView view, string title)
        => new(title, view, null, isMain: false);

    /// <summary>为待激活惰性本地终端原位挂载真实 ConPTY 进程（不插入重连横幅提示）。</summary>
    public void ActivateLocal(Services.ConPtySession con)
    {
        AttachBackendCore(con, "本地终端会话退出", "已退出", true, null, (c, r) => con.Resize(c, r), isReconnect: false);
        StatusChanged?.Invoke();
    }

    private void MarkDisconnected(string logPrefix, string statusPrefix, string msg, bool isInfo = false)
    {
        if (Interlocked.Exchange(ref _disconnectedNotified, 1) != 0)
            return;

        _isDisconnected = true;
        _writeChannel?.Writer.TryComplete();

        var cleanMsg = string.IsNullOrWhiteSpace(msg) ? "连接已关闭" : msg.Trim();
        var displayLine = cleanMsg.Contains(statusPrefix, StringComparison.Ordinal)
            ? cleanMsg
            : $"{statusPrefix}：{cleanMsg}";
        Status = displayLine;

        // 终端视口末尾注入柔和提示行（ANSI 90 = 主题 TermMuted，兼容深浅色与高对比）
        View.EnqueueBytes(Encoding.UTF8.GetBytes($"\r\n\x1b[90m── [{displayLine}] ──\x1b[0m\r\n"));
        _tsNeedPrefix = true;

        if (isInfo)
            Services.AppLog.Info($"{logPrefix}（{Title}）：{cleanMsg}");
        else
            Services.AppLog.Error($"{logPrefix}（{Title}）：{cleanMsg}");

        StatusChanged?.Invoke();
    }

    /// <summary>独立 SSH 会话：接线 RX→View、输入→异步队列写、resize→通道窗口变更。</summary>
    public static TerminalSession Ssh(Backends.Ssh.SshBackend backend, TerminalView view, string title)
    {
        var s = new TerminalSession(title, view, backend, isMain: false);
        s.AttachBackendCore(backend, "独立 SSH 会话中断", "已断开", false, null, (c, r) => backend.ResizeTerminal(c, r), isReconnect: false);
        return s;
    }

    /// <summary>独立 RTT 会话（J-Link 探针 + SEGGER RTT；无 resize 概念）。
    /// 下行写失败只警一次且全量兜底捕获（绝不因二次按键崩溃）：目标不消费 RTT 输入是常态故障。</summary>
    public static TerminalSession Rtt(Backends.Rtt.RttBackend backend, TerminalView view, string title)
    {
        view.ConvertEol = true;
        var s = new TerminalSession(title, view, backend, isMain: false);
        int writeWarned = 0;
        s.AttachBackendCore(backend, "独立 RTT 会话中断", "已断开", false, ex =>
        {
            if (Interlocked.Exchange(ref writeWarned, 1) == 0)
                Services.AppLog.Warn($"RTT 发送失败（{title}，后续同类不再提示）：{ex.Message}");
        }, null, isReconnect: false);
        return s;
    }

    /// <summary>独立 Telnet 会话（无 resize 通知：v1 不做 NAWS）。</summary>
    public static TerminalSession Telnet(Backends.Telnet.TelnetBackend backend, TerminalView view, string title)
    {
        var s = new TerminalSession(title, view, backend, isMain: false);
        s.AttachBackendCore(backend, "独立 Telnet 会话中断", "已断开", false, null, null, isReconnect: false);
        return s;
    }

    /// <summary>本地终端会话（ConPTY）：输入管道走异步队列写入，resize→ConPTY。</summary>
    public static TerminalSession Local(Services.ConPtySession con, TerminalView view, string title)
    {
        var s = new TerminalSession(title, view, con, isMain: false);
        s.AttachBackendCore(con, "本地终端会话退出", "已退出", true, null, (c, r) => con.Resize(c, r), isReconnect: false);
        return s;
    }

    /// <summary>UI 线程快速释放视图与日志（不执行任何阻塞网络/串口 I/O，可与 <see cref="DisposeBackend"/> 拆分使用）。</summary>
    public void DisposeView()
    {
        _isDisconnected = true;
        _writeChannel?.Writer.TryComplete();
        StopLogging();
        if (Interlocked.Exchange(ref _viewDisposed, 1) != 0)
            return;

        if (View.Dispatcher.CheckAccess())
        {
            if (_viewInputHandler is not null) { View.InputEmitted -= _viewInputHandler; _viewInputHandler = null; }
            if (_viewResizeHandler is not null) { View.Resized -= _viewResizeHandler; _viewResizeHandler = null; }
            View.Dispose();
        }
        else if (!View.Dispatcher.HasShutdownStarted)
        {
            View.Dispatcher.BeginInvoke(() =>
            {
                if (_viewInputHandler is not null) { View.InputEmitted -= _viewInputHandler; _viewInputHandler = null; }
                if (_viewResizeHandler is not null) { View.Resized -= _viewResizeHandler; _viewResizeHandler = null; }
                View.Dispose();
            });
        }
    }

    /// <summary>后台线程安全释放后端（含可能的 Thread.Join / 断开 I/O，幂等不抛）。</summary>
    public void DisposeBackend()
    {
        _isDisconnected = true;
        _writeChannel?.Writer.TryComplete();
        StopLogging();
        if (Interlocked.Exchange(ref _backendDisposed, 1) != 0)
            return;

        var b = Interlocked.Exchange(ref _backend, null);
        if (b is not null)
        {
            if (_backendDataHandler is not null) b.DataReceived -= _backendDataHandler;
            if (_backendErrorHandler is not null) b.ErrorOccurred -= _backendErrorHandler;
            try { b.Close(); } catch { }
            try { b.Dispose(); } catch { }
        }
    }

    /// <summary>应用关窗退出专用：在后台快速释放后端并返回可等待任务，确保 ConPTY 在进程退出前完成拆卸。</summary>
    public Task DisposeBackendForExitAsync()
    {
        _isDisconnected = true;
        _writeChannel?.Writer.TryComplete();
        StopLogging();
        if (Interlocked.Exchange(ref _backendDisposed, 1) != 0)
            return Task.CompletedTask;

        var b = Interlocked.Exchange(ref _backend, null);
        if (b is null)
            return Task.CompletedTask;

        if (_backendDataHandler is not null) b.DataReceived -= _backendDataHandler;
        if (_backendErrorHandler is not null) b.ErrorOccurred -= _backendErrorHandler;

        if (b is Services.ConPtySession con)
            return con.DisposeForExitAsync();

        return Task.Run(() =>
        {
            try { b.Close(); } catch { }
            try { b.Dispose(); } catch { }
        });
    }

    /// <summary>关闭会话：独立会话断开 backend 并释放视图（主连接会话仅释放视图，连接归主面板管）。</summary>
    public void Dispose()
    {
        DisposeView();
        DisposeBackend();
    }
}
