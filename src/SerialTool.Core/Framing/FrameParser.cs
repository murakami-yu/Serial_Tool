using System.Runtime.InteropServices;
using SerialTool.Core.Checksum;

namespace SerialTool.Core.Framing;

/// <summary>解析出的一帧（含错误帧）。</summary>
/// <param name="Ts">时间戳。</param>
/// <param name="Raw">帧原始字节（错误帧为当前候选段）。</param>
/// <param name="Ok">校验/帧尾是否通过。</param>
/// <param name="Error">失败原因（Ok=true 时为空）。</param>
/// <param name="TemplateName">来源模板名（多模板仲裁时区分）。</param>
/// <param name="CommandOffset">命令域在 Raw 中的偏移（无命令域为 -1）。</param>
/// <param name="PayloadOffset">数据域在 Raw 中的偏移。</param>
/// <param name="PayloadLength">数据域长度。</param>
public sealed record ParsedFrame(
    DateTime Ts,
    byte[] Raw,
    bool Ok,
    string Error,
    string TemplateName,
    int CommandOffset,
    int PayloadOffset,
    int PayloadLength);

/// <summary>单模板解析尝试结果。</summary>
internal enum ParseStatus
{
    /// <summary>结构完整（校验可能通过或失败），TotalLen 有效（含帧前杂波）。</summary>
    Frame,

    /// <summary>结构可匹配但字节不足，等待更多数据。</summary>
    NeedMore,

    /// <summary>结构不匹配（无帧头/长度超限/固定字段不匹配），本模板放弃。</summary>
    Mismatch,
}

internal enum CompiledFieldKind : byte
{
    Data = 0,
    Cmd = 1,
    Addr = 2,
    Fixed = 3,
    Length = 4,
}

internal enum CompiledLengthScope : byte
{
    Payload = 0,
    CmdAndPayload = 1,
    Total = 2,
}

internal enum CompiledChecksumScope : byte
{
    All = 0,
    AfterHeader = 1,
    Payload = 2,
}

internal readonly record struct TryResult(
    ParseStatus Status,
    int TotalLen,
    bool CheckOk,
    int CommandOffset,
    int PayloadOffset,
    int PayloadLength,
    int GarbageLen = 0,
    int FrameLen = 0)
{
    internal static readonly TryResult NeedMore = new(ParseStatus.NeedMore, 0, false, 0, 0, 0);
    internal static readonly TryResult Mismatch = new(ParseStatus.Mismatch, 0, false, 0, 0, 0);
}

internal readonly record struct CompiledField(
    FrameField Field,
    CompiledFieldKind Kind,
    CompiledLengthScope LengthScope,
    byte[] MatchBytes);

/// <summary>预编译协议模板：构造解析器时一次性解析帧头/帧尾/固定匹配 HEX、校验与作用域枚举，消除热循环字符串分支与重复解析。</summary>
internal sealed class CompiledTemplate
{
    public FrameTemplate Template { get; }
    public byte[] Header { get; }
    public byte[] Footer { get; }
    public ChecksumAlgorithm ChecksumAlg { get; }
    public int ChecksumSize { get; }
    public bool ReverseChecksum { get; }
    public CompiledChecksumScope ChecksumScope { get; }
    public string FramingMode { get; }
    public int TimeoutMs { get; }
    public bool IsTimeoutMode { get; }
    public bool EffectiveUseLength { get; }
    public bool EffectiveScanToFooter { get; }
    public CompiledField[] Fields { get; }
    public int CmdBytesTotal { get; }
    public int NonDataBytesTotal { get; }
    public int AfterDataBytesTotal { get; }
    public int MaxFrameLength => Template.MaxFrameLength;

    public CompiledTemplate(FrameTemplate template)
    {
        Template = template;
        Header = FrameParser.ParseHex(template.Header);
        Footer = FrameParser.ParseHex(template.Footer);
        ChecksumAlg = template.ChecksumAlg;
        ChecksumSize = Checksums.SizeOf(ChecksumAlg);
        ReverseChecksum = ChecksumSize > 1 && template.ChecksumBigEndian != Checksums.WireIsBigEndian(ChecksumAlg);
        ChecksumScope = FrameParser.ParseChecksumScope(template.ChecksumScope);
        FramingMode = string.IsNullOrEmpty(template.FramingMode) ? "length" : template.FramingMode;
        TimeoutMs = template.TimeoutMs > 0 ? template.TimeoutMs : 20;
        IsTimeoutMode = FramingMode == "timeout";

        var fields = new CompiledField[template.Fields.Count];
        var cmdTotal = 0;
        var nonDataTotal = 0;
        var afterDataTotal = 0;
        var seenData = false;
        var hasLengthField = false;
        var dataScanFlag = false;

        for (var i = 0; i < template.Fields.Count; i++)
        {
            var f = template.Fields[i];
            var kind = FrameParser.ParseFieldKind(f.Kind);
            var lenScope = FrameParser.ParseLengthScope(f.LengthScope);
            var match = string.IsNullOrWhiteSpace(f.MatchHex)
                ? Array.Empty<byte>()
                : FrameParser.ParseHex(f.MatchHex);
            fields[i] = new CompiledField(f, kind, lenScope, match);

            if (kind == CompiledFieldKind.Data)
            {
                seenData = true;
                dataScanFlag = f.ScanToFooter;
            }
            else
            {
                nonDataTotal += f.Size;
                if (kind == CompiledFieldKind.Cmd) cmdTotal += f.Size;
                if (kind == CompiledFieldKind.Length) hasLengthField = true;
                if (seenData) afterDataTotal += f.Size;
            }
        }

        Fields = fields;
        CmdBytesTotal = cmdTotal;
        NonDataBytesTotal = nonDataTotal;
        AfterDataBytesTotal = afterDataTotal;

        // FramingMode 为 fixed / footer / timeout 时严格按定界模式语义解析，不被旧 JSON 残留 length 段覆盖；
        // FramingMode 为 length（含旧版缺省值）时若无 length 段则兼容按 data.ScanToFooter 或定长解析。
        EffectiveUseLength = FramingMode == "length" && hasLengthField;
        EffectiveScanToFooter = Footer.Length > 0 && (
            FramingMode == "footer" ||
            (FramingMode == "length" && !hasLengthField && dataScanFlag));
    }
}

