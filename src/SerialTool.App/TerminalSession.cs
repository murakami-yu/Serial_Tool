using System;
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
    public IBusBackend? Backend { get; }

    public bool IsMain => Backend is null;

    /// <summary>状态文本（标签工具提示 / 状态栏）。</summary>
    public string Status { get; set; } = "";

    /// <summary>会话是否已断开或退出（用于熄灭在线状态灯并拦截断线后写入）。</summary>
    public bool IsDisconnected => _isDisconnected;

    /// <summary>连接状态变化通知（断线/退出时触发，供宿主面板刷新状态灯与状态栏）。</summary>
    public event Action? StatusChanged;

    private volatile bool _isDisconnected;
    private Channel<byte[]>? _writeChannel;
    private int _viewDisposed;
    private int _backendDisposed;
    private int _disconnectedNotified;

    // ---------- 实时日志（RTT-T「实时保存」同款）：接收字节 UTF-8 解码后原样落盘 ----------

    private Services.SessionLogger? _logger;
    private System.Text.Decoder? _logDecoder; // 跨接收包的多字节字符状态（防中文截断成乱码）

    // ---------- 时间戳（RTT-T「时间戳」同款）：每行行首注入 [HH:mm:ss.fff]，用户开关 ----------

    private volatile bool _timestamps;
    private bool _tsNeedPrefix = true; // 行首状态（读线程独占写；会话首行即注入）

    /// <summary>时间戳开关：开启后每行行首注入 [HH:mm:ss.fff]（显示/日志/导出一致）。</summary>
    public bool TimestampsEnabled
    {
        get => _timestamps;
        set
        {
            _timestamps = value;
            if (value) _tsNeedPrefix = true; // 开启后下一行即生效
        }
    }

    /// <summary>读线程回调：接收字节流的会话级转换（当前仅时间戳注入）。
    /// 单点转换供 显示+日志 共用，保证两者内容一致。注入只发生在行首（换行后的第一个内容字节前），
    /// 不触碰行内 ANSI 转义与多字节 UTF-8 序列。</summary>
    internal byte[] Transform(ReadOnlySpan<byte> data)
    {
        if (!_timestamps) return data.ToArray();
        var result = new List<byte>(data.Length + 32);
        foreach (var b in data)
        {
            if (_tsNeedPrefix && b != (byte)'\n' && b != (byte)'\r')
            {
                result.AddRange(System.Text.Encoding.ASCII.GetBytes($"[{DateTime.Now:HH:mm:ss.fff}] "));
                _tsNeedPrefix = false;
            }
            result.Add(b);
            if (b == (byte)'\n' || b == (byte)'\r') _tsNeedPrefix = true; // \r\n 只注入一次（\n 到达时仍处行首守卫）
        }
        return result.ToArray();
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
        _logger = new Services.SessionLogger();
        _logger.Open(path);
        try
        {
            var existing = View.ExportAllText(); // UI 线程调用（LogToggle 路径）
            if (existing.Length > 0)
                _logger.Write(existing);
        }
        catch
        {
            // 倾倒失败不影响后续实时记录
        }
        _logDecoder = System.Text.Encoding.UTF8.GetDecoder();
        return path;
    }

    /// <summary>停止实时日志（线程安全幂等；Dispose 路径亦调用）。</summary>
    public void StopLogging()
    {
        var logger = Interlocked.Exchange(ref _logger, null);
        _logDecoder = null;
        try { logger?.Dispose(); } catch { }
    }

    /// <summary>读线程回调：接收字节解码后落盘（未开启静默忽略）。</summary>
    private void LogBytes(ReadOnlySpan<byte> data)
    {
        var logger = _logger;
        var decoder = _logDecoder;
        if (logger is null || decoder is null) return;
        try
        {
            var chars = new char[decoder.GetCharCount(data, false)];
            decoder.GetChars(data, chars, false);
            if (chars.Length > 0)
                logger.Write(new string(chars));
        }
        catch
        {
            // 日志绝不影响收发
        }
    }

    private TerminalSession(string title, TerminalView view, IBusBackend? backend)
    {
        Title = title;
        View = view;
        Backend = backend;
    }

    /// <summary>主连接会话：View 已由 MainViewModel 接线（RawRxTap/SendTerminalBytes）。</summary>
    public static TerminalSession ForMain(TerminalView view, string title)
        => new(title, view, null);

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

        View.InputEmitted += bytes =>
        {
            if (bytes.Length == 0 || IsDisconnected || Volatile.Read(ref _backendDisposed) != 0 || !backend.IsOpen)
                return;
            if (!ch.Writer.TryWrite(bytes))
                onWriteError?.Invoke(new InvalidOperationException("发送队列已满（对端暂未消费输入）"));
        };

        _ = Task.Run(async () =>
        {
            var reader = ch.Reader;
            try
            {
                while (await reader.WaitToReadAsync().ConfigureAwait(false))
                {
                    while (reader.TryRead(out var chunk))
                    {
                        if (IsDisconnected || Volatile.Read(ref _backendDisposed) != 0 || !backend.IsOpen)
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

        if (isInfo)
            Services.AppLog.Info($"{logPrefix}（{Title}）：{cleanMsg}");
        else
            Services.AppLog.Error($"{logPrefix}（{Title}）：{cleanMsg}");

        StatusChanged?.Invoke();
    }

    /// <summary>独立 SSH 会话：接线 RX→View、输入→异步队列写、resize→通道窗口变更。</summary>
    public static TerminalSession Ssh(Backends.Ssh.SshBackend backend, TerminalView view, string title)
    {
        var s = new TerminalSession(title, view, backend);
        backend.DataReceived += (_, e) => { var t = s.Transform(e.Bytes); s.LogBytes(t); view.EnqueueBytes(t); };   // 读线程 → 单点转换 → 日志+显示共用
        backend.ErrorOccurred += (_, msg) => s.MarkDisconnected("独立 SSH 会话中断", "已断开", msg);
        s.AttachAsyncWriter(backend);
        view.Resized += (cols, rows) =>
        {
            if (s.IsDisconnected || !backend.IsOpen) return;
            try { backend.ResizeTerminal(cols, rows); }
            catch { /* 断线竞态忽略 */ }
        };
        return s;
    }

    /// <summary>独立 RTT 会话（J-Link 探针 + SEGGER RTT；无 resize 概念）。
    /// 下行写失败只警一次且全量兜底捕获（绝不因二次按键崩溃）：目标不消费 RTT 输入是常态故障。</summary>
    public static TerminalSession Rtt(Backends.Rtt.RttBackend backend, TerminalView view, string title)
    {
        var s = new TerminalSession(title, view, backend);
        backend.DataReceived += (_, e) => { var t = s.Transform(e.Bytes); s.LogBytes(t); view.EnqueueBytes(t); };
        backend.ErrorOccurred += (_, msg) => s.MarkDisconnected("独立 RTT 会话中断", "已断开", msg);
        int writeWarned = 0;
        s.AttachAsyncWriter(backend, ex =>
        {
            if (Interlocked.Exchange(ref writeWarned, 1) == 0)
                Services.AppLog.Warn($"RTT 发送失败（{title}，后续同类不再提示）：{ex.Message}");
        });
        return s;
    }

    /// <summary>独立 Telnet 会话（无 resize 通知：v1 不做 NAWS）。</summary>
    public static TerminalSession Telnet(Backends.Telnet.TelnetBackend backend, TerminalView view, string title)
    {
        var s = new TerminalSession(title, view, backend);
        backend.DataReceived += (_, e) => { var t = s.Transform(e.Bytes); s.LogBytes(t); view.EnqueueBytes(t); };
        backend.ErrorOccurred += (_, msg) => s.MarkDisconnected("独立 Telnet 会话中断", "已断开", msg);
        s.AttachAsyncWriter(backend);
        return s;
    }

    /// <summary>本地终端会话（ConPTY）：输入管道走异步队列写入，resize→ConPTY。</summary>
    public static TerminalSession Local(Services.ConPtySession con, TerminalView view, string title)
    {
        var s = new TerminalSession(title, view, con);
        con.DataReceived += (_, e) => { var t = s.Transform(e.Bytes); s.LogBytes(t); view.EnqueueBytes(t); };
        con.ErrorOccurred += (_, msg) => s.MarkDisconnected("本地终端会话退出", "已退出", msg, isInfo: true);
        s.AttachAsyncWriter(con);
        view.Resized += (cols, rows) =>
        {
            if (s.IsDisconnected || !con.IsOpen) return;
            try { con.Resize(cols, rows); }
            catch { }
        };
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
            View.Dispose();
        }
        else if (!View.Dispatcher.HasShutdownStarted)
        {
            View.Dispatcher.BeginInvoke(View.Dispose);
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

        try { Backend?.Close(); } catch { }
        try { Backend?.Dispose(); } catch { }
    }

    /// <summary>关闭会话：独立会话断开 backend 并释放视图（主连接会话仅释放视图，连接归主面板管）。</summary>
    public void Dispose()
    {
        DisposeView();
        DisposeBackend();
    }
}
