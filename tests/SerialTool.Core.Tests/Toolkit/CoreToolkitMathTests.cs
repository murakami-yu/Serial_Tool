using System.Globalization;
using SerialTool.Core.Toolkit;
using Xunit;

namespace SerialTool.Core.Tests.Toolkit;

public class CoreToolkitMathTests
{
    private static readonly byte[] StandardVector = "123456789"u8.ToArray();

    // ==================== 1. EncodingConverter ====================

    [Fact]
    public void EncodingConverter_TextRoundTrip_AsciiUtf8Gbk()
    {
        const string ascii = "AT+RST\r\n";
        var asciiBytes = EncodingConverter.TextToBytes(ascii, TextEncodingKind.Ascii);
        Assert.Equal(new byte[] { 0x41, 0x54, 0x2B, 0x52, 0x53, 0x54, 0x0D, 0x0A }, asciiBytes);
        Assert.Equal(ascii, EncodingConverter.BytesToText(asciiBytes, TextEncodingKind.Ascii));

        const string zh = "中文";
        var utf8Bytes = EncodingConverter.TextToBytes(zh, TextEncodingKind.Utf8);
        Assert.Equal(new byte[] { 0xE4, 0xB8, 0xAD, 0xE6, 0x96, 0x87 }, utf8Bytes);
        Assert.Equal(zh, EncodingConverter.BytesToText(utf8Bytes, TextEncodingKind.Utf8));

        var gbkBytes = EncodingConverter.TextToBytes(zh, TextEncodingKind.Gbk);
        Assert.Equal(new byte[] { 0xD6, 0xD0, 0xCE, 0xC4 }, gbkBytes);
        Assert.Equal(zh, EncodingConverter.BytesToText(gbkBytes, TextEncodingKind.Gbk));
    }

    [Fact]
    public void EncodingConverter_BytesToText_ReplaceControlChars()
    {
        var raw = new byte[] { 0x48, 0x69, 0x00, 0x01, 0x0D, 0x0A, 0x09, 0x7F };
        Assert.Equal("Hi..\r\n\t.", EncodingConverter.BytesToText(raw, TextEncodingKind.Ascii, replaceControlChars: true));
        Assert.Equal("Hi......", EncodingConverter.BytesToPrintablePreview(raw, TextEncodingKind.Ascii, preserveNewlines: false));
    }

    [Fact]
    public void EncodingConverter_FormatBytes_AllFormats()
    {
        var sample = new byte[] { 0xAA, 0x55 };
        Assert.Equal("AA 55", EncodingConverter.FormatBytes(sample, HexOutputFormat.SpacedHex));
        Assert.Equal("AA55", EncodingConverter.FormatBytes(sample, HexOutputFormat.CompactHex));
        Assert.Equal("0xAA, 0x55", EncodingConverter.FormatBytes(sample, HexOutputFormat.Prefix0x));
        Assert.Equal("const uint8_t data[2] = { 0xAA, 0x55 };", EncodingConverter.FormatBytes(sample, HexOutputFormat.CArray));

        var mixed = new byte[] { 0x41, 0x22, 0x5C, 0x00, 0x09, 0x0A, 0x0D, 0xAA, 0xFF };
        Assert.Equal("A\\\"\\\\\\0\\t\\n\\r\\xAA\\xFF", EncodingConverter.FormatBytes(mixed, HexOutputFormat.CEscape));

        Assert.Equal(string.Empty, EncodingConverter.FormatBytes(ReadOnlySpan<byte>.Empty, HexOutputFormat.SpacedHex));
        Assert.Equal("const uint8_t data[0] = {};", EncodingConverter.FormatBytes(ReadOnlySpan<byte>.Empty, HexOutputFormat.CArray));
    }

    [Fact]
    public void EncodingConverter_CEscape_FullByteRangeRoundTrip()
    {
        var allBytes = new byte[256];
        for (var i = 0; i < 256; i++)
            allBytes[i] = (byte)i;

        var escaped = EncodingConverter.FormatBytes(allBytes, HexOutputFormat.CEscape);
        Assert.True(EncodingConverter.TryUnescapeCString(escaped, out var decoded, out var error, TextEncodingKind.Ascii), error);
        Assert.Equal(allBytes, decoded);
    }

