using SerialTool.Core;
using Xunit;

namespace SerialTool.Core.Tests;

public class RxFilterTests
{
    private static readonly byte[] Hay = { 0xAA, 0x55, 0x01, 0x02 };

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
        Assert.True(RxFilter.IsMatch("hel", System.Text.Encoding.ASCII.GetBytes("hello")));
    }

    [Fact]
    public void TextNeedle_MatchesDecodedText()
    {
        _ = TextDecode.ToDisplay(Array.Empty<byte>()); // 触发静态构造：注册 GBK 编码提供程序
        var gbk = System.Text.Encoding.GetEncoding("GBK");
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
        Assert.True(RxFilter.IsMatch("-", System.Text.Encoding.ASCII.GetBytes("A-B")));
        Assert.False(RxFilter.IsMatch("-", System.Text.Encoding.ASCII.GetBytes("AB")));
    }

    [Fact]
    public void HexLikeAsciiWord_MatchesCaseInsensitiveText()
        => Assert.True(RxFilter.IsMatch("dead", System.Text.Encoding.ASCII.GetBytes("DeadBeef")));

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
}
