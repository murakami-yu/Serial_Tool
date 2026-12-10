using System.Collections.Concurrent;
using System.ComponentModel;
using System.Globalization;
using System.IO;
using System.Net.Sockets;
using System.Text;

namespace SerialTool.App.Services;

/// <summary>
/// 软件运行日志：关键操作（启动/退出、连接/断开、发送失败、配置读写异常、后端错误中断、
/// SSH 指纹裁决、独立终端会话等）按天落盘，便于事后还原操作序列、定位「何时做了什么、哪步失败」。
/// 与 CrashLogger（崩溃/挂起转储）和 SessionLogger（用户主动开启的收发数据记录）互补：
/// 本日志始终开启、无锁入队 + 后台单消费者异步批量落盘，绝不阻塞 UI 线程或原生 DLL 回调线程。
/// 目录 Logs/app/app_yyyyMMdd.log；exe 目录不可写时回落 %LOCALAPPDATA%\SerialTool\Logs\app。
/// 首次解析目录时清理 30 天前的旧文件。任何写入失败静默忽略——日志绝不拖垮应用。
/// </summary>
public static class AppLog
{
    private const int RetentionDays = 30;
    private const int MaxQueuedEntries = 16_384;

    private static readonly UTF8Encoding Utf8NoBom = new(encoderShouldEmitUTF8Identifier: false);
    private static readonly ConcurrentQueue<(string Day, string Line)> Queue = new();
    private static readonly AutoResetEvent WakeEvent = new(initialState: false);
    private static readonly object DirGate = new();
    private static readonly object WriteGate = new();

    private static int _queuedCount;
    private static int _wakeSignaled;
    private static string? _dir;
    private static string _currentDay = string.Empty;
    private static StreamWriter? _writer;

    static AppLog()
    {
        var writerThread = new Thread(WriterLoop)
        {
            IsBackground = true,
            Name = "AppLogWriter",
        };
        writerThread.Start();
    }

    /// <summary>运行日志目录（供「打开目录」类功能使用）。</summary>
    public static string Dir => LogDir();

    /// <summary>常规事件（连接/断开/启动/退出等）。</summary>
    public static void Info(string message) => Write("INFO", message, null);

    /// <summary>可恢复异常（连接失败/发送失败/配置读写失败等）。</summary>
    public static void Warn(string message, Exception? ex = null) => Write("WARN", message, ex);

    /// <summary>错误中断（后端掉线/崩溃报告已写等）。</summary>
    public static void Error(string message, Exception? ex = null) => Write("ERROR", message, ex);

    /// <summary>同步排空待写日志队列并刷盘（用于进程正常退出或崩溃转储前兜底）。</summary>
    public static void Flush() => DrainToDisk(timeoutMs: 1000);

    /// <summary>
    /// 格式化单行异常诊断信息：除异常类型与消息外，为 IOException / Win32Exception / SocketException
    /// 补充十六进制 HResult 与 Win32 / Socket 错误码，便于从日志直接定位底层驱动故障（如 RJCP 传入裸 Win32 错误码）。
    /// </summary>
    public static string FormatExceptionForLog(Exception ex)
    {
        ArgumentNullException.ThrowIfNull(ex);
        var sb = new StringBuilder(128);
        AppendSingleException(sb, ex);

        var inner = ex is AggregateException agg && agg.InnerExceptions.Count == 1
            ? agg.InnerExceptions[0]
            : ex.InnerException;
        if (inner is not null)
        {
            sb.Append(" -> ");
            AppendSingleException(sb, inner);
        }

        return sb.ToString();
    }

    private static void AppendSingleException(StringBuilder sb, Exception ex)
    {
        sb.Append(ex.GetType().Name).Append(": ").Append(ex.Message);

        if (ex is SocketException se)
        {
            sb.Append(" [SocketError=").Append(se.SocketErrorCode)
              .Append('(').Append((int)se.SocketErrorCode)
              .Append("), HResult=0x").Append(unchecked((uint)se.HResult).ToString("X8", CultureInfo.InvariantCulture))
              .Append(']');
            return;
        }

        if (ex is Win32Exception w32)
        {
            sb.Append(" [Win32=0x").Append(w32.NativeErrorCode.ToString("X", CultureInfo.InvariantCulture))
              .Append('/').Append(w32.NativeErrorCode)
              .Append(", HResult=0x").Append(unchecked((uint)w32.HResult).ToString("X8", CultureInfo.InvariantCulture))
              .Append(']');
            return;
        }

        var hr = ex.HResult;
        var uhr = unchecked((uint)hr);
        var hasWin32Hr = (uhr & 0xFFFF0000u) == 0x80070000u;
        var hasRawWin32 = hr is > 0 and <= 0xFFFF;

        if (hasWin32Hr || hasRawWin32)
        {
            var win32 = hasWin32Hr ? (hr & 0xFFFF) : hr;
            sb.Append(" [HResult=0x").Append(uhr.ToString("X8", CultureInfo.InvariantCulture))
              .Append(", Win32=0x").Append(win32.ToString("X", CultureInfo.InvariantCulture))
              .Append('/').Append(win32)
              .Append(']');
        }
        else if (ex is IOException && hr != 0)
        {
            sb.Append(" [HResult=0x").Append(uhr.ToString("X8", CultureInfo.InvariantCulture)).Append(']');
        }
    }