/// <summary>
/// 单模板流式解析器：字节流喂入，自动处理粘包/半包/前导杂波/假帧头/校验失败重同步。
/// v2 字段链模型：支持 addr/cmd/fixed/length/data、LengthScope+LengthOffset、ChecksumScope、
/// 帧尾扫描、超时分帧与校验字节序可配；内部使用预编译模板与头索引游标避免热循环分配与 O(N²) 移位。
/// </summary>
public sealed class FrameParser
{
    private const int CompactThreshold = 4096;

    private readonly CompiledTemplate _ct;
    private readonly List<byte> _buf = new(1024);
    private int _head;
    private DateTime _lastFeedTime;
    private bool _hasLastFeedTime;

    /// <summary>解析出一帧（成功或失败），解析线程同步触发。</summary>
    public event Action<ParsedFrame>? FrameEmitted;

    /// <summary>未成帧被丢弃的字节数。</summary>
    public long DroppedBytes { get; private set; }

    public FrameParser(FrameTemplate template)
    {
        ArgumentNullException.ThrowIfNull(template);
        template.Validate();
        _ct = new CompiledTemplate(template);
    }

    private int Available => _buf.Count - _head;

    private ReadOnlySpan<byte> CurrentSpan()
        => CollectionsMarshal.AsSpan(_buf).Slice(_head);

    private void Consume(int count)
    {
        if (count <= 0) return;
        _head += count;
        if (_head >= _buf.Count)
        {
            _buf.Clear();
            _head = 0;
        }
        else if (_head >= CompactThreshold || _head * 2 >= _buf.Count)
        {
            _buf.RemoveRange(0, _head);
            _head = 0;
        }
    }

    /// <summary>喂入一段原始字节（粘包/半包随意，默认取当前 UTC 时间用于超时分帧）。</summary>
    public void Feed(ReadOnlySpan<byte> data) => Feed(data, DateTime.UtcNow);

    /// <summary>喂入一段原始字节并附带时间戳（支持超时分帧模板在包间隔 ≥ TimeoutMs 时先结算前帧）。</summary>
    public void Feed(ReadOnlySpan<byte> data, DateTime now)
    {
        if (_ct.IsTimeoutMode && Available > 0 && _hasLastFeedTime &&
            (now - _lastFeedTime).TotalMilliseconds >= _ct.TimeoutMs)
        {
            FlushTimeoutCore();
        }

        if (!data.IsEmpty)
        {
            _buf.AddRange(data);
            _lastFeedTime = now;
            _hasLastFeedTime = true;
        }

        if (_ct.IsTimeoutMode)
        {
            TrimLeadingGarbageForTimeout();
            if (Available >= _ct.MaxFrameLength)
                FlushTimeoutCore();
            return;
        }

        while (Available > 0)
        {
            var span = CurrentSpan();
            var r = TryParse(_ct, span);
            switch (r.Status)
            {
                case ParseStatus.Frame:
                {
                    var candidate = span.Slice(r.GarbageLen, r.FrameLen);
                    var raw = candidate.ToArray();
                    var err = r.CheckOk ? string.Empty : BuildVerifyError(_ct, raw, r.PayloadOffset, r.PayloadLength);
                    DroppedBytes += r.GarbageLen;
                    Consume(r.TotalLen);
                    FrameEmitted?.Invoke(new ParsedFrame(DateTime.Now, raw, r.CheckOk, err,
                        _ct.Template.Name, r.CommandOffset, r.PayloadOffset, r.PayloadLength));
                    break;
                }

                case ParseStatus.NeedMore:
                    // 帧头之前的杂波对本模板必然无用，安全裁剪
                    var idx = span.IndexOf(_ct.Header.AsSpan());
                    if (idx > 0)
                    {
                        DroppedBytes += idx;
                        Consume(idx);
                    }
                    return;

                default: // Mismatch
                    idx = span.IndexOf(_ct.Header.AsSpan());
                    if (idx < 0)
                    {
                        var keep = _ct.Header.Length - 1;
                        if (span.Length > keep)
                        {
                            var drop = span.Length - keep;
                            DroppedBytes += drop;
                            Consume(drop);
                        }
                        return;
                    }
                    if (idx > 0)
                    {
                        DroppedBytes += idx;
                        Consume(idx);
                    }
                    // 帧头在 0 但结构 Mismatch（长度超限/固定匹配失败等）→ 假帧头回退 1 字节
                    DroppedBytes++;
                    Consume(1);
                    break;
            }
        }
    }

