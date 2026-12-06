using System.Text.Json;
using SerialTool.Core.Checksum;
using SerialTool.Core.Framing;
using Xunit;

namespace SerialTool.Core.Tests;

public class FrameParserTests
{
    /// <summary>HEX 文本转字节（空串=空数组，非法即抛）。</summary>
    private static byte[] H(string s)
        => SerialTool.Core.Hex.TryParse(s, out var b) && (b.Length > 0 || string.IsNullOrWhiteSpace(s))
            ? b
            : throw new FormatException($"HEX 非法: {s}");

    /// <summary>按模板追加校验（应用模板的字节序配置）。</summary>
    private static byte[] AppendCk(FrameTemplate t, byte[] body)
    {
        var ck = Checksums.Compute(t.ChecksumAlg, body);
        if (t.ChecksumBigEndian != Checksums.WireIsBigEndian(t.ChecksumAlg))
            ck = ck.Reverse().ToArray();
        return body.Concat(ck).ToArray();
    }

    /// <summary>补帧尾。</summary>
    private static byte[] Frame(FrameTemplate t, byte[] body)
        => AppendCk(t, body).Concat(H(t.Footer)).ToArray();

    private static List<ParsedFrame> Run(FrameTemplate t, params byte[][] chunks)
    {
        var parser = new FrameParser(t);
        var frames = new List<ParsedFrame>();
        parser.FrameEmitted += frames.Add;
        foreach (var c in chunks)
            parser.Feed(c);
        return frames;
    }

    private static List<ParsedFrame> RunMulti(List<FrameTemplate> ts, params byte[][] chunks)
    {
        var parser = new MultiFrameParser(ts);
        var frames = new List<ParsedFrame>();
        parser.FrameEmitted += frames.Add;
        foreach (var c in chunks)
            parser.Feed(c);
        return frames;
    }

    // ---------- 用户协议 1：Modbus（长度域在帧中间 + CRC 高前低后） ----------

    [Fact]
    public void Modbus_ReadRequest_010300000001()
    {
        var t = FrameTemplate.Samples()[0]; // 定长：01 03 0000 0001 + CRC(高前)
        var body = H("01 03 00 00 00 01");
        var f = Run(t, Frame(t, body));
        Assert.Single(f);
        Assert.True(f[0].Ok);
        Assert.Equal(1, f[0].CommandOffset);           // 帧头 1 字节后即命令域
        Assert.Equal(6, f[0].PayloadOffset);           // header1+cmd1+fixed4
        Assert.Equal(0, f[0].PayloadLength);
        Assert.Equal(8, f[0].Raw.Length);              // 6 + CRC2
    }

    [Fact]
    public void Modbus_WriteRequest_LengthInMiddle()
    {
        var t = FrameTemplate.Samples()[1]; // 01 10 [addr2][qty2][len1] data + CRC
        var payload = H("AA 01 52 03 00 01 4E 96 3C 40"); // 10 字节写入数据
        var body = H("01 10 00 00 00 01").Concat(new byte[] { 0x0A }).Concat(payload).ToArray();
        var f = Run(t, Frame(t, body));
        Assert.Single(f);
        Assert.True(f[0].Ok);
        Assert.Equal(0x10, f[0].Raw[1]);               // cmd 在帧头后
        Assert.Equal(7, f[0].PayloadOffset);           // header1+cmd1+fixed4+len1
        Assert.Equal(10, f[0].PayloadLength);          // byteCount = 0x0A
        Assert.Equal(19, f[0].Raw.Length);             // 17 + CRC2
    }

    [Fact]
    public void Modbus_ReadResponse_LengthField()
    {
        var t = FrameTemplate.Samples()[2]; // 01 03 [len] data + CRC
        var body = H("01 03 02").Concat(H("12 34")).ToArray();
        var f = Run(t, Frame(t, body));
        Assert.Single(f);
        Assert.True(f[0].Ok);
        Assert.Equal(2, f[0].PayloadLength);
    }

