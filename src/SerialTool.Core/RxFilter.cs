using System.Buffers;
using System.Text;
using System.Text.Unicode;
using SerialTool.Core.Framing;

namespace SerialTool.Core;

/// <summary>接收区筛选自动识别模式。</summary>
public enum RxFilterMode
{
    /// <summary>空过滤词（未启用筛选）。</summary>
    None = 0,

    /// <summary>纯文本筛选（大小写不敏感子串匹配）。</summary>
    TextOnly = 1,

    /// <summary>HEX 字节 + 文本双重筛选（合法成对 HEX 序列同时匹配字节与显示文本）。</summary>
    HexAndText = 2,
}

/// <summary>字符区间（0-based，半开区间 [Start, Start + Length)）。</summary>
public readonly record struct TextSpan(int Start, int Length);

/// <summary>原始字节区间（0-based，半开区间 [Start, Start + Length)）。</summary>
public readonly record struct ByteSpan(int Start, int Length);

/// <summary>分段 HEX 渲染映射段：描述原始字节区间 [ByteStart, ByteEnd) 在显示行中的起始字符偏移 CharStart。</summary>
public readonly record struct HexRenderSegment(int ByteStart, int ByteEnd, int CharStart);

/// <summary>
/// 协议解析帧标准四段字节划分：
/// Header = [0, HeaderEnd)，Cmd = [CmdStart, CmdEnd)，Payload = [PayloadStart, PayloadEnd)，Tail = [TailStart, rawLength)。
/// 统一处理 CommandOffset &lt; 0（无命令域）场景，保证 ViewModel 与 View 分段完全一致。
/// </summary>
public readonly record struct ParsedFrameByteRanges(
    int HeaderEnd,
    int CmdStart,
    int CmdEnd,
    int PayloadStart,
    int PayloadEnd,
    int TailStart)
{
    /// <summary>根据 <see cref="ParsedFrame"/> 计算标准分段字节区间。</summary>
    public static ParsedFrameByteRanges From(ParsedFrame frame)
    {
        ArgumentNullException.ThrowIfNull(frame);
        return From(frame.Raw.Length, frame.CommandOffset, frame.PayloadOffset, frame.PayloadLength);
    }

    /// <summary>根据原始帧长与偏移元数据计算标准分段字节区间（自动钳位越界值并处理 CommandOffset &lt; 0）。</summary>
    public static ParsedFrameByteRanges From(int rawLength, int commandOffset, int payloadOffset, int payloadLength)
    {
        var len = Math.Max(0, rawLength);
        var payStart = Math.Clamp(payloadOffset, 0, len);
        var safePayLen = Math.Max(0, payloadLength);
        var payEnd = (int)Math.Min((long)len, (long)payStart + safePayLen);

        int headerEnd;
        int cmdStart;
        int cmdEnd;
        if (commandOffset >= 0)
        {
            cmdStart = Math.Clamp(commandOffset, 0, payStart);
            headerEnd = cmdStart;
            cmdEnd = payStart;
        }
        else
        {
            headerEnd = payStart;
            cmdStart = payStart;
            cmdEnd = payStart;
        }

        return new ParsedFrameByteRanges(
            HeaderEnd: headerEnd,
            CmdStart: cmdStart,
            CmdEnd: cmdEnd,
            PayloadStart: payStart,
            PayloadEnd: payEnd,
            TailStart: payEnd);
    }

    /// <summary>
    /// 按标准四段顺序构造非空 <see cref="HexRenderSegment"/> 列表，用于跨分隔符（如 " │ "）的字节→字符投影。
    /// </summary>
    public HexRenderSegment[] BuildHexSegments(int rawLength, int firstSegmentCharStart = 0, int separatorCharLength = 3)
    {
        var len = Math.Max(0, rawLength);
        var sepLen = Math.Max(0, separatorCharLength);
        Span<(int Start, int End)> parts = stackalloc (int, int)[4];
        parts[0] = (0, Math.Clamp(HeaderEnd, 0, len));
        parts[1] = (Math.Clamp(CmdStart, 0, len), Math.Clamp(CmdEnd, 0, len));
        parts[2] = (Math.Clamp(PayloadStart, 0, len), Math.Clamp(PayloadEnd, 0, len));
        parts[3] = (Math.Clamp(TailStart, 0, len), len);

        var count = 0;
        for (var i = 0; i < 4; i++)
        {
            if (parts[i].End > parts[i].Start)
                count++;
        }
        if (count == 0)
            return Array.Empty<HexRenderSegment>();

        var result = new HexRenderSegment[count];
        var outIdx = 0;
        var charPos = Math.Max(0, firstSegmentCharStart);
        for (var i = 0; i < 4; i++)
        {
            var (s, e) = parts[i];
            if (e <= s) continue;
            if (outIdx > 0)
                charPos += sepLen;
            result[outIdx++] = new HexRenderSegment(s, e, charPos);
            charPos += (e - s) * 3 - 1;
        }
        return result;
    }
}