    /// <summary>检查超时分帧模板是否满足空闲超时窗口，满足则冲刷并结算当前缓冲为帧。</summary>
    public void FlushTimeout(DateTime now)
    {
        if (!_ct.IsTimeoutMode || Available == 0 || !_hasLastFeedTime)
            return;
        if ((now - _lastFeedTime).TotalMilliseconds < _ct.TimeoutMs)
            return;
        FlushTimeoutCore();
    }

    /// <summary>清空缓冲与超时状态。</summary>
    public void Reset()
    {
        _buf.Clear();
        _head = 0;
        _hasLastFeedTime = false;
    }

    private void TrimLeadingGarbageForTimeout()
    {
        var span = CurrentSpan();
        if (span.IsEmpty) return;

        var idx = span.IndexOf(_ct.Header.AsSpan());
        if (idx < 0)
        {
            var keep = _ct.Header.Length - 1;
            if (span.Length > keep)
            {
                var drop = span.Length - keep;
                DroppedBytes += drop;
                Consume(drop);
            }
            return;
        }
        if (idx > 0)
        {
            DroppedBytes += idx;
            Consume(idx);
        }
    }

    private void FlushTimeoutCore()
    {
        while (Available > 0)
        {
            var span = CurrentSpan();
            var r = TryParseTimeout(_ct, span);
            if (r.Status == ParseStatus.Frame)
            {
                var raw = span.Slice(r.GarbageLen, r.FrameLen).ToArray();
                var err = r.CheckOk ? string.Empty : BuildVerifyError(_ct, raw, r.PayloadOffset, r.PayloadLength);
                DroppedBytes += r.GarbageLen;
                Consume(r.TotalLen);
                FrameEmitted?.Invoke(new ParsedFrame(DateTime.Now, raw, r.CheckOk, err,
                    _ct.Template.Name, r.CommandOffset, r.PayloadOffset, r.PayloadLength));
            }
            else
            {
                DroppedBytes += span.Length;
                Consume(span.Length);
            }
        }
        _hasLastFeedTime = false;
    }

    // ---------- 核心结构解析（纯函数：零堆分配 Span 试探，多模板仲裁共用） ----------

