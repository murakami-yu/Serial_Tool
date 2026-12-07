using System.Diagnostics;
using System.Text;
using SerialTool.Core;
using Xunit;

namespace SerialTool.Core.Tests;

public class RxTextSearchTests
{
    [Fact]
    public void Compile_EmptyAndNullQuery_ReturnsEmptyValidSearch()
    {
        var s1 = RxTextSearch.Compile(null, new RxSearchOptions());
        Assert.True(s1.IsEmpty);
        Assert.True(s1.IsValid);
        Assert.Null(s1.ErrorMessage);
        Assert.Equal(string.Empty, s1.Query);
        Assert.False(s1.HasSmartHexNeedle);
        Assert.Empty(s1.FindMatchesInLine("hello", 0, 5, ReadOnlySpan<byte>.Empty, false));
        Assert.Equal(0, s1.CountMatchesInLine("hello", 0, 5, ReadOnlySpan<byte>.Empty, false));

        var s2 = RxTextSearch.Compile("");
        Assert.True(s2.IsEmpty);
        Assert.True(s2.IsValid);
    }

    [Theory]
    [InlineData("31", true)]
    [InlineData("3132", true)]
    [InlineData("31 32", true)]
    [InlineData("31-32", true)]
    [InlineData("31,32", true)]
    [InlineData("0xAA 0x55", true)]
    [InlineData("0xAA, 0x55", true)]
    [InlineData("0Xaa55", true)]
    [InlineData("  aa-55,01 ", true)]
    [InlineData("3", false)]          // 奇数位
    [InlineData("31 3", false)]       // 令牌奇数位
    [InlineData("3 1", false)]        // 拆开的单个半字节
    [InlineData("0x", false)]         // 空 0x 前缀
    [InlineData("0x1 0x2", false)]    // 0x 后奇数位
    [InlineData("10x2", false)]       // 非法中置 0x
    [InlineData("23:27:59", false)]   // 时间戳冒号绝不误识别为智能 HEX
    [InlineData("23:27", false)]
    [InlineData("OK", false)]
    [InlineData("   ", false)]
    [InlineData("---", false)]
    public void Compile_SmartHexParsing_FollowsStrictRules(string query, bool expectedSmartHex)
    {
        var search = RxTextSearch.Compile(query, new RxSearchOptions(MatchCase: false, UseRegex: false, SmartHexBytes: true));
        Assert.True(search.IsValid);
        Assert.Equal(expectedSmartHex, search.HasSmartHexNeedle);

        var disabled = RxTextSearch.Compile(query, new RxSearchOptions(MatchCase: false, UseRegex: false, SmartHexBytes: false));
        Assert.False(disabled.HasSmartHexNeedle);

        var regex = RxTextSearch.Compile(query, new RxSearchOptions(MatchCase: false, UseRegex: true, SmartHexBytes: true));
        Assert.False(regex.HasSmartHexNeedle);
    }

    [Fact]
    public void PlainText_MatchesCaseSensitivityAndTimestampPrefix()
    {
        const string line = "[23:27:59.123] ← Hello HELLO hello";
        const int bodyStart = 17;
        var raw = Encoding.UTF8.GetBytes("Hello HELLO hello");

        // 大小写不敏感
        var insensitive = RxTextSearch.Compile("hello", new RxSearchOptions(MatchCase: false));
        var m1 = insensitive.FindMatchesInLine(line, bodyStart, line.Length - bodyStart, raw, isHexBody: false);
        Assert.Equal(3, m1.Count);
        Assert.Equal(3, insensitive.CountMatchesInLine(line, bodyStart, line.Length - bodyStart, raw, isHexBody: false));

        // 大小写敏感
        var sensitive = RxTextSearch.Compile("HELLO", new RxSearchOptions(MatchCase: true));
        var m2 = sensitive.FindMatchesInLine(line, bodyStart, line.Length - bodyStart, raw, isHexBody: false);
        Assert.Single(m2);
        Assert.Equal(new TextSpan(23, 5), m2[0].VisualSpans[0]);
        Assert.Equal(1, sensitive.CountMatchesInLine(line, bodyStart, line.Length - bodyStart, raw, isHexBody: false));

        // 直接搜索时间戳
        var tsSearch = RxTextSearch.Compile("23:27:59", new RxSearchOptions());
        var m3 = tsSearch.FindMatchesInLine(line, bodyStart, line.Length - bodyStart, raw, isHexBody: false);
        Assert.Single(m3);
        Assert.Equal(1, m3[0].PrimaryStart);
        Assert.Equal(8, m3[0].PrimaryLength);
        Assert.Equal(1, tsSearch.CountMatchesInLine(line, bodyStart, line.Length - bodyStart, raw, isHexBody: false));
    }

