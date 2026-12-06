using System.Collections;
using System.Net;
using System.Net.Sockets;
using System.Text;
using SerialTool.Backends.Tcp;
using SerialTool.Backends.Telnet;
using SerialTool.Core;
using SerialTool.Core.Checksum;
using SerialTool.Core.Framing;

namespace SerialTool.Core.Tests;

/// <summary>
/// v1.6.0 核心管线与通讯后端零分配 / 低开销改造专项回归单测。
/// 覆盖新增 Span 重载、静态查表池、单调游标解码、预编译规则缓存与边界容错。
/// </summary>
public class CorePerfRegressionTests
{
    // ==================== 1. Hex 零分配编解码与大缓冲格式化 ====================

    [Fact]
    public void Hex_EncodeToUtf16_And_Encode_All256ByteValues_MatchReference()
    {
        var all = new byte[256];
        for (var i = 0; i < 256; i++)
            all[i] = (byte)i;

        var expected = string.Join(" ", all.Select(b => b.ToString("X2")));
        Assert.Equal(expected, Hex.Encode(all));

        Span<char> dst = stackalloc char[256 * 3 - 1];
        var written = Hex.EncodeToUtf16(all, dst);
        Assert.Equal(expected.Length, written);
        Assert.Equal(expected, new string(dst[..written]));

        Assert.Equal(0, Hex.EncodeToUtf16(ReadOnlySpan<byte>.Empty, Span<char>.Empty));
        Assert.Throws<ArgumentException>(() =>
        {
            var small = new char[4];
            Hex.EncodeToUtf16(new byte[] { 0xAA, 0x55 }, small); // 需 5 字符
        });
    }

    [Fact]
    public void Hex_ToAscii_All256ByteValues_MatchPrintableRange()
    {
        var all = new byte[256];
        for (var i = 0; i < 256; i++)
            all[i] = (byte)i;

        var actual = Hex.ToAscii(all);
        Assert.Equal(256, actual.Length);
        for (var i = 0; i < 256; i++)
        {
            var exp = i is >= 0x20 and < 0x7F ? (char)i : '.';
            Assert.Equal(exp, actual[i]);
        }
    }

    [Fact]
    public void Hex_TryParseSpan_ValidInvalidOddAndSmallBuffer_ZeroAlloc()
    {
        Span<byte> buf = stackalloc byte[8];

        Assert.True(Hex.TryParse("".AsSpan(), buf, out var n0));
        Assert.Equal(0, n0);

        Assert.True(Hex.TryParse("  , - : \r\n ".AsSpan(), buf, out var nSep));
        Assert.Equal(0, nSep);

        Assert.True(Hex.TryParse("aa 55,01-fe:09".AsSpan(), buf, out var nValid));
        Assert.Equal(5, nValid);
        Assert.Equal(new byte[] { 0xAA, 0x55, 0x01, 0xFE, 0x09 }, buf[..nValid].ToArray());

        // 奇数位、非法字符、目标缓冲不足均返回 false 且 bytesWritten 归零
        Assert.False(Hex.TryParse("AA 5".AsSpan(), buf, out var nOdd));
        Assert.Equal(0, nOdd);

        Assert.False(Hex.TryParse("AA GG".AsSpan(), buf, out var nInv));
        Assert.Equal(0, nInv);

        Span<byte> tiny = stackalloc byte[2];
        Assert.False(Hex.TryParse("AA 55 01".AsSpan(), tiny, out var nTooSmall));
        Assert.Equal(0, nTooSmall);

        // 预热后断言 Span 重载与 EncodeToUtf16 零堆分配
        var sampleText = "AA 55 01 02 03 04";
        Span<char> charBuf = stackalloc char[32];
        _ = Hex.TryParse(sampleText.AsSpan(), buf, out _);
        _ = Hex.EncodeToUtf16(buf[..6], charBuf);

        var before = GC.GetAllocatedBytesForCurrentThread();
        for (var i = 0; i < 100; i++)
        {
            Hex.TryParse(sampleText.AsSpan(), buf, out var len);
            Hex.EncodeToUtf16(buf[..len], charBuf);
        }
        var after = GC.GetAllocatedBytesForCurrentThread();
        Assert.Equal(0, after - before);
    }

