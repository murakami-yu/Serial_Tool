using System.Text;
using SerialTool.Core;
using SerialTool.Core.Framing;
using Xunit;

namespace SerialTool.Core.Tests;

public class RxFilterTests
{
    private static readonly byte[] Hay = { 0xAA, 0x55, 0x01, 0x02 };

    static RxFilterTests()
    {
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("   ")]
    public void EmptyNeedle_AlwaysMatches(string? needle)
        => Assert.True(RxFilter.IsMatch(needle, Hay));

    [Fact]
    public void EmptyHay_NeverMatches()
        => Assert.False(RxFilter.IsMatch("AA", Array.Empty<byte>()));

    [Theory]
    [InlineData("AA 55")]            // 完整前缀，含空格
    [InlineData("aa55")]             // 小写无分隔
    [InlineData("aa,55-01")]         // 混合分隔符
    [InlineData("5501")]             // 中段子串
    public void HexSubstring_Matches(string needle)
        => Assert.True(RxFilter.IsMatch(needle, Hay));

    [Theory]
    [InlineData("AB 55")]            // 首字节不匹配
    [InlineData("AA 56")]            // 尾字节不匹配
    [InlineData("0102AA")]           // 不连续（跨空格的字节序列不存在）
    public void HexNonSubstring_NoMatch(string needle)
        => Assert.False(RxFilter.IsMatch(needle, Hay));

    [Fact]
    public void OddHexDigits_FallsBackToTextMatch()
    {
        // "A" 是奇数位 HEX → 回退文本匹配；ToDisplay("AA 55 01 02") 无 '.' 字母 A，不命中
        Assert.False(RxFilter.IsMatch("A", Hay));
        // ASCII 文本子串命中
        Assert.True(RxFilter.IsMatch("hel", Encoding.ASCII.GetBytes("hello")));
    }

    [Fact]
    public void TextNeedle_MatchesDecodedText()
    {
        _ = TextDecode.ToDisplay(Array.Empty<byte>()); // 触发静态构造：注册 GBK 编码提供程序
        var gbk = Encoding.GetEncoding("GBK");
        Assert.True(RxFilter.IsMatch("育种", gbk.GetBytes("育种数据")));
        Assert.False(RxFilter.IsMatch("灌溉", gbk.GetBytes("育种数据")));
    }

    [Fact]
    public void NormalizeHex_StripsSeparatorsAndUppercases()
    {
        Assert.Equal("AA5501", RxFilter.NormalizeHex("aa 55,01"));
        Assert.Equal("", RxFilter.NormalizeHex(" - : "));
    }

    [Theory]
    [InlineData("A5")]        // 跨字节半字节：AA 的低半字节 A + 55 的高半字节 5
    [InlineData("50")]        // 跨字节半字节：55 的低半字节 5 + 01 的高半字节 0
    [InlineData("A5 50")]     // 连续跨字节半字节序列
    [InlineData("10")]        // 01 的低半字节 1 + 02 的高半字节 0
    public void HexCrossByteNibble_DoesNotFalseMatch(string needle)
        => Assert.False(RxFilter.IsMatch(needle, Hay));

    [Fact]
    public void SeparatorOnlyNeedle_FallsBackToTextMatch()
    {
        Assert.True(RxFilter.IsMatch("-", Encoding.ASCII.GetBytes("A-B")));
        Assert.False(RxFilter.IsMatch("-", Encoding.ASCII.GetBytes("AB")));
    }

    [Fact]
    public void HexLikeAsciiWord_MatchesCaseInsensitiveText()
        => Assert.True(RxFilter.IsMatch("dead", Encoding.ASCII.GetBytes("DeadBeef")));

    [Fact]
    public void CompiledRxFilter_PredecodedAndByteAlignedBehavior()
    {
        var empty = CompiledRxFilter.Compile("   ");
        Assert.True(empty.IsEmpty);
        Assert.True(empty.IsMatch(ReadOnlySpan<byte>.Empty));

        var hexFilter = CompiledRxFilter.Compile("AA 55");
        Assert.False(hexFilter.IsEmpty);
        Assert.True(hexFilter.IsMatch(Hay));
        Assert.False(CompiledRxFilter.Compile("A5").IsMatch(Hay));

        // 复用预解码文本，支持空原始字节（系统分隔行）匹配
        var textFilter = CompiledRxFilter.Compile("热切换");
        Assert.True(textFilter.IsMatch(ReadOnlySpan<byte>.Empty, predecodedText: "已从 COM1 热切换到 COM2"));
        Assert.False(textFilter.IsMatch(ReadOnlySpan<byte>.Empty, predecodedText: "已断开"));
        Assert.False(textFilter.IsMatch(ReadOnlySpan<byte>.Empty));
    }