/// <summary>
/// 接收区视图层过滤：命中 = 字节对齐 HEX 子序列匹配 或 显示文本包含。
/// 只影响视图渲染，数据缓冲与日志始终全量。
/// </summary>
public static class RxFilter
{
    private static readonly Encoding GbkEncoding;

    static RxFilter()
    {
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
        GbkEncoding = Encoding.GetEncoding("GBK");
    }

    /// <summary>将 <see cref="TextEncodingMode"/> 解析为当前字节片对应的具体 <see cref="Encoding"/>。</summary>
    public static Encoding ResolveEncoding(ReadOnlySpan<byte> raw, TextEncodingMode mode) => mode switch
    {
        TextEncodingMode.Utf8 => Encoding.UTF8,
        TextEncodingMode.Gbk => GbkEncoding,
        _ => Utf8.IsValid(raw) ? Encoding.UTF8 : GbkEncoding,
    };

    /// <summary>规范化 HEX 匹配文本：去空格/逗号/横线/冒号分隔并转大写（与 Hex.Encode 输出同域）。</summary>
    public static string NormalizeHex(string text)
    {
        if (string.IsNullOrEmpty(text)) return string.Empty;

        char[]? rented = null;
        var buf = text.Length <= 256
            ? stackalloc char[256]
            : (rented = ArrayPool<char>.Shared.Rent(text.Length));

        try
        {
            var len = 0;
            foreach (var c in text)
            {
                if (!char.IsWhiteSpace(c) && c is not ',' and not '-' and not ':')
                    buf[len++] = char.ToUpperInvariant(c);
            }
            return len == 0 ? string.Empty : new string(buf[..len]);
        }
        finally
        {
            if (rented is not null)
                ArrayPool<char>.Shared.Return(rented);
        }
    }

    /// <summary>hay 是否命中过滤词（空/空白过滤词恒命中）。合法成对 HEX 过滤词在原始字节上执行字节对齐子序列匹配
    /// （消除跨字节半字节误命中并避免整行 HEX 编码分配）；奇数位、仅分隔符或含非 HEX 字符自动回退为纯文本匹配
    /// （大小写不敏感，与接收区文本显示内容比对）。</summary>
    public static bool IsMatch(string? needle, byte[] hay)
    {
        if (string.IsNullOrWhiteSpace(needle)) return true;
        if (hay is null || hay.Length == 0) return false;
        return CompiledRxFilter.Compile(needle).IsMatch(hay);
    }

    /// <summary>
    /// 将原始字节匹配区间投影到平铺 <see cref="Hex.Encode"/> 字符串上的字符区间：
    /// 自动合并连续/重叠字节区间 [b0, b1) 为单个字符区间 [b0*3, (b1-1)*3+2)（防止连续 00 触发 Run 数量爆炸），
    /// 并受 <paramref name="maxCharSpans"/> 上限保护。
    /// </summary>
    public static IReadOnlyList<TextSpan> ProjectByteSpansToHexCharSpans(
        IReadOnlyList<ByteSpan> byteSpans,
        int rawLength,
        int maxCharSpans = 64)
    {
        if (byteSpans is null || byteSpans.Count == 0 || rawLength <= 0 || maxCharSpans <= 0)
            return Array.Empty<TextSpan>();

        var coalesced = CoalesceByteSpans(byteSpans, rawLength);
        if (coalesced.Count == 0)
            return Array.Empty<TextSpan>();

        var take = Math.Min(coalesced.Count, maxCharSpans);
        var result = new TextSpan[take];
        for (var i = 0; i < take; i++)
        {
            var bs = coalesced[i];
            var charStart = bs.Start * 3;
            var charLen = bs.Length * 3 - 1;
            result[i] = new TextSpan(charStart, charLen);
        }
        return result;
    }

