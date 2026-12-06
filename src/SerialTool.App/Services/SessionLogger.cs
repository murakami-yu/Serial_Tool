using System.IO;
using System.Text;

namespace SerialTool.App.Services;

/// <summary>
/// 会话日志：将持续到达的收发数据行写入 txt 文件。
/// 采用 16KB 缓冲批量写入（FlushRx 每批末尾单次 Flush，Stop/Close/Dispose 必刷盘），消除高频逐行系统调用。
/// 内部锁防护读线程写入与 UI 线程关闭的竞态（终端会话日志在读线程实时写入）。
/// </summary>
public sealed class SessionLogger : IDisposable
{
    private static readonly UTF8Encoding Utf8NoBom = new(encoderShouldEmitUTF8Identifier: false);

    private readonly object _gate = new();
    private StreamWriter? _writer;

    /// <summary>当前是否处于写入状态。</summary>
    public bool IsActive { get { lock (_gate) return _writer is not null; } }

    /// <summary>当前日志文件路径（未开启时为 null）。</summary>
    public string? FilePath { get; private set; }

    /// <summary>打开（或切换）日志文件；<paramref name="append"/> 默认 true 兼容终端追加模式，主调试会话传 false 保证独立新文件。</summary>
    public void Open(string path, bool append = true)
    {
        Close();
        var dir = System.IO.Path.GetDirectoryName(path);
        if (!string.IsNullOrEmpty(dir))
            Directory.CreateDirectory(dir);
        lock (_gate)
        {
            _writer = new StreamWriter(path, append: append, Utf8NoBom, bufferSize: 16_384)
            {
                AutoFlush = false,
            };
            FilePath = path;
        }
    }

    /// <summary>立即刷新缓冲到磁盘（供主会话每批末尾单次调用）。</summary>
    public void Flush()
    {
        lock (_gate)
        {
            try { _writer?.Flush(); }
            catch { /* 忽略退出期 I/O 异常 */ }
        }
    }

    /// <summary>写入一行（缓冲写入，调用方在批次末尾调用 <see cref="Flush"/> 一次性落盘）。</summary>
    public void WriteLine(string line)
    {
        lock (_gate)
            _writer?.WriteLine(line);
    }

    /// <summary>写入原始文本（不追加换行；独立终端字节流在后台线程按块实时刷盘）。</summary>
    public void Write(string text)
    {
        lock (_gate)
        {
            if (_writer is null) return;
            _writer.Write(text);
            _writer.Flush();
        }
    }

    /// <summary>停止并关闭日志文件（与 <see cref="Close"/> 等价）。</summary>
    public void Stop() => Close();

    /// <summary>关闭日志文件，幂等，关闭前确保刷盘。</summary>
    public void Close()
    {
        lock (_gate)
        {
            if (_writer is null) return;
            try { _writer.Flush(); } catch { /* 忽略 */ }
            try { _writer.Dispose(); } catch { /* 忽略 */ }
            _writer = null;
        }
    }

    public void Dispose() => Close();
}