    // ==================== v1.8.0 新增：模式元数据、解析帧分段、跨编码反推与投影 ====================

    [Fact]
    public void CompiledRxFilter_ExposesModeNeedleTextAndHexFlags()
    {
        var empty = CompiledRxFilter.Compile("  \t ");
        Assert.True(empty.IsEmpty);
        Assert.Equal(string.Empty, empty.NeedleText);
        Assert.False(empty.HasHexBytes);
        Assert.Equal(RxFilterMode.None, empty.Mode);

        var hexAndText = CompiledRxFilter.Compile("  aa 55  ");
        Assert.False(hexAndText.IsEmpty);
        Assert.Equal("aa 55", hexAndText.NeedleText);
        Assert.True(hexAndText.HasHexBytes);
        Assert.Equal(RxFilterMode.HexAndText, hexAndText.Mode);
        Assert.Equal(new byte[] { 0xAA, 0x55 }, hexAndText.HexBytes.ToArray());

        var textOnly = CompiledRxFilter.Compile("  OK ");
        Assert.False(textOnly.IsEmpty);
        Assert.Equal("OK", textOnly.NeedleText);
        Assert.False(textOnly.HasHexBytes);
        Assert.Equal(RxFilterMode.TextOnly, textOnly.Mode);

        var oddHex = CompiledRxFilter.Compile("A");
        Assert.False(oddHex.HasHexBytes);
        Assert.Equal(RxFilterMode.TextOnly, oddHex.Mode);
    }

    [Fact]
    public void ParsedFrameByteRanges_HandlesCommandAndNoCommandCleanly()
    {
        // 标准带命令域帧：Header [0,2), Cmd [2,4), Payload [4,6), Tail [6,7)
        var withCmd = ParsedFrameByteRanges.From(rawLength: 7, commandOffset: 2, payloadOffset: 4, payloadLength: 2);
        Assert.Equal(new ParsedFrameByteRanges(HeaderEnd: 2, CmdStart: 2, CmdEnd: 4, PayloadStart: 4, PayloadEnd: 6, TailStart: 6), withCmd);

        var segsWithCmd = withCmd.BuildHexSegments(rawLength: 7, firstSegmentCharStart: 10, separatorCharLength: 3);
        Assert.Equal(4, segsWithCmd.Length);
        Assert.Equal(new HexRenderSegment(0, 2, 10), segsWithCmd[0]); // "AA 55" -> len 5, +3 = 18
        Assert.Equal(new HexRenderSegment(2, 4, 18), segsWithCmd[1]); // "81 02" -> len 5, +3 = 26
        Assert.Equal(new HexRenderSegment(4, 6, 26), segsWithCmd[2]); // "10 20" -> len 5, +3 = 34
        Assert.Equal(new HexRenderSegment(6, 7, 34), segsWithCmd[3]); // "CS"    -> len 2

        // 无命令域帧（CommandOffset == -1）：Header [0,3), Cmd 空 [3,3), Payload [3,5), Tail [5,6)
        var noCmd = ParsedFrameByteRanges.From(rawLength: 6, commandOffset: -1, payloadOffset: 3, payloadLength: 2);
        Assert.Equal(new ParsedFrameByteRanges(HeaderEnd: 3, CmdStart: 3, CmdEnd: 3, PayloadStart: 3, PayloadEnd: 5, TailStart: 5), noCmd);

        var segsNoCmd = noCmd.BuildHexSegments(rawLength: 6, firstSegmentCharStart: 0, separatorCharLength: 3);
        Assert.Equal(3, segsNoCmd.Length);
        Assert.Equal(new HexRenderSegment(0, 3, 0), segsNoCmd[0]);  // "AA 55 02" -> len 8, +3 = 11
        Assert.Equal(new HexRenderSegment(3, 5, 11), segsNoCmd[1]); // "10 20"    -> len 5, +3 = 19
        Assert.Equal(new HexRenderSegment(5, 6, 19), segsNoCmd[2]); // "CS"

        // ParsedFrame 重载与越界钳位保护
        var pf = new ParsedFrame(DateTime.UnixEpoch, new byte[4], true, "", "T", CommandOffset: -1, PayloadOffset: 10, PayloadLength: 10);
        var clamped = ParsedFrameByteRanges.From(pf);
        Assert.Equal(new ParsedFrameByteRanges(4, 4, 4, 4, 4, 4), clamped);
    }