    [Fact]
    public void EncodingConverter_UnescapeCString_SupportsTextAndErrors()
    {
        var bytes = EncodingConverter.UnescapeCString("AT+OK\\r\\n\\0\\t\\\\\\xAA\\x55");
        Assert.Equal(new byte[] { (byte)'A', (byte)'T', (byte)'+', (byte)'O', (byte)'K', 0x0D, 0x0A, 0x00, 0x09, (byte)'\\', 0xAA, 0x55 }, bytes);

        var gbkBytes = EncodingConverter.UnescapeCString("中文\\x0D\\x0A", TextEncodingKind.Gbk);
        Assert.Equal(new byte[] { 0xD6, 0xD0, 0xCE, 0xC4, 0x0D, 0x0A }, gbkBytes);

        Assert.False(EncodingConverter.TryUnescapeCString("AT\\", out _, out var err1));
        Assert.NotNull(err1);
        Assert.False(EncodingConverter.TryUnescapeCString("\\xA", out _, out var err2));
        Assert.NotNull(err2);
        Assert.False(EncodingConverter.TryUnescapeCString("\\xGG", out _, out var err3));
        Assert.NotNull(err3);
        Assert.False(EncodingConverter.TryUnescapeCString("\\q", out _, out var err4));
        Assert.NotNull(err4);
        Assert.Throws<FormatException>(() => EncodingConverter.UnescapeCString("\\xZ1"));
    }

    [Theory]
    [InlineData("AA 55 01 02", new byte[] { 0xAA, 0x55, 0x01, 0x02 })]
    [InlineData("AA550102", new byte[] { 0xAA, 0x55, 0x01, 0x02 })]
    [InlineData("aa:55-01,02\r\n", new byte[] { 0xAA, 0x55, 0x01, 0x02 })]
    [InlineData("0xAA, 0X55, 0x1, 0x02", new byte[] { 0xAA, 0x55, 0x01, 0x02 })]
    [InlineData("{ 0xAA, 0x55, 0x01, 0x02 };", new byte[] { 0xAA, 0x55, 0x01, 0x02 })]
    [InlineData("const uint8_t data[4] = { 0xAA, 0x55, 0x01, 0x02 };", new byte[] { 0xAA, 0x55, 0x01, 0x02 })]
    [InlineData("static const unsigned char buf[] = {\n  0xAA, // header\n  /* payload */ 0x55, 0x01, 0x02\n};", new byte[] { 0xAA, 0x55, 0x01, 0x02 })]
    [InlineData("   // only comment\n   /* block */ ", new byte[0])]
    public void EncodingConverter_TryParseHex_TolerantInputs(string input, byte[] expected)
    {
        var ok = EncodingConverter.TryParseHex(input, out var actual, out var error);
        Assert.True(ok, error);
        Assert.Null(error);
        Assert.Equal(expected, actual);
    }

    [Theory]
    [InlineData("AA 5")]
    [InlineData("0x123")]
    [InlineData("0x")]
    [InlineData("AA GG")]
    [InlineData("const uint8_t d[2] = { 0xAA, 0xZZ };")]
    [InlineData("{ 0xAA, 0x55")]
    [InlineData("/* unclosed comment 0xAA")]
    public void EncodingConverter_TryParseHex_RejectsMalformedInputsWithChineseError(string input)
    {
        var ok = EncodingConverter.TryParseHex(input, out var bytes, out var error);
        Assert.False(ok);
        Assert.Empty(bytes);
        Assert.False(string.IsNullOrWhiteSpace(error));
    }

    [Fact]
    public void EncodingConverter_Base64_RoundTripAndValidation()
    {
        var data = new byte[] { 0x01, 0x03, 0x00, 0x00, 0x00, 0x0A, 0xC5, 0xCD };
        var b64 = EncodingConverter.BytesToBase64(data);
        Assert.Equal("AQMAAAAKxc0=", b64);

        Assert.True(EncodingConverter.TryBase64ToBytes("AQMA\r\n AAAK xc0=", out var decoded, out var err), err);
        Assert.Equal(data, decoded);

        Assert.True(EncodingConverter.TryBase64ToBytes("   ", out var empty, out var emptyErr), emptyErr);
        Assert.Empty(empty);

        Assert.False(EncodingConverter.TryBase64ToBytes("ABC", out _, out var errLen));
        Assert.NotNull(errLen);
        Assert.False(EncodingConverter.TryBase64ToBytes("@@@@", out _, out var errChar));
        Assert.NotNull(errChar);
    }

    // ==================== 2. ChecksumCalculator ====================