    private static void Write(string level, string message, Exception? ex)
    {
        try
        {
            var now = DateTime.Now;
            var day = now.ToString("yyyyMMdd", CultureInfo.InvariantCulture);
            var sb = new StringBuilder(message.Length + 48);
            sb.Append('[').Append(now.ToString("yyyy-MM-dd HH:mm:ss.fff", CultureInfo.InvariantCulture))
              .Append("] [").Append(level)
              .Append("] [T").Append(Environment.CurrentManagedThreadId).Append("] ")
              .Append(message);
            if (ex is not null)
                sb.Append(" | ").Append(FormatExceptionForLog(ex));

            Queue.Enqueue((day, sb.ToString()));
            if (Interlocked.Increment(ref _queuedCount) > MaxQueuedEntries)
            {
                if (Queue.TryDequeue(out _))
                    Interlocked.Decrement(ref _queuedCount);
            }

            if (Interlocked.CompareExchange(ref _wakeSignaled, 1, 0) == 0)
                WakeEvent.Set();
        }
        catch { /* 日志自身绝不影响应用 */ }
    }

    private static void WriterLoop()
    {
        while (true)
        {
            try
            {
                WakeEvent.WaitOne();
                Volatile.Write(ref _wakeSignaled, 0);
                DrainToDisk(timeoutMs: Timeout.Infinite);
            }
            catch
            {
                // 后台写线程永不退出
            }
        }
    }

    private static void DrainToDisk(int timeoutMs)
    {
        if (Queue.IsEmpty) return;

        var lockTaken = false;
        try
        {
            Monitor.TryEnter(WriteGate, timeoutMs, ref lockTaken);
            if (!lockTaken) return;

            var wroteAny = false;
            while (Queue.TryDequeue(out var entry))
            {
                Interlocked.Decrement(ref _queuedCount);
                try
                {
                    var w = EnsureWriterLocked(entry.Day);
                    w.WriteLine(entry.Line);
                    wroteAny = true;
                }
                catch
                {
                    CloseWriterLocked();
                }
            }

            if (wroteAny)
            {
                try { _writer?.Flush(); }
                catch { CloseWriterLocked(); }
            }
        }
        catch { /* 忽略日志刷盘异常 */ }
        finally
        {
            if (lockTaken)
                Monitor.Exit(WriteGate);
        }
    }

    private static StreamWriter EnsureWriterLocked(string day)
    {
        if (_writer is not null && day == _currentDay)
            return _writer;

        CloseWriterLocked();
        var path = Path.Combine(LogDir(), $"app_{day}.log");
        var fs = new FileStream(path, FileMode.Append, FileAccess.Write, FileShare.ReadWrite, bufferSize: 8192);
        _writer = new StreamWriter(fs, Utf8NoBom, bufferSize: 4096)
        {
            AutoFlush = false,
        };
        _currentDay = day;
        return _writer;
    }

    private static void CloseWriterLocked()
    {
        if (_writer is null) return;
        try { _writer.Flush(); } catch { }
        try { _writer.Dispose(); } catch { }
        _writer = null;
        _currentDay = string.Empty;
    }

    private static string LogDir()
    {
        lock (DirGate)
        {
            if (_dir is not null) return _dir;
            var dir = Path.Combine(AppContext.BaseDirectory, "Logs", "app");
            try
            {
                Directory.CreateDirectory(dir);
                var probe = Path.Combine(dir, ".probe");
                File.WriteAllText(probe, ""); File.Delete(probe);   // exe 旁可写性探测
            }
            catch
            {
                dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                    "SerialTool", "Logs", "app");
                Directory.CreateDirectory(dir);
            }
            _dir = dir;
            CleanupOld(dir);
            return dir;
        }
    }

    /// <summary>删除超过保留期的旧日志（尽力而为，失败忽略）。</summary>
    private static void CleanupOld(string dir)
    {
        try
        {
            var cutoff = DateTime.Now.AddDays(-RetentionDays);
            foreach (var f in Directory.EnumerateFiles(dir, "app_*.log"))
            {
                if (File.GetLastWriteTime(f) < cutoff)
                    File.Delete(f);
            }
        }
        catch { }
    }
}