    [Fact]
    public void ChecksumBigEndian_WireOrderApplied()
    {
        // 同一帧体，大端/小端模板互不认账（校验值字节序不同）
        var big = FrameTemplate.Samples()[0];          // ChecksumBigEndian = true
        var little = new FrameTemplate
        {
            Name = "小端版",
            Header = "01",
            Fields = { new FrameField { Kind = "cmd", Size = 1 }, new FrameField { Kind = "fixed", Size = 4 }, new FrameField { Kind = "data", DataFixedSize = 0 } },
            Checksum = "crc16Modbus",
            ChecksumBigEndian = false,                 // Modbus 标准低前
        };
        var frameBig = Frame(big, H("01 03 00 00 00 01"));
        Assert.True(Run(big, frameBig)[0].Ok);
        Assert.False(Run(little, frameBig)[0].Ok);     // 字节序不符 → 校验失败
        var frameLittle = Frame(little, H("01 03 00 00 00 01"));
        Assert.True(Run(little, frameLittle)[0].Ok);
    }

    // ---------- 用户协议 2：EM（无长度域，帧尾扫描） ----------

    [Fact]
    public void EM_ScanToFooter()
    {
        var t = FrameTemplate.Samples()[3]; // EA [src/dst2] [cmd] data CRC ED
        var body = H("EA 01 02 05").Concat(H("11 22 33")).ToArray(); // data = 11 22 33
        var f = Run(t, Frame(t, body));
        Assert.Single(f);
        Assert.True(f[0].Ok);
        Assert.Equal(3, f[0].CommandOffset);           // EA + 2 字节地址
        Assert.Equal(4, f[0].PayloadOffset);
        Assert.Equal(3, f[0].PayloadLength);
    }

    [Fact]
    public void EM_DataContainsFooterByte_ScanNext()
    {
        var t = FrameTemplate.Samples()[3];
        var payload = H("11 ED 33");                    // 数据域内出现帧尾字节 ED
        var body = H("EA 01 02 05").Concat(payload).ToArray();
        var f = Run(t, Frame(t, body));                 // 正确 CRC 在真帧尾前
        Assert.Single(f);
        Assert.True(f[0].Ok);
        Assert.Equal(3, f[0].PayloadLength);            // ED 被正确归入数据域
    }

    // ---------- 多模板仲裁（帧头相同结构不同 / 帧头不同混合流） ----------

    [Fact]
    public void Multi_ModbusReadAndWriteMixed()
    {
        var ts = FrameTemplate.Samples();               // 读请求(定长)在前 = 高优先级
        var read = Frame(ts[0], H("01 03 00 00 00 01"));
        var write = Frame(ts[1],
            H("01 10 00 00 00 02").Concat(new byte[] { 0x04 }).Concat(H("AA BB CC DD")).ToArray());
        var f = RunMulti(ts, read.Concat(write).ToArray());
        Assert.Equal(2, f.Count);
        Assert.All(f, x => Assert.True(x.Ok));
        Assert.Equal(ts[0].Name, f[0].TemplateName);    // 定长模板吃读帧
        Assert.Equal(ts[1].Name, f[1].TemplateName);    // 写帧被读模板结构拒绝（长度不符后 CRC 失败），由写模板吃
        Assert.Equal(4, f[1].PayloadLength);
    }

    [Fact]
    public void Multi_DifferentHeaders_StreamSplit()
    {
        var ts = FrameTemplate.Samples();               // Modbus 家族 + EM
        var em = Frame(ts[3], H("EA 01 02 05").Concat(H("77 88")).ToArray());
        var read = Frame(ts[0], H("01 03 00 00 00 01"));
        var f = RunMulti(ts, em.Concat(read).ToArray());
        Assert.Equal(2, f.Count);
        Assert.All(f, x => Assert.True(x.Ok));
        Assert.Equal(ts[3].Name, f[0].TemplateName);
        Assert.Equal(ts[0].Name, f[1].TemplateName);
    }