    [Theory]
    [InlineData(ChecksumPreset.Xor8, 0x31u, "0x31", "31", "31", true)]
    [InlineData(ChecksumPreset.Sum8, 0xDDu, "0xDD", "DD", "DD", true)]
    [InlineData(ChecksumPreset.Sum16BigEndian, 0x01DDu, "0x01DD", "01 DD", "DD 01", true)]
    [InlineData(ChecksumPreset.Sum16LittleEndian, 0x01DDu, "0x01DD", "01 DD", "DD 01", false)]
    [InlineData(ChecksumPreset.TwosComplement8, 0x23u, "0x23", "23", "23", true)]
    [InlineData(ChecksumPreset.Lrc, 0x23u, "0x23", "23", "23", true)]
    [InlineData(ChecksumPreset.Crc8Smbus, 0xF4u, "0xF4", "F4", "F4", true)]
    [InlineData(ChecksumPreset.Crc8Maxim, 0xA1u, "0xA1", "A1", "A1", true)]
    [InlineData(ChecksumPreset.Crc8Rohc, 0xD0u, "0xD0", "D0", "D0", true)]
    [InlineData(ChecksumPreset.Crc16Modbus, 0x4B37u, "0x4B37", "4B 37", "37 4B", false)]
    [InlineData(ChecksumPreset.Crc16CcittFalse, 0x29B1u, "0x29B1", "29 B1", "B1 29", true)]
    [InlineData(ChecksumPreset.Crc16Xmodem, 0x31C3u, "0x31C3", "31 C3", "C3 31", true)]
    [InlineData(ChecksumPreset.Crc16Ibm, 0xBB3Du, "0xBB3D", "BB 3D", "3D BB", false)]
    [InlineData(ChecksumPreset.Crc16Kermit, 0x2189u, "0x2189", "21 89", "89 21", false)]
    [InlineData(ChecksumPreset.Crc32Ieee, 0xCBF43926u, "0xCBF43926", "CB F4 39 26", "26 39 F4 CB", true)]
    [InlineData(ChecksumPreset.Crc32Mpeg2, 0x0376E6E7u, "0x0376E6E7", "03 76 E6 E7", "E7 E6 76 03", true)]
    public void ChecksumCalculator_Standard123456789Vectors_AllPresets(
        ChecksumPreset preset,
        uint expectedRaw,
        string expectedValueHex,
        string expectedBe,
        string expectedLe,
        bool expectedDefaultBe)
    {
        var row = ChecksumCalculator.ComputePreset(preset, StandardVector);
        Assert.Equal(preset, row.Preset);
        Assert.Equal(expectedRaw, row.RawValue);
        Assert.Equal(expectedValueHex, row.ValueHex);
        Assert.Equal(expectedBe, row.BigEndianHex);
        Assert.Equal(expectedLe, row.LittleEndianHex);
        Assert.Equal(expectedDefaultBe, row.DefaultWireIsBigEndian);

        var expectedPrefix = Hex.Encode(StandardVector);
        Assert.Equal($"{expectedPrefix} {expectedBe}", row.FullFrameBigEndian);
        Assert.Equal($"{expectedPrefix} {expectedLe}", row.FullFrameLittleEndian);
        Assert.Equal(expectedDefaultBe ? row.FullFrameBigEndian : row.FullFrameLittleEndian, row.DefaultFullFrame);
    }

    [Fact]
    public void ChecksumCalculator_RocksoftCustomCrc_MatchesAllBuiltInCrcPresets()
    {
        byte[][] payloads =
        {
            StandardVector,
            Array.Empty<byte>(),
            new byte[] { 0x00 },
            new byte[] { 0x01, 0x03, 0x00, 0x00, 0x00, 0x0A },
            new byte[] { 0xAA, 0x55, 0xFF, 0x10, 0x20, 0x7F, 0x80 },
        };

        foreach (var preset in ChecksumCalculator.CrcPresets)
        {
            var p = ChecksumCalculator.GetPresetParams(preset);
            Assert.True(ChecksumCalculator.TryValidateCustomCrcParams(p, out var err), err);

            foreach (var payload in payloads)
            {
                var presetVal = ChecksumCalculator.ComputePresetValue(preset, payload);
                var customVal = ChecksumCalculator.ComputeCustomCrc(payload, p);
                Assert.Equal(presetVal, customVal);
            }
        }
    }

