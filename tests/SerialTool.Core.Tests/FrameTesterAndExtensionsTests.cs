using System.Buffers.Binary;
using System.Text;
using System.Text.Json;
using SerialTool.Core.Checksum;
using SerialTool.Core.Framing;

namespace SerialTool.Core.Tests;

public class FrameTesterAndExtensionsTests
{
    private static byte[] H(string s)
        => Hex.TryParse(s, out var b) ? b : throw new FormatException($"HEX 非法: {s}");

    private static List<ParsedFrame> ParseStream(FrameTemplate t, params byte[][] chunks)
    {
        var parser = new FrameParser(t);
        var frames = new List<ParsedFrame>();
        parser.FrameEmitted += frames.Add;
        foreach (var c in chunks)
            parser.Feed(c);
        return frames;
    }

    // ---------- 预置模板自洽（Samples & DefaultPresets） ----------

    [Fact]
    public void DefaultPresets_AllFiveTemplates_ValidateAndPassTesterAndParser()
    {
        var presets = FrameTemplate.DefaultPresets();
        Assert.Equal(5, presets.Count);
        Assert.Equal("Modbus-RTU 读响应 (03)", presets[0].Name);
        Assert.Equal("Modbus-RTU 读请求 (03)", presets[1].Name);
        Assert.Equal("AA55 传感器遥测帧", presets[2].Name);
        Assert.Equal("EM 帧尾定界协议", presets[3].Name);
        Assert.Equal("NMEA / ASCII 行协议", presets[4].Name);

        foreach (var t in presets)
        {
            t.Validate();
            Assert.False(string.IsNullOrWhiteSpace(t.SampleHex));

            // FrameTester 应完全通过并产出段与子字段
            var res = FrameTester.Test(t, t.SampleHex);
            Assert.True(res.Ok, $"模板 {t.Name} 示例帧测试失败: {res.Error}");
            Assert.NotEmpty(res.Segments);
            Assert.NotEmpty(res.SubFields);
            Assert.True(res.ChecksumOk);

            // FrameParser 流式解析也应完全通过且 Raw 非空
            var parsed = ParseStream(t, H(t.SampleHex));
            Assert.Single(parsed);
            Assert.True(parsed[0].Ok, $"模板 {t.Name} 流解析失败: {parsed[0].Error}");
            Assert.Equal(res.TotalBytes, parsed[0].Raw.Length);
        }
    }

    [Fact]
    public void Samples_AllFourBackwardCompatTemplates_PassTester()
    {
        var samples = FrameTemplate.Samples();
        Assert.Equal(4, samples.Count);
        foreach (var t in samples)
        {
            t.Validate();
            Assert.False(string.IsNullOrWhiteSpace(t.SampleHex));
            var res = FrameTester.Test(t, t.SampleHex);
            Assert.True(res.Ok, $"兼容模板 {t.Name} 示例帧失败: {res.Error}");
        }
    }

