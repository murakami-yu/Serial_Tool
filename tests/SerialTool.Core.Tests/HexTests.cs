using SerialTool.Core;
using Xunit;

namespace SerialTool.Core.Tests;

public class HexTests
{
    [Theory]
    [InlineData("AA 55 01", new byte[] { 0xAA, 0x55, 0x01 })]
    [InlineData("aa55 01", new byte[] { 0xAA, 0x55, 0x01 })]
    [InlineData("AA-55,0F\n01", new byte[] { 0xAA, 0x55, 0x0F, 0x01 })]
    [InlineData("Aa:b5", new byte[] { 0xAA, 0xB5 })]
    public void Parse_TolerantFormats(string input, byte[] expected)
    {
        Assert.True(Hex.TryParse(input, out var bytes));
        Assert.Equal(expected, bytes);
    }

    [Fact]
    public void Parse_Empty_ReturnsEmptyArray()
    {
        Assert.True(Hex.TryParse("", out var bytes));
        Assert.Empty(bytes);
        Assert.True(Hex.TryParse(null, out bytes));
        Assert.Empty(bytes);
    }

    [Theory]
    [InlineData("AA5")]        // 奇数位
    [InlineData("GG")]          // 非法字符
    [InlineData("AA 0G")]       // 混入非法字符
    [InlineData("0x55")]        // 前缀不支持
    public void Parse_Invalid_ReturnsFalse(string input)
        => Assert.False(Hex.TryParse(input, out _));

    [Fact]
    public void Encode_UpperCaseSpaceSeparated()
    {
        Assert.Equal("AA 55 01", Hex.Encode(new byte[] { 0xAA, 0x55, 0x01 }));
        Assert.Equal(string.Empty, Hex.Encode(Array.Empty<byte>()));
    }

    [Fact]
    public void Encode_RoundTrip_WithParse()
    {
        Assert.True(Hex.TryParse("AA 55 01", out var bytes));
        Assert.Equal("AA 55 01", Hex.Encode(bytes));
    }

    [Fact]
    public void ToAscii_PrintableAndDot()
    {
        Assert.Equal("A..z", Hex.ToAscii(new byte[] { 0x41, 0x01, 0x7F, 0x7A }));
        Assert.Equal(string.Empty, Hex.ToAscii(Array.Empty<byte>()));
    }

    [Fact]
    public void TryParseDetailed_ValidAndEmpty_ReturnsNullError()
    {
        Assert.True(Hex.TryParse("AA 55,01-0F:a0", out var bytes, out var err));
        Assert.Null(err);
        Assert.Equal(new byte[] { 0xAA, 0x55, 0x01, 0x0F, 0xA0 }, bytes);

        Assert.True(Hex.TryParse("  ,-: ", out var empty, out var emptyErr));
        Assert.Null(emptyErr);
        Assert.Empty(empty);

        Assert.True(Hex.TryParse(null, out var nullBytes, out var nullErr));
        Assert.Null(nullErr);
        Assert.Empty(nullBytes);
    }

    [Theory]
    [InlineData("AA 0G", "第 5 个字符", "'G'")]
    [InlineData("AA G", "第 4 个字符", "'G'")]
    [InlineData("0x55", "第 2 个字符", "'x'")]
    public void TryParseDetailed_InvalidChar_ReportsPositionAndChar(string input, string expectedPos, string expectedChar)
    {
        Assert.False(Hex.TryParse(input, out var bytes, out var err));
        Assert.Empty(bytes);
        Assert.NotNull(err);
        Assert.Contains(expectedPos, err);
        Assert.Contains(expectedChar, err);
    }

    [Theory]
    [InlineData("AA5", "第 3 个字符")]
    [InlineData("AA 5", "第 4 个字符")]
    [InlineData("F", "第 1 个字符")]
    public void TryParseDetailed_OddDigits_ReportsPositionAndOddHint(string input, string expectedPos)
    {
        Assert.False(Hex.TryParse(input, out var bytes, out var err));
        Assert.Empty(bytes);
        Assert.NotNull(err);
        Assert.Contains(expectedPos, err);
        Assert.Contains("奇数", err);
    }