    [Theory]
    [InlineData("3132")]
    [InlineData("31 32")]
    [InlineData("31-32")]
    [InlineData("31,32")]
    [InlineData("0x31 0x32")]
    [InlineData("0x3132")]
    public void SmartHex_FlatHexBody_MatchesWithoutDuplication(string query)
    {
        var raw = new byte[] { 0x31, 0x32, 0x33 };
        var body = Hex.Encode(raw); // "31 32 33"
        var prefix = "[23:27:59.123] ← ";
        var fullLine = prefix + body;

        var search = RxTextSearch.Compile(query, new RxSearchOptions(SmartHexBytes: true));
        var matches = search.FindMatchesInLine(fullLine, prefix.Length, body.Length, raw, isHexBody: true);
        var count = search.CountMatchesInLine(fullLine, prefix.Length, body.Length, raw, isHexBody: true);

        Assert.Single(matches);
        Assert.Equal(1, count);
        Assert.Equal(prefix.Length, matches[0].PrimaryStart);
        Assert.Equal(5, matches[0].PrimaryLength);
        Assert.Equal(new[] { new TextSpan(prefix.Length, 5) }, matches[0].VisualSpans);
    }

    [Fact]
    public void SmartHex_NeverFalselyMatchesTimestamp_AndDeduplicatesSharedBodyHits()
    {
        var raw = new byte[] { 0x23, 0x27, 0x59 };
        var body = Hex.Encode(raw); // "23 27 59"
        var prefix = "[23:27:59.123] ← ";
        var fullLine = prefix + body;

        // "23:27:59" 只匹配时间戳，绝不误撞 HEX 正文 "23 27 59"
        var tsOnly = RxTextSearch.Compile("23:27:59", new RxSearchOptions(SmartHexBytes: true));
        var mTs = tsOnly.FindMatchesInLine(fullLine, prefix.Length, body.Length, raw, isHexBody: true);
        Assert.Single(mTs);
        Assert.Equal(1, mTs[0].PrimaryStart);
        Assert.Equal(8, mTs[0].PrimaryLength);
        Assert.Equal(1, tsOnly.CountMatchesInLine(fullLine, prefix.Length, body.Length, raw, isHexBody: true));

        // "2327" 在不含 0x23 0x27 的行上绝不误撞时间戳 [23:27:59.123]
        var otherRaw = new byte[] { 0x11, 0x22, 0x33 };
        var otherBody = Hex.Encode(otherRaw);
        var otherLine = prefix + otherBody;
        var s2327 = RxTextSearch.Compile("2327", new RxSearchOptions(SmartHexBytes: true));
        Assert.Empty(s2327.FindMatchesInLine(otherLine, prefix.Length, otherBody.Length, otherRaw, isHexBody: true));
        Assert.Equal(0, s2327.CountMatchesInLine(otherLine, prefix.Length, otherBody.Length, otherRaw, isHexBody: true));

        // "23" 同时命中时间戳的 "23"（123 中还有一次 "23"）与正文 "23"（正文只计 1 次，去重）
        var s23 = RxTextSearch.Compile("23", new RxSearchOptions(SmartHexBytes: true));
        var m23 = s23.FindMatchesInLine(fullLine, prefix.Length, body.Length, raw, isHexBody: true);
        var c23 = s23.CountMatchesInLine(fullLine, prefix.Length, body.Length, raw, isHexBody: true);
        Assert.Equal(3, m23.Count);
        Assert.Equal(m23.Count, c23);
        Assert.Equal(1, m23[0].PrimaryStart);             // "[23"
        Assert.Equal(11, m23[1].PrimaryStart);            // ".123"
        Assert.Equal(prefix.Length, m23[2].PrimaryStart); // 正文 "23"

        // 文本视图（isHexBody = false）下 "3132" 不会触发智能 HEX 字节匹配
        var textLine = "[23:27:59.123] ← 12";
        var s3132 = RxTextSearch.Compile("3132", new RxSearchOptions(SmartHexBytes: true));
        Assert.Empty(s3132.FindMatchesInLine(textLine, prefix.Length, 2, new byte[] { 0x31, 0x32 }, isHexBody: false));
        Assert.Equal(0, s3132.CountMatchesInLine(textLine, prefix.Length, 2, new byte[] { 0x31, 0x32 }, isHexBody: false));
    }