    [Fact]
    public void Hex_FormatInput_AlreadyFormattedReusesString_AndLargePasteUsesPoolCleanly()
    {
        var canonical = "AA 55 01 02";
        var res = Hex.FormatInput(canonical, canonical.Length, keepTrailingSpace: false);
        Assert.Same(canonical, res.Text);
        Assert.Equal(canonical.Length, res.CaretIndex);

        // 超过 256 字符的大段无空格粘贴走 ArrayPool 分支
        var rawHex = string.Concat(Enumerable.Repeat("A5", 300)); // 600 个字符 = 300 字节
        var formatted = Hex.FormatInput(rawHex, rawHex.Length, keepTrailingSpace: false);
        Assert.Equal(300 * 3 - 1, formatted.Text.Length);
        Assert.Equal(formatted.Text.Length, formatted.CaretIndex);
        Assert.True(Hex.TryParse(formatted.Text, out var parsed));
        Assert.Equal(300, parsed.Length);
    }

    // ==================== 2. TextDecode SearchValues 快路径与跨包 ArrayPool ====================

    [Fact]
    public void TextDecode_Sanitize_MatchesReferenceAcrossAllBmpChars()
    {
        // 验证 SearchValues<char> 集合与 char.IsControl(c) || c == '\uFFFD' 在全 0..0xD7FF, 0xE000..0xFFFF 完全等价
        var sbRaw = new StringBuilder(64000);
        var sbExpNoNl = new StringBuilder(64000);
        var sbExpPreserve = new StringBuilder(64000);

        for (var c = 0; c <= 0xFFFF; c++)
        {
            if (c is >= 0xD800 and <= 0xDFFF) continue; // 跳过孤立代理项，保证合法 UTF-8
            var ch = (char)c;
            if (ch == '\r') continue; // \r 合并逻辑单独测试
            sbRaw.Append(ch);
            sbExpNoNl.Append(char.IsControl(ch) || ch == '\uFFFD' ? '.' : ch);
            sbExpPreserve.Append(ch is '\n' or '\t' ? ch : (char.IsControl(ch) || ch == '\uFFFD' ? '.' : ch));
        }

        var utf8 = Encoding.UTF8.GetBytes(sbRaw.ToString());
        Assert.Equal(sbExpNoNl.ToString(), TextDecode.ToDisplay(utf8, TextEncodingMode.Utf8, preserveNewlines: false));
        Assert.Equal(sbExpPreserve.ToString(), TextDecode.ToDisplay(utf8, TextEncodingMode.Utf8, preserveNewlines: true));
    }

    [Fact]
    public void StreamTextDecoder_LargeSplitPacket_AndDenseGbkTail_DecodeCleanly()
    {
        // 构造 > 256 字节跨包截断场景（触发 ArrayPool 分支）
        var longText = string.Concat(Enumerable.Repeat("串口高速零分配流式解码测试🚀", 25));
        var utf8 = Encoding.UTF8.GetBytes(longText);
        // 找到第一个多字节首字节切在包尾，第二包长度 > 300 字节
        var cut = 2; // '串' 为 3 字节 UTF-8，切在前 2 字节后
        var dec = new StreamTextDecoder();
        var part1 = dec.Decode(utf8.AsSpan(0, cut), TextEncodingMode.Auto, preserveNewlines: true);
        var part2 = dec.Decode(utf8.AsSpan(cut), TextEncodingMode.Auto, preserveNewlines: true);
        Assert.Equal(longText, part1 + part2 + dec.Flush(TextEncodingMode.Auto));

        // 密集纯中文 GBK（无 ASCII 同步字节）+ 跨包单字节切分
        _ = TextDecode.ToDisplay(ReadOnlySpan<byte>.Empty);
        var gbk = Encoding.GetEncoding("GBK");
        var denseCn = string.Concat(Enumerable.Repeat("育种恒温箱传感器遥测帧数据流", 30));
        var gbkBytes = gbk.GetBytes(denseCn);
        var gbkDec = new StreamTextDecoder();
        var gbkSb = new StringBuilder();
        for (var i = 0; i < gbkBytes.Length; i += 7) // 奇数步长频繁切断双字节汉字
        {
            var len = Math.Min(7, gbkBytes.Length - i);
            gbkSb.Append(gbkDec.Decode(gbkBytes.AsSpan(i, len), TextEncodingMode.Gbk, preserveNewlines: true));
        }
        gbkSb.Append(gbkDec.Flush(TextEncodingMode.Gbk));
        Assert.Equal(denseCn, gbkSb.ToString());
    }

