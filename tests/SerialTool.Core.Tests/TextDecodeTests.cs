using System.Text;
using SerialTool.Core;
using Xunit;

namespace SerialTool.Core.Tests;

public class TextDecodeTests
{
    static TextDecodeTests()
    {
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
    }

    [Fact]
    public void PureAscii_Passthrough()
    {
        var bytes = "Hello 123"u8.ToArray();
        Assert.Equal("Hello 123", TextDecode.ToDisplay(bytes));
    }

    [Fact]
    public void Utf8Chinese_Decoded()
    {
        var bytes = "育种测试"u8.ToArray();
        Assert.Equal("育种测试", TextDecode.ToDisplay(bytes));
    }

    [Fact]
    public void GbkChinese_Decoded()
    {
        // 设备发 GBK 编码中文（非法 UTF-8 → 走 GBK 分支）
        var gbk = Encoding.GetEncoding("GBK");
        var bytes = gbk.GetBytes("育种温度 25.6C");
        Assert.Equal("育种温度 25.6C", TextDecode.ToDisplay(bytes));
    }

    [Fact]
    public void ControlChars_Dots()
    {
        var bytes = new byte[] { 0x41, 0x01, 0x0D, 0x0A, 0x7F, 0x42 };
        Assert.Equal("A....B", TextDecode.ToDisplay(bytes));
    }

    [Fact]
    public void MixedChineseAndControl()
    {
        var gbk = Encoding.GetEncoding("GBK");
        // 0x01/0x00 在 GBK 中是单字节，不会破坏后续汉字对齐（0xAA 等前导字节会错位配对）
        var bytes = new byte[] { 0x01 }.Concat(gbk.GetBytes("种")).Concat(new byte[] { 0x00 }).ToArray();
        Assert.Equal(".种.", TextDecode.ToDisplay(bytes));
    }

    [Fact]
    public void EmptyInput()
        => Assert.Equal(string.Empty, TextDecode.ToDisplay(Array.Empty<byte>()));

    [Fact]
    public void ToDisplay_ExplicitEncodingAndPreserveNewlines()
    {
        var gbk = Encoding.GetEncoding("GBK");
        var gbkBytes = gbk.GetBytes("第一行\r\n第二\t行\x01完");
        Assert.Equal("第一行\n第二\t行.完",
            TextDecode.ToDisplay(gbkBytes, TextEncodingMode.Gbk, preserveNewlines: true));

        var utf8Bytes = "行1\r\n行2\r行3\t\x02"u8.ToArray();
        Assert.Equal("行1\n行2\n行3\t.",
            TextDecode.ToDisplay(utf8Bytes, TextEncodingMode.Utf8, preserveNewlines: true));
    }

    [Fact]
    public void StreamTextDecoder_SplitUtf8AcrossPackets_DecodesCleanly()
    {
        var full = "育种测试🚀完成"u8.ToArray(); // 含 3 字节中文 + 4 字节 emoji
        var decUtf8 = new StreamTextDecoder();
        var decAuto = new StreamTextDecoder();

        var sbUtf8 = new StringBuilder();
        var sbAuto = new StringBuilder();
        // 逐字节投喂：最极端跨包拆断场景
        foreach (var b in full)
        {
            var one = new[] { b };
            sbUtf8.Append(decUtf8.Decode(one, TextEncodingMode.Utf8));
            sbAuto.Append(decAuto.Decode(one, TextEncodingMode.Auto));
        }
        sbUtf8.Append(decUtf8.Flush(TextEncodingMode.Utf8));
        sbAuto.Append(decAuto.Flush(TextEncodingMode.Auto));

        Assert.Equal("育种测试🚀完成", sbUtf8.ToString());
        Assert.Equal("育种测试🚀完成", sbAuto.ToString());
    }

    [Fact]
    public void StreamTextDecoder_SplitGbkAcrossPackets_DecodesCleanly()
    {
        var gbk = Encoding.GetEncoding("GBK");
        var full = gbk.GetBytes("OK:育种温度25.6度");

        var decGbk = new StreamTextDecoder();
        var decAuto = new StreamTextDecoder();

        var sbGbk = new StringBuilder();
        var sbAuto = new StringBuilder();
        foreach (var b in full)
        {
            var one = new[] { b };
            sbGbk.Append(decGbk.Decode(one, TextEncodingMode.Gbk));
            sbAuto.Append(decAuto.Decode(one, TextEncodingMode.Auto));
        }
        sbGbk.Append(decGbk.Flush(TextEncodingMode.Gbk));
        sbAuto.Append(decAuto.Flush(TextEncodingMode.Auto));

        Assert.Equal("OK:育种温度25.6度", sbGbk.ToString());
        Assert.Equal("OK:育种温度25.6度", sbAuto.ToString());
    }

    [Fact]
    public void StreamTextDecoder_SplitCrLf_AndReset()
    {
        var dec = new StreamTextDecoder();
        var p1 = dec.Decode("line1\r"u8, TextEncodingMode.Utf8, preserveNewlines: true);
        var p2 = dec.Decode("\nline2\r"u8, TextEncodingMode.Utf8, preserveNewlines: true);
        var p3 = dec.Decode("line3"u8, TextEncodingMode.Utf8, preserveNewlines: true);
        Assert.Equal("line1\nline2\nline3", p1 + p2 + p3);

        // 半截 UTF-8 遇 Reset 应清空不污染后续数据
        Assert.Equal(string.Empty, dec.Decode(new byte[] { 0xE6, 0xB5 }, TextEncodingMode.Utf8));
        dec.Reset();
        Assert.Equal("AB", dec.Decode("AB"u8, TextEncodingMode.Utf8));
    }
}