    [Fact]
    public void SmartHex_CrossSeparatorInParsedFrame_ProducesOneLogicalMatchWithMultipleVisualSpans()
    {
        // "[23:27:59.123] ✓ [55] AA 55 │ 81 │ 10 20 │ FF"
        var raw = new byte[] { 0xAA, 0x55, 0x81, 0x10, 0x20, 0xFF };
        var ranges = ParsedFrameByteRanges.From(raw.Length, commandOffset: 2, payloadOffset: 3, payloadLength: 2);
        var prefix = "[23:27:59.123] ✓ [55] ";
        var hexBody = "AA 55 │ 81 │ 10 20 │ FF";
        var fullLine = prefix + hexBody;
        var segments = ranges.BuildHexSegments(raw.Length, firstSegmentCharStart: prefix.Length, separatorCharLength: 3);

        // 跨 1 个 " │ "：5581 → 1 处逻辑命中，2 个 VisualSpans（"55" 与 "81"）
        var s5581 = RxTextSearch.Compile("5581", new RxSearchOptions(SmartHexBytes: true));
        var m1 = s5581.FindMatchesInLine(fullLine, prefix.Length, hexBody.Length, raw, isHexBody: true, segments);
        Assert.Single(m1);
        Assert.Equal(1, s5581.CountMatchesInLine(fullLine, prefix.Length, hexBody.Length, raw, isHexBody: true, segments));
        Assert.Equal(2, m1[0].VisualSpans.Count);
        Assert.Equal("55", fullLine.Substring(m1[0].VisualSpans[0].Start, m1[0].VisualSpans[0].Length));
        Assert.Equal("81", fullLine.Substring(m1[0].VisualSpans[1].Start, m1[0].VisualSpans[1].Length));
        Assert.Equal(m1[0].VisualSpans[0].Start, m1[0].PrimaryStart);
        Assert.Equal(m1[0].VisualSpans[1].Start + 2 - m1[0].VisualSpans[0].Start, m1[0].PrimaryLength);

        // 跨 2 个 " │ "：558110 → 1 处逻辑命中，3 个 VisualSpans（"55"、"81"、"10"）
        var s3Seg = RxTextSearch.Compile("55-81-10", new RxSearchOptions(SmartHexBytes: true));
        var m2 = s3Seg.FindMatchesInLine(fullLine, prefix.Length, hexBody.Length, raw, isHexBody: true, segments);
        Assert.Single(m2);
        Assert.Equal(1, s3Seg.CountMatchesInLine(fullLine, prefix.Length, hexBody.Length, raw, isHexBody: true, segments));
        Assert.Equal(3, m2[0].VisualSpans.Count);
        Assert.Equal("55", fullLine.Substring(m2[0].VisualSpans[0].Start, m2[0].VisualSpans[0].Length));
        Assert.Equal("81", fullLine.Substring(m2[0].VisualSpans[1].Start, m2[0].VisualSpans[1].Length));
        Assert.Equal("10", fullLine.Substring(m2[0].VisualSpans[2].Start, m2[0].VisualSpans[2].Length));

        // 模板名 "[55]" + 正文 "55" 同时命中且正文不重复
        var s55 = RxTextSearch.Compile("55", new RxSearchOptions(SmartHexBytes: true));
        var m3 = s55.FindMatchesInLine(fullLine, prefix.Length, hexBody.Length, raw, isHexBody: true, segments);
        Assert.Equal(2, m3.Count);
        Assert.Equal(2, s55.CountMatchesInLine(fullLine, prefix.Length, hexBody.Length, raw, isHexBody: true, segments));
        Assert.Equal(18, m3[0].PrimaryStart); // "[55]" 内
        Assert.Equal(prefix.Length + 3, m3[1].PrimaryStart); // Header "55"
    }

    [Fact]
    public void Regex_InvalidPatterns_ReturnConciseChineseErrorAndNoThrow()
    {
        foreach (var bad in new[] { "[", "(abc", "*", "[z-a]", "\\" })
        {
            var search = RxTextSearch.Compile(bad, new RxSearchOptions(UseRegex: true));
            Assert.False(search.IsValid);
            Assert.False(string.IsNullOrWhiteSpace(search.ErrorMessage));
            Assert.Contains("正则", search.ErrorMessage);
            Assert.Empty(search.FindMatchesInLine("abc 123", 0, 7, ReadOnlySpan<byte>.Empty, false));
            Assert.Equal(0, search.CountMatchesInLine("abc 123", 0, 7, ReadOnlySpan<byte>.Empty, false));
        }
    }