    // ==================== 3. Checksums Span 零分配重载 ====================

    [Fact]
    public void Checksums_SpanOverload_MatchesHeapOverload_AndAllocatesZero()
    {
        var data = "123456789_SerialTool_v1.6.0"u8.ToArray();
        Span<byte> dst = stackalloc byte[8];

        foreach (var alg in Enum.GetValues<ChecksumAlgorithm>())
        {
            var expected = Checksums.Compute(alg, data);
            var written = Checksums.Compute(alg, data, dst);
            Assert.Equal(expected.Length, written);
            Assert.Equal(expected, dst[..written].ToArray());
        }

        Assert.Throws<ArgumentException>(() =>
        {
            var tiny = new byte[1];
            Checksums.Compute(ChecksumAlgorithm.Crc16Modbus, data, tiny);
        });
        Assert.Throws<ArgumentOutOfRangeException>(() =>
        {
            var buf = new byte[4];
            Checksums.Compute((ChecksumAlgorithm)999, data, buf);
        });
        Assert.False(Checksums.Verify(ChecksumAlgorithm.Crc32, new byte[] { 0x01, 0x02 })); // 帧长小于校验宽度

        var validFrame = data.Concat(Checksums.Compute(ChecksumAlgorithm.Crc16Modbus, data)).ToArray();
        _ = Checksums.Verify(ChecksumAlgorithm.Crc16Modbus, validFrame);

        var before = GC.GetAllocatedBytesForCurrentThread();
        for (var i = 0; i < 100; i++)
        {
            Checksums.Compute(ChecksumAlgorithm.Crc32, data, dst);
            Assert.True(Checksums.Verify(ChecksumAlgorithm.Crc16Modbus, validFrame));
        }
        var after = GC.GetAllocatedBytesForCurrentThread();
        Assert.Equal(0, after - before);
    }

    // ==================== 4. FrameParser / MultiFrameParser 仲裁与帧尾内嵌字节 ====================

    [Fact]
    public void MultiFrameParser_SharedHeaderArbitration_AndEmbeddedFooterBytes_ParseAccurately()
    {
        var presets = FrameTemplate.DefaultPresets();
        // 前两个预置均为 Header="01"（Modbus 读响应 vs Modbus 读请求）
        var multi = new MultiFrameParser(new[] { presets[0], presets[1] });
        var emitted = new List<ParsedFrame>();
        multi.FrameEmitted += emitted.Add;

        Hex.TryParse(presets[1].SampleHex, out var reqBytes);
        Hex.TryParse(presets[0].SampleHex, out var respBytes);
        multi.Feed(reqBytes.Concat(respBytes).ToArray());

        Assert.Equal(2, emitted.Count);
        Assert.True(emitted[0].Ok);
        Assert.Equal(presets[1].Name, emitted[0].TemplateName);
        Assert.True(emitted[1].Ok);
        Assert.Equal(presets[0].Name, emitted[1].TemplateName);

        // 帧尾扫描模板：载荷内部包含多个假帧尾 0xED 字节，仍能跨过假帧尾精确匹配真帧尾
        var emTpl = presets[3]; // Header=EA, Footer=ED, afterHeader CRC16-Modbus LE
        var payloadWithFakeFooters = new byte[] { 0xED, 0x11, 0xED, 0xED, 0x22 };
        var sampleHex = FrameTester.BuildSampleHex(emTpl, payloadWithFakeFooters, new byte[] { 0x12 });
        Hex.TryParse(sampleHex, out var emFrame);

        var emParser = new FrameParser(emTpl);
        var emList = new List<ParsedFrame>();
        emParser.FrameEmitted += emList.Add;
        emParser.Feed(emFrame);

        Assert.Single(emList);
        Assert.True(emList[0].Ok);
        Assert.Equal(emFrame, emList[0].Raw);

        // 坏校验帧紧跟合法帧时立即触发重同步并准确产出中文诊断文本
        var normalSampleHex = FrameTester.BuildSampleHex(emTpl, new byte[] { 0x11, 0x22, 0x33 }, new byte[] { 0x12 });
        Hex.TryParse(normalSampleHex, out var normalEmFrame);
        var corrupted = (byte[])normalEmFrame.Clone();
        corrupted[^2] ^= 0xFF; // 破坏 CRC 字节
        emList.Clear();
        emParser.Feed(corrupted.Concat(normalEmFrame).ToArray());
        Assert.Equal(2, emList.Count);
        Assert.False(emList[0].Ok);
        Assert.Contains("校验错误(期望", emList[0].Error);
        Assert.True(emList[1].Ok);
    }