    /// <summary>
    /// 对缓冲按预编译模板组帧尝试（零分配纯函数）。
    /// 帧头可不在缓冲 0 位：TotalLen = GarbageLen + FrameLen，成帧字节位于 span.Slice(GarbageLen, FrameLen)。
    /// Frame=结构完整（CheckOk 指示校验）；NeedMore=数据不足；Mismatch=本模板放弃。
    /// </summary>
    internal static TryResult TryParse(CompiledTemplate ct, ReadOnlySpan<byte> span, bool allowResyncProbe = true)
    {
        var header = ct.Header;
        var footer = ct.Footer;
        var ckSize = ct.ChecksumSize;

        var start = span.IndexOf(header.AsSpan());
        if (start < 0) return TryResult.Mismatch;

        var offset = start + header.Length;
        var cmdOffset = -1;
        var payOffset = -1;
        var payLen = -1;
        var hasLength = false;

        foreach (var cf in ct.Fields)
        {
            var f = cf.Field;
            switch (cf.Kind)
            {
                case CompiledFieldKind.Cmd:
                    if (span.Length < offset + f.Size) return TryResult.NeedMore;
                    if (!MatchFieldBytes(span, offset, f.Size, cf.MatchBytes)) return TryResult.Mismatch;
                    if (cmdOffset < 0) cmdOffset = offset - start;
                    offset += f.Size;
                    break;

                case CompiledFieldKind.Addr:
                case CompiledFieldKind.Fixed:
                    if (span.Length < offset + f.Size) return TryResult.NeedMore;
                    if (!MatchFieldBytes(span, offset, f.Size, cf.MatchBytes)) return TryResult.Mismatch;
                    offset += f.Size;
                    break;

                case CompiledFieldKind.Length:
                {
                    if (span.Length < offset + f.Size) return TryResult.NeedMore;
                    if (!ct.EffectiveUseLength)
                    {
                        // fixed / footer 模式下忽略旧 JSON 残留 length 段的长度语义，按固定宽度推进
                        offset += f.Size;
                        break;
                    }

                    // long 累加：4 字节域最高位置位时 int 会溢出为负（v > MaxFrameLength 拦不住负值，
                    // 后续 offset += payLen 回退再切片负长度即抛异常——线路噪声可远程触发崩溃）
                    var v = 0L;
                    for (var i = 0; i < f.Size; i++)
                        v = f.BigEndian ? (v << 8) | span[offset + i] : v | ((long)span[offset + i] << (8 * i));

                    var maxReasonable = (long)ct.MaxFrameLength + Math.Abs((long)f.LengthOffset) + 4096L;
                    if (v > maxReasonable) return TryResult.Mismatch; // 假帧头

                    var scopeLen = v + f.LengthOffset;
                    var computedPayLen = cf.LengthScope switch
                    {
                        CompiledLengthScope.CmdAndPayload => scopeLen - ct.CmdBytesTotal,
                        CompiledLengthScope.Total => scopeLen - (header.Length + ct.NonDataBytesTotal + ckSize + footer.Length),
                        _ => scopeLen,
                    };

                    if (computedPayLen < 0 || computedPayLen > ct.MaxFrameLength)
                        return TryResult.Mismatch; // 假帧头

                    payLen = (int)computedPayLen;
                    hasLength = true;
                    offset += f.Size;
                    break;
                }

                case CompiledFieldKind.Data when ct.EffectiveScanToFooter:
                    return TryScanToFooter(ct, span, start, offset, cmdOffset, allowResyncProbe);

                case CompiledFieldKind.Data:
                    payLen = hasLength ? payLen : f.DataFixedSize;
                    payOffset = offset - start;
                    if (payLen < 0 || payLen > ct.MaxFrameLength) return TryResult.Mismatch;
                    offset += payLen;
                    break;
            }
        }

        if (payOffset < 0)
        {
            payOffset = offset - start; // 无数据域：空 payload
            payLen = 0;
        }

        var totalRel = offset - start + ckSize + footer.Length;
        if (totalRel > ct.MaxFrameLength) return TryResult.Mismatch;
        if (span.Length < start + totalRel) return TryResult.NeedMore;

        var candidate = span.Slice(start, totalRel);
        var checkOk = VerifySpan(ct, candidate, payOffset, payLen);
        return new TryResult(ParseStatus.Frame, start + totalRel, checkOk, cmdOffset, payOffset, payLen,
            GarbageLen: start, FrameLen: totalRel);
    }

    /// <summary>超时分帧结算解析：将已达到空闲超时（或最大帧长）的完整缓冲段按字段链与校验切分为单帧（零堆分配）。</summary>
    internal static TryResult TryParseTimeout(CompiledTemplate ct, ReadOnlySpan<byte> span)
    {
        var start = span.IndexOf(ct.Header.AsSpan());
        if (start < 0) return TryResult.Mismatch;

        var frameLen = Math.Min(span.Length - start, ct.MaxFrameLength);
        var slice = span.Slice(start, frameLen);
        var ckSize = ct.ChecksumSize;
        var footerLen = ct.Footer.Length;
        var pos = ct.Header.Length;
        var minTail = ct.AfterDataBytesTotal + ckSize + footerLen;
        if (slice.Length < pos + minTail)
            return TryResult.Mismatch;

        var bodyEnd = slice.Length - ckSize - footerLen;
        var cmdOffset = -1;
        var payOffset = -1;
        var payLen = 0;

        foreach (var cf in ct.Fields)
        {
            var f = cf.Field;
            switch (cf.Kind)
            {
                case CompiledFieldKind.Cmd:
                    if (pos + f.Size > bodyEnd) return TryResult.Mismatch;
                    if (!MatchFieldBytes(slice, pos, f.Size, cf.MatchBytes)) return TryResult.Mismatch;
                    if (cmdOffset < 0) cmdOffset = pos;
                    pos += f.Size;
                    break;

                case CompiledFieldKind.Addr:
                case CompiledFieldKind.Fixed:
                    if (pos + f.Size > bodyEnd) return TryResult.Mismatch;
                    if (!MatchFieldBytes(slice, pos, f.Size, cf.MatchBytes)) return TryResult.Mismatch;
                    pos += f.Size;
                    break;

                case CompiledFieldKind.Length:
                    // 超时定界模式下忽略残留 length 段的长度语义，仅按其宽度推进
                    if (pos + f.Size > bodyEnd) return TryResult.Mismatch;
                    pos += f.Size;
                    break;

                case CompiledFieldKind.Data:
                    payOffset = pos;
                    var pEnd = bodyEnd - ct.AfterDataBytesTotal;
                    if (pEnd < pos) return TryResult.Mismatch;
                    payLen = pEnd - pos;
                    pos = pEnd;
                    break;
            }
        }

        if (payOffset < 0)
        {
            payOffset = pos;
            payLen = 0;
        }

        var checkOk = VerifySpan(ct, slice, payOffset, payLen);
        return new TryResult(ParseStatus.Frame, start + frameLen, checkOk, cmdOffset, payOffset, payLen,
            GarbageLen: start, FrameLen: frameLen);
    }

