namespace SerialTool.Core.Framing;

/// <summary>
/// 主终端单次原始字节到达时的分帧换行判定结果。
/// </summary>
/// <param name="BreakBefore">本次字节入队终端前，是否需要先为已跨过超时阈值的上一帧补发 <c>\r\n</c>。</param>
/// <param name="BreakAfter">本次字节入队终端后，是否因单包达到缓冲安全上限而立即补发 <c>\r\n</c>。</param>
public readonly record struct TerminalBreakDecision(bool BreakBefore, bool BreakAfter);

/// <summary>
/// 主连接终端视图分帧换行同步状态机（纯逻辑，由调用方在轻量串行锁内调用以保证字节流与换行严格保序）：
/// <list type="bullet">
/// <item><description>超时分帧模式（非 SSH 且 <c>timeoutMs &gt; 0</c>）：与 <see cref="RxTimeoutAssembler"/> 保持一致的分帧边界——原始字节 0ms 实时上屏，同帧短间隔分片不拆行，达到空闲超时（或下一包跨超时到达前）仅当帧末尾非 <c>\n</c> 时补发一次换行；</description></item>
/// <item><description>协议解析模式（非 SSH 且启用模板解析）：配合 <see cref="OnRawBytesForParser"/> 与 <see cref="OnFrameEmitted"/>，在成帧末尾非 <c>\n</c> 且当前行存在未换行字节时补发一次换行，避免粘包多帧或自带 <c>\r\n</c>/<c>\n</c> 报文产生多余空行。</description></item>
/// </list>
/// </summary>
public sealed class TerminalFrameBreakTracker
{
    private readonly int _maxBufferBytes;
    private bool _pendingTimeoutBreak;
    private bool _hasUnbrokenBytes;
    private int _bufferedBytes;
    private DateTime _lastRxTime;

    public TerminalFrameBreakTracker(int maxBufferBytes = RxTimeoutAssembler.DefaultMaxBufferBytes)
    {
        if (maxBufferBytes <= 0)
            throw new ArgumentOutOfRangeException(nameof(maxBufferBytes), "缓冲上限必须大于 0");
        _maxBufferBytes = maxBufferBytes;
    }

    /// <summary>当前是否存在等待超时到达后补发换行的未结帧。</summary>
    public bool HasPendingTimeoutBreak => _pendingTimeoutBreak;

    /// <summary>当前终端行是否存在尚未以换行符结束的接收字节。</summary>
    public bool HasUnbrokenLine => _hasUnbrokenBytes;

    /// <summary>最近一次接收分片的时间戳。</summary>
    public DateTime LastRxTime => _lastRxTime;

    /// <summary>当前超时分帧周期内累计字节数。</summary>
    public int BufferedBytes => _bufferedBytes;

    /// <summary>
    /// 超时分帧路径下新到达一段原始字节时推进状态：
    /// 若上一帧距本次 <paramref name="ts"/> 已达到 <paramref name="timeoutMs"/> 且上一帧末尾非 <c>\n</c>，
    /// 返回 <c>BreakBefore = true</c> 以便调用方先补发换行再输出本次字节。
    /// </summary>
    public TerminalBreakDecision OnDataReceived(
        DateTime ts,
        ReadOnlySpan<byte> bytes,
        int timeoutMs,
        bool enabled = true)
    {
        if (!enabled)
        {
            Reset();
            return default;
        }

        if (bytes.IsEmpty)
            return default;

        if (timeoutMs <= 0)
        {
            Reset();
            return default;
        }

        var breakBefore = false;
        if (_bufferedBytes > 0 && (ts - _lastRxTime).TotalMilliseconds >= timeoutMs)
        {
            breakBefore = _pendingTimeoutBreak;
            _bufferedBytes = 0;
            _pendingTimeoutBreak = false;
            _hasUnbrokenBytes = false;
        }

        _lastRxTime = ts;
        _bufferedBytes += bytes.Length;

        var needBreak = bytes[^1] != (byte)'\n';
        _pendingTimeoutBreak = needBreak;
        _hasUnbrokenBytes = needBreak;

        var breakAfter = false;
        if (_bufferedBytes >= _maxBufferBytes)
        {
            breakAfter = _pendingTimeoutBreak;
            _bufferedBytes = 0;
            _pendingTimeoutBreak = false;
            _hasUnbrokenBytes = false;
        }

        return new TerminalBreakDecision(breakBefore, breakAfter);
    }

    /// <summary>
    /// 定时轮询检查当前未结帧是否已达到空闲超时（与 <see cref="RxTimeoutAssembler.FlushIfDue"/> 同步调用）。
    /// </summary>
    public bool FlushIfDue(DateTime now, int timeoutMs, bool enabled = true)
    {
        if (!enabled)
        {
            Reset();
            return false;
        }

        if (_bufferedBytes == 0)
            return false;

        if (timeoutMs <= 0)
        {
            Reset();
            return false;
        }

        if (_bufferedBytes >= _maxBufferBytes || (now - _lastRxTime).TotalMilliseconds >= timeoutMs)
        {
            var emit = _pendingTimeoutBreak;
            _bufferedBytes = 0;
            _pendingTimeoutBreak = false;
            _hasUnbrokenBytes = false;
            return emit;
        }

        return false;
    }

    /// <summary>
    /// 协议帧解析路径下记录本次旁路上屏的原始字节末尾状态（供后续 <see cref="OnFrameEmitted"/> 判定是否需要补发换行）。
    /// </summary>
    public void OnRawBytesForParser(ReadOnlySpan<byte> bytes, bool enabled = true)
    {
        if (!enabled)
        {
            Reset();
            return;
        }

        _pendingTimeoutBreak = false;
        _bufferedBytes = 0;
        if (!bytes.IsEmpty)
            _hasUnbrokenBytes = bytes[^1] != (byte)'\n';
    }

    /// <summary>
    /// 协议帧解析器吐出一帧时调用：若启用且该帧末尾非 <c>\n</c> 且当前终端行仍有未换行输出，返回 <c>true</c> 并清零行状态。
    /// </summary>
    public bool OnFrameEmitted(ReadOnlySpan<byte> frameRaw, bool enabled = true)
    {
        if (!enabled)
        {
            Reset();
            return false;
        }

        _pendingTimeoutBreak = false;
        _bufferedBytes = 0;
        if (frameRaw.IsEmpty)
            return false;

        if (frameRaw[^1] == (byte)'\n')
        {
            _hasUnbrokenBytes = false;
            return false;
        }

        if (!_hasUnbrokenBytes)
            return false;

        _hasUnbrokenBytes = false;
        return true;
    }

    /// <summary>
    /// 收尾冲刷（用于断开连接、热切换端口/模式、开启协议解析或关闭超时分帧前）：
    /// 若存在挂起的未换行超时帧则返回 <c>true</c> 补发一次换行，并清零全部状态。
    /// </summary>
    public bool FlushAll(bool enabled = true)
    {
        if (!enabled)
        {
            Reset();
            return false;
        }

        var emit = _pendingTimeoutBreak;
        Reset();
        return emit;
    }

    /// <summary>无条件重置所有挂起换行状态（不触发换行，用于清空接收区或连接关闭复位）。</summary>
    public void Reset()
    {
        _pendingTimeoutBreak = false;
        _hasUnbrokenBytes = false;
        _bufferedBytes = 0;
        _lastRxTime = default;
    }
}