    [Fact]
    public void DefaultPresets_SpecificDecodedValuesMatchSpec()
    {
        var presets = FrameTemplate.DefaultPresets();

        // 1. Modbus-RTU 读响应: reg0=25.0 °C, reg1=3.00 V
        var r0 = FrameTester.Test(presets[0], presets[0].SampleHex);
        Assert.True(r0.Ok);
        Assert.Equal(2, r0.SubFields.Count);
        Assert.Equal("reg0", r0.SubFields[0].Name);
        Assert.Equal("25.0", r0.SubFields[0].ValueText);
        Assert.Equal("°C", r0.SubFields[0].Unit);
        Assert.Equal("reg1", r0.SubFields[1].Name);
        Assert.Equal("3.00", r0.SubFields[1].ValueText);
        Assert.Equal("V", r0.SubFields[1].Unit);

        // 2. Modbus-RTU 读请求: 01 03 00 00 00 02 C4 0B
        Assert.Equal("01 03 00 00 00 02 C4 0B", presets[1].SampleHex);
        var r1 = FrameTester.Test(presets[1], presets[1].SampleHex);
        Assert.True(r1.Ok);
        Assert.Equal("0", r1.SubFields[0].ValueText);
        Assert.Equal("2", r1.SubFields[1].ValueText);
        Assert.Equal("reg", r1.SubFields[1].Unit);

        // 3. AA55 传感器遥测帧: temp=25.31 °C, humi=58.0 %, vbat=3.710 V
        var r2 = FrameTester.Test(presets[2], presets[2].SampleHex);
        Assert.True(r2.Ok);
        Assert.Equal("25.31", r2.SubFields[0].ValueText);
        Assert.Equal("58.0", r2.SubFields[1].ValueText);
        Assert.Equal("3.710", r2.SubFields[2].ValueText);

        // 4. EM 帧尾定界协议: status=1, adc=3.710 V (LE, afterHeader CRC)
        var r3 = FrameTester.Test(presets[3], presets[3].SampleHex);
        Assert.True(r3.Ok);
        Assert.Contains(r3.Segments, s => s.Kind == "addr" && !s.IsError);
        Assert.Contains(r3.Segments, s => s.Kind == "tail");
        Assert.Equal("1", r3.SubFields[0].ValueText);
        Assert.Equal("3.710", r3.SubFields[1].ValueText);

        // 5. NMEA / ASCII 行协议: 同时支持 HEX 与原始 ASCII 文本输入
        var r4Hex = FrameTester.Test(presets[4], presets[4].SampleHex);
        Assert.True(r4Hex.Ok);
        Assert.Equal("TEMP,25.31,58.2", r4Hex.SubFields[0].ValueText);

        var xorByte = Checksums.Compute(ChecksumAlgorithm.Xor, Encoding.UTF8.GetBytes("TEMP,25.31,58.2"))[0];
        var rawAscii = "$TEMP,25.31,58.2" + (char)xorByte + "\r\n";
        var r4Ascii = FrameTester.Test(presets[4], rawAscii);
        Assert.True(r4Ascii.Ok, r4Ascii.Error);
        Assert.Equal("TEMP,25.31,58.2", r4Ascii.SubFields[0].ValueText);
    }

    // ---------- 向后兼容：旧版 v2 JSON 无新增字段反序列化 ----------

    [Fact]
    public void LegacyV2Json_DeserializesCleanlyWithBackwardCompatDefaults()
    {
        var legacyJson = """
        {
          "name": "旧版v2协议",
          "header": "AA 55",
          "footer": "",
          "fields": [
            { "kind": "cmd", "size": 1, "bigEndian": false, "dataFixedSize": 0, "scanToFooter": false },
            { "kind": "length", "size": 1, "bigEndian": false, "dataFixedSize": 0, "scanToFooter": false },
            { "kind": "data", "size": 0, "bigEndian": false, "dataFixedSize": 0, "scanToFooter": false }
          ],
          "checksum": "xor",
          "checksumBigEndian": true,
          "maxFrameLength": 256,
          "enabled": true
        }
        """;

        var t = JsonSerializer.Deserialize<FrameTemplate>(legacyJson);
        Assert.NotNull(t);
        t!.Validate();
        Assert.Equal("binary", t.Format);
        Assert.Equal("length", t.FramingMode);
        Assert.True(t.DefaultBigEndian);
        Assert.Equal(20, t.TimeoutMs);
        Assert.Equal("all", t.ChecksumScope);
        Assert.Equal("", t.SampleHex);
        Assert.Equal("payload", t.Fields[1].LengthScope);
        Assert.Equal(0, t.Fields[1].LengthOffset);
        Assert.Empty(t.Fields[2].SubFields);

        var sample = FrameTester.BuildSampleHex(t, new byte[] { 0x11, 0x22 }, new byte[] { 0x05 });
        var parsed = ParseStream(t, H(sample));
        Assert.Single(parsed);
        Assert.True(parsed[0].Ok);
        Assert.Equal(2, parsed[0].PayloadLength);
    }

    // ---------- FrameParser 扩展：addr + MatchHex ----------