    [Theory]
    [InlineData("aaaaaa", 6, "aa aa aa", 8)]
    [InlineData("aaaaaaa", 7, "aa aa aa a", 10)]
    [InlineData("aaggffee", 8, "aa gg ff ee", 11)]
    [InlineData("AA5501", 6, "AA 55 01", 8)]
    [InlineData("01,02-03:04", 11, "01 02 03 04", 11)]
    [InlineData("a", 1, "a", 1)]
    [InlineData("aa", 2, "aa", 2)]
    [InlineData("aaa", 3, "aa a", 4)]
    [InlineData("aa aaa", 6, "aa aa a", 7)]
    [InlineData("aa  bb   cc", 11, "aa bb cc", 8)]
    [InlineData("", 0, "", 0)]
    public void FormatInput_GroupsByTwoAndMapsCaret(string raw, int caret, string expectedText, int expectedCaret)
    {
        var res = Hex.FormatInput(raw, caret, keepTrailingSpace: false);
        Assert.Equal(expectedText, res.Text);
        Assert.Equal(expectedCaret, res.CaretIndex);
    }

    [Fact]
    public void FormatInput_KeepTrailingSpace_OnlyWhenManuallyTypedAtEvenBoundary()
    {
        // 手动键入空格：成对末尾保留单个尾随空格，双空格折叠为单空格
        var r1 = Hex.FormatInput("aa ", 3, keepTrailingSpace: true);
        Assert.Equal("aa ", r1.Text);
        Assert.Equal(3, r1.CaretIndex);

        var r2 = Hex.FormatInput("aa  ", 4, keepTrailingSpace: true);
        Assert.Equal("aa ", r2.Text);
        Assert.Equal(3, r2.CaretIndex);

        // 奇数位后按空格不留悬空空格
        var rOdd = Hex.FormatInput("a ", 2, keepTrailingSpace: true);
        Assert.Equal("a", rOdd.Text);
        Assert.Equal(1, rOdd.CaretIndex);

        // 退格删掉第 3 个字符后变成 "aa "（keepTrailingSpace = false）：自动回收尾随空格
        var rBack = Hex.FormatInput("aa ", 3, keepTrailingSpace: false);
        Assert.Equal("aa", rBack.Text);
        Assert.Equal(2, rBack.CaretIndex);

        // 中间 "aa| bb" 按空格跳到空格后 "aa |bb"
        var rMid = Hex.FormatInput("aa  bb", 3, keepTrailingSpace: true);
        Assert.Equal("aa bb", rMid.Text);
        Assert.Equal(3, rMid.CaretIndex);
    }

    [Fact]
    public void FormatInput_MiddleInsertAndMultiline_PreservesCaretAndNewlines()
    {
        // 在 "a|a bb" 中间键入 'f' -> "afa bb" (caret 2) -> "af ab b" (caret 2)
        var mid1 = Hex.FormatInput("afa bb", 2, keepTrailingSpace: false);
        Assert.Equal("af ab b", mid1.Text);
        Assert.Equal(2, mid1.CaretIndex);

        // 再键入 'f' -> "aff ab b" (caret 3) -> "af fa bb" (caret 4)
        var mid2 = Hex.FormatInput("aff ab b", 3, keepTrailingSpace: false);
        Assert.Equal("af fa bb", mid2.Text);
        Assert.Equal(4, mid2.CaretIndex);

        // 保留多行换行
        var multi = Hex.FormatInput("aa55\r\n0102", 10, keepTrailingSpace: false);
        Assert.Equal("aa 55\r\n01 02", multi.Text);
        Assert.Equal(12, multi.CaretIndex);

        // 末尾空行保持光标在第二行
        var trailingNl = Hex.FormatInput("aa55\r\n", 6, keepTrailingSpace: false);
        Assert.Equal("aa 55\r\n", trailingNl.Text);
        Assert.Equal(7, trailingNl.CaretIndex);
    }

    [Fact]
    public void Diagnose_ValidHex_NoErrors()
    {
        var d = Hex.Diagnose("aa aa aa");
        Assert.True(d.IsValid);
        Assert.False(d.HasInvalidChar);
        Assert.False(d.HasOddNibble);
        Assert.Equal(3, d.ByteCount);
        Assert.Null(d.ErrorMessage);
        Assert.Empty(d.ErrorSpans);
    }