    [Fact]
    public void ChecksumCalculator_KnownModbusFrameAndExtraRocksoftVectors()
    {
        var modbusBody = new byte[] { 0x01, 0x03, 0x00, 0x00, 0x00, 0x0A };
        var modbusRow = ChecksumCalculator.ComputePreset(ChecksumPreset.Crc16Modbus, modbusBody);
        Assert.Equal("0xCDC5", modbusRow.ValueHex);
        Assert.Equal("C5 CD", modbusRow.LittleEndianHex);
        Assert.Equal("01 03 00 00 00 0A C5 CD", modbusRow.DefaultFullFrame);

        // Modbus ASCII LRC: Sum8 = 0x0E -> two's complement = 0xF2
        var lrcRow = ChecksumCalculator.ComputePreset(ChecksumPreset.Lrc, modbusBody);
        Assert.Equal("0xF2", lrcRow.ValueHex);

        // CRC-16/USB: poly=0x8005, init=0xFFFF, refin=true, refout=true, xorout=0xFFFF -> 0xB4C8
        var crc16Usb = ChecksumCalculator.ComputeCustomCrc(
            StandardVector,
            new CustomCrcParams(16, 0x8005u, 0xFFFFu, true, true, 0xFFFFu));
        Assert.Equal(0xB4C8u, crc16Usb);

        // CRC-16/X-25: poly=0x1021, init=0xFFFF, refin=true, refout=true, xorout=0xFFFF -> 0x906E
        var crc16X25 = ChecksumCalculator.ComputeCustomCrc(
            StandardVector,
            new CustomCrcParams(16, 0x1021u, 0xFFFFu, true, true, 0xFFFFu));
        Assert.Equal(0x906Eu, crc16X25);

        // CRC-32/BZIP2: poly=0x04C11DB7, init=0xFFFFFFFF, refin=false, refout=false, xorout=0xFFFFFFFF -> 0xFC891918
        var crc32Bzip2 = ChecksumCalculator.ComputeCustomCrc(
            StandardVector,
            new CustomCrcParams(32, 0x04C11DB7u, 0xFFFFFFFFu, false, false, 0xFFFFFFFFu));
        Assert.Equal(0xFC891918u, crc32Bzip2);
    }

    [Fact]
    public void ChecksumCalculator_ComputeAllPresetsAndValidation()
    {
        var all = ChecksumCalculator.ComputeAllPresets(StandardVector);
        Assert.Equal(ChecksumCalculator.AllPresets.Count, all.Count);
        Assert.Equal(16, all.Count);

        // 非 CRC 预设无 Rocksoft 参数
        Assert.False(ChecksumCalculator.TryGetPresetParams(ChecksumPreset.Xor8, out _));
        Assert.Throws<ArgumentException>(() => ChecksumCalculator.GetPresetParams(ChecksumPreset.Sum8));

        // 越界自定义参数校验
        Assert.False(ChecksumCalculator.TryValidateCustomCrcParams(new CustomCrcParams(12, 0x07u, 0, false, false, 0), out _));
        Assert.False(ChecksumCalculator.TryValidateCustomCrcParams(new CustomCrcParams(8, 0x1FFu, 0, false, false, 0), out _));
        Assert.False(ChecksumCalculator.TryValidateCustomCrcParams(new CustomCrcParams(16, 0x1021u, 0x10000u, false, false, 0), out _));
        Assert.False(ChecksumCalculator.TryValidateCustomCrcParams(new CustomCrcParams(8, 0x07u, 0, false, false, 0x100u), out _));
        Assert.Throws<ArgumentOutOfRangeException>(() =>
            ChecksumCalculator.ComputeCustomCrc(StandardVector, new CustomCrcParams(8, 0x1021u, 0, false, false, 0)));
    }

    // ==================== 3. BitRegisterModel ====================

    [Theory]
    [InlineData(BitWidth.Bits8, 0xFFUL, -1L)]
    [InlineData(BitWidth.Bits8, 0x80UL, -128L)]
    [InlineData(BitWidth.Bits8, 0x7FUL, 127L)]
    [InlineData(BitWidth.Bits16, 0xFFFFUL, -1L)]
    [InlineData(BitWidth.Bits16, 0x8000UL, -32768L)]
    [InlineData(BitWidth.Bits32, 0xFFFF_FFFFUL, -1L)]
    [InlineData(BitWidth.Bits32, 0x8000_0000UL, int.MinValue)]
    [InlineData(BitWidth.Bits64, 0xFFFF_FFFF_FFFF_FFFFUL, -1L)]
    [InlineData(BitWidth.Bits64, 0x8000_0000_0000_0000UL, long.MinValue)]
    public void BitRegisterModel_SignedAndUnsignedConversions(BitWidth width, ulong raw, long expectedSigned)
    {
        Assert.Equal(expectedSigned, BitRegisterModel.ToSigned(raw, width));
        Assert.Equal(raw, BitRegisterModel.FromSigned(expectedSigned, width));
        Assert.Equal(expectedSigned.ToString(CultureInfo.InvariantCulture), BitRegisterModel.FormatDec(raw, width, signed: true));
        Assert.Equal(raw.ToString(CultureInfo.InvariantCulture), BitRegisterModel.FormatDec(raw, width, signed: false));
    }