    [Fact]
    public void FrameParser_AddrFieldWithMatchHex_FiltersNonMatchingAddress()
    {
        var t = new FrameTemplate
        {
            Name = "地址过滤协议",
            Header = "EA",
            Footer = "ED",
            Checksum = "xor",
            ChecksumScope = "all",
            Fields =
            {
                new FrameField { Kind = "addr", Size = 1, MatchHex = "02" },
                new FrameField { Kind = "cmd", Size = 1 },
                new FrameField { Kind = "data", DataFixedSize = 2 },
            },
        };

        // 第一帧 addr=01（不匹配，应作为假帧头跳过），第二帧 addr=02（匹配）
        var wrongBody = H("EA 01 10 11 22");
        var wrongFrame = wrongBody.Concat(Checksums.Compute(ChecksumAlgorithm.Xor, wrongBody)).Concat(H("ED")).ToArray();

        var rightBody = H("EA 02 10 33 44");
        var rightFrame = rightBody.Concat(Checksums.Compute(ChecksumAlgorithm.Xor, rightBody)).Concat(H("ED")).ToArray();

        var parsed = ParseStream(t, wrongFrame.Concat(rightFrame).ToArray());
        Assert.Single(parsed);
        Assert.True(parsed[0].Ok);
        Assert.Equal(0x02, parsed[0].Raw[1]);
        Assert.Equal(2, parsed[0].CommandOffset);
        Assert.Equal(3, parsed[0].PayloadOffset);
        Assert.Equal(2, parsed[0].PayloadLength);
    }

    // ---------- FrameParser 扩展：LengthScope & LengthOffset ----------

    [Fact]
    public void FrameParser_LengthScope_CmdAndPayload_AndOffset()
    {
        var t = new FrameTemplate
        {
            Name = "命令加载荷口径",
            Header = "AA 55",
            Checksum = "sum8",
            ChecksumScope = "all",
            Fields =
            {
                new FrameField { Kind = "length", Size = 1, BigEndian = true, LengthScope = "cmdAndPayload", LengthOffset = -1 },
                new FrameField { Kind = "cmd", Size = 2 },
                new FrameField { Kind = "data" },
            },
        };

        // cmd(2B) + payload(3B) = 5; LengthOffset=-1 => 线上长度字节应为 5 - (-1) = 6
        var sample = FrameTester.BuildSampleHex(t, new byte[] { 0xA1, 0xB2, 0xC3 }, new byte[] { 0x01, 0x02 });
        var bytes = H(sample);
        Assert.Equal(0x06, bytes[2]);

        var testRes = FrameTester.Test(t, sample);
        Assert.True(testRes.Ok, testRes.Error);

        var parsed = ParseStream(t, bytes);
        Assert.Single(parsed);
        Assert.True(parsed[0].Ok);
        Assert.Equal(3, parsed[0].CommandOffset);
        Assert.Equal(5, parsed[0].PayloadOffset);
        Assert.Equal(3, parsed[0].PayloadLength);
    }

    [Fact]
    public void FrameParser_LengthScope_Total_AndOffset()
    {
        var t = new FrameTemplate
        {
            Name = "整帧长度口径",
            Header = "AA",
            Footer = "55",
            Checksum = "xor",
            ChecksumScope = "all",
            Fields =
            {
                new FrameField { Kind = "length", Size = 1, BigEndian = true, LengthScope = "total", LengthOffset = 2 },
                new FrameField { Kind = "cmd", Size = 1 },
                new FrameField { Kind = "data" },
            },
        };

        // total = 1(head)+1(len)+1(cmd)+4(data)+1(xor)+1(foot) = 9; LengthOffset=+2 => 线上长度字节=7
        var sample = FrameTester.BuildSampleHex(t, new byte[] { 0x10, 0x20, 0x30, 0x40 }, new byte[] { 0x77 });
        var bytes = H(sample);
        Assert.Equal(9, bytes.Length);
        Assert.Equal(7, bytes[1]);

        var testRes = FrameTester.Test(t, sample);
        Assert.True(testRes.Ok, testRes.Error);

        var parsed = ParseStream(t, bytes);
        Assert.Single(parsed);
        Assert.True(parsed[0].Ok);
        Assert.Equal(4, parsed[0].PayloadLength);
    }

    // ---------- FrameParser 扩展：ChecksumScope ----------

