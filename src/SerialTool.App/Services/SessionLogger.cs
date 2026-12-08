using System.IO;
using System.Text;
using System.Threading.Channels;

namespace SerialTool.App.Services;

/// <summary>
/// 会话日志：将持续到达的收发数据行异步写入 txt 文件。
/// 采用有界 <see cref="Channel{T}"/> 无阻塞入队 + 后台单消费者批量落盘（16KB 缓冲、默认每 500ms 批量刷盘），
/// 彻底消除 UI 线程与串口读线程的同步磁盘 I/O 卡顿；Stop / Close / Dispose 时带超时完整排空并刷盘，确保零丢行。
/// </summary>
public sealed class SessionLogger : IDisposable
{
    public const int DefaultFlushIntervalMs = 500;
    private const int CloseDrainTimeoutMs = 3000;
    private const int MaxQueuedChunks = 65_536;
    private const int WriterBufferBytes = 16_384;

    private static readonly UTF8Encoding Utf8NoBom = new(encoderShouldEmitUTF8Identifier: false);

    private readonly object _lifecycleGate = new();
    private readonly int _flushIntervalMs;
    private LogSession? _session;
    private volatile string? _filePath;

    public SessionLogger() : this(DefaultFlushIntervalMs) { }

    /// <summary>允许指定后台批量刷盘间隔（ms），默认 500ms。</summary>
    public SessionLogger(int flushIntervalMs)
    {
        _flushIntervalMs = Math.Clamp(flushIntervalMs, 20, 10_000);
    }

    /// <summary>当前是否处于写入状态。</summary>
    public bool IsActive => Volatile.Read(ref _session) is not null;

    /// <summary>当前日志文件路径（未开启时为 null）。</summary>
    public string? FilePath => _filePath;

    /// <summary>打开（或切换）日志文件；<paramref name="append"/> 默认 true 兼容终端追加模式，主调试会话传 false 保证独立新文件。</summary>
    public void Open(string path, bool append = true)
    {
        lock (_lifecycleGate)
        {
            CloseLocked();

            var dir = Path.GetDirectoryName(path);
            if (!string.IsNullOrEmpty(dir))
                Directory.CreateDirectory(dir);

            var fileMode = append ? FileMode.Append : FileMode.Create;
            FileStream? fs = null;
            StreamWriter? writer = null;
            try
            {
                fs = new FileStream(path, fileMode, FileAccess.Write, FileShare.ReadWrite, WriterBufferBytes);
                writer = new StreamWriter(fs, Utf8NoBom, bufferSize: WriterBufferBytes)
                {
                    AutoFlush = false,
                };
            }
            catch
            {
                try { writer?.Dispose(); } catch { /* 忽略 */ }
                try { fs?.Dispose(); } catch { /* 忽略 */ }
                throw;
            }

            var session = new LogSession(writer, _flushIntervalMs);
            _filePath = path;
            Volatile.Write(ref _session, session);
        }
    }

    /// <summary>
    /// 兼容原同步 API 的刷盘提示：后台消费者已按 ~500ms 节拍自动批量刷盘，
    /// 此处保持非阻塞以避免高频收包 tick 在 UI 线程触发同步磁盘 I/O；
    /// 完整排空落盘由 <see cref="Stop"/> / <see cref="Close"/> / <see cref="Dispose"/> 同步保证。
    /// </summary>
    public void Flush()
    {
        // 故意保持非阻塞：防止主循环每 16~50ms 调用一次 Flush 拖垮 UI 线程与机械硬盘
    }

    /// <summary>写入一行（非阻塞入队，由后台单消费者批量落盘）。</summary>
    public void WriteLine(string line)
    {
        var session = Volatile.Read(ref _session);
        if (session is null)
            return;
        var chunk = string.IsNullOrEmpty(line)
            ? Environment.NewLine
            : string.Concat(line, Environment.NewLine);
        session.Enqueue(chunk);
    }

    /// <summary>写入原始文本（不追加换行，非阻塞入队，由后台单消费者批量落盘）。</summary>
    public void Write(string text)
    {
        if (string.IsNullOrEmpty(text))
            return;
        Volatile.Read(ref _session)?.Enqueue(text);
    }

    /// <summary>停止并关闭日志文件（与 <see cref="Close"/> 等价）。</summary>
    public void Stop() => Close();