    /// <summary>
    /// 将原始字节匹配区间投影到分段 HEX（如带 " │ " 分隔符的协议解析帧）的字符区间：
    /// 段内连续字节自动合并为单段高亮，绝不跨越分隔符涂色，并受 <paramref name="maxCharSpans"/> 上限保护。
    /// </summary>
    public static IReadOnlyList<TextSpan> ProjectByteSpansToSegmentedHexCharSpans(
        IReadOnlyList<ByteSpan> byteSpans,
        int rawLength,
        ReadOnlySpan<HexRenderSegment> segments,
        int maxCharSpans = 64)
    {
        if (byteSpans is null || byteSpans.Count == 0 || rawLength <= 0 || segments.IsEmpty || maxCharSpans <= 0)
            return Array.Empty<TextSpan>();

        var coalesced = CoalesceByteSpans(byteSpans, rawLength);
        if (coalesced.Count == 0)
            return Array.Empty<TextSpan>();

        List<TextSpan>? result = null;
        for (var s = 0; s < segments.Length; s++)
        {
            var seg = segments[s];
            var segStart = Math.Max(0, seg.ByteStart);
            var segEnd = Math.Min(rawLength, seg.ByteEnd);
            if (segEnd <= segStart) continue;

            for (var i = 0; i < coalesced.Count; i++)
            {
                var bs = coalesced[i];
                var bStart = bs.Start;
                var bEnd = bs.Start + bs.Length;
                if (bEnd <= segStart) continue;
                if (bStart >= segEnd) break;

                var oStart = Math.Max(bStart, segStart);
                var oEnd = Math.Min(bEnd, segEnd);
                if (oEnd <= oStart) continue;

                var charStart = seg.CharStart + (oStart - seg.ByteStart) * 3;
                var charLen = (oEnd - oStart) * 3 - 1;
                result ??= new List<TextSpan>();
                result.Add(new TextSpan(charStart, charLen));
                if (result.Count >= maxCharSpans)
                    return result;
            }
        }

        return result is { Count: > 0 } ? result : Array.Empty<TextSpan>();
    }

    /// <summary>对字节区间列表钳位到 [0, rawLength)、按起点排序并合并重叠或相邻区间。</summary>
    internal static List<ByteSpan> CoalesceByteSpans(IReadOnlyList<ByteSpan> input, int rawLength)
    {
        var list = new List<ByteSpan>(input.Count);
        var sorted = true;
        var prevStart = -1;

        for (var i = 0; i < input.Count; i++)
        {
            var bs = input[i];
            if (bs.Length <= 0) continue;
            var start = Math.Clamp(bs.Start, 0, rawLength);
            var end = (int)Math.Min((long)rawLength, (long)bs.Start + bs.Length);
            if (end <= start) continue;

            if (start < prevStart) sorted = false;
            prevStart = start;
            list.Add(new ByteSpan(start, end - start));
        }

        if (list.Count <= 1)
            return list;

        if (!sorted)
            list.Sort(static (a, b) =>
            {
                var cmp = a.Start.CompareTo(b.Start);
                return cmp != 0 ? cmp : a.Length.CompareTo(b.Length);
            });

        var write = 0;
        var curStart = list[0].Start;
        var curEnd = curStart + list[0].Length;
        for (var i = 1; i < list.Count; i++)
        {
            var next = list[i];
            var nextEnd = next.Start + next.Length;
            if (next.Start <= curEnd)
            {
                if (nextEnd > curEnd)
                    curEnd = nextEnd;
            }
            else
            {
                list[write++] = new ByteSpan(curStart, curEnd - curStart);
                curStart = next.Start;
                curEnd = nextEnd;
            }
        }
        list[write++] = new ByteSpan(curStart, curEnd - curStart);
        if (write < list.Count)
            list.RemoveRange(write, list.Count - write);
        return list;
    }
}

/// <summary>
/// 预编译接收过滤器：一次性解析 HEX 目标字节与文本过滤词，供高频刷屏、精准行内高亮与增量计数零重复解析复用。
/// </summary>
public sealed class CompiledRxFilter
{
    private static readonly CompiledRxFilter EmptyInstance = new(string.Empty, null);
    private static readonly DecoderReplacementFallback ReplacementFallback = new("\uFFFD");
    private static readonly Encoding SafeGbkEncoding;

    static CompiledRxFilter()
    {
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
        SafeGbkEncoding = Encoding.GetEncoding(936, EncoderFallback.ReplacementFallback, ReplacementFallback);
    }

    private readonly string _needleText;
    private readonly byte[]? _needleBytes;

    private CompiledRxFilter(string needleText, byte[]? needleBytes)
    {
        _needleText = needleText;
        _needleBytes = needleBytes;
    }

    /// <summary>过滤词是否为空（为空时恒命中）。</summary>
    public bool IsEmpty => _needleText.Length == 0;

    /// <summary>去除首尾空白后的规范过滤词文本（空过滤器返回空串）。</summary>
    public string NeedleText => _needleText;

    /// <summary>当前过滤词是否同时解析出了合法成对 HEX 字节序列。</summary>
    public bool HasHexBytes => _needleBytes is { Length: > 0 };

    /// <summary>自动识别后的筛选模式。</summary>
    public RxFilterMode Mode => IsEmpty
        ? RxFilterMode.None
        : (HasHexBytes ? RxFilterMode.HexAndText : RxFilterMode.TextOnly);

    /// <summary>解析出的 HEX 目标字节序列（非 HEX 模式为空）。</summary>
    public ReadOnlyMemory<byte> HexBytes => _needleBytes ?? ReadOnlyMemory<byte>.Empty;