    [Theory]
    [InlineData("all")]
    [InlineData("afterHeader")]
    [InlineData("payload")]
    public void FrameParser_And_Tester_HonorAllChecksumScopes(string scope)
    {
        var t = new FrameTemplate
        {
            Name = $"scope-{scope}",
            Header = "AA 55",
            Footer = "0D",
            Checksum = "crc16Modbus",
            ChecksumBigEndian = false,
            ChecksumScope = scope,
            Fields =
            {
                new FrameField { Kind = "addr", Size = 1 },
                new FrameField { Kind = "cmd", Size = 1 },
                new FrameField { Kind = "length", Size = 1 },
                new FrameField { Kind = "data" },
            },
        };

        var sample = FrameTester.BuildSampleHex(t, new byte[] { 0xDE, 0xAD, 0xBE, 0xEF }, new byte[] { 0x42 });
        var bytes = H(sample);

        // 正确 scope 必须通过
        Assert.True(FrameTester.Test(t, sample).Ok);
        var parsed = ParseStream(t, bytes);
        Assert.Single(parsed);
        Assert.True(parsed[0].Ok);

        // 换用其他 scope 必须校验失败（三者输入不同）
        var otherScope = scope == "all" ? "afterHeader" : scope == "afterHeader" ? "payload" : "all";
        t.ChecksumScope = otherScope;
        var wrongRes = FrameTester.Test(t, sample);
        Assert.False(wrongRes.Ok);
        Assert.False(wrongRes.ChecksumOk);
        Assert.Contains("校验不匹配", wrongRes.Error);

        var wrongParsed = ParseStream(t, bytes);
        Assert.Single(wrongParsed);
        Assert.False(wrongParsed[0].Ok);
    }

    // ---------- FrameTester：所有 8 种 PayloadSubField 数据类型 & 诊断 ----------

    [Fact]
    public void FrameTester_DecodesAllSubFieldDataTypes()
    {
        var payload = new byte[20];
        payload[0] = 200;                                                   // u8 = 200
        payload[1] = unchecked((byte)(sbyte)-12);                           // i8 = -12
        BinaryPrimitives.WriteUInt16BigEndian(payload.AsSpan(2, 2), 1234);  // u16 BE = 1234 -> *0.1 = 123.4
        BinaryPrimitives.WriteInt16LittleEndian(payload.AsSpan(4, 2), -250);// i16 LE = -250 -> *0.01 = -2.50
        BinaryPrimitives.WriteUInt32BigEndian(payload.AsSpan(6, 4), 100000);// u32 BE = 100000
        BinaryPrimitives.WriteInt32LittleEndian(payload.AsSpan(10, 4), -42);// i32 LE = -42
        BinaryPrimitives.WriteSingleBigEndian(payload.AsSpan(14, 4), 3.5f); // f32 BE = 3.5
        payload[18] = (byte)'O';                                            // ascii "OK"
        payload[19] = (byte)'K';

        var t = new FrameTemplate
        {
            Name = "全类型解码",
            Header = "AA",
            Checksum = "crc8",
            Fields =
            {
                new FrameField { Kind = "length", Size = 1 },
                new FrameField
                {
                    Kind = "data",
                    SubFields =
                    {
                        new PayloadSubField { Name = "f_u8", DataType = "u8", Offset = 0, Scale = 1 },
                        new PayloadSubField { Name = "f_i8", DataType = "i8", Offset = 1, Scale = 1 },
                        new PayloadSubField { Name = "f_u16", DataType = "u16", Offset = 2, BigEndian = true, Scale = 0.1, Unit = "V" },
                        new PayloadSubField { Name = "f_i16", DataType = "i16", Offset = 4, BigEndian = false, Scale = 0.01, Unit = "A" },
                        new PayloadSubField { Name = "f_u32", DataType = "u32", Offset = 6, BigEndian = true, Scale = 1 },
                        new PayloadSubField { Name = "f_i32", DataType = "i32", Offset = 10, BigEndian = false, Scale = 1 },
                        new PayloadSubField { Name = "f_f32", DataType = "f32", Offset = 14, BigEndian = true, Scale = 1, Unit = "m/s" },
                        new PayloadSubField { Name = "f_asc", DataType = "ascii", Offset = 18, Length = 2 },
                    },
                },
            },
        };

        var sample = FrameTester.BuildSampleHex(t, payload);
        var res = FrameTester.Test(t, sample);

        Assert.True(res.Ok, res.Error);
        Assert.Equal(8, res.SubFields.Count);
        Assert.Equal("200", res.SubFields[0].ValueText);
        Assert.Equal("-12", res.SubFields[1].ValueText);
        Assert.Equal("123.4", res.SubFields[2].ValueText);
        Assert.Equal("V", res.SubFields[2].Unit);
        Assert.Equal("-2.50", res.SubFields[3].ValueText);
        Assert.Equal("100000", res.SubFields[4].ValueText);
        Assert.Equal("-42", res.SubFields[5].ValueText);
        Assert.Equal("3.5", res.SubFields[6].ValueText);
        Assert.Equal("m/s", res.SubFields[6].Unit);
        Assert.Equal("OK", res.SubFields[7].ValueText);
        Assert.Null(res.SubFields[7].NumericValue);
    }

