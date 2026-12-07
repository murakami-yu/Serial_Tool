using System.Runtime.CompilerServices;
using System.Text.RegularExpressions;

namespace SerialTool.Core;

/// <summary>接收区快速查找选项（Ctrl+F）。</summary>
public readonly record struct RxSearchOptions(
    bool MatchCase = false,
    bool UseRegex = false,
    bool SmartHexBytes = true);

/// <summary>
/// 单行内的一个逻辑查找命中。
/// 常规文本/正则命中包含 1 个 <see cref="VisualSpans"/>；智能 HEX 跨 " │ " 分隔符命中为 1 个逻辑命中并携带多个 <see cref="VisualSpans"/>。
/// </summary>
public sealed record RxLineMatch(
    int PrimaryStart,
    int PrimaryLength,
    IReadOnlyList<TextSpan> VisualSpans);

/// <summary>
/// 接收区快速查找编译引擎：
/// 支持大小写敏感、带 ReDoS 超时与零长保护的正则表达式，以及非正则模式下的智能 HEX 字节匹配（支持跨 " │ " 分隔符且绝不误撞时间戳）。
/// </summary>
public sealed class RxTextSearch
{
    private static readonly TimeSpan RegexTimeout = TimeSpan.FromMilliseconds(100);

    private readonly Regex? _regex;
    private readonly byte[]? _smartHexBytes;

    private RxTextSearch(
        string query,
        RxSearchOptions options,
        Regex? regex,
        byte[]? smartHexBytes,
        bool isValid,
        string? errorMessage)
    {
        Query = query;
        Options = options;
        _regex = regex;
        _smartHexBytes = smartHexBytes;
        IsValid = isValid;
        ErrorMessage = errorMessage;
    }

    /// <summary>原始查询词（null 规范为空串）。</summary>
    public string Query { get; }

    /// <summary>编译使用的查找选项。</summary>
    public RxSearchOptions Options { get; }

    /// <summary>查询词是否为空。</summary>
    public bool IsEmpty => Query.Length == 0;

    /// <summary>查询是否合法（无效正则时为 false）。</summary>
    public bool IsValid { get; }

    /// <summary>无效正则时的简洁中文诊断信息；合法时为 null。</summary>
    public string? ErrorMessage { get; }

    /// <summary>是否已解析出可用于 HEX 正文字节级匹配的智能 HEX 目标字节序列。</summary>
    public bool HasSmartHexNeedle => _smartHexBytes is { Length: > 0 };

    /// <summary>使用默认选项编译查找器。</summary>
    public static RxTextSearch Compile(string? query)
        => Compile(query, new RxSearchOptions());

    /// <summary>按指定选项编译查找器（无效正则不抛异常，返回 IsValid = false 与中文 ErrorMessage）。</summary>
    public static RxTextSearch Compile(string? query, RxSearchOptions options)
    {
        var normalized = query ?? string.Empty;
        if (normalized.Length == 0)
            return new RxTextSearch(string.Empty, options, regex: null, smartHexBytes: null, isValid: true, errorMessage: null);

        if (options.UseRegex)
        {
            try
            {
                var regexOptions = RegexOptions.CultureInvariant
                    | (options.MatchCase ? RegexOptions.None : RegexOptions.IgnoreCase);
                var regex = new Regex(normalized, regexOptions, RegexTimeout);
                return new RxTextSearch(normalized, options, regex, smartHexBytes: null, isValid: true, errorMessage: null);
            }
            catch (ArgumentException ex)
            {
                return new RxTextSearch(normalized, options, regex: null, smartHexBytes: null, isValid: false, errorMessage: FormatRegexError(ex));
            }
        }

        byte[]? smartHex = null;
        if (options.SmartHexBytes && TryParseSmartHex(normalized, out var parsed) && parsed.Length > 0)
            smartHex = parsed;

        return new RxTextSearch(normalized, options, regex: null, smartHexBytes: smartHex, isValid: true, errorMessage: null);
    }