    [Fact]
    public void BitRegisterModel_ParseAndFormatAllBases()
    {
        Assert.Equal("1010 0101", BitRegisterModel.FormatBin(0xA5UL, BitWidth.Bits8, grouped: true));
        Assert.Equal("10100101", BitRegisterModel.FormatBin(0xA5UL, BitWidth.Bits8, grouped: false));
        Assert.Equal("245", BitRegisterModel.FormatOct(0xA5UL, BitWidth.Bits8));
        Assert.Equal("A5", BitRegisterModel.FormatHex(0xA5UL, BitWidth.Bits8));
        Assert.Equal("0x00A5", BitRegisterModel.FormatHex(0xA5UL, BitWidth.Bits16, withPrefix: true));
        Assert.Equal("1777777777777777777777", BitRegisterModel.FormatOct(ulong.MaxValue, BitWidth.Bits64));

        Assert.True(BitRegisterModel.TryParseBin("0b1010_0101", BitWidth.Bits8, out var fromBin, out var err1), err1);
        Assert.Equal(0xA5UL, fromBin);

        Assert.True(BitRegisterModel.TryParseOct("0o245", BitWidth.Bits8, out var fromOct, out var err2), err2);
        Assert.Equal(0xA5UL, fromOct);

        Assert.True(BitRegisterModel.TryParseHex("0xDEAD_BEEF", BitWidth.Bits32, out var fromHex, out var err3), err3);
        Assert.Equal(0xDEAD_BEEFUL, fromHex);

        Assert.True(BitRegisterModel.TryParseDec("-128", BitWidth.Bits8, signed: true, out var fromSignedDec, out var err4), err4);
        Assert.Equal(0x80UL, fromSignedDec);

        Assert.True(BitRegisterModel.TryParseDec("18446744073709551615", BitWidth.Bits64, signed: false, out var max64, out var err5), err5);
        Assert.Equal(ulong.MaxValue, max64);

        Assert.True(BitRegisterModel.TryParseOct("1777777777777777777777", BitWidth.Bits64, out var maxOct64, out var err6), err6);
        Assert.Equal(ulong.MaxValue, maxOct64);

        // 越界与非法字符拒绝
        Assert.False(BitRegisterModel.TryParseBin("1_0000_0000", BitWidth.Bits8, out _, out _));
        Assert.False(BitRegisterModel.TryParseOct("0o400", BitWidth.Bits8, out _, out _));
        Assert.False(BitRegisterModel.TryParseDec("-1", BitWidth.Bits8, signed: false, out _, out _));
        Assert.False(BitRegisterModel.TryParseDec("128", BitWidth.Bits8, signed: true, out _, out _));
        Assert.False(BitRegisterModel.TryParseHex("0x100", BitWidth.Bits8, out _, out _));
        Assert.False(BitRegisterModel.TryParseHex("0x1_0000_0000_0000_0000", BitWidth.Bits64, out _, out _));
    }