    /// <summary>编译过滤词（空或全空白返回共享空实例）。</summary>
    public static CompiledRxFilter Compile(string? needle)
    {
        if (string.IsNullOrWhiteSpace(needle))
            return EmptyInstance;

        var trimmed = needle.Trim();
        var hexBytes = Hex.TryParse(needle, out var parsed) && parsed.Length > 0 ? parsed : null;
        return new CompiledRxFilter(trimmed, hexBytes);
    }

    /// <summary>
    /// 判定原始字节（与可选已解码文本）是否命中当前过滤词。
    /// 若调用方已缓存 <paramref name="predecodedText"/> 则直接复用，避免重复文本解码。
    /// </summary>
    public bool IsMatch(ReadOnlySpan<byte> raw, string? predecodedText = null)
    {
        if (IsEmpty) return true;

        if (raw.IsEmpty)
            return !string.IsNullOrEmpty(predecodedText)
                && predecodedText.Contains(_needleText, StringComparison.OrdinalIgnoreCase);

        if (_needleBytes is { Length: > 0 } nb && raw.IndexOf(nb.AsSpan()) >= 0)
            return true;

        var text = predecodedText ?? TextDecode.ToDisplay(raw);
        return text.Contains(_needleText, StringComparison.OrdinalIgnoreCase);
    }

    /// <summary>
    /// 按指定 <see cref="TextEncodingMode"/> 判定原始字节（与可选已解码文本）是否命中当前过滤词。
    /// </summary>
    public bool IsMatch(ReadOnlySpan<byte> raw, TextEncodingMode encodingMode, string? predecodedText = null)
    {
        if (IsEmpty) return true;

        if (raw.IsEmpty)
            return !string.IsNullOrEmpty(predecodedText)
                && predecodedText.Contains(_needleText, StringComparison.OrdinalIgnoreCase);

        if (_needleBytes is { Length: > 0 } nb && raw.IndexOf(nb.AsSpan()) >= 0)
            return true;

        var text = predecodedText ?? TextDecode.ToDisplay(raw, encodingMode, preserveNewlines: false);
        return text.Contains(_needleText, StringComparison.OrdinalIgnoreCase);
    }

    /// <summary>
    /// 判定协议解析帧元数据（模板名 / 子字段摘要 / 错误说明）是否命中当前过滤词（大小写不敏感；空过滤器返回 false）。
    /// 支持带方括号形式（如 "[模板名]"）匹配非空模板名。
    /// </summary>
    public bool MatchesParsedFrameMeta(string? templateName, string? summary, string? errorText)
    {
        if (IsEmpty) return false;

        if (!string.IsNullOrEmpty(templateName))
        {
            if (templateName.Contains(_needleText, StringComparison.OrdinalIgnoreCase))
                return true;
            if (_needleText.AsSpan().IndexOfAny('[', ']') >= 0 && ContainsBracketed(templateName, _needleText))
                return true;
        }

        if (!string.IsNullOrEmpty(summary) && summary.Contains(_needleText, StringComparison.OrdinalIgnoreCase))
            return true;

        if (!string.IsNullOrEmpty(errorText) && errorText.Contains(_needleText, StringComparison.OrdinalIgnoreCase))
            return true;

        return false;
    }

    /// <summary>
    /// 在文本中查找所有不重叠的大小写不敏感匹配区间，最多返回 <paramref name="maxSpans"/> 处。
    /// </summary>
    public IReadOnlyList<TextSpan> FindTextSpans(string? text, int maxSpans = 64)
    {
        if (IsEmpty || string.IsNullOrEmpty(text) || maxSpans <= 0)
            return Array.Empty<TextSpan>();

        return FindTextSpansCore(text.AsSpan(), _needleText.AsSpan(), maxSpans);
    }

    /// <summary>
    /// 在原始字节流中查找所有字节对齐的非重叠 HEX 匹配区间（非 HEX 过滤器或无命中返回空集合）。
    /// </summary>
    public IReadOnlyList<ByteSpan> FindHexByteSpans(ReadOnlySpan<byte> raw)
    {
        if (IsEmpty || _needleBytes is not { Length: > 0 } nb || raw.Length < nb.Length)
            return Array.Empty<ByteSpan>();

        var needleSpan = nb.AsSpan();
        var first = raw.IndexOf(needleSpan);
        if (first < 0)
            return Array.Empty<ByteSpan>();

        var list = new List<ByteSpan>();
        var pos = first;
        var needleLen = needleSpan.Length;
        while (pos >= 0)
        {
            list.Add(new ByteSpan(pos, needleLen));
            var nextStart = pos + needleLen;
            if (nextStart > raw.Length - needleLen)
                break;
            var rel = raw.Slice(nextStart).IndexOf(needleSpan);
            pos = rel < 0 ? -1 : nextStart + rel;
        }
        return list;
    }