    /// <summary>
    /// 帧尾扫描模式：数据域长度由帧尾位置界定。帧尾可能出现在数据内 → 逐位置在 ReadOnlySpan 上零分配验算；
    /// 同时加入最大帧长越界守卫与下一帧重同步探测，防止单个坏校验或丢帧尾坏帧卡死并吞没后续合法报文。
    /// </summary>
    private static TryResult TryScanToFooter(CompiledTemplate ct, ReadOnlySpan<byte> span,
        int start, int dataStart, int cmdOffset, bool allowResyncProbe)
    {
        var footer = ct.Footer;
        var ckSize = ct.ChecksumSize;
        var maxLen = ct.MaxFrameLength;

        TryResult? firstBad = null;

        var searchFrom = dataStart;
        while (searchFrom <= span.Length - footer.Length)
        {
            var rel = span.Slice(searchFrom).IndexOf(footer.AsSpan());
            if (rel < 0) break;

            var fPos = searchFrom + rel;
            var ckStart = fPos - ckSize;
            if (ckStart < dataStart)
            {
                searchFrom = fPos + 1; // 帧尾出现太早，继续找
                continue;
            }

            var totalRel = fPos + footer.Length - start;
            if (totalRel > maxLen)
            {
                if (firstBad is { } bad)
                    return bad;
                return TryResult.Mismatch;
            }

            var candidate = span.Slice(start, totalRel);
            var payOffset = dataStart - start;
            var payLen = ckStart - dataStart;
            if (VerifySpan(ct, candidate, payOffset, payLen))
            {
                return new TryResult(ParseStatus.Frame, start + totalRel, true, cmdOffset, payOffset, payLen,
                    GarbageLen: start, FrameLen: totalRel);
            }

            firstBad ??= new TryResult(ParseStatus.Frame, fPos + footer.Length, false, cmdOffset, payOffset, payLen,
                GarbageLen: start, FrameLen: totalRel);
            searchFrom = fPos + 1; // 数据域内出现帧尾字节 → 尝试下一位置
        }

        // 丢帧尾或长垃圾流保护：超过最大帧长立即释放，不再无休止等待
        if (span.Length - start > maxLen)
        {
            if (firstBad is { } bad)
                return bad;
            return TryResult.Mismatch;
        }

        // 坏校验重同步探测：若首个帧尾之后已经紧跟下一帧校验通过的合法报文，立即吐出坏帧并推进
        if (allowResyncProbe && firstBad is { } bad2 && bad2.TotalLen > 0 && bad2.TotalLen < span.Length)
        {
            var tail = span.Slice(bad2.TotalLen);
            if (tail.Length >= ct.Header.Length && tail.Slice(0, ct.Header.Length).SequenceEqual(ct.Header.AsSpan()))
            {
                var probe = TryParse(ct, tail, allowResyncProbe: false);
                if (probe.Status == ParseStatus.Frame && probe.CheckOk)
                    return bad2;
            }
        }

        return TryResult.NeedMore;
    }

    /// <summary>在只读切片上执行零分配帧尾与校验域比对。</summary>
    private static bool VerifySpan(CompiledTemplate ct, ReadOnlySpan<byte> candidate, int payOffset, int payLen)
    {
        var footer = ct.Footer;
        var ckSize = ct.ChecksumSize;

        if (footer.Length > 0 && !candidate.Slice(candidate.Length - footer.Length).SequenceEqual(footer.AsSpan()))
            return false;

        if (ckSize > 0)
        {
            var ckInput = GetChecksumInput(ct, candidate, payOffset, payLen);
            Span<byte> calc = stackalloc byte[8];
            var written = ComputeWireChecksum(ct, ckInput, calc);
            var actual = candidate.Slice(candidate.Length - ckSize - footer.Length, ckSize);
            if (!calc[..written].SequenceEqual(actual))
                return false;
        }
        return true;
    }

    /// <summary>仅在确认需要输出错误帧时按需构建中文诊断说明（避免多模板仲裁或帧尾扫描途中的无效字符串分配）。</summary>
    internal static string BuildVerifyError(CompiledTemplate ct, ReadOnlySpan<byte> candidate, int payOffset, int payLen)
    {
        var footer = ct.Footer;
        var ckSize = ct.ChecksumSize;

        if (footer.Length > 0 && !candidate.Slice(candidate.Length - footer.Length).SequenceEqual(footer.AsSpan()))
            return "帧尾不匹配";

        if (ckSize > 0)
        {
            var ckInput = GetChecksumInput(ct, candidate, payOffset, payLen);
            Span<byte> calc = stackalloc byte[8];
            var written = ComputeWireChecksum(ct, ckInput, calc);
            var actual = candidate.Slice(candidate.Length - ckSize - footer.Length, ckSize);
            if (!calc[..written].SequenceEqual(actual))
                return $"校验错误(期望 {Hex.Encode(calc[..written])} 实际 {Hex.Encode(actual)})";
        }
        return string.Empty;
    }