    [Fact]
    public void BitRegisterModel_BitOperationsAndEndianSwap()
    {
        ulong v = 0;
        v = BitRegisterModel.SetBit(v, 3, true, BitWidth.Bits8);
        Assert.Equal(0x08UL, v);
        Assert.True(BitRegisterModel.GetBit(v, 3, BitWidth.Bits8));

        v = BitRegisterModel.FlipBit(v, 3, BitWidth.Bits8);
        Assert.Equal(0x00UL, v);

        Assert.Equal(0xFFFFUL, BitRegisterModel.SetAll(BitWidth.Bits16));
        Assert.Equal(0UL, BitRegisterModel.ClearAll());
        Assert.Equal(0x5AUL, BitRegisterModel.BitwiseNot(0xA5UL, BitWidth.Bits8));

        Assert.Equal(0x4AUL, BitRegisterModel.ShiftLeft(0xA5UL, BitWidth.Bits8, 1));
        Assert.Equal(0x52UL, BitRegisterModel.ShiftRightLogical(0xA5UL, BitWidth.Bits8, 1));
        Assert.Equal(0UL, BitRegisterModel.ShiftLeft(0xFFUL, BitWidth.Bits8, 8));
        Assert.Equal(0UL, BitRegisterModel.ShiftRightLogical(0xFFUL, BitWidth.Bits8, 8));
        Assert.Equal(0UL, BitRegisterModel.ShiftLeft(ulong.MaxValue, BitWidth.Bits64, 64));

        Assert.Equal(0xABUL, BitRegisterModel.EndianSwap(0xABUL, BitWidth.Bits8));
        Assert.Equal(0x3412UL, BitRegisterModel.EndianSwap(0x1234UL, BitWidth.Bits16));
        Assert.Equal(0x78563412UL, BitRegisterModel.EndianSwap(0x12345678UL, BitWidth.Bits32));
        Assert.Equal(0x0807060504030201UL, BitRegisterModel.EndianSwap(0x0102030405060708UL, BitWidth.Bits64));
    }

    [Fact]
    public void BitRegisterModel_ExtractBitField()
    {
        var field = BitRegisterModel.ExtractBitField(0x1234_5678UL, BitWidth.Bits32, highBit: 7, lowBit: 4);
        Assert.Equal(7, field.HighBit);
        Assert.Equal(4, field.LowBit);
        Assert.Equal(4, field.Length);
        Assert.Equal(0x7UL, field.Value);
        Assert.Equal("0x7", field.HexValue);
        Assert.Equal("0111", field.BinValue);
        Assert.Equal("0x000000F0", field.MaskHex);
        Assert.Equal("(val >> 4) & 0xFU", field.CExpression);

        var lowField = BitRegisterModel.ExtractBitField(0xABCDUL, BitWidth.Bits16, highBit: 7, lowBit: 0);
        Assert.Equal(0xCDUL, lowField.Value);
        Assert.Equal("0xCD", lowField.HexValue);
        Assert.Equal("val & 0xFFU", lowField.CExpression);

        var full64 = BitRegisterModel.ExtractBitField(0x0123_4567_89AB_CDEFUL, BitWidth.Bits64, highBit: 63, lowBit: 0);
        Assert.Equal(0x0123_4567_89AB_CDEFUL, full64.Value);
        Assert.Equal("val & 0xFFFFFFFFFFFFFFFFULL", full64.CExpression);

        Assert.False(BitRegisterModel.TryExtractBitField(0xFF, BitWidth.Bits8, highBit: 2, lowBit: 5, out _, out _));
        Assert.False(BitRegisterModel.TryExtractBitField(0xFF, BitWidth.Bits8, highBit: 8, lowBit: 0, out _, out _));
        Assert.Throws<ArgumentOutOfRangeException>(() => BitRegisterModel.ExtractBitField(0, BitWidth.Bits8, 9, 0));
    }

    // ==================== 4. FloatEndianConverter ====================

    [Fact]
    public void FloatEndianConverter_16Bit_EncodeDecode()
    {
        const short neg = -12345; // 0xCFC7
        Assert.Equal(new byte[] { 0xCF, 0xC7 }, FloatEndianConverter.EncodeInt16(neg, ByteOrder2.AbBigEndian));
        Assert.Equal(new byte[] { 0xC7, 0xCF }, FloatEndianConverter.EncodeInt16(neg, ByteOrder2.BaLittleEndian));

        Assert.Equal(neg, FloatEndianConverter.DecodeInt16(new byte[] { 0xCF, 0xC7 }, ByteOrder2.AbBigEndian));
        Assert.Equal(neg, FloatEndianConverter.DecodeInt16(new byte[] { 0xC7, 0xCF }, ByteOrder2.BaLittleEndian));
        Assert.Equal((ushort)0xCFC7, FloatEndianConverter.DecodeUInt16(new byte[] { 0xCF, 0xC7 }, ByteOrder2.AbBigEndian));

        var all = FloatEndianConverter.EncodeAll16(neg);
        Assert.Equal(2, all.Count);
        Assert.Equal("CF C7", all[0].HexBytes);
        Assert.Equal("C7 CF", all[1].HexBytes);
    }