    /// <summary>
    /// 按指定 <paramref name="encoding"/>（UTF-8 / GBK / ASCII 等）解码原始字节并执行大小写不敏感文本匹配，
    /// 再将每个命中的字符区间精准反推回原始字节区间 [byteStart, byteLen)。
    /// 优雅容忍包尾截断或非法多字节序列，绝不抛异常或返回越界区间。
    /// </summary>
    public IReadOnlyList<ByteSpan> FindTextByteSpans(ReadOnlySpan<byte> raw, Encoding encoding)
    {
        ArgumentNullException.ThrowIfNull(encoding);
        if (IsEmpty || raw.IsEmpty)
            return Array.Empty<ByteSpan>();

        var codePage = encoding.CodePage;

        // 快路径 1：单字节编码（ASCII / Latin1 / Windows-1252 等），每字节严格对应 1 个字符
        if (encoding.IsSingleByte)
            return FindTextByteSpansSingleByte(raw, encoding);

        // 快路径 2：UTF-8 或 GBK 在纯 ASCII 数据下 1 字节严格对应 1 字符
        if ((codePage == 65001 || codePage == 936) && Ascii.IsValid(raw))
            return FindTextByteSpansAsciiDirect(raw);

        // 精确多字节解码与反推路径
        if (codePage == 65001)
            return FindTextByteSpansUtf8(raw);

        if (codePage == 936)
            return FindTextByteSpansGbk(raw);

        return FindTextByteSpansGeneric(raw, encoding);
    }

    /// <summary>按 <see cref="TextEncodingMode"/> 解析编码后执行文本→字节区间反推。</summary>
    public IReadOnlyList<ByteSpan> FindTextByteSpans(ReadOnlySpan<byte> raw, TextEncodingMode encodingMode)
        => FindTextByteSpans(raw, RxFilter.ResolveEncoding(raw, encodingMode));

    /// <summary>
    /// 合并 HEX 字节匹配（若 <see cref="HasHexBytes"/> 为 true）与编码反推文本字节匹配，
    /// 排序并合并重叠或相邻的字节区间。
    /// </summary>
    public IReadOnlyList<ByteSpan> FindAllMatchingByteSpans(ReadOnlySpan<byte> raw, Encoding encoding)
    {
        ArgumentNullException.ThrowIfNull(encoding);
        if (IsEmpty || raw.IsEmpty)
            return Array.Empty<ByteSpan>();

        var hexSpans = HasHexBytes ? FindHexByteSpans(raw) : Array.Empty<ByteSpan>();
        var textSpans = FindTextByteSpans(raw, encoding);

        if (hexSpans.Count == 0 && textSpans.Count == 0)
            return Array.Empty<ByteSpan>();

        if (hexSpans.Count == 0)
            return RxFilter.CoalesceByteSpans(textSpans, raw.Length);

        if (textSpans.Count == 0)
            return RxFilter.CoalesceByteSpans(hexSpans, raw.Length);

        var combined = new List<ByteSpan>(hexSpans.Count + textSpans.Count);
        for (var i = 0; i < hexSpans.Count; i++) combined.Add(hexSpans[i]);
        for (var i = 0; i < textSpans.Count; i++) combined.Add(textSpans[i]);
        return RxFilter.CoalesceByteSpans(combined, raw.Length);
    }

    /// <summary>按 <see cref="TextEncodingMode"/> 合并 HEX 与文本字节匹配区间。</summary>
    public IReadOnlyList<ByteSpan> FindAllMatchingByteSpans(ReadOnlySpan<byte> raw, TextEncodingMode encodingMode)
        => FindAllMatchingByteSpans(raw, RxFilter.ResolveEncoding(raw, encodingMode));

    // -------------------- 内部辅助实现 --------------------

    private static bool ContainsBracketed(string templateName, string needle)
    {
        var totalLen = templateName.Length + 2;
        if (needle.Length > totalLen) return false;

        char[]? rented = null;
        var buf = totalLen <= 256
            ? stackalloc char[256]
            : (rented = ArrayPool<char>.Shared.Rent(totalLen));
        try
        {
            var span = buf[..totalLen];
            span[0] = '[';
            templateName.AsSpan().CopyTo(span.Slice(1));
            span[totalLen - 1] = ']';
            return span.IndexOf(needle.AsSpan(), StringComparison.OrdinalIgnoreCase) >= 0;
        }
        finally
        {
            if (rented is not null)
                ArrayPool<char>.Shared.Return(rented);
        }
    }

    private static IReadOnlyList<TextSpan> FindTextSpansCore(
        ReadOnlySpan<char> haystack,
        ReadOnlySpan<char> needle,
        int maxSpans)
    {
        if (needle.IsEmpty || haystack.Length < needle.Length || maxSpans <= 0)
            return Array.Empty<TextSpan>();

        var first = haystack.IndexOf(needle, StringComparison.OrdinalIgnoreCase);
        if (first < 0)
            return Array.Empty<TextSpan>();

        var list = new List<TextSpan>();
        var pos = first;
        var needleLen = needle.Length;
        while (pos >= 0 && list.Count < maxSpans)
        {
            list.Add(new TextSpan(pos, needleLen));
            var nextStart = pos + needleLen;
            if (nextStart > haystack.Length - needleLen)
                break;
            var rel = haystack.Slice(nextStart).IndexOf(needle, StringComparison.OrdinalIgnoreCase);
            pos = rel < 0 ? -1 : nextStart + rel;
        }
        return list;
    }

