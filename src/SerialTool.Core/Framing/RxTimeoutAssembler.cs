namespace SerialTool.Core.Framing;

/// <summary>超时分帧合并后的单个接收数据块。</summary>
public sealed record RxPacket(DateTime Timestamp, byte[] Bytes);

/// <summary>
/// SSCOM 风格接收超时分帧聚合器（纯逻辑、线程安全）：
/// - timeoutMs &lt;= 0：关闭分帧，立即透传每包原始字节；
/// - timeoutMs &gt; 0：将短时间隔连续到达的分片合并为同一包（保留首片时间戳，按末片时间戳判定空闲超时），
///   当空闲达到 timeoutMs 或累计字节达到安全上限（默认 64KB）时输出合并后的 <see cref="RxPacket"/>。
/// </summary>
public sealed class RxTimeoutAssembler
{
    /// <summary>单包缓冲安全上限（64 KB），防止持续高速无空闲流导致内存无限增长。</summary>
    public const int DefaultMaxBufferBytes = 64 * 1024;

    private readonly object _sync = new();
    private readonly int _maxBufferBytes;
    private readonly List<byte[]> _chunks = new();
    private int _totalBytes;
    private DateTime? _firstTs;
    private DateTime _lastTs;

    public RxTimeoutAssembler(int maxBufferBytes = DefaultMaxBufferBytes)
    {
        if (maxBufferBytes <= 0)
            throw new ArgumentOutOfRangeException(nameof(maxBufferBytes), "缓冲上限必须大于 0");
        _maxBufferBytes = maxBufferBytes;
    }

    /// <summary>当前是否仍有未刷出的缓冲字节。</summary>
    public bool HasPending
    {
        get { lock (_sync) return _totalBytes > 0; }
    }

    /// <summary>当前缓冲区中累计字节数。</summary>
    public int PendingBytes
    {
        get { lock (_sync) return _totalBytes; }
    }

    /// <summary>
    /// 喂入新到达的一段原始字节：
    /// - timeoutMs &lt;= 0 时直接返回完整包（若有历史未刷出残片则一并拼接返回）；
    /// - timeoutMs &gt; 0 时，若上一批缓冲距本次 <paramref name="ts"/> 已超时，则立即返回上一批包并将本次字节置入新缓冲；
    ///   否则追加到当前缓冲，若累计达到安全上限则立即整包刷出，未达上限返回 null。
    /// </summary>
    public RxPacket? Feed(DateTime ts, byte[] bytes, int timeoutMs)
    {
        if (bytes is null || bytes.Length == 0)
            return null;

        lock (_sync)
        {
            if (timeoutMs <= 0)
            {
                if (_totalBytes == 0)
                    return new RxPacket(ts, bytes);

                AppendLocked(ts, bytes);
                return FlushLocked();
            }

            // 上一批残片与本次到达之间已经超过超时阈值 → 先提交上一批，再缓存本次
            if (_totalBytes > 0 && (ts - _lastTs).TotalMilliseconds >= timeoutMs)
            {
                var prev = FlushLocked();
                AppendLocked(ts, bytes);
                return prev;
            }

            AppendLocked(ts, bytes);
            if (_totalBytes >= _maxBufferBytes)
                return FlushLocked();

            return null;
        }
    }

    /// <summary>
    /// 轮询检查当前缓冲是否已满足空闲超时（(now - lastTs) &gt;= timeoutMs）或达到安全上限，满足则刷出合并包。
    /// </summary>
    public RxPacket? FlushIfDue(DateTime now, int timeoutMs)
    {
        lock (_sync)
        {
            if (_totalBytes == 0)
                return null;

            if (timeoutMs <= 0 ||
                _totalBytes >= _maxBufferBytes ||
                (now - _lastTs).TotalMilliseconds >= timeoutMs)
            {
                return FlushLocked();
            }

            return null;
        }
    }

    /// <summary>无条件刷出当前全部缓冲字节（用于关闭连接、关闭超时分帧、切换配置等场景）。</summary>
    public RxPacket? FlushAll()
    {
        lock (_sync)
        {
            return _totalBytes == 0 ? null : FlushLocked();
        }
    }

    /// <summary>清空尚未刷出的缓冲数据（用于用户点击清空接收区）。</summary>
    public void Clear()
    {
        lock (_sync)
        {
            _chunks.Clear();
            _totalBytes = 0;
            _firstTs = null;
            _lastTs = default;
        }
    }

    private void AppendLocked(DateTime ts, byte[] bytes)
    {
        if (_chunks.Count == 0)
            _firstTs = ts;
        _lastTs = ts;
        _chunks.Add(bytes);
        _totalBytes += bytes.Length;
    }

    private RxPacket FlushLocked()
    {
        var ts = _firstTs ?? _lastTs;
        byte[] merged;
        if (_chunks.Count == 1)
        {
            merged = new byte[_chunks[0].Length];
            Buffer.BlockCopy(_chunks[0], 0, merged, 0, merged.Length);
        }
        else
        {
            merged = new byte[_totalBytes];
            int offset = 0;
            foreach (var chunk in _chunks)
            {
                Buffer.BlockCopy(chunk, 0, merged, offset, chunk.Length);
                offset += chunk.Length;
            }
        }

        _chunks.Clear();
        _totalBytes = 0;
        _firstTs = null;
        _lastTs = default;
        return new RxPacket(ts, merged);
    }
}