    // ==================== 5. RxTimeoutAssembler 单分片零拷贝验证 ====================

    [Fact]
    public void RxTimeoutAssembler_SingleChunkFlush_ReturnsOriginalArrayWithoutCopy()
    {
        var asm = new RxTimeoutAssembler();
        var t0 = new DateTime(2026, 12, 6, 0, 0, 0, DateTimeKind.Utc);
        var original = new byte[] { 0xAA, 0x55, 0x01, 0x02 };

        Assert.Null(asm.Feed(t0, original, timeoutMs: 20));
        var flushed = asm.FlushIfDue(t0.AddMilliseconds(25), timeoutMs: 20);
        Assert.NotNull(flushed);
        Assert.Same(original, flushed!.Bytes);
    }

    // ==================== 6. UartWaveDecoder 单调游标与静态 Bits 池 ====================

    private sealed class ReadOnlyListWrapper<T>(IList<T> inner) : IReadOnlyList<T>
    {
        public int Count => inner.Count;
        public T this[int index] => inner[index];
        public IEnumerator<T> GetEnumerator() => inner.GetEnumerator();
        IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();
    }

    [Theory]
    [InlineData(115200, 115200)]
    [InlineData(115200, 57600)]
    [InlineData(115200, 230400)]
    [InlineData(921600, 115200)]
    public void UartWaveDecoder_MonotonicCursor_MatchesBinarySearchLevelAtBitByBit(int actualBaud, int decodeBaud)
    {
        var rng = new Random(42);
        var data = new byte[128];
        rng.NextBytes(data);

        var edges = new List<WaveEdge>();
        int prevLevel = 1;
        double t = 0.0005;
        for (var i = 0; i < data.Length; i += 8)
        {
            t = UartWaveDecoder.EncodeBytes(data.AsSpan(i, 8), t, actualBaud, ref prevLevel, edges, gapBits: (i % 3) * 0.25);
            t += 0.0002;
        }

        var fastList = UartWaveDecoder.Decode(edges, decodeBaud);
        var spanDecoded = UartWaveDecoder.Decode(System.Runtime.InteropServices.CollectionsMarshal.AsSpan(edges), decodeBaud);
        var interfaceDecoded = UartWaveDecoder.Decode(new ReadOnlyListWrapper<WaveEdge>(edges), decodeBaud);

        Assert.Equal(fastList.Count, spanDecoded.Count);
        Assert.Equal(fastList.Count, interfaceDecoded.Count);

        double bitSec = 1.0 / decodeBaud;
        for (var i = 0; i < fastList.Count; i++)
        {
            var d = fastList[i];
            Assert.Equal(d.Value, spanDecoded[i].Value);
            Assert.Equal(d.FramingError, spanDecoded[i].FramingError);
            Assert.Same(d.Bits, spanDecoded[i].Bits);      // 相同掩码复用同一静态 byte[10] 实例
            Assert.Same(d.Bits, interfaceDecoded[i].Bits);

            // 逐 bit 对照 LevelAt 二分查找基准
            for (var k = 0; k < 10; k++)
            {
                var expectedBit = (byte)UartWaveDecoder.LevelAt(edges, d.StartSec + (k + 0.5) * bitSec);
                Assert.Equal(expectedBit, d.Bits[k]);
            }
        }
    }