    /// <summary>
    /// 在单行完整显示文本上查找全部逻辑命中：
    /// 文本/正则覆盖整行（含时间戳）；启用智能 HEX 且 <paramref name="isHexBody"/> 为 true 时，
    /// 同步在 <paramref name="rawBytes"/> 上执行字节级匹配并投影至正文（平铺或跨 " │ " 分段），并与直接文本命中去重合并。
    /// </summary>
    public IReadOnlyList<RxLineMatch> FindMatchesInLine(
        string fullLineText,
        int bodyCharStart,
        int bodyCharLength,
        ReadOnlySpan<byte> rawBytes,
        bool isHexBody,
        ReadOnlySpan<HexRenderSegment> hexSegments = default,
        int maxMatches = 512)
    {
        if (IsEmpty || !IsValid || string.IsNullOrEmpty(fullLineText) || maxMatches <= 0)
            return Array.Empty<RxLineMatch>();

        if (Options.UseRegex)
            return FindRegexMatches(fullLineText, maxMatches);

        var comparison = Options.MatchCase ? StringComparison.Ordinal : StringComparison.OrdinalIgnoreCase;
        var runSmartHex = Options.SmartHexBytes && isHexBody && HasSmartHexNeedle && !rawBytes.IsEmpty;

        if (!runSmartHex)
            return FindDirectTextMatches(fullLineText, comparison, maxMatches);

        var smartMatches = FindSmartHexMatches(fullLineText, bodyCharStart, bodyCharLength, rawBytes, hexSegments, maxMatches);
        var directSpans = FindDirectTextSpans(fullLineText.AsSpan(), Query.AsSpan(), comparison, maxMatches);

        if (smartMatches.Count == 0)
            return WrapTextSpans(directSpans);

        if (directSpans.Count == 0)
            return smartMatches;

        return MergeDirectAndSmartMatches(directSpans, smartMatches, maxMatches);
    }

    /// <summary>
    /// 快速统计单行内的逻辑命中数（用于被筛选隐藏行的全量命中统计，尽量零分配）。
    /// </summary>
    public int CountMatchesInLine(
        string fullLineText,
        int bodyCharStart,
        int bodyCharLength,
        ReadOnlySpan<byte> rawBytes,
        bool isHexBody,
        ReadOnlySpan<HexRenderSegment> hexSegments = default)
    {
        if (IsEmpty || !IsValid || string.IsNullOrEmpty(fullLineText))
            return 0;

        if (Options.UseRegex)
            return CountRegexMatches(fullLineText);

        var comparison = Options.MatchCase ? StringComparison.Ordinal : StringComparison.OrdinalIgnoreCase;
        var runSmartHex = Options.SmartHexBytes && isHexBody && HasSmartHexNeedle && !rawBytes.IsEmpty;

        if (!runSmartHex)
            return CountDirectTextOccurrences(fullLineText.AsSpan(), Query.AsSpan(), comparison);

        // 无直接文本命中时直接走零分配智能 HEX 计数
        var lineSpan = fullLineText.AsSpan();
        var querySpan = Query.AsSpan();
        var firstDirect = lineSpan.IndexOf(querySpan, comparison);
        if (firstDirect < 0)
            return CountSmartHexMatchesOnly(fullLineText.Length, bodyCharStart, bodyCharLength, rawBytes, hexSegments);

        // 双指针无分配计数：严格与 FindMatchesInLine 去重规则一致（同正文区域重叠时优先智能 HEX）
        return CountMergedDirectAndSmart(
            lineSpan,
            querySpan,
            comparison,
            firstDirect,
            bodyCharStart,
            bodyCharLength,
            rawBytes,
            hexSegments);
    }

    // -------------------- 正则匹配 --------------------

    private IReadOnlyList<RxLineMatch> FindRegexMatches(string fullLineText, int maxMatches)
    {
        var regex = _regex!;
        List<RxLineMatch>? list = null;
        try
        {
            foreach (var vm in regex.EnumerateMatches(fullLineText))
            {
                // 零长度匹配防护：跳过 0 长命中，由引擎安全步进，杜绝死循环
                if (vm.Length <= 0)
                    continue;

                list ??= new List<RxLineMatch>();
                var span = new TextSpan(vm.Index, vm.Length);
                list.Add(new RxLineMatch(span.Start, span.Length, new[] { span }));
                if (list.Count >= maxMatches)
                    break;
            }
        }
        catch (RegexMatchTimeoutException)
        {
            // ReDoS 超时保护：安全返回已收集结果（或空），绝不卡死 UI
        }

        return list is { Count: > 0 } ? list : Array.Empty<RxLineMatch>();
    }

    private int CountRegexMatches(string fullLineText)
    {
        var regex = _regex!;
        var count = 0;
        try
        {
            foreach (var vm in regex.EnumerateMatches(fullLineText))
            {
                if (vm.Length > 0)
                    count++;
            }
        }
        catch (RegexMatchTimeoutException)
        {
            // 超时安全退出
        }
        return count;
    }