    [Fact]
    public void MatchesParsedFrameMeta_CaseInsensitiveAndEmptyBehavior()
    {
        var empty = CompiledRxFilter.Compile("");
        Assert.False(empty.MatchesParsedFrameMeta("Modbus", "temp=25.5", "校验错误"));

        var fTpl = CompiledRxFilter.Compile("modbus");
        Assert.True(fTpl.MatchesParsedFrameMeta("Modbus-RTU", null, null));
        Assert.False(fTpl.MatchesParsedFrameMeta("Sensor", "temp=25", ""));

        var fBracket = CompiledRxFilter.Compile("[modbus]");
        Assert.True(fBracket.MatchesParsedFrameMeta("Modbus", null, null));
        Assert.False(fBracket.MatchesParsedFrameMeta("", null, null));

        var fSum = CompiledRxFilter.Compile("TEMP=25");
        Assert.True(fSum.MatchesParsedFrameMeta("Sensor", "temp=25.5°C", null));

        var fErr = CompiledRxFilter.Compile("校验错误");
        Assert.True(fErr.MatchesParsedFrameMeta("Sensor", null, "校验错误(期望 AA 实际 BB)"));
    }

    [Fact]
    public void FindTextSpans_CaseInsensitiveNonOverlappingAndCappedAt64()
    {
        var empty = CompiledRxFilter.Compile("  ");
        Assert.Empty(empty.FindTextSpans("hello"));

        var f = CompiledRxFilter.Compile("aa");
        var spans = f.FindTextSpans("AaAaA");
        Assert.Equal(new[] { new TextSpan(0, 2), new TextSpan(2, 2) }, spans);

        // 上限 64 段保护
        var repeated = string.Concat(Enumerable.Repeat("OK ", 100));
        var okFilter = CompiledRxFilter.Compile("ok");
        var capped = okFilter.FindTextSpans(repeated);
        Assert.Equal(64, capped.Count);
        Assert.Equal(new TextSpan(0, 2), capped[0]);
        Assert.Equal(new TextSpan(63 * 3, 2), capped[63]);
    }

    [Fact]
    public void FindHexByteSpans_FindsAllNonOverlappingByteMatches()
    {
        var f = CompiledRxFilter.Compile("AA AA");
        var spans = f.FindHexByteSpans(new byte[] { 0xAA, 0xAA, 0xAA, 0xAA, 0xAA });
        Assert.Equal(new[] { new ByteSpan(0, 2), new ByteSpan(2, 2) }, spans);

        var textOnly = CompiledRxFilter.Compile("OK");
        Assert.Empty(textOnly.FindHexByteSpans(Encoding.ASCII.GetBytes("OK")));
    }

    [Fact]
    public void FindTextByteSpans_Utf8AndGbkCrossModeMapping()
    {
        var gbk = Encoding.GetEncoding("GBK");
        var utf8Bytes = Encoding.UTF8.GetBytes("前育种OK");
        var gbkBytes = gbk.GetBytes("前育种OK");

        var filterZh = CompiledRxFilter.Compile("育种");
        // UTF-8: '前' 3B [0..3), '育种' 6B [3..9), 'OK' 2B [9..11)
        Assert.Equal(new[] { new ByteSpan(3, 6) }, filterZh.FindTextByteSpans(utf8Bytes, Encoding.UTF8));
        // GBK 编码去解 UTF-8 字节不会匹配中文词
        Assert.Empty(filterZh.FindTextByteSpans(utf8Bytes, gbk));

        // GBK: '前' 2B [0..2), '育种' 4B [2..6), 'OK' 2B [6..8)
        Assert.Equal(new[] { new ByteSpan(2, 4) }, filterZh.FindTextByteSpans(gbkBytes, gbk));
        // UTF-8 编码去解 GBK 字节不会匹配中文词
        Assert.Empty(filterZh.FindTextByteSpans(gbkBytes, Encoding.UTF8));

        // 混合中文 + 大小写不敏感 ASCII
        var filterMix = CompiledRxFilter.Compile("种ok");
        Assert.Equal(new[] { new ByteSpan(6, 5) }, filterMix.FindTextByteSpans(utf8Bytes, Encoding.UTF8));
        Assert.Equal(new[] { new ByteSpan(4, 4) }, filterMix.FindTextByteSpans(gbkBytes, gbk));

        // TextEncodingMode 重载
        Assert.Equal(new[] { new ByteSpan(2, 4) }, filterZh.FindTextByteSpans(gbkBytes, TextEncodingMode.Gbk));
        Assert.Equal(new[] { new ByteSpan(3, 6) }, filterZh.FindTextByteSpans(utf8Bytes, TextEncodingMode.Auto));
    }