    private IReadOnlyList<ByteSpan> FindTextByteSpansAsciiDirect(ReadOnlySpan<byte> raw)
    {
        if (raw.Length < _needleText.Length)
            return Array.Empty<ByteSpan>();

        char[]? rented = null;
        var buf = raw.Length <= 256
            ? stackalloc char[256]
            : (rented = ArrayPool<char>.Shared.Rent(raw.Length));
        try
        {
            var chars = buf[..raw.Length];
            for (var i = 0; i < raw.Length; i++)
                chars[i] = (char)raw[i];

            var textSpans = FindTextSpansCore(chars, _needleText.AsSpan(), int.MaxValue);
            if (textSpans.Count == 0)
                return Array.Empty<ByteSpan>();

            var result = new ByteSpan[textSpans.Count];
            for (var i = 0; i < textSpans.Count; i++)
                result[i] = new ByteSpan(textSpans[i].Start, textSpans[i].Length);
            return result;
        }
        finally
        {
            if (rented is not null)
                ArrayPool<char>.Shared.Return(rented);
        }
    }

    private IReadOnlyList<ByteSpan> FindTextByteSpansSingleByte(ReadOnlySpan<byte> raw, Encoding encoding)
    {
        var decoder = encoding.GetDecoder();
        decoder.Fallback = ReplacementFallback;

        var maxChars = Math.Max(raw.Length, encoding.GetMaxCharCount(raw.Length));
        char[]? rented = null;
        var buf = maxChars <= 256
            ? stackalloc char[256]
            : (rented = ArrayPool<char>.Shared.Rent(maxChars));
        try
        {
            decoder.Convert(raw, buf, flush: true, out _, out var charsUsed, out _);
            var chars = buf[..charsUsed];
            var textSpans = FindTextSpansCore(chars, _needleText.AsSpan(), int.MaxValue);
            if (textSpans.Count == 0)
                return Array.Empty<ByteSpan>();

            var result = new List<ByteSpan>(textSpans.Count);
            for (var i = 0; i < textSpans.Count; i++)
            {
                var start = Math.Clamp(textSpans[i].Start, 0, raw.Length);
                var end = Math.Clamp(textSpans[i].Start + textSpans[i].Length, start, raw.Length);
                if (end > start)
                    result.Add(new ByteSpan(start, end - start));
            }
            return result.Count > 0 ? result : Array.Empty<ByteSpan>();
        }
        finally
        {
            if (rented is not null)
                ArrayPool<char>.Shared.Return(rented);
        }
    }

    private IReadOnlyList<ByteSpan> FindTextByteSpansUtf8(ReadOnlySpan<byte> raw)
    {
        // 单字节 UTF-8 最多产出 1 char，故 raw.Length 必为 UTF-16 字符数上界
        char[]? rented = null;
        var buf = raw.Length <= 256
            ? stackalloc char[256]
            : (rented = ArrayPool<char>.Shared.Rent(raw.Length));
        try
        {
            // Pass 1：使用 Rune.DecodeFromUtf8（与 RFC 3629 最大合法前缀规则一致）零异常解码
            var charLen = 0;
            var bi = 0;
            while (bi < raw.Length)
            {
                var status = Rune.DecodeFromUtf8(raw.Slice(bi), out var rune, out var consumed);
                if (consumed <= 0) consumed = 1;
                if (status != OperationStatus.Done)
                {
                    buf[charLen++] = '\uFFFD';
                }
                else
                {
                    charLen += rune.EncodeToUtf16(buf.Slice(charLen));
                }
                bi += consumed;
            }

            var textSpans = FindTextSpansCore(buf[..charLen], _needleText.AsSpan(), int.MaxValue);
            if (textSpans.Count == 0)
                return Array.Empty<ByteSpan>();

            // Pass 2：仅在确实命中时按相同步进将每个 char 区间精确映射到原始字节范围
            var result = new List<ByteSpan>(textSpans.Count);
            var matchIdx = 0;
            var curChar = 0;
            var curMatchStartByte = -1;
            var targetStart = textSpans[0].Start;
            var targetEnd = targetStart + textSpans[0].Length;

            bi = 0;
            while (bi < raw.Length && matchIdx < textSpans.Count)
            {
                var status = Rune.DecodeFromUtf8(raw.Slice(bi), out var rune, out var consumed);
                if (consumed <= 0) consumed = 1;
                var cCount = status == OperationStatus.Done ? rune.Utf16SequenceLength : 1;
                var nextChar = curChar + cCount;
                var nextByte = Math.Min(raw.Length, bi + consumed);

                // 一个代理对（cCount == 2）可能跨 match 边界，需用循环处理可能在同一码点内开始/结束的匹配
                while (matchIdx < textSpans.Count)
                {
                    if (curMatchStartByte < 0 && targetStart < nextChar)
                        curMatchStartByte = bi;

                    if (curMatchStartByte >= 0 && targetEnd <= nextChar)
                    {
                        var byteLen = nextByte - curMatchStartByte;
                        if (byteLen > 0)
                            result.Add(new ByteSpan(curMatchStartByte, byteLen));

                        curMatchStartByte = -1;
                        matchIdx++;
                        if (matchIdx < textSpans.Count)
                        {
                            targetStart = textSpans[matchIdx].Start;
                            targetEnd = targetStart + textSpans[matchIdx].Length;
                            continue;
                        }
                    }
                    break;
                }

                curChar = nextChar;
                bi = nextByte;
            }

            return result.Count > 0 ? result : Array.Empty<ByteSpan>();
        }
        finally
        {
            if (rented is not null)
                ArrayPool<char>.Shared.Return(rented);
        }
    }

