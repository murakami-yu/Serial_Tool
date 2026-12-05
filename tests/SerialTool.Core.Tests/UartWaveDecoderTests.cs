using SerialTool.Core.Framing;

namespace SerialTool.Core.Tests;

public class UartWaveDecoderTests
{
    [Fact]
    public void EncodeAndDecode_All256ByteValues_MatchingBaud_ZeroFramingErrors()
    {
        var allBytes = Enumerable.Range(0, 256).Select(i => (byte)i).ToArray();
        var edges = new List<WaveEdge>();
        int level = 1;

        double endSec = UartWaveDecoder.EncodeBytes(allBytes, 0.001, 115200, ref level, edges, gapBits: 0.25);
        Assert.Equal(1, level);
        Assert.True(endSec > 0.001);

        var decoded = UartWaveDecoder.Decode(edges, 115200);
        Assert.Equal(256, decoded.Count);
        for (int i = 0; i < 256; i++)
        {
            Assert.Equal((byte)i, decoded[i].Value);
            Assert.False(decoded[i].FramingError);
            Assert.Equal(10, decoded[i].Bits.Length);
            Assert.Equal(0, decoded[i].Bits[0]); // Start bit = 0
            Assert.Equal(1, decoded[i].Bits[9]); // Stop bit = 1
        }
    }

    [Fact]
    public void EncodeAndDecode_ZeroGap_BackToBackBytes_DecodeCleanly()
    {
        byte[] data = { 0x00, 0xFF, 0x55, 0xAA, 0x01, 0x80 };
        var edges = new List<WaveEdge>();
        int level = 1;

        UartWaveDecoder.EncodeBytes(data, 0.0, 9600, ref level, edges, gapBits: 0.0);
        var decoded = UartWaveDecoder.Decode(edges, 9600);

        Assert.Equal(data.Length, decoded.Count);
        for (int i = 0; i < data.Length; i++)
        {
            Assert.Equal(data[i], decoded[i].Value);
            Assert.False(decoded[i].FramingError);
        }
    }

    [Fact]
    public void EncodeAndDecode_ChainedChunks_PreserveTimingAndValues()
    {
        var edges = new List<WaveEdge>();
        int level = 1;

        double t1 = UartWaveDecoder.EncodeBytes(new byte[] { 0xAA, 0x55 }, 0.0, 57600, ref level, edges);
        double t2 = UartWaveDecoder.EncodeBytes(new byte[] { 0x01, 0x02, 0x03 }, t1 + 0.002, 57600, ref level, edges);

        Assert.True(t2 > t1 + 0.002);
        var decoded = UartWaveDecoder.Decode(edges, 57600);
        Assert.Equal(new byte[] { 0xAA, 0x55, 0x01, 0x02, 0x03 }, decoded.Select(d => d.Value).ToArray());
        Assert.All(decoded, d => Assert.False(d.FramingError));
        Assert.True(decoded[2].StartSec >= t1 + 0.002 - 1e-9);
    }

    [Fact]
    public void Decode_MismatchedBaud_FlagsFramingError()
    {
        byte[] data = { 0xAA, 0x55, 0x05, 0x81, 0x12, 0x34, 0x56, 0x78, 0x3C };
        var edges = new List<WaveEdge>();
        int level = 1;

        // 真实 115200 bps 发送，却按 38400 bps 或 57600 bps 错误解码 → 必检出帧错误
        UartWaveDecoder.EncodeBytes(data, 0.0, 115200, ref level, edges, gapBits: 0.25);

        var wrongSlow = UartWaveDecoder.Decode(edges, 57600);
        Assert.Contains(wrongSlow, d => d.FramingError);

        var wrongFast = UartWaveDecoder.Decode(edges, 230400);
        Assert.Contains(wrongFast, d => d.FramingError);
    }

    [Fact]
    public void LevelAt_ReturnsIdleBeforeFirstEdgeAndTracksTransitions()
    {
        var edges = new List<WaveEdge>();
        int level = 1;
        UartWaveDecoder.EncodeBytes(new byte[] { 0x01 }, 1.0, 1000, ref level, edges); // bit = 1ms

        Assert.Equal(1, UartWaveDecoder.LevelAt(edges, 0.5));      // 起始前空闲高电平
        Assert.Equal(0, UartWaveDecoder.LevelAt(edges, 1.0005));   // Start bit (0)
        Assert.Equal(1, UartWaveDecoder.LevelAt(edges, 1.0015));   // D0 = 1
        Assert.Equal(0, UartWaveDecoder.LevelAt(edges, 1.0025));   // D1 = 0
        Assert.Equal(1, UartWaveDecoder.LevelAt(edges, 1.0095));   // Stop bit = 1
        Assert.Equal(1, UartWaveDecoder.LevelAt(edges, 5.0));      // 结束后空闲高电平
    }

    [Theory]
    [InlineData(0xAA, true, false, false, "AA")]
    [InlineData(0xAA, true, false, true, "0xAA")]
    [InlineData(0xAA, true, true, false, "AA!")]
    [InlineData(0xAA, true, true, true, "0xAA!")]
    [InlineData(0x41, false, false, false, "A")]
    [InlineData(0x41, false, false, true, "'A'")]
    [InlineData(0x41, false, true, false, "A!")]
    [InlineData(0x41, false, true, true, "'A'!")]
    [InlineData(0x0D, false, false, false, @"\r")]
    [InlineData(0x0A, false, false, false, @"\n")]
    [InlineData(0x09, false, false, false, @"\t")]
    [InlineData(0x00, false, false, false, "␀")]
    [InlineData(0xFF, false, false, false, "·")]
    [InlineData(0x0A, false, true, true, @"'\n'!")]
    public void FormatByte_UnifiedHexAndTextFormatting(
        byte value, bool hexMode, bool fe, bool crosshair, string expected)
    {
        Assert.Equal(expected, UartWaveDecoder.FormatByte(value, hexMode, fe, crosshair));
    }

    [Fact]
    public void InvalidArguments_Throw()
    {
        int level = 1;
        var edges = new List<WaveEdge>();
        Assert.Throws<ArgumentOutOfRangeException>(() =>
            UartWaveDecoder.EncodeBytes(new byte[] { 0x01 }, 0, 0, ref level, edges));
        Assert.Throws<ArgumentOutOfRangeException>(() =>
            UartWaveDecoder.Decode(edges, -9600));
    }
}