    [Fact]
    public void FindTextByteSpans_TruncatedAndInvalidMultiByteSequencesNeverThrowOrOverflow()
    {
        var gbk = Encoding.GetEncoding("GBK");
        var strictUtf8 = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: true);

        // 非法首字节 0xE4 后紧跟合法 3 字节 UTF-8 '中' (E4 B8 AD)
        var malformedUtf8 = new byte[] { 0xE4, 0xE4, 0xB8, 0xAD, 0xE4, 0xB8 }; // 末尾截断 2 字节
        var fZhong = CompiledRxFilter.Compile("中");
        var spans = fZhong.FindTextByteSpans(malformedUtf8, strictUtf8);
        Assert.Equal(new[] { new ByteSpan(1, 3) }, spans);

        // 非法字节 0xFF 位于 "OK" 之前：绝不可因 U+FFFD 编码回 3 字节而偏移越界
        var invalidLeadUtf8 = new byte[] { 0xFF, (byte)'O', (byte)'K', 0xE4 };
        var fOk = CompiledRxFilter.Compile("ok");
        Assert.Equal(new[] { new ByteSpan(1, 2) }, fOk.FindTextByteSpans(invalidLeadUtf8, strictUtf8));

        // 4 字节 UTF-8 代理对 Emoji (F0 9F 98 80)
        var emojiUtf8 = Encoding.UTF8.GetBytes("A😀B");
        var fEmoji = CompiledRxFilter.Compile("😀");
        Assert.Equal(new[] { new ByteSpan(1, 4) }, fEmoji.FindTextByteSpans(emojiUtf8, Encoding.UTF8));
        Assert.Equal(new[] { new ByteSpan(5, 1) }, CompiledRxFilter.Compile("b").FindTextByteSpans(emojiUtf8, Encoding.UTF8));

        // GBK 截断尾字节（'育' = D3 FD + 孤立首字节 D6）
        var truncatedGbk = new byte[] { 0xD3, 0xFD, 0xD6 };
        Assert.Equal(new[] { new ByteSpan(0, 2) }, CompiledRxFilter.Compile("育").FindTextByteSpans(truncatedGbk, gbk));
        Assert.Empty(CompiledRxFilter.Compile("种").FindTextByteSpans(truncatedGbk, gbk));

        // GBK 孤立首字节 + 空格 + OK（不应吞掉空格或导致 OK 字节偏移漂移）
        var strayLeadGbk = new byte[] { 0xD3, 0x20, (byte)'O', (byte)'K' };
        Assert.Equal(new[] { new ByteSpan(2, 2) }, fOk.FindTextByteSpans(strayLeadGbk, gbk));

        // ASCII 非法高字节 + OK（高字节不误匹配 '?'）
        var asciiInvalid = new byte[] { 0xFF, (byte)'O', (byte)'K' };
        Assert.Equal(new[] { new ByteSpan(1, 2) }, fOk.FindTextByteSpans(asciiInvalid, Encoding.ASCII));
        Assert.Empty(CompiledRxFilter.Compile("?").FindTextByteSpans(asciiInvalid, Encoding.ASCII));