    private static ReadOnlySpan<byte> GetChecksumInput(
        CompiledTemplate ct, ReadOnlySpan<byte> raw, int payOffset, int payLen)
    {
        var bodyEnd = raw.Length - ct.ChecksumSize - ct.Footer.Length;
        if (bodyEnd < 0) return ReadOnlySpan<byte>.Empty;

        var headerLen = ct.Header.Length;
        return ct.ChecksumScope switch
        {
            CompiledChecksumScope.AfterHeader => headerLen >= 0 && headerLen <= bodyEnd
                ? raw.Slice(headerLen, bodyEnd - headerLen)
                : ReadOnlySpan<byte>.Empty,
            CompiledChecksumScope.Payload => payOffset >= 0 && payLen >= 0 && payOffset + payLen <= bodyEnd
                ? raw.Slice(payOffset, payLen)
                : ReadOnlySpan<byte>.Empty,
            _ => raw.Slice(0, bodyEnd),
        };
    }

    internal static ReadOnlySpan<byte> GetChecksumInput(
        FrameTemplate t, ReadOnlySpan<byte> raw, int headerLen, int ckSize, int footerLen, int payOffset, int payLen)
    {
        var bodyEnd = raw.Length - ckSize - footerLen;
        if (bodyEnd < 0) return ReadOnlySpan<byte>.Empty;

        return ParseChecksumScope(t.ChecksumScope) switch
        {
            CompiledChecksumScope.AfterHeader => headerLen >= 0 && headerLen <= bodyEnd
                ? raw.Slice(headerLen, bodyEnd - headerLen)
                : ReadOnlySpan<byte>.Empty,
            CompiledChecksumScope.Payload => payOffset >= 0 && payLen >= 0 && payOffset + payLen <= bodyEnd
                ? raw.Slice(payOffset, payLen)
                : ReadOnlySpan<byte>.Empty,
            _ => raw.Slice(0, bodyEnd),
        };
    }

    private static int ComputeWireChecksum(CompiledTemplate ct, ReadOnlySpan<byte> input, Span<byte> destination)
    {
        var written = Checksums.Compute(ct.ChecksumAlg, input, destination);
        if (ct.ReverseChecksum)
            destination[..written].Reverse();
        return written;
    }

    internal static byte[] ComputeWireChecksum(FrameTemplate t, ReadOnlySpan<byte> input)
    {
        var alg = t.ChecksumAlg;
        var calc = Checksums.Compute(alg, input);
        if (calc.Length > 1 && t.ChecksumBigEndian != Checksums.WireIsBigEndian(alg))
            Array.Reverse(calc);
        return calc;
    }

    internal static CompiledFieldKind ParseFieldKind(string? kind) => kind switch
    {
        "cmd" => CompiledFieldKind.Cmd,
        "addr" => CompiledFieldKind.Addr,
        "fixed" => CompiledFieldKind.Fixed,
        "length" => CompiledFieldKind.Length,
        _ => CompiledFieldKind.Data,
    };

    internal static CompiledLengthScope ParseLengthScope(string? scope) => scope switch
    {
        "cmdAndPayload" or "cmdPayload" => CompiledLengthScope.CmdAndPayload,
        "total" or "full" => CompiledLengthScope.Total,
        _ => CompiledLengthScope.Payload,
    };

    internal static CompiledChecksumScope ParseChecksumScope(string? scope) => scope switch
    {
        "afterHeader" => CompiledChecksumScope.AfterHeader,
        "payload" or "payloadOnly" => CompiledChecksumScope.Payload,
        _ => CompiledChecksumScope.All,
    };

    internal static string NormalizeLengthScope(string? scope) => scope switch
    {
        "cmdAndPayload" or "cmdPayload" => "cmdAndPayload",
        "total" or "full" => "total",
        _ => "payload",
    };

    internal static string NormalizeChecksumScope(string? scope) => scope switch
    {
        "afterHeader" => "afterHeader",
        "payload" or "payloadOnly" => "payload",
        _ => "all",
    };

    private static bool MatchFieldBytes(ReadOnlySpan<byte> span, int offset, int size, byte[] expected)
    {
        if (expected.Length == 0)
            return true;
        if (expected.Length > size)
            return false;
        return span.Slice(offset, expected.Length).SequenceEqual(expected.AsSpan());
    }

    internal static byte[] ParseHex(string text)
        => Hex.TryParse(text, out var b) ? b : throw new FormatException($"HEX 非法: {text}");
}

/// <summary>
/// 多模板并行解析器：同一字节流按模板优先级（列表顺序）仲裁，支持流式定界与超时分帧模板混用。
/// 策略：先找"结构匹配且校验通过"的最高优先级帧；全部结构匹配但校验失败时，
/// 按优先级输出第一个为错误帧（真坏帧不被其他模板误吞）。
/// </summary>
public sealed class MultiFrameParser
{
    private const int HoldLimit = 4096; // NeedMore 滞留上限（防假数据无限堆积）
    private const int CompactThreshold = 4096;