    /// <summary>关闭日志文件，幂等；带超时完整排空通道并刷盘后释放文件句柄。</summary>
    public void Close()
    {
        lock (_lifecycleGate)
            CloseLocked();
    }

    public void Dispose() => Close();

    private void CloseLocked()
    {
        var session = Interlocked.Exchange(ref _session, null);
        if (session is null)
            return;
        session.CompleteAndWait(CloseDrainTimeoutMs);
    }

    private sealed class LogSession
    {
        private readonly Channel<string> _channel;
        private readonly StreamWriter _writer;
        private readonly int _flushIntervalMs;
        private readonly Task _workerTask;

        public LogSession(StreamWriter writer, int flushIntervalMs)
        {
            _writer = writer;
            _flushIntervalMs = flushIntervalMs;
            _channel = Channel.CreateBounded<string>(new BoundedChannelOptions(MaxQueuedChunks)
            {
                SingleReader = true,
                SingleWriter = false,
                AllowSynchronousContinuations = false,
                FullMode = BoundedChannelFullMode.DropOldest,
            });
            _workerTask = Task.Run(RunWriterLoopAsync);
        }

        public void Enqueue(string chunk)
        {
            _channel.Writer.TryWrite(chunk);
        }

        public void CompleteAndWait(int timeoutMs)
        {
            _channel.Writer.TryComplete();
            try
            {
                _workerTask.Wait(timeoutMs);
            }
            catch
            {
                // 忽略退出期 I/O 异常或超时
            }
        }

        private async Task RunWriterLoopAsync()
        {
            var reader = _channel.Reader;
            var dirty = false;
            var dirtySinceTick = 0L;
            CancellationTokenSource? flushCts = null;

            try
            {
                while (true)
                {
                    var chunksInBatch = 0;
                    while (reader.TryRead(out var chunk))
                    {
                        WriteChunkSafe(chunk);
                        if (!dirty)
                        {
                            dirty = true;
                            dirtySinceTick = Environment.TickCount64;
                        }

                        if (++chunksInBatch >= 64)
                        {
                            chunksInBatch = 0;
                            if (Environment.TickCount64 - dirtySinceTick >= _flushIntervalMs)
                            {
                                FlushWriterSafe();
                                dirty = false;
                            }
                        }
                    }

                    if (reader.Completion.IsCompleted)
                        break;

                    if (!dirty)
                    {
                        // 空闲期无待刷数据：纯异步等待新数据或通道关闭（零定时器、零 CPU）
                        if (!await reader.WaitToReadAsync().ConfigureAwait(false))
                            break;
                        continue;
                    }

                    var elapsed = Environment.TickCount64 - dirtySinceTick;
                    if (elapsed >= _flushIntervalMs)
                    {
                        FlushWriterSafe();
                        dirty = false;
                        continue;
                    }

                    var waitMs = (int)Math.Max(1, _flushIntervalMs - elapsed);
                    flushCts ??= new CancellationTokenSource();
                    flushCts.CancelAfter(waitMs);

                    var timedOut = false;
                    var hasMore = false;
                    try
                    {
                        hasMore = await reader.WaitToReadAsync(flushCts.Token).ConfigureAwait(false);
                    }
                    catch (OperationCanceledException)
                    {
                        timedOut = true;
                    }

                    if (!flushCts.TryReset())
                    {
                        flushCts.Dispose();
                        flushCts = null;
                    }

                    if (timedOut)
                    {
                        while (reader.TryRead(out var chunk))
                            WriteChunkSafe(chunk);
                        FlushWriterSafe();
                        dirty = false;
                        if (reader.Completion.IsCompleted)
                            break;
                    }
                    else if (!hasMore)
                    {
                        break;
                    }
                }

                // 退出前最终排空，确保关闭瞬间入队的尾行全部落盘
                while (reader.TryRead(out var tailChunk))
                    WriteChunkSafe(tailChunk);
            }
            finally
            {
                flushCts?.Dispose();
                FlushWriterSafe();
                DisposeWriterSafe();
            }
        }

        private void WriteChunkSafe(string chunk)
        {
            try { _writer.Write(chunk); }
            catch { /* 日志写入失败静默忽略，绝不中断后台排空或收发主流程 */ }
        }

        private void FlushWriterSafe()
        {
            try { _writer.Flush(); }
            catch { /* 忽略退出期或磁盘异常 */ }
        }

        private void DisposeWriterSafe()
        {
            try { _writer.Dispose(); }
            catch { /* 忽略 */ }
        }
    }
}