    // -------------------- 常规文本匹配 --------------------

    private IReadOnlyList<RxLineMatch> FindDirectTextMatches(
        string fullLineText,
        StringComparison comparison,
        int maxMatches)
    {
        var lineSpan = fullLineText.AsSpan();
        var querySpan = Query.AsSpan();
        var first = lineSpan.IndexOf(querySpan, comparison);
        if (first < 0)
            return Array.Empty<RxLineMatch>();

        var list = new List<RxLineMatch>();
        var pos = first;
        var qLen = querySpan.Length;
        while (pos >= 0 && list.Count < maxMatches)
        {
            var span = new TextSpan(pos, qLen);
            list.Add(new RxLineMatch(pos, qLen, new[] { span }));
            var nextStart = pos + qLen;
            if (nextStart > lineSpan.Length - qLen)
                break;
            var rel = lineSpan.Slice(nextStart).IndexOf(querySpan, comparison);
            pos = rel < 0 ? -1 : nextStart + rel;
        }
        return list;
    }

    private static List<TextSpan> FindDirectTextSpans(
        ReadOnlySpan<char> lineSpan,
        ReadOnlySpan<char> querySpan,
        StringComparison comparison,
        int maxMatches)
    {
        var list = new List<TextSpan>();
        var first = lineSpan.IndexOf(querySpan, comparison);
        if (first < 0)
            return list;

        var pos = first;
        var qLen = querySpan.Length;
        while (pos >= 0 && list.Count < maxMatches)
        {
            list.Add(new TextSpan(pos, qLen));
            var nextStart = pos + qLen;
            if (nextStart > lineSpan.Length - qLen)
                break;
            var rel = lineSpan.Slice(nextStart).IndexOf(querySpan, comparison);
            pos = rel < 0 ? -1 : nextStart + rel;
        }
        return list;
    }

    private static IReadOnlyList<RxLineMatch> WrapTextSpans(List<TextSpan> spans)
    {
        if (spans.Count == 0)
            return Array.Empty<RxLineMatch>();
        var result = new RxLineMatch[spans.Count];
        for (var i = 0; i < spans.Count; i++)
        {
            var s = spans[i];
            result[i] = new RxLineMatch(s.Start, s.Length, new[] { s });
        }
        return result;
    }

    private static int CountDirectTextOccurrences(
        ReadOnlySpan<char> lineSpan,
        ReadOnlySpan<char> querySpan,
        StringComparison comparison)
    {
        var qLen = querySpan.Length;
        if (qLen == 0 || lineSpan.Length < qLen)
            return 0;

        var count = 0;
        var pos = 0;
        while (pos <= lineSpan.Length - qLen)
        {
            var rel = lineSpan.Slice(pos).IndexOf(querySpan, comparison);
            if (rel < 0) break;
            count++;
            pos += rel + qLen;
        }
        return count;
    }

    // -------------------- 智能 HEX 字节级匹配与投影 --------------------

    private List<RxLineMatch> FindSmartHexMatches(
        string fullLineText,
        int bodyCharStart,
        int bodyCharLength,
        ReadOnlySpan<byte> rawBytes,
        ReadOnlySpan<HexRenderSegment> hexSegments,
        int maxMatches)
    {
        var result = new List<RxLineMatch>();
        var needle = _smartHexBytes.AsSpan();
        if (needle.IsEmpty || rawBytes.Length < needle.Length)
            return result;

        var lineLen = fullLineText.Length;
        var clampedBodyStart = Math.Clamp(bodyCharStart, 0, lineLen);
        var clampedBodyEnd = Math.Clamp(clampedBodyStart + Math.Max(0, bodyCharLength), clampedBodyStart, lineLen);

        var pos = 0;
        var needleLen = needle.Length;
        while (pos <= rawBytes.Length - needleLen && result.Count < maxMatches)
        {
            var rel = rawBytes.Slice(pos).IndexOf(needle);
            if (rel < 0) break;

            var bStart = pos + rel;
            if (!hexSegments.IsEmpty)
            {
                if (TryProjectSegmentedMatch(bStart, needleLen, rawBytes.Length, lineLen, hexSegments, out var match))
                    result.Add(match);
            }
            else
            {
                var cStart = clampedBodyStart + bStart * 3;
                var cLen = needleLen * 3 - 1;
                if (cLen > 0 && cStart >= clampedBodyStart && cStart + cLen <= clampedBodyEnd)
                {
                    var span = new TextSpan(cStart, cLen);
                    result.Add(new RxLineMatch(cStart, cLen, new[] { span }));
                }
            }

            pos = bStart + needleLen;
        }

        return result;
    }