    private readonly CompiledTemplate[] _templates;
    private readonly bool _hasTimeoutTemplates;
    private readonly int _minTimeoutMs;
    private readonly int _minKeepBytes;
    private readonly List<byte> _buf = new(1024);
    private int _head;
    private DateTime _lastFeedTime;
    private bool _hasLastFeedTime;

    public event Action<ParsedFrame>? FrameEmitted;

    public long DroppedBytes { get; private set; }

    public MultiFrameParser(IEnumerable<FrameTemplate> templates)
    {
        ArgumentNullException.ThrowIfNull(templates);
        var list = templates.ToList();
        if (list.Count == 0)
            throw new ArgumentException("至少需要一个模板", nameof(templates));

        _templates = new CompiledTemplate[list.Count];
        var hasTimeout = false;
        var minTimeout = int.MaxValue;
        var minKeep = int.MaxValue;

        for (var i = 0; i < list.Count; i++)
        {
            list[i].Validate();
            var ct = new CompiledTemplate(list[i]);
            _templates[i] = ct;
            if (ct.IsTimeoutMode)
            {
                hasTimeout = true;
                if (ct.TimeoutMs < minTimeout) minTimeout = ct.TimeoutMs;
            }
            var keep = Math.Max(0, ct.Header.Length - 1);
            if (keep < minKeep) minKeep = keep;
        }

        _hasTimeoutTemplates = hasTimeout;
        _minTimeoutMs = hasTimeout ? minTimeout : 0;
        _minKeepBytes = minKeep == int.MaxValue ? 0 : minKeep;
    }

    private int Available => _buf.Count - _head;

    private ReadOnlySpan<byte> CurrentSpan()
        => CollectionsMarshal.AsSpan(_buf).Slice(_head);

    private void Consume(int count)
    {
        if (count <= 0) return;
        _head += count;
        if (_head >= _buf.Count)
        {
            _buf.Clear();
            _head = 0;
        }
        else if (_head >= CompactThreshold || _head * 2 >= _buf.Count)
        {
            _buf.RemoveRange(0, _head);
            _head = 0;
        }
    }

    /// <summary>喂入一段原始字节（默认取当前 UTC 时间用于超时分帧）。</summary>
    public void Feed(ReadOnlySpan<byte> data) => Feed(data, DateTime.UtcNow);

    /// <summary>喂入一段原始字节并附带时间戳（包间隔达到超时阈值时先结算前帧再追加新数据）。</summary>
    public void Feed(ReadOnlySpan<byte> data, DateTime now)
    {
        if (_hasTimeoutTemplates && Available > 0 && _hasLastFeedTime &&
            (now - _lastFeedTime).TotalMilliseconds >= _minTimeoutMs)
        {
            FlushTimeout(now);
        }

        if (!data.IsEmpty)
        {
            _buf.AddRange(data);
            _lastFeedTime = now;
            _hasLastFeedTime = true;
        }

        ParseLoop();
    }

    /// <summary>冲刷已达到空闲超时阈值的超时分帧模板候选帧。</summary>
    public void FlushTimeout(DateTime now)
    {
        if (!_hasTimeoutTemplates || Available == 0 || !_hasLastFeedTime)
            return;

        var idleMs = (now - _lastFeedTime).TotalMilliseconds;
        if (idleMs < _minTimeoutMs)
            return;

        while (Available > 0)
        {
            var span = CurrentSpan();
            TryResult? bestError = null;
            CompiledTemplate? bestErrorTemplate = null;
            var matched = false;
            var anyPendingLongerTimeout = false;

            foreach (var ct in _templates)
            {
                if (!ct.IsTimeoutMode) continue;
                if (idleMs < ct.TimeoutMs)
                {
                    anyPendingLongerTimeout = true;
                    continue;
                }

                var r = FrameParser.TryParseTimeout(ct, span);
                if (r.Status != ParseStatus.Frame) continue;
                if (r.CheckOk)
                {
                    var raw = span.Slice(r.GarbageLen, r.FrameLen).ToArray();
                    DroppedBytes += r.GarbageLen;
                    Consume(r.TotalLen);
                    FrameEmitted?.Invoke(new ParsedFrame(DateTime.Now, raw, true, string.Empty,
                        ct.Template.Name, r.CommandOffset, r.PayloadOffset, r.PayloadLength));
                    ParseLoop();
                    matched = true;
                    break;
                }
                if (bestError is null)
                {
                    bestError = r;
                    bestErrorTemplate = ct;
                }
            }

            if (matched)
                continue;

            if (bestError is { } err)
            {
                var bestErrorRaw = span.Slice(err.GarbageLen, err.FrameLen).ToArray();
                var errMsg = FrameParser.BuildVerifyError(bestErrorTemplate!, bestErrorRaw, err.PayloadOffset, err.PayloadLength);
                DroppedBytes += err.GarbageLen;
                Consume(err.TotalLen);
                FrameEmitted?.Invoke(new ParsedFrame(DateTime.Now, bestErrorRaw, false, errMsg,
                    bestErrorTemplate!.Template.Name, err.CommandOffset, err.PayloadOffset, err.PayloadLength));
                ParseLoop();
                continue;
            }

            if (anyPendingLongerTimeout)
                break;

            // 存在非超时模板仍在等待后续字节时保留缓冲；全为超时模板且无法匹配则丢弃陈旧杂波
            var anyStreamingWaiting = false;
            foreach (var ct in _templates)
            {
                if (ct.IsTimeoutMode) continue;
                if (FrameParser.TryParse(ct, span).Status == ParseStatus.NeedMore)
                {
                    anyStreamingWaiting = true;
                    break;
                }
            }
            if (!anyStreamingWaiting)
            {
                DroppedBytes += span.Length;
                Consume(span.Length);
            }
            break;
        }

        if (Available == 0)
            _hasLastFeedTime = false;
    }