    private IReadOnlyList<ByteSpan> FindTextByteSpansGbk(ReadOnlySpan<byte> raw)
    {
        // GBK 每个有效序列（1 字节或 2 字节）产出 1 个 UTF-16 char，故 raw.Length 必为上界
        char[]? rented = null;
        var buf = raw.Length <= 256
            ? stackalloc char[256]
            : (rented = ArrayPool<char>.Shared.Rent(raw.Length));
        try
        {
            var decoder = SafeGbkEncoding.GetDecoder();
            Span<char> oneChar = stackalloc char[2];

            // Pass 1：按 GBK 字节边界规则解码
            var charLen = 0;
            var bi = 0;
            while (bi < raw.Length)
            {
                var b = raw[bi];
                if (b < 0x80)
                {
                    buf[charLen++] = (char)b;
                    bi++;
                }
                else if (b is >= 0x81 and <= 0xFE)
                {
                    if (bi + 1 < raw.Length)
                    {
                        var b2 = raw[bi + 1];
                        if (b2 is >= 0x40 and <= 0xFE && b2 != 0x7F)
                        {
                            decoder.Reset();
                            decoder.Convert(raw.Slice(bi, 2), oneChar, flush: true, out _, out var used, out _);
                            if (used > 0)
                            {
                                for (var k = 0; k < used && charLen < buf.Length; k++)
                                    buf[charLen++] = oneChar[k];
                            }
                            else if (charLen < buf.Length)
                            {
                                buf[charLen++] = '\uFFFD';
                            }
                            bi += 2;
                            continue;
                        }
                    }
                    // 截断或非法次字节：当前首字节输出替换符，不吞下一字节
                    buf[charLen++] = '\uFFFD';
                    bi++;
                }
                else
                {
                    decoder.Reset();
                    decoder.Convert(raw.Slice(bi, 1), oneChar, flush: true, out _, out var used, out _);
                    if (used > 0)
                    {
                        for (var k = 0; k < used && charLen < buf.Length; k++)
                            buf[charLen++] = oneChar[k];
                    }
                    else
                    {
                        buf[charLen++] = '\uFFFD';
                    }
                    bi++;
                }
            }

            var textSpans = FindTextSpansCore(buf[..charLen], _needleText.AsSpan(), int.MaxValue);
            if (textSpans.Count == 0)
                return Array.Empty<ByteSpan>();

            // Pass 2：按完全相同的 GBK 字节步进反推原始字节范围
            var result = new List<ByteSpan>(textSpans.Count);
            var matchIdx = 0;
            var curChar = 0;
            var curMatchStartByte = -1;
            var targetStart = textSpans[0].Start;
            var targetEnd = targetStart + textSpans[0].Length;

            bi = 0;
            while (bi < raw.Length && matchIdx < textSpans.Count)
            {
                var b = raw[bi];
                int consumed;
                int cCount;
                if (b < 0x80)
                {
                    consumed = 1;
                    cCount = 1;
                }
                else if (b is >= 0x81 and <= 0xFE && bi + 1 < raw.Length && raw[bi + 1] is >= 0x40 and <= 0xFE && raw[bi + 1] != 0x7F)
                {
                    consumed = 2;
                    decoder.Reset();
                    decoder.Convert(raw.Slice(bi, 2), oneChar, flush: true, out _, out var used, out _);
                    cCount = Math.Max(1, used);
                }
                else
                {
                    consumed = 1;
                    cCount = 1;
                }

                var nextChar = curChar + cCount;
                var nextByte = Math.Min(raw.Length, bi + consumed);

                while (matchIdx < textSpans.Count)
                {
                    if (curMatchStartByte < 0 && targetStart < nextChar)
                        curMatchStartByte = bi;

                    if (curMatchStartByte >= 0 && targetEnd <= nextChar)
                    {
                        var byteLen = nextByte - curMatchStartByte;
                        if (byteLen > 0)
                            result.Add(new ByteSpan(curMatchStartByte, byteLen));

                        curMatchStartByte = -1;
                        matchIdx++;
                        if (matchIdx < textSpans.Count)
                        {
                            targetStart = textSpans[matchIdx].Start;
                            targetEnd = targetStart + textSpans[matchIdx].Length;
                            continue;
                        }
                    }
                    break;
                }

                curChar = nextChar;
                bi = nextByte;
            }

            return result.Count > 0 ? result : Array.Empty<ByteSpan>();
        }
        finally
        {
            if (rented is not null)
                ArrayPool<char>.Shared.Return(rented);
        }
    }