    [Fact]
    public void Diagnose_OddNibbleOnly_UnderlinesLastCharWithoutInvalidCharFlag()
    {
        var d = Hex.Diagnose("aa aa aa a");
        Assert.False(d.IsValid);
        Assert.False(d.HasInvalidChar);
        Assert.True(d.HasOddNibble);
        Assert.Equal(3, d.ByteCount);
        Assert.Single(d.ErrorSpans);
        Assert.Equal(new HexErrorSpan(9, 1, HexErrorKind.OddNibble), d.ErrorSpans[0]);
    }

    [Fact]
    public void Diagnose_InvalidChars_UnderlinesContiguousBadCharsAndSetsInvalidFlag()
    {
        var d = Hex.Diagnose("aa gg ff ee");
        Assert.False(d.IsValid);
        Assert.True(d.HasInvalidChar);
        Assert.False(d.HasOddNibble);
        Assert.Single(d.ErrorSpans);
        Assert.Equal(new HexErrorSpan(3, 2, HexErrorKind.InvalidChar), d.ErrorSpans[0]);
        Assert.Contains("'g'", d.ErrorMessage);
    }

    [Fact]
    public void Diagnose_FirstErrorOnly_RevealsNextErrorAfterFix()
    {
        // 混合：既有非法 gg，末尾又缺 1 位 e -> 仅显示第一处错误 gg
        var d1 = Hex.Diagnose("aa gg ff e");
        Assert.True(d1.HasInvalidChar);
        Assert.True(d1.HasOddNibble);
        Assert.Single(d1.ErrorSpans);
        Assert.Equal(new HexErrorSpan(3, 2, HexErrorKind.InvalidChar), d1.ErrorSpans[0]);

        // 修完 gg 为 11 后 -> 自动揭示下一处错误（末尾奇数 e）
        var d1Fixed = Hex.Diagnose("aa 11 ff e");
        Assert.False(d1Fixed.HasInvalidChar);
        Assert.True(d1Fixed.HasOddNibble);
        Assert.Single(d1Fixed.ErrorSpans);
        Assert.Equal(new HexErrorSpan(9, 1, HexErrorKind.OddNibble), d1Fixed.ErrorSpans[0]);

        // 末尾奇数字符本身是非法字符 g -> 仅一处 InvalidChar
        var d2 = Hex.Diagnose("aa aa aa g");
        Assert.True(d2.HasInvalidChar);
        Assert.True(d2.HasOddNibble);
        Assert.Single(d2.ErrorSpans);
        Assert.Equal(new HexErrorSpan(9, 1, HexErrorKind.InvalidChar), d2.ErrorSpans[0]);

        // 偶数个非分隔字符但中间含单非法字符 g -> 仅标记 g，不误伤末尾正常 f
        var d3 = Hex.Diagnose("aa gf ff");
        Assert.True(d3.HasInvalidChar);
        Assert.False(d3.HasOddNibble);
        Assert.Single(d3.ErrorSpans);
        Assert.Equal(new HexErrorSpan(3, 1, HexErrorKind.InvalidChar), d3.ErrorSpans[0]);

        // 多处离散非法字符 -> 仅显示第一处 gg；修完 gg 后再显示 zz
        var d4 = Hex.Diagnose("aa gg zz ee");
        Assert.Single(d4.ErrorSpans);
        Assert.Equal(new HexErrorSpan(3, 2, HexErrorKind.InvalidChar), d4.ErrorSpans[0]);

        var d4Next = Hex.Diagnose("aa 22 zz ee");
        Assert.Single(d4Next.ErrorSpans);
        Assert.Equal(new HexErrorSpan(6, 2, HexErrorKind.InvalidChar), d4Next.ErrorSpans[0]);

        // 多行中首行奇数、次行偶数 -> 精准标记首行末尾字符而非次行正常字节
        var d5 = Hex.Diagnose("aa a\r\nbb");
        Assert.False(d5.HasInvalidChar);
        Assert.True(d5.HasOddNibble);
        Assert.Single(d5.ErrorSpans);
        Assert.Equal(new HexErrorSpan(3, 1, HexErrorKind.OddNibble), d5.ErrorSpans[0]);
    }
}