    [Fact]
    public void Multi_BadFrameSameFamily_EmitsErrorThenParsesGood()
    {
        var ts = FrameTemplate.Samples();
        var bad = Frame(ts[0], H("01 03 00 00 00 01"));
        bad[^2] ^= 0xFF;                                // 破坏 CRC
        var good = Frame(ts[0], H("01 03 00 00 00 02"));
        var f = RunMulti(ts, bad.Concat(good).ToArray());
        Assert.Equal(2, f.Count);
        Assert.False(f[0].Ok);
        Assert.Contains("校验错误", f[0].Error);
        Assert.True(f[1].Ok);
    }

    [Fact]
    public void Multi_CorruptBytesBeforeForeignGoodFrame_AbsorbedAsGarbage()
    {
        // 跨协议坏字节 + 有效 EM 帧：校验通过的帧优先，坏字节按前导杂波吸收（计入丢弃）
        var ts = FrameTemplate.Samples();
        var bad = Frame(ts[0], H("01 03 00 00 00 01"));
        bad[^2] ^= 0xFF;
        var good = Frame(ts[3], H("EA 01 02 05").Concat(H("99")).ToArray());
        var parser = new MultiFrameParser(ts);
        var f = new List<ParsedFrame>();
        parser.FrameEmitted += f.Add;
        parser.Feed(bad.Concat(good).ToArray());
        Assert.Single(f);
        Assert.True(f[0].Ok);
        Assert.Equal(ts[3].Name, f[0].TemplateName);
        Assert.Equal(8, parser.DroppedBytes);           // 坏字节全部计入丢弃
    }

    // ---------- 通用行为（沿用 v1 保证） ----------

    [Fact]
    public void HalfPacket_ByteByByteFeed()
    {
        var t = FrameTemplate.Samples()[2];
        var frame = Frame(t, H("01 03 02").Concat(H("56 78")).ToArray());
        var f = Run(t, frame.Select(b => new[] { b }).ToArray());
        Assert.Single(f);
        Assert.True(f[0].Ok);
    }

    [Fact]
    public void StickyPackets_TwoFramesOneChunk()
    {
        var t = FrameTemplate.Samples()[2];
        var a = Frame(t, H("01 03 02").Concat(H("01 02")).ToArray());
        var b = Frame(t, H("01 03 02").Concat(H("03 04")).ToArray());
        var f = Run(t, a.Concat(b).ToArray());
        Assert.Equal(2, f.Count);
        Assert.All(f, x => Assert.True(x.Ok));
    }

    [Fact]
    public void FalseHeader_HugeLength_Skipped()
    {
        var t = FrameTemplate.Samples()[2];
        t.MaxFrameLength = 32;
        var falseHeader = H("01 03 FF");                // 长度 0xFF 超限 → 假帧头
        var good = Frame(t, H("01 03 02").Concat(H("0A 0B")).ToArray());
        var f = Run(t, falseHeader.Concat(good).ToArray());
        Assert.Single(f);
        Assert.True(f[0].Ok);
    }

    [Fact]
    public void NoChecksum_PassesThrough()
    {
        var t = new FrameTemplate
        {
            Name = "无校验定长",
            Header = "AA",
            Fields = { new FrameField { Kind = "data", DataFixedSize = 3 } },
            Checksum = "none",
        };
        var f = Run(t, H("AA 12 34 56"));
        Assert.Single(f);
        Assert.True(f[0].Ok);
        Assert.Equal(3, f[0].PayloadLength);
    }

    [Fact]
    public void TwoByteLength_BigEndian()
    {
        var t = new FrameTemplate
        {
            Name = "双字节大端长度",
            Header = "AA 55",
            Fields = { new FrameField { Kind = "length", Size = 2, BigEndian = true }, new FrameField { Kind = "data" } },
            Checksum = "xor",
        };
        var payload = new byte[300];
        for (var i = 0; i < payload.Length; i++) payload[i] = (byte)i;
        var body = H("AA 55").Concat(new byte[] { 0x01, 0x2C }).Concat(payload).ToArray(); // 300 = 0x012C
        var f = Run(t, AppendCk(t, body));
        Assert.Single(f);
        Assert.True(f[0].Ok);
        Assert.Equal(300, f[0].PayloadLength);
    }