    private IReadOnlyList<ByteSpan> FindTextByteSpansGeneric(ReadOnlySpan<byte> raw, Encoding encoding)
    {
        var decoder = encoding.GetDecoder();
        decoder.Fallback = ReplacementFallback;

        var maxChars = Math.Max(raw.Length * 2, encoding.GetMaxCharCount(raw.Length) + 4);
        var chars = ArrayPool<char>.Shared.Rent(maxChars);
        var charByteStarts = ArrayPool<int>.Shared.Rent(maxChars);
        var charByteEnds = ArrayPool<int>.Shared.Rent(maxChars);

        try
        {
            var charLen = 0;
            var unitByteStart = 0;
            Span<char> stepBuf = stackalloc char[8];

            for (var b = 0; b < raw.Length; b++)
            {
                decoder.Convert(raw.Slice(b, 1), stepBuf, flush: false, out _, out var produced, out _);
                if (produced <= 0) continue;

                var isSingleSurrogatePair = produced == 2
                    && char.IsHighSurrogate(stepBuf[0])
                    && char.IsLowSurrogate(stepBuf[1]);

                if (b == unitByteStart || produced == 1 || isSingleSurrogatePair)
                {
                    for (var k = 0; k < produced && charLen < maxChars; k++)
                    {
                        chars[charLen] = stepBuf[k];
                        charByteStarts[charLen] = unitByteStart;
                        charByteEnds[charLen] = b + 1;
                        charLen++;
                    }
                }
                else
                {
                    // 当前字节逼出了前序悬空字节的替换符以及当前字节自身字符
                    var tailCount = produced >= 2
                        && char.IsHighSurrogate(stepBuf[produced - 2])
                        && char.IsLowSurrogate(stepBuf[produced - 1])
                        ? 2
                        : 1;
                    var prefixCount = produced - tailCount;
                    for (var k = 0; k < prefixCount && charLen < maxChars; k++)
                    {
                        chars[charLen] = stepBuf[k];
                        charByteStarts[charLen] = unitByteStart;
                        charByteEnds[charLen] = b;
                        charLen++;
                    }
                    for (var k = prefixCount; k < produced && charLen < maxChars; k++)
                    {
                        chars[charLen] = stepBuf[k];
                        charByteStarts[charLen] = b;
                        charByteEnds[charLen] = b + 1;
                        charLen++;
                    }
                }
                unitByteStart = b + 1;
            }

            // 冲刷包尾不完整多字节残留
            decoder.Convert(ReadOnlySpan<byte>.Empty, stepBuf, flush: true, out _, out var flushed, out _);
            for (var k = 0; k < flushed && charLen < maxChars; k++)
            {
                chars[charLen] = stepBuf[k];
                charByteStarts[charLen] = Math.Min(unitByteStart, raw.Length);
                charByteEnds[charLen] = raw.Length;
                charLen++;
            }

            var textSpans = FindTextSpansCore(chars.AsSpan(0, charLen), _needleText.AsSpan(), int.MaxValue);
            if (textSpans.Count == 0)
                return Array.Empty<ByteSpan>();

            var result = new List<ByteSpan>(textSpans.Count);
            for (var i = 0; i < textSpans.Count; i++)
            {
                var ts = textSpans[i];
                var firstIdx = ts.Start;
                var lastIdx = ts.Start + ts.Length - 1;
                if (firstIdx < 0 || lastIdx >= charLen) continue;
                var bStart = Math.Clamp(charByteStarts[firstIdx], 0, raw.Length);
                var bEnd = Math.Clamp(charByteEnds[lastIdx], bStart, raw.Length);
                if (bEnd > bStart)
                    result.Add(new ByteSpan(bStart, bEnd - bStart));
            }
            return result.Count > 0 ? result : Array.Empty<ByteSpan>();
        }
        finally
        {
            ArrayPool<char>.Shared.Return(chars);
            ArrayPool<int>.Shared.Return(charByteStarts);
            ArrayPool<int>.Shared.Return(charByteEnds);
        }
    }
}