    [Theory]
    [InlineData("^", "abc", 0)]
    [InlineData("$", "abc", 0)]
    [InlineData(@"\b", "abc def", 0)]
    [InlineData("(?=a)", "aaa", 0)]
    [InlineData("a*", "aba", 2)]
    [InlineData(".*", "hello", 1)]
    public void Regex_ZeroLengthMatches_NeverLoopAndMaintainCountParity(string pattern, string line, int expectedCount)
    {
        var search = RxTextSearch.Compile(pattern, new RxSearchOptions(UseRegex: true));
        Assert.True(search.IsValid);

        var matches = search.FindMatchesInLine(line, 0, line.Length, ReadOnlySpan<byte>.Empty, false);
        var count = search.CountMatchesInLine(line, 0, line.Length, ReadOnlySpan<byte>.Empty, false);

        Assert.Equal(expectedCount, matches.Count);
        Assert.Equal(expectedCount, count);
        Assert.All(matches, m => Assert.True(m.PrimaryLength > 0));
    }

    [Fact]
    public void Regex_CatastrophicBacktracking_TerminatesSafelyViaTimeout()
    {
        // 经典 ReDoS 模式：100ms 超时保护必须在合理时间内安全返回而不抛异常
        var search = RxTextSearch.Compile("(a+)+$", new RxSearchOptions(UseRegex: true));
        Assert.True(search.IsValid);

        var evil = new string('a', 45) + "!";
        var sw = Stopwatch.StartNew();
        var matches = search.FindMatchesInLine(evil, 0, evil.Length, ReadOnlySpan<byte>.Empty, false);
        var count = search.CountMatchesInLine(evil, 0, evil.Length, ReadOnlySpan<byte>.Empty, false);
        sw.Stop();

        Assert.Empty(matches);
        Assert.Equal(0, count);
        Assert.True(sw.Elapsed < TimeSpan.FromSeconds(5), $"ReDoS 超时保护耗时异常: {sw.Elapsed}");
    }

    [Fact]
    public void Regex_MatchesTimestampAndHonorsMatchCase()
    {
        const string line = "[23:27:59.123] ← ok OK Ok";
        var ts = RxTextSearch.Compile(@"\d{2}:\d{2}:\d{2}", new RxSearchOptions(UseRegex: true));
        var mTs = ts.FindMatchesInLine(line, 17, 8, ReadOnlySpan<byte>.Empty, false);
        Assert.Single(mTs);
        Assert.Equal("23:27:59", line.Substring(mTs[0].PrimaryStart, mTs[0].PrimaryLength));

        var sensitive = RxTextSearch.Compile("OK", new RxSearchOptions(MatchCase: true, UseRegex: true));
        Assert.Single(sensitive.FindMatchesInLine(line, 17, 8, ReadOnlySpan<byte>.Empty, false));
        Assert.Equal(1, sensitive.CountMatchesInLine(line, 17, 8, ReadOnlySpan<byte>.Empty, false));

        var insensitive = RxTextSearch.Compile("OK", new RxSearchOptions(MatchCase: false, UseRegex: true));
        Assert.Equal(3, insensitive.FindMatchesInLine(line, 17, 8, ReadOnlySpan<byte>.Empty, false).Count);
        Assert.Equal(3, insensitive.CountMatchesInLine(line, 17, 8, ReadOnlySpan<byte>.Empty, false));
    }

    [Fact]
    public void SmartHex_TrailingSpaceOverlappingBody_PrefersSmartHexSpan()
    {
        var raw = new byte[] { 0x31, 0x32, 0x33 };
        var prefix = "[00:00:00.000] ← ";
        var body = Hex.Encode(raw); // "31 32 33"
        var fullLine = prefix + body;

        var search = RxTextSearch.Compile("31 32 ", new RxSearchOptions(SmartHexBytes: true));
        var matches = search.FindMatchesInLine(fullLine, prefix.Length, body.Length, raw, isHexBody: true);
        var count = search.CountMatchesInLine(fullLine, prefix.Length, body.Length, raw, isHexBody: true);

        Assert.Single(matches);
        Assert.Equal(1, count);
        Assert.Equal(new TextSpan(prefix.Length, 5), matches[0].VisualSpans[0]);
    }
}