    [Fact]
    public void FloatEndianConverter_32Bit_AllFourByteOrders()
    {
        // 25.0f == 0x41C80000
        const float val = 25.0f;
        var abcd = FloatEndianConverter.EncodeFloat32(val, ByteOrder4.AbcdBigEndian);
        var dcba = FloatEndianConverter.EncodeFloat32(val, ByteOrder4.DcbaLittleEndian);
        var cdab = FloatEndianConverter.EncodeFloat32(val, ByteOrder4.CdabWordSwapLe);
        var badc = FloatEndianConverter.EncodeFloat32(val, ByteOrder4.BadcByteSwapBe);

        Assert.Equal(new byte[] { 0x41, 0xC8, 0x00, 0x00 }, abcd);
        Assert.Equal(new byte[] { 0x00, 0x00, 0xC8, 0x41 }, dcba);
        Assert.Equal(new byte[] { 0x00, 0x00, 0x41, 0xC8 }, cdab);
        Assert.Equal(new byte[] { 0xC8, 0x41, 0x00, 0x00 }, badc);

        Assert.Equal(val, FloatEndianConverter.DecodeFloat32(abcd, ByteOrder4.AbcdBigEndian));
        Assert.Equal(val, FloatEndianConverter.DecodeFloat32(dcba, ByteOrder4.DcbaLittleEndian));
        Assert.Equal(val, FloatEndianConverter.DecodeFloat32(cdab, ByteOrder4.CdabWordSwapLe));
        Assert.Equal(val, FloatEndianConverter.DecodeFloat32(badc, ByteOrder4.BadcByteSwapBe));

        // Int32 / UInt32 distinct bytes 0x12345678
        const uint u = 0x12345678u;
        Assert.Equal(new byte[] { 0x12, 0x34, 0x56, 0x78 }, FloatEndianConverter.EncodeUInt32(u, ByteOrder4.AbcdBigEndian));
        Assert.Equal(new byte[] { 0x78, 0x56, 0x34, 0x12 }, FloatEndianConverter.EncodeUInt32(u, ByteOrder4.DcbaLittleEndian));
        Assert.Equal(new byte[] { 0x56, 0x78, 0x12, 0x34 }, FloatEndianConverter.EncodeUInt32(u, ByteOrder4.CdabWordSwapLe));
        Assert.Equal(new byte[] { 0x34, 0x12, 0x78, 0x56 }, FloatEndianConverter.EncodeUInt32(u, ByteOrder4.BadcByteSwapBe));

        Assert.Equal(u, FloatEndianConverter.DecodeUInt32(new byte[] { 0x56, 0x78, 0x12, 0x34 }, ByteOrder4.CdabWordSwapLe));
        Assert.Equal(u, FloatEndianConverter.DecodeUInt32(new byte[] { 0x34, 0x12, 0x78, 0x56 }, ByteOrder4.BadcByteSwapBe));

        var decodedAll = FloatEndianConverter.DecodeAll32(abcd);
        Assert.Equal(4, decodedAll.Count);
        Assert.Equal(25.0f, decodedAll[0].Float32Value);
        Assert.Equal("25", decodedAll[0].Float32Text);
    }

    [Fact]
    public void FloatEndianConverter_64Bit_AllFourByteOrders()
    {
        const ulong u64 = 0x0102_0304_0506_0708UL;
        var be = FloatEndianConverter.EncodeUInt64(u64, ByteOrder8.BigEndian);
        var le = FloatEndianConverter.EncodeUInt64(u64, ByteOrder8.LittleEndian);
        var wordSwap = FloatEndianConverter.EncodeUInt64(u64, ByteOrder8.WordSwapLe);
        var dwordSwap = FloatEndianConverter.EncodeUInt64(u64, ByteOrder8.DWordSwap);

        Assert.Equal(new byte[] { 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08 }, be);
        Assert.Equal(new byte[] { 0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01 }, le);
        Assert.Equal(new byte[] { 0x07, 0x08, 0x05, 0x06, 0x03, 0x04, 0x01, 0x02 }, wordSwap);
        Assert.Equal(new byte[] { 0x05, 0x06, 0x07, 0x08, 0x01, 0x02, 0x03, 0x04 }, dwordSwap);

        Assert.Equal(u64, FloatEndianConverter.DecodeUInt64(be, ByteOrder8.BigEndian));
        Assert.Equal(u64, FloatEndianConverter.DecodeUInt64(le, ByteOrder8.LittleEndian));
        Assert.Equal(u64, FloatEndianConverter.DecodeUInt64(wordSwap, ByteOrder8.WordSwapLe));
        Assert.Equal(u64, FloatEndianConverter.DecodeUInt64(dwordSwap, ByteOrder8.DWordSwap));

        const double pi = Math.PI;
        foreach (var order in new[] { ByteOrder8.BigEndian, ByteOrder8.LittleEndian, ByteOrder8.WordSwapLe, ByteOrder8.DWordSwap })
        {
            var encoded = FloatEndianConverter.EncodeDouble64(pi, order);
            Assert.Equal(pi, FloatEndianConverter.DecodeDouble64(encoded, order));
        }

        Assert.True(FloatEndianConverter.TryParseFixedBytes("0x41, 0xC8, 0x00, 0x00", 4, out var fixed4, out var err), err);
        Assert.Equal(25.0f, FloatEndianConverter.DecodeFloat32(fixed4, ByteOrder4.AbcdBigEndian));
        Assert.False(FloatEndianConverter.TryParseFixedBytes("41 C8", 4, out _, out var lenErr));
        Assert.NotNull(lenErr);
    }