    private static bool TryProjectSegmentedMatch(
        int byteStart,
        int byteLength,
        int rawLength,
        int lineLength,
        ReadOnlySpan<HexRenderSegment> hexSegments,
        out RxLineMatch match)
    {
        var bEnd = byteStart + byteLength;
        var coveredBytes = 0;
        List<TextSpan>? visualSpans = null;
        TextSpan singleSpan = default;
        var spanCount = 0;

        for (var i = 0; i < hexSegments.Length; i++)
        {
            var seg = hexSegments[i];
            var segStart = Math.Max(0, seg.ByteStart);
            var segEnd = Math.Min(rawLength, seg.ByteEnd);
            if (segEnd <= segStart) continue;

            var oStart = Math.Max(byteStart, segStart);
            var oEnd = Math.Min(bEnd, segEnd);
            if (oEnd <= oStart) continue;

            var cStart = seg.CharStart + (oStart - seg.ByteStart) * 3;
            var cLen = (oEnd - oStart) * 3 - 1;
            if (cLen <= 0 || cStart < 0 || cStart + cLen > lineLength)
                continue;

            coveredBytes += oEnd - oStart;
            var ts = new TextSpan(cStart, cLen);
            if (spanCount == 0)
            {
                singleSpan = ts;
            }
            else
            {
                visualSpans ??= new List<TextSpan>(4) { singleSpan };
                visualSpans.Add(ts);
            }
            spanCount++;
        }

        if (spanCount == 0 || coveredBytes < byteLength)
        {
            match = default!;
            return false;
        }

        if (spanCount == 1)
        {
            match = new RxLineMatch(singleSpan.Start, singleSpan.Length, new[] { singleSpan });
            return true;
        }

        var first = visualSpans![0];
        var last = visualSpans[^1];
        match = new RxLineMatch(first.Start, (last.Start + last.Length) - first.Start, visualSpans);
        return true;
    }

    private static bool TryComputeSmartHexBounds(
        int byteStart,
        int byteLength,
        int rawLength,
        int lineLength,
        int clampedBodyStart,
        int clampedBodyEnd,
        ReadOnlySpan<HexRenderSegment> hexSegments,
        out int primaryStart,
        out int primaryEnd)
    {
        if (hexSegments.IsEmpty)
        {
            var cStart = clampedBodyStart + byteStart * 3;
            var cLen = byteLength * 3 - 1;
            if (cLen > 0 && cStart >= clampedBodyStart && cStart + cLen <= clampedBodyEnd)
            {
                primaryStart = cStart;
                primaryEnd = cStart + cLen;
                return true;
            }
            primaryStart = 0;
            primaryEnd = 0;
            return false;
        }

        var bEnd = byteStart + byteLength;
        var coveredBytes = 0;
        var firstStart = -1;
        var lastEnd = -1;

        for (var i = 0; i < hexSegments.Length; i++)
        {
            var seg = hexSegments[i];
            var segStart = Math.Max(0, seg.ByteStart);
            var segEnd = Math.Min(rawLength, seg.ByteEnd);
            if (segEnd <= segStart) continue;

            var oStart = Math.Max(byteStart, segStart);
            var oEnd = Math.Min(bEnd, segEnd);
            if (oEnd <= oStart) continue;

            var cStart = seg.CharStart + (oStart - seg.ByteStart) * 3;
            var cLen = (oEnd - oStart) * 3 - 1;
            if (cLen <= 0 || cStart < 0 || cStart + cLen > lineLength)
                continue;

            coveredBytes += oEnd - oStart;
            if (firstStart < 0) firstStart = cStart;
            lastEnd = cStart + cLen;
        }

        if (firstStart < 0 || coveredBytes < byteLength)
        {
            primaryStart = 0;
            primaryEnd = 0;
            return false;
        }

        primaryStart = firstStart;
        primaryEnd = lastEnd;
        return true;
    }