        // 通用编码（UTF-16LE）含尾部截断单字节
        var utf16WithTruncatedTail = new byte[] { (byte)'O', 0x00, (byte)'K', 0x00, (byte)'X' };
        Assert.Equal(new[] { new ByteSpan(0, 4) }, fOk.FindTextByteSpans(utf16WithTruncatedTail, Encoding.Unicode));
    }

    [Fact]
    public void FindAllMatchingByteSpans_MergesHexAndTextAndCoalescesAdjacent()
    {
        var f = CompiledRxFilter.Compile("dead");
        // [DE AD] + ASCII "dead" 相邻 → 合并为 [0, 6)
        var adjacent = new byte[] { 0xDE, 0xAD, (byte)'d', (byte)'e', (byte)'a', (byte)'d' };
        Assert.Equal(new[] { new ByteSpan(0, 6) }, f.FindAllMatchingByteSpans(adjacent, Encoding.UTF8));

        // 中间插入 0x20 → 保持两段 [0, 2) 与 [3, 4)
        var separated = new byte[] { 0xDE, 0xAD, 0x20, (byte)'D', (byte)'E', (byte)'A', (byte)'D' };
        Assert.Equal(new[] { new ByteSpan(0, 2), new ByteSpan(3, 4) }, f.FindAllMatchingByteSpans(separated, Encoding.UTF8));
    }

    [Fact]
    public void ProjectByteSpansToHexCharSpans_MergesContinuousZerosAndEnforces64Cap()
    {
        // 100 个连续 0x00（即使传入 100 个独立 ByteSpan）合并为 1 个连续字符区间 [0, 299)
        var hundredZeros = new byte[100];
        var filterZero = CompiledRxFilter.Compile("00");
        var rawSpans = filterZero.FindHexByteSpans(hundredZeros);
        Assert.Equal(100, rawSpans.Count);

        var projected = RxFilter.ProjectByteSpansToHexCharSpans(rawSpans, hundredZeros.Length);
        Assert.Single(projected);
        Assert.Equal(new TextSpan(0, 299), projected[0]);

        // 100 个间隔命中的 0x00（00 FF 00 FF ...）触发 64 段上限保护
        var alternating = new byte[200];
        for (var i = 0; i < alternating.Length; i++)
            alternating[i] = (i & 1) == 0 ? (byte)0x00 : (byte)0xFF;

        var altSpans = filterZero.FindAllMatchingByteSpans(alternating, Encoding.UTF8);
        Assert.Equal(100, altSpans.Count);
        var cappedProjected = RxFilter.ProjectByteSpansToHexCharSpans(altSpans, alternating.Length, maxCharSpans: 64);
        Assert.Equal(64, cappedProjected.Count);
        Assert.Equal(new TextSpan(0, 2), cappedProjected[0]);
        Assert.Equal(new TextSpan(63 * 2 * 3, 2), cappedProjected[63]);
    }

    [Fact]
    public void ProjectByteSpansToSegmentedHexCharSpans_NeverPaintsAcrossSeparator()
    {
        // Header [0,2) "AA 55" @10, " │ " @15..18, Cmd [2,3) "81" @18, " │ " @20..23, Payload [3,5) "10 20" @23, " │ " @28..31, Tail [5,6) "FF" @31
        var ranges = ParsedFrameByteRanges.From(rawLength: 6, commandOffset: 2, payloadOffset: 3, payloadLength: 2);
        var segments = ranges.BuildHexSegments(rawLength: 6, firstSegmentCharStart: 10, separatorCharLength: 3);

        // 跨 Header + Cmd + Payload 的连续字节 [1, 4) -> 55, 81, 10
        var spans = RxFilter.ProjectByteSpansToSegmentedHexCharSpans(
            new[] { new ByteSpan(1, 3) },
            rawLength: 6,
            segments);

        Assert.Equal(
            new[]
            {
                new TextSpan(13, 2), // Header 中的 "55"（绝不包含 15..18 的 " │ "）
                new TextSpan(18, 2), // Cmd 中的 "81"（绝不包含 20..23 的 " │ "）
                new TextSpan(23, 2), // Payload 中的 "10"
            },
            spans);

        // 同段内相邻字节 [3, 4) + [4, 5) 在 Payload 段内合并为单段 "10 20"
        var mergedInSeg = RxFilter.ProjectByteSpansToSegmentedHexCharSpans(
            new[] { new ByteSpan(3, 1), new ByteSpan(4, 1) },
            rawLength: 6,
            segments);
        Assert.Equal(new[] { new TextSpan(23, 5) }, mergedInSeg);
    }
}