    [Fact]
    public void FourByteLength_BigEndian_Max()
    {
        var t = new FrameTemplate
        {
            Name = "四字节大端长度",
            Header = "AA 55",
            Fields = { new FrameField { Kind = "length", Size = 4, BigEndian = true }, new FrameField { Kind = "data" } },
            Checksum = "xor",
        };
        var body = H("AA 55").Concat(new byte[] { 0x00, 0x00, 0x01, 0x2C }).Concat(new byte[300]).ToArray(); // 300
        var f = Run(t, AppendCk(t, body));
        Assert.Single(f);
        Assert.True(f[0].Ok);
        Assert.Equal(300, f[0].PayloadLength);
    }

    [Fact]
    public void FourByteLength_HighBitOverflow_DoesNotThrow()
    {
        // 回归：长度域 int 累加在 4 字节最高位置位时溢出为负 → 曾抛 ArgumentOutOfRangeException 终结进程
        var t = new FrameTemplate
        {
            Name = "四字节大端长度",
            Header = "AA 55",
            Fields = { new FrameField { Kind = "length", Size = 4, BigEndian = true }, new FrameField { Kind = "data" } },
            Checksum = "xor",
        };
        t.MaxFrameLength = 32;
        var noise = H("AA 55 80 00 00 05 01 02 03 04 05");  // 长度 0x80000005（溢出值）→ 假帧头跳过
        var good = new byte[] { 0x00, 0x00, 0x00, 0x02, 0x99, 0x88 }; // 长度 2 + 载荷
        var f = Run(t, noise.Concat(AppendCk(t, H("AA 55").Concat(good).ToArray())).ToArray());
        Assert.Single(f);
        Assert.True(f[0].Ok);
        Assert.Equal(2, f[0].PayloadLength);
    }

    [Fact]
    public void FourByteLength_HighBitOverflow_LittleEndian_DoesNotThrow()
    {
        var t = new FrameTemplate
        {
            Name = "四字节小端长度",
            Header = "AA 55",
            Fields = { new FrameField { Kind = "length", Size = 4, BigEndian = false }, new FrameField { Kind = "data" } },
            Checksum = "xor",
        };
        t.MaxFrameLength = 32;
        var noise = H("AA 55 05 00 00 80 01 02 03 04 05");  // 小端 0x80000005
        var good = new byte[] { 0x02, 0x00, 0x00, 0x00, 0x99, 0x88 };
        var f = Run(t, noise.Concat(AppendCk(t, H("AA 55").Concat(good).ToArray())).ToArray());
        Assert.Single(f);
        Assert.True(f[0].Ok);
        Assert.Equal(2, f[0].PayloadLength);
    }

    [Fact]
    public void Reset_ClearsBuffer()
    {
        var t = FrameTemplate.Samples()[2];
        var parser = new FrameParser(t);
        var frames = new List<ParsedFrame>();
        parser.FrameEmitted += frames.Add;
        parser.Feed(H("01 03 02 12"));                  // 半包滞留
        parser.Reset();
        parser.Feed(Frame(t, H("01 03 02").Concat(H("34 56")).ToArray()));
        Assert.Single(frames);
        Assert.True(frames[0].Ok);
    }

    // ---------- 模板校验与迁移 ----------

    [Fact]
    public void TemplateValidate_BadHeader_Throws()
    {
        var t = FrameTemplate.Samples()[0];
        t.Header = "GG";
        Assert.Throws<FormatException>(() => new FrameParser(t));
    }

    [Fact]
    public void TemplateValidate_TwoLengthFields_Throws()
    {
        var t = new FrameTemplate
        {
            Header = "AA",
            Fields = { new FrameField { Kind = "length", Size = 1 }, new FrameField { Kind = "length", Size = 1 }, new FrameField { Kind = "data" } },
        };
        Assert.Throws<FormatException>(() => t.Validate());
    }