    private int CountSmartHexMatchesOnly(
        int lineLen,
        int bodyCharStart,
        int bodyCharLength,
        ReadOnlySpan<byte> rawBytes,
        ReadOnlySpan<HexRenderSegment> hexSegments)
    {
        var needle = _smartHexBytes.AsSpan();
        var needleLen = needle.Length;
        if (needleLen == 0 || rawBytes.Length < needleLen)
            return 0;

        var clampedBodyStart = Math.Clamp(bodyCharStart, 0, lineLen);
        var clampedBodyEnd = Math.Clamp(clampedBodyStart + Math.Max(0, bodyCharLength), clampedBodyStart, lineLen);

        var count = 0;
        var pos = 0;
        while (pos <= rawBytes.Length - needleLen)
        {
            var rel = rawBytes.Slice(pos).IndexOf(needle);
            if (rel < 0) break;
            var bStart = pos + rel;
            if (TryComputeSmartHexBounds(bStart, needleLen, rawBytes.Length, lineLen, clampedBodyStart, clampedBodyEnd, hexSegments, out _, out _))
                count++;
            pos = bStart + needleLen;
        }
        return count;
    }

    private int CountMergedDirectAndSmart(
        ReadOnlySpan<char> lineSpan,
        ReadOnlySpan<char> querySpan,
        StringComparison comparison,
        int firstDirectPos,
        int bodyCharStart,
        int bodyCharLength,
        ReadOnlySpan<byte> rawBytes,
        ReadOnlySpan<HexRenderSegment> hexSegments)
    {
        var needle = _smartHexBytes.AsSpan();
        var needleLen = needle.Length;
        var qLen = querySpan.Length;
        var lineLen = lineSpan.Length;
        var clampedBodyStart = Math.Clamp(bodyCharStart, 0, lineLen);
        var clampedBodyEnd = Math.Clamp(clampedBodyStart + Math.Max(0, bodyCharLength), clampedBodyStart, lineLen);

        var count = 0;
        var dPos = firstDirectPos;
        var hasDirect = dPos >= 0;

        var byteCursor = 0;
        while (byteCursor <= rawBytes.Length - needleLen)
        {
            var rel = rawBytes.Slice(byteCursor).IndexOf(needle);
            if (rel < 0) break;
            var bStart = byteCursor + rel;
            byteCursor = bStart + needleLen;

            if (!TryComputeSmartHexBounds(bStart, needleLen, rawBytes.Length, lineLen, clampedBodyStart, clampedBodyEnd, hexSegments, out var sStart, out var sEnd))
                continue;

            // 先计入严格位于当前智能 HEX 命中之前的直接文本命中
            while (hasDirect && dPos + qLen <= sStart)
            {
                count++;
                AdvanceDirect(lineSpan, querySpan, comparison, ref dPos, ref hasDirect);
            }

            // 与当前智能 HEX 命中存在字符重叠的直接文本命中去重丢弃（优先智能 HEX）
            while (hasDirect && dPos < sEnd)
            {
                AdvanceDirect(lineSpan, querySpan, comparison, ref dPos, ref hasDirect);
            }

            count++;
        }

        // 计入剩余在全部智能 HEX 命中之后的直接文本命中
        while (hasDirect)
        {
            count++;
            AdvanceDirect(lineSpan, querySpan, comparison, ref dPos, ref hasDirect);
        }

        return count;
    }

    private static void AdvanceDirect(
        ReadOnlySpan<char> lineSpan,
        ReadOnlySpan<char> querySpan,
        StringComparison comparison,
        ref int dPos,
        ref bool hasDirect)
    {
        var nextStart = dPos + querySpan.Length;
        if (nextStart > lineSpan.Length - querySpan.Length)
        {
            dPos = -1;
            hasDirect = false;
            return;
        }
        var rel = lineSpan.Slice(nextStart).IndexOf(querySpan, comparison);
        if (rel < 0)
        {
            dPos = -1;
            hasDirect = false;
        }
        else
        {
            dPos = nextStart + rel;
        }
    }