    /// <summary>清空缓冲与超时状态。</summary>
    public void Reset()
    {
        _buf.Clear();
        _head = 0;
        _hasLastFeedTime = false;
    }

    private void ParseLoop()
    {
        while (Available > 0)
        {
            var span = CurrentSpan();
            TryResult? bestError = null;
            CompiledTemplate? bestErrorTemplate = null;
            var waiting = false;

            foreach (var ct in _templates)
            {
                if (ct.IsTimeoutMode)
                {
                    var hIdx = span.IndexOf(ct.Header.AsSpan());
                    if (hIdx >= 0)
                    {
                        if (span.Length - hIdx >= ct.MaxFrameLength)
                        {
                            var tr = FrameParser.TryParseTimeout(ct, span);
                            if (tr.Status == ParseStatus.Frame)
                            {
                                if (tr.CheckOk)
                                {
                                    var tRaw = span.Slice(tr.GarbageLen, tr.FrameLen).ToArray();
                                    DroppedBytes += tr.GarbageLen;
                                    Consume(tr.TotalLen);
                                    FrameEmitted?.Invoke(new ParsedFrame(DateTime.Now, tRaw, true, string.Empty,
                                        ct.Template.Name, tr.CommandOffset, tr.PayloadOffset, tr.PayloadLength));
                                    goto NEXT;
                                }
                                if (bestError is null)
                                {
                                    bestError = tr;
                                    bestErrorTemplate = ct;
                                }
                            }
                        }
                        else
                        {
                            waiting = true;
                        }
                    }
                    continue;
                }

                var r = FrameParser.TryParse(ct, span);
                if (r.Status == ParseStatus.NeedMore) waiting = true;
                if (r.Status != ParseStatus.Frame) continue;
                if (r.CheckOk)
                {
                    // 校验通过：唯一一次切片拷贝成帧（帧前杂波一并消费并计入丢弃）
                    var raw = span.Slice(r.GarbageLen, r.FrameLen).ToArray();
                    DroppedBytes += r.GarbageLen;
                    Consume(r.TotalLen);
                    FrameEmitted?.Invoke(new ParsedFrame(DateTime.Now, raw, true, string.Empty,
                        ct.Template.Name, r.CommandOffset, r.PayloadOffset, r.PayloadLength));
                    goto NEXT;
                }
                if (bestError is null)
                {
                    bestError = r;
                    bestErrorTemplate = ct;
                }
            }

            if (bestError is { } err)
            {
                // 错误帧：仅在没有任何高/低优先级模板校验通过时执行唯一一次切片拷贝与错误格式化
                var bestErrorRaw = span.Slice(err.GarbageLen, err.FrameLen).ToArray();
                var errMsg = FrameParser.BuildVerifyError(bestErrorTemplate!, bestErrorRaw, err.PayloadOffset, err.PayloadLength);
                DroppedBytes += err.GarbageLen;
                Consume(err.TotalLen);
                FrameEmitted?.Invoke(new ParsedFrame(DateTime.Now, bestErrorRaw, false, errMsg,
                    bestErrorTemplate!.Template.Name, err.CommandOffset, err.PayloadOffset, err.PayloadLength));
                goto NEXT;
            }

            if (waiting)
            {
                // 等更多数据；假帧头导致的无限滞留兜底裁剪
                if (Available > HoldLimit)
                {
                    DroppedBytes++;
                    Consume(1);
                    goto NEXT;
                }
                return;
            }

            // 全部 Mismatch：无任何模板帧头 → 保留最短帧头前缀；有帧头但结构不符 → 回退 1 字节
            var anyHeader = false;
            foreach (var ct in _templates)
            {
                if (ct.Header.Length > 0 && span.IndexOf(ct.Header.AsSpan()) >= 0)
                {
                    anyHeader = true;
                    break;
                }
            }
            if (!anyHeader)
            {
                if (span.Length > _minKeepBytes)
                {
                    var drop = span.Length - _minKeepBytes;
                    DroppedBytes += drop;
                    Consume(drop);
                }
                return;
            }
            DroppedBytes++;
            Consume(1);
        NEXT: ;
        }
    }
}