    [Fact]
    public void TemplateValidate_ScanWithoutFooter_Throws()
    {
        var t = new FrameTemplate
        {
            Header = "AA",
            Fields = { new FrameField { Kind = "data", ScanToFooter = true } },
        };
        Assert.Throws<FormatException>(() => t.Validate());
    }

    [Fact]
    public void MigrateV1_ConvertsToFieldChain()
    {
        var v1 = """
        {
          "name": "旧模板",
          "header": "AA 55",
          "lengthBytes": 1,
          "lengthBigEndian": false,
          "cmdBytes": 1,
          "checksum": "crc16Modbus",
          "maxFrameLength": 256
        }
        """;
        var migrated = FrameTemplate.MigrateV1(JsonDocument.Parse(v1).RootElement);
        Assert.NotNull(migrated);
        Assert.Equal(3, migrated!.Fields.Count);         // cmd(1) + length(1) + data
        Assert.Equal("cmd", migrated.Fields[0].Kind);
        Assert.Equal("length", migrated.Fields[1].Kind);
        Assert.Equal("data", migrated.Fields[2].Kind);
        // v2 JSON 不迁移
        var v2 = JsonSerializer.Serialize(FrameTemplate.Samples()[0]);
        Assert.Null(FrameTemplate.MigrateV1(JsonDocument.Parse(v2).RootElement));
    }

    // ---------- 模板级超时分帧 + 帧尾坏帧重同步 + 定界模式一致性 + 头游标压缩 ----------

    [Fact]
    public void TimeoutMode_SingleParser_FlushesOnIdleAndInterFrameGap()
    {
        var t = new FrameTemplate
        {
            Name = "超时变长帧",
            FramingMode = "timeout",
            TimeoutMs = 20,
            Header = "AA 55",
            Checksum = "xor",
            Fields =
            {
                new FrameField { Kind = "cmd", Size = 1 },
                new FrameField { Kind = "data" },
            },
        };

        var f1 = AppendCk(t, H("AA 55 01 11 22 33"));
        var f2 = AppendCk(t, H("AA 55 02 99"));

        var parser = new FrameParser(t);
        var emitted = new List<ParsedFrame>();
        parser.FrameEmitted += emitted.Add;

        var t0 = new DateTime(2026, 1, 1, 0, 0, 0, DateTimeKind.Utc);
        // 半包投喂，间隔 5ms (<20ms) 不结算
        parser.Feed(f1[..4], t0);
        parser.Feed(f1[4..], t0.AddMilliseconds(5));
        Assert.Empty(emitted);

        // 未到超时点不结算
        parser.FlushTimeout(t0.AddMilliseconds(15));
        Assert.Empty(emitted);

        // 下包间隔 >= 20ms 到来时自动先结算前帧，再缓存后帧
        parser.Feed(f2, t0.AddMilliseconds(30));
        Assert.Single(emitted);
        Assert.True(emitted[0].Ok);
        Assert.Equal(2, emitted[0].CommandOffset);
        Assert.Equal(3, emitted[0].PayloadOffset);
        Assert.Equal(3, emitted[0].PayloadLength);

        // FlushTimeout 结算第二帧
        parser.FlushTimeout(t0.AddMilliseconds(55));
        Assert.Equal(2, emitted.Count);
        Assert.True(emitted[1].Ok);
        Assert.Equal(1, emitted[1].PayloadLength);
    }