    private static IReadOnlyList<RxLineMatch> MergeDirectAndSmartMatches(
        List<TextSpan> directSpans,
        List<RxLineMatch> smartMatches,
        int maxMatches)
    {
        var result = new List<RxLineMatch>(Math.Min(maxMatches, directSpans.Count + smartMatches.Count));
        var dIdx = 0;
        var sIdx = 0;

        while (sIdx < smartMatches.Count && result.Count < maxMatches)
        {
            var sm = smartMatches[sIdx++];
            var sStart = sm.PrimaryStart;
            var sEnd = sm.PrimaryStart + sm.PrimaryLength;

            while (dIdx < directSpans.Count && directSpans[dIdx].Start + directSpans[dIdx].Length <= sStart)
            {
                var ds = directSpans[dIdx++];
                result.Add(new RxLineMatch(ds.Start, ds.Length, new[] { ds }));
                if (result.Count >= maxMatches)
                    return result;
            }

            while (dIdx < directSpans.Count && directSpans[dIdx].Start < sEnd)
                dIdx++;

            result.Add(sm);
        }

        while (dIdx < directSpans.Count && result.Count < maxMatches)
        {
            var ds = directSpans[dIdx++];
            result.Add(new RxLineMatch(ds.Start, ds.Length, new[] { ds }));
        }

        return result;
    }

    // -------------------- 智能 HEX 查询解析（不吞冒号，绝不误撞 HH:mm:ss 时间戳） --------------------

    /// <summary>
    /// 解析智能 HEX 查询：容忍空格、连字符（-）、逗号（,）分隔及可选 0x/0X 令牌前缀，
    /// 要求每个非空令牌含偶数（≥2）位合法十六进制数字；冒号（:）不视为分隔符以避免将时间戳误判为 HEX。
    /// </summary>
    internal static bool TryParseSmartHex(string input, out byte[] bytes)
    {
        bytes = Array.Empty<byte>();
        if (string.IsNullOrEmpty(input))
            return false;

        var totalBytes = 0;
        var i = 0;
        var len = input.Length;

        // Pass 1：校验并统计总字节数
        while (i < len)
        {
            while (i < len && IsSmartHexSeparator(input[i]))
                i++;
            if (i >= len) break;

            if (i + 1 < len && input[i] == '0' && input[i + 1] is 'x' or 'X')
                i += 2;

            var tokenDigits = 0;
            while (i < len && !IsSmartHexSeparator(input[i]))
            {
                if (HexVal(input[i]) < 0)
                    return false;
                tokenDigits++;
                i++;
            }

            if (tokenDigits == 0 || (tokenDigits & 1) != 0)
                return false;

            totalBytes += tokenDigits / 2;
        }

        if (totalBytes == 0)
            return false;

        // Pass 2：写入字节数组
        var result = new byte[totalBytes];
        var outIdx = 0;
        i = 0;
        while (i < len)
        {
            while (i < len && IsSmartHexSeparator(input[i]))
                i++;
            if (i >= len) break;

            if (i + 1 < len && input[i] == '0' && input[i + 1] is 'x' or 'X')
                i += 2;

            while (i < len && !IsSmartHexSeparator(input[i]))
            {
                var hi = HexVal(input[i++]);
                var lo = HexVal(input[i++]);
                result[outIdx++] = (byte)((hi << 4) | lo);
            }
        }

        bytes = result;
        return true;
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static bool IsSmartHexSeparator(char c)
        => c is ' ' or '\t' or '-' or ',';

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static int HexVal(char c) => c switch
    {
        >= '0' and <= '9' => c - '0',
        >= 'a' and <= 'f' => c - 'a' + 10,
        >= 'A' and <= 'F' => c - 'A' + 10,
        _ => -1,
    };

    private static string FormatRegexError(ArgumentException ex)
    {
        if (ex is RegexParseException rpe)
        {
            return rpe.Error switch
            {
                RegexParseError.InsufficientClosingParentheses => "正则无效：缺少右括号 ')'",
                RegexParseError.InsufficientOpeningParentheses => "正则无效：多余的右括号 ')'",
                RegexParseError.UnterminatedBracket => "正则无效：缺少右中括号 ']'",
                RegexParseError.QuantifierAfterNothing => "正则无效：量词前缺少匹配项",
                RegexParseError.NestedQuantifiersNotParenthesized => "正则无效：嵌套量词未加括号",
                RegexParseError.QuantifierOrCaptureGroupOutOfRange => "正则无效：量词范围越界",
                RegexParseError.ReversedQuantifierRange => "正则无效：量词范围倒置",
                RegexParseError.ReversedCharacterRange => "正则无效：字符范围倒置",
                RegexParseError.UnescapedEndingBackslash => "正则无效：末尾存在孤立转义符 '\\'",
                RegexParseError.UnrecognizedEscape => "正则无效：无法识别的转义序列",
                RegexParseError.InvalidGroupingConstruct => "正则无效：分组语法错误",
                _ => "正则表达式语法错误",
            };
        }
        return "正则表达式语法错误";
    }
}