    [Fact]
    public void FloatEndianConverter_Ieee754Breakdown_NormalAndEdgeCases()
    {
        // Float32: 25.0f -> 0 10000011 10010000000000000000000
        var f25 = FloatEndianConverter.AnalyzeFloat32(25.0f);
        Assert.False(f25.IsDouble);
        Assert.Equal(0, f25.SignBit);
        Assert.Equal(131u, f25.RawExponent);
        Assert.Equal(4, f25.UnbiasedExponent);
        Assert.Equal(0x480000UL, f25.RawMantissa);
        Assert.Equal("0", f25.SignBits);
        Assert.Equal("10000011", f25.ExponentBits);
        Assert.Equal("10010000000000000000000", f25.MantissaBits);
        Assert.Equal("Normal", f25.Classification);

        // Float32 edge cases: +0, -0, Subnormal, +Inf, -Inf, NaN
        var fPosZero = FloatEndianConverter.AnalyzeFloat32(0.0f);
        Assert.Equal("Zero", fPosZero.Classification);
        Assert.Equal(0, fPosZero.SignBit);

        var fNegZero = FloatEndianConverter.AnalyzeFloat32(-0.0f);
        Assert.Equal("Zero", fNegZero.Classification);
        Assert.Equal(1, fNegZero.SignBit);

        var fSub = FloatEndianConverter.AnalyzeFloat32(float.Epsilon);
        Assert.Equal("Subnormal", fSub.Classification);
        Assert.Equal(0u, fSub.RawExponent);
        Assert.Equal(-126, fSub.UnbiasedExponent);
        Assert.Equal(1UL, fSub.RawMantissa);

        Assert.Equal("+Infinity", FloatEndianConverter.AnalyzeFloat32(float.PositiveInfinity).Classification);
        Assert.Equal("-Infinity", FloatEndianConverter.AnalyzeFloat32(float.NegativeInfinity).Classification);
        Assert.Equal("NaN", FloatEndianConverter.AnalyzeFloat32(float.NaN).Classification);

        // Double64: -25.0 -> 0xC039_0000_0000_0000
        var dNeg25 = FloatEndianConverter.AnalyzeDouble64(-25.0);
        Assert.True(dNeg25.IsDouble);
        Assert.Equal(1, dNeg25.SignBit);
        Assert.Equal(1027u, dNeg25.RawExponent);
        Assert.Equal(4, dNeg25.UnbiasedExponent);
        Assert.Equal("1", dNeg25.SignBits);
        Assert.Equal("10000000011", dNeg25.ExponentBits);
        Assert.Equal(52, dNeg25.MantissaBits.Length);
        Assert.StartsWith("1001", dNeg25.MantissaBits, StringComparison.Ordinal);
        Assert.Equal("Normal", dNeg25.Classification);

        var dSub = FloatEndianConverter.AnalyzeDouble64(double.Epsilon);
        Assert.Equal("Subnormal", dSub.Classification);
        Assert.Equal(-1022, dSub.UnbiasedExponent);
        Assert.Equal(1UL, dSub.RawMantissa);

        Assert.Equal("Zero", FloatEndianConverter.AnalyzeDouble64(0.0).Classification);
        Assert.Equal("+Infinity", FloatEndianConverter.AnalyzeDouble64(double.PositiveInfinity).Classification);
        Assert.Equal("-Infinity", FloatEndianConverter.AnalyzeDouble64(double.NegativeInfinity).Classification);
        Assert.Equal("NaN", FloatEndianConverter.AnalyzeDouble64(double.NaN).Classification);
    }
}