    [Fact]
    public void TimeoutMode_MultiParser_MixedWithStreamingTemplate()
    {
        var streaming = FrameTemplate.Samples()[2]; // Modbus 读响应（帧头 01）
        var timeout = new FrameTemplate
        {
            Name = "自定义超时帧",
            FramingMode = "timeout",
            TimeoutMs = 25,
            Header = "BB 66",
            Checksum = "sum8",
            Fields =
            {
                new FrameField { Kind = "cmd", Size = 1 },
                new FrameField { Kind = "data" },
            },
        };

        var modbus = Frame(streaming, H("01 03 02 12 34"));
        var custom = AppendCk(timeout, H("BB 66 07 AA BB CC"));

        var parser = new MultiFrameParser(new[] { streaming, timeout });
        var emitted = new List<ParsedFrame>();
        parser.FrameEmitted += emitted.Add;

        var t0 = new DateTime(2026, 1, 1, 0, 0, 0, DateTimeKind.Utc);
        parser.Feed(modbus, t0);
        Assert.Single(emitted);
        Assert.Equal(streaming.Name, emitted[0].TemplateName);

        parser.Feed(custom, t0.AddMilliseconds(5));
        Assert.Single(emitted); // 等待超时

        parser.FlushTimeout(t0.AddMilliseconds(35));
        Assert.Equal(2, emitted.Count);
        Assert.True(emitted[1].Ok);
        Assert.Equal(timeout.Name, emitted[1].TemplateName);
        Assert.Equal(3, emitted[1].PayloadLength);
    }

    [Fact]
    public void FooterScan_BadChecksumFollowedByGoodFrame_ResyncsImmediately()
    {
        var t = FrameTemplate.Samples()[3]; // EA [fixed2] [cmd1] data CRC ED
        var bad = Frame(t, H("EA 01 02 05 11 22"));
        bad[^2] ^= 0xFF; // 破坏 CRC
        var good = Frame(t, H("EA 01 02 06 33 44 55"));

        var f = Run(t, bad.Concat(good).ToArray());
        Assert.Equal(2, f.Count);
        Assert.False(f[0].Ok);
        Assert.Contains("校验错误", f[0].Error);
        Assert.True(f[1].Ok);
        Assert.Equal(3, f[1].PayloadLength);
    }

    [Fact]
    public void FooterScan_MissingFooterExceedingMaxFrameLength_DoesNotStall()
    {
        var t = FrameTemplate.Samples()[3];
        t.MaxFrameLength = 32;
        var truncated = new byte[40];
        truncated[0] = 0xEA; // 假帧头/丢帧尾，后续无 ED
        for (var i = 1; i < truncated.Length; i++) truncated[i] = 0x10;

        var good = Frame(t, H("EA 01 02 05 77 88"));
        var f = Run(t, truncated.Concat(good).ToArray());
        Assert.Single(f);
        Assert.True(f[0].Ok);
        Assert.Equal(2, f[0].PayloadLength);
    }

    [Fact]
    public void FixedMode_WithStrayLengthField_HonorsFixedSizeInParserAndTester()
    {
        // 旧 JSON 切换为 fixed 后残留 length 段：解析器与测试台行为须 100% 一致
        var t = new FrameTemplate
        {
            Name = "定长残留长度段",
            FramingMode = "fixed",
            Header = "AA",
            Checksum = "xor",
            Fields =
            {
                new FrameField { Kind = "length", Size = 1 }, // 字节值 0x99 不应被当做长度
                new FrameField { Kind = "data", DataFixedSize = 2 },
            },
        };

        var body = H("AA 99 11 22");
        var frame = AppendCk(t, body);

        var testRes = FrameTester.Test(t, Hex.Encode(frame));
        Assert.True(testRes.Ok, testRes.Error);

        var parsed = Run(t, frame);
        Assert.Single(parsed);
        Assert.True(parsed[0].Ok);
        Assert.Equal(2, parsed[0].PayloadLength);
    }

    [Fact]
    public void HeadCursorCompaction_HeavyLeadingNoise_PreservesExactDropCount()
    {
        var t = FrameTemplate.Samples()[2];
        var noise = new byte[5000];
        Array.Fill(noise, (byte)0xEE); // 不含帧头 0x01
        var good = Frame(t, H("01 03 02 55 AA"));

        var parser = new FrameParser(t);
        var frames = new List<ParsedFrame>();
        parser.FrameEmitted += frames.Add;
        parser.Feed(noise);
        parser.Feed(good);

        Assert.Single(frames);
        Assert.True(frames[0].Ok);
        Assert.Equal(5000, parser.DroppedBytes);
    }
}