    [Fact]
    public void UartWaveDecoder_FormatByte_ZeroAllocationLookup()
    {
        _ = UartWaveDecoder.FormatByte(0xAA, true, false, false);
        var before = GC.GetAllocatedBytesForCurrentThread();
        for (var b = 0; b < 256; b++)
        {
            _ = UartWaveDecoder.FormatByte((byte)b, true, false, false);
            _ = UartWaveDecoder.FormatByte((byte)b, true, true, true);
            _ = UartWaveDecoder.FormatByte((byte)b, false, false, false);
            _ = UartWaveDecoder.FormatByte((byte)b, false, true, true);
        }
        var after = GC.GetAllocatedBytesForCurrentThread();
        Assert.Equal(0, after - before);
    }

    // ==================== 7. FieldPlot / AutoReply 预编译缓存与零分配求值 ====================

    [Fact]
    public void FieldPlotAndAutoReply_PropertyMutationUpdatesCache_AndHotPathAllocatesZero()
    {
        var frame = new ParsedFrame(
            DateTime.UtcNow,
            new byte[] { 0xAA, 0x55, 0x81, 0x09, 0xE3, 0x11, 0x22 },
            Ok: true,
            Error: string.Empty,
            TemplateName: "T1",
            CommandOffset: 2,
            PayloadOffset: 3,
            PayloadLength: 2);

        var plot = new FieldPlotConfig
        {
            Enabled = true,
            Template = "T1",
            CommandHex = "81",
            Offset = 0,
            Width = 2,
            BigEndian = true,
            Signed = true,
            Scale = 0.01,
        };
        Assert.Equal(25.31, FieldPlotEvaluator.Evaluate(plot, frame)!.Value, precision: 4);

        // 动态修改 CommandHex 为非法值再改回新合法值，验证预解析缓存即时同步
        plot.CommandHex = "ZZ";
        Assert.Null(FieldPlotEvaluator.Evaluate(plot, frame));
        plot.CommandHex = "82";
        Assert.Null(FieldPlotEvaluator.Evaluate(plot, frame));
        plot.CommandHex = "81";
        Assert.NotNull(FieldPlotEvaluator.Evaluate(plot, frame));

        var rule = new AutoReplyRule
        {
            Enabled = true,
            Template = "T1",
            CommandHex = "81",
            MatchHex = "09 E3",
            ReplyHex = "AA 55 00",
        };
        Assert.True(AutoReplyMatcher.IsMatch(rule, frame));

        rule.MatchHex = "FF FF";
        Assert.False(AutoReplyMatcher.IsMatch(rule, frame));
        rule.MatchHex = "09 E3";
        Assert.True(AutoReplyMatcher.IsMatch(rule, frame));

        // 预热后断言热路径零堆分配
        _ = FieldPlotEvaluator.Evaluate(plot, frame);
        _ = AutoReplyMatcher.IsMatch(rule, frame);
        var before = GC.GetAllocatedBytesForCurrentThread();
        for (var i = 0; i < 200; i++)
        {
            _ = FieldPlotEvaluator.Evaluate(plot, frame);
            _ = AutoReplyMatcher.IsMatch(rule, frame);
        }
        var after = GC.GetAllocatedBytesForCurrentThread();
        Assert.Equal(0, after - before);
    }

    // ==================== 8. FrameTester 子字段摘要快路径与科学计数法精度 ====================