    [Fact]
    public void FrameTester_FailureDiagnostics_AreClear()
    {
        var t = FrameTemplate.DefaultPresets()[3]; // EM: EA [addr=01] [cmd] [data] [crc16] ED

        // 1. 空输入
        var empty = FrameTester.Test(t, "   ");
        Assert.False(empty.Ok);
        Assert.Contains("请输入", empty.Error);

        // 2. 非法 HEX
        var badHex = FrameTester.Test(t, "EA 01 ZZ");
        Assert.False(badHex.Ok);
        Assert.Contains("HEX", badHex.Error);

        // 3. 帧头不匹配
        var badHead = FrameTester.Test(t, "FF 01 12 01 7E 0E 00 00 ED");
        Assert.False(badHead.Ok);
        Assert.Contains("帧头不匹配", badHead.Error);
        Assert.Contains(badHead.Segments, s => s.Kind == "head" && s.IsError);

        // 4. 帧尾不匹配
        var badTail = FrameTester.Test(t, "EA 01 12 01 7E 0E 00 00 EE");
        Assert.False(badTail.Ok);
        Assert.Contains("帧尾不匹配", badTail.Error);

        // 5. 地址固定匹配失败 + 校验错误
        var bytes = H(t.SampleHex);
        bytes[1] = 0x09; // 破坏 addr=01
        bytes[^2] ^= 0xFF; // 破坏 CRC
        var badBoth = FrameTester.Test(t, Hex.Encode(bytes));
        Assert.False(badBoth.Ok);
        Assert.False(badBoth.ChecksumOk);
        Assert.NotEqual(badBoth.ExpectedChecksumHex, badBoth.ActualChecksumHex);
        Assert.Contains(badBoth.Segments, s => s.Kind == "addr" && s.IsError);
        Assert.Contains(badBoth.Segments, s => s.Kind == "checksum" && s.IsError);
    }

    [Fact]
    public void FormatSubFieldSummary_FormatsDecodedValuesAndSkipsInvalid()
    {
        var telemetry = FrameTemplate.DefaultPresets()[2]; // AA55 传感器遥测帧: temp/humi/vbat
        var parsed = ParseStream(telemetry, H(telemetry.SampleHex));
        Assert.Single(parsed);

        var summary = FrameTester.FormatSubFieldSummary(telemetry, parsed[0]);
        Assert.Equal("temp=25.31°C  humi=58.0%  vbat=3.710V", summary);

        // 校验失败帧返回空串
        var failed = parsed[0] with { Ok = false, Error = "校验错误" };
        Assert.Equal(string.Empty, FrameTester.FormatSubFieldSummary(telemetry, failed));

        // 无 SubFields 的模板返回空串
        var noSub = FrameTemplate.Samples()[0];
        var pNoSub = ParseStream(noSub, H(noSub.SampleHex));
        Assert.Equal(string.Empty, FrameTester.FormatSubFieldSummary(noSub, pNoSub[0]));
    }
}