    [Fact]
    public void FrameTester_FormatSubFieldSummary_ScientificScaleAndAsciiMatchDecodeSubFields()
    {
        var tpl = new FrameTemplate
        {
            Name = "SciTest",
            Header = "AA",
            Checksum = "xor",
            Fields =
            {
                new FrameField { Kind = "cmd", Size = 1 },
                new FrameField
                {
                    Kind = "data",
                    DataFixedSize = 8,
                    SubFields =
                    {
                        new PayloadSubField { Name = "u_sci", DataType = "u16", Offset = 0, BigEndian = true, Scale = 1e-5, Unit = "A" },
                        new PayloadSubField { Name = "f_val", DataType = "f32", Offset = 2, BigEndian = false, Scale = 1.0, Unit = "V" },
                        new PayloadSubField { Name = "tag", DataType = "ascii", Offset = 6, Length = 2, Unit = "" },
                    },
                },
            },
        };

        var payload = new byte[8];
        payload[0] = 0x00; payload[1] = 0x19; // 25 * 1e-5 = 0.000250
        System.Buffers.Binary.BinaryPrimitives.WriteSingleLittleEndian(payload.AsSpan(2, 4), 3.3f);
        payload[6] = (byte)'O'; payload[7] = 0; // 带 NUL 尾随裁剪

        var rawHex = FrameTester.BuildSampleHex(tpl, payload, new byte[] { 0x01 });
        var parser = new FrameParser(tpl);
        ParsedFrame? parsed = null;
        parser.FrameEmitted += f => parsed = f;
        Hex.TryParse(rawHex, out var rawBytes);
        parser.Feed(rawBytes);

        Assert.NotNull(parsed);
        var summaryFromTpl = FrameTester.FormatSubFieldSummary(tpl, parsed!);
        var summaryDirect = FrameTester.FormatSubFieldSummary(tpl.Fields[1].SubFields, payload);
        Assert.Equal(summaryFromTpl, summaryDirect);
        Assert.Equal("u_sci=0.00025A  f_val=3.3V  tag=O", summaryDirect);
    }

    // ==================== 9. Telnet 快速路径与后端零拷贝写入回归 ====================

    [Fact]
    public async Task TelnetAndTcpBackends_ZeroCopyWrite_HandlesPlainAndEscapedIacCleanly()
    {
        // 大于 256 字节的含 IAC 协商块验证 ArrayPool 路径
        var neg = new TelnetNegotiator();
        var bigChunk = new byte[400];
        Array.Fill(bigChunk, (byte)'X');
        bigChunk[100] = 255; bigChunk[101] = 255; // 转义 0xFF 数据字节
        bigChunk[300] = 255; bigChunk[301] = 251; bigChunk[302] = 1; // WILL ECHO -> DO ECHO

        var (cleanData, replies) = neg.Feed(bigChunk);
        Assert.Equal(396, cleanData.Length); // 395 个 'X' + 1 个 0xFF
        Assert.Equal(0xFF, cleanData[100]);
        Assert.Equal(new byte[] { 255, 253, 1 }, replies);

        // TelnetBackend.Write 同时验证无 0xFF 直写路径与含 0xFF 转义路径
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        try
        {
            var port = ((IPEndPoint)listener.LocalEndpoint).Port;
            var serverTask = Task.Run(() =>
            {
                using var peer = listener.AcceptTcpClient();
                using var ns = peer.GetStream();
                var recv = new List<byte>();
                var buf = new byte[64];
                while (recv.Count < 8)
                {
                    var n = ns.Read(buf, 0, buf.Length);
                    if (n <= 0) break;
                    recv.AddRange(buf.AsSpan(0, n));
                }
                return recv.ToArray();
            });

            using var telnet = new TelnetBackend();
            telnet.Open(new TelnetConfig("127.0.0.1", port));
            telnet.Write("ABCD"u8);                           // 无 0xFF 直写快路径 (4B)
            telnet.Write(new byte[] { 0x10, 0xFF, 0x20 });    // 含 0xFF 转义路径 (线上传输 4B: 10 FF FF 20)
            var wire = await serverTask.WaitAsync(TimeSpan.FromSeconds(3));
            telnet.Close();

            Assert.Equal(new byte[] { (byte)'A', (byte)'B', (byte)'C', (byte)'D', 0x10, 0xFF, 0xFF, 0x20 }, wire);
        }
        finally
        {
            listener.Stop();
        }
    }
}
