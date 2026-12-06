using System.Buffers.Binary;
using System.Globalization;
using System.Text;
using SerialTool.Core.Checksum;

namespace SerialTool.Core.Framing;

/// <summary>实时报文测试台解析出的单个分段（对应色块标签）。</summary>
/// <param name="Kind">分段类型：head / addr / cmd / length / fixed / data / checksum / tail。</param>
/// <param name="Label">可读标签（如 "帧头 Sync"、"长度 (4)"、"载荷 (4B)"、"CRC16 ✓"）。</param>
/// <param name="DisplayText">展示文本（HEX 或 ASCII）。</param>
/// <param name="Bytes">该分段原始字节。</param>
/// <param name="Offset">在整帧中的起始字节偏移。</param>
/// <param name="IsError">该分段是否存在匹配/校验错误。</param>
public sealed record FrameTestSegment(
    string Kind,
    string Label,
    string DisplayText,
    byte[] Bytes,
    int Offset,
    bool IsError = false);

/// <summary>载荷子字段解码结果。</summary>
/// <param name="Name">子字段名称。</param>
/// <param name="DataType">数据类型（u8/i8/u16/i16/u32/i32/f32/ascii）。</param>
/// <param name="RawText">该子字段对应的原始 HEX。</param>
/// <param name="ValueText">换算后的可读数值或 ASCII 字符串。</param>
/// <param name="NumericValue">数值类型时的换算后浮点值（ascii 类型为 null）。</param>
/// <param name="Unit">单位（如 °C、V、%）。</param>
public sealed record DecodedSubField(
    string Name,
    string DataType,
    string RawText,
    string ValueText,
    double? NumericValue,
    string Unit);

/// <summary>实时报文测试台解析与验算结果。</summary>
public sealed record FrameTestResult(
    bool Ok,
    string Summary,
    string Error,
    int TotalBytes,
    byte[] RawBytes,
    string ExpectedChecksumHex,
    string ActualChecksumHex,
    bool? ChecksumOk,
    IReadOnlyList<FrameTestSegment> Segments,
    IReadOnlyList<DecodedSubField> SubFields);

/// <summary>
/// 协议模板实时报文测试台（纯函数）：
/// 1. 解析原始 HEX（或 ASCII 协议下的文本/HEX）；
/// 2. 拆分为带标签与类型色块的段列表（head/addr/cmd/length/fixed/data/checksum/tail）；
/// 3. 核对帧头、帧尾、固定匹配、长度域口径/补偿及真实校验和（期望 vs 实际）；
/// 4. 按载荷 <see cref="PayloadSubField"/> 解码物理量与 ASCII 文本；
/// 5. 提供 <see cref="BuildSampleHex"/> 为任意模板生成合法规范示例帧。
/// </summary>
public static class FrameTester
{
    private static readonly string[] FixedDecimalFormats =
    {
        "0", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8",
    };
    /// <summary>对单条测试报文执行完整结构解剖、校验验算与子字段解码。</summary>
    public static FrameTestResult Test(FrameTemplate template, string rawInput)
    {
        ArgumentNullException.ThrowIfNull(template);

        var segs = new List<FrameTestSegment>();
        var subFields = new List<DecodedSubField>();

        if (string.IsNullOrWhiteSpace(rawInput))
            return Fail("请输入原始报文进行实时解析", Array.Empty<byte>(), segs, subFields);

        if (!Hex.TryParse(template.Header, out var hb))
            return Fail("模板帧头 HEX 非法", Array.Empty<byte>(), segs, subFields);
        if (!Hex.TryParse(template.Footer, out var fb))
            return Fail("模板帧尾 HEX 非法", Array.Empty<byte>(), segs, subFields);

        bool isAscii = string.Equals(template.Format, "ascii", StringComparison.OrdinalIgnoreCase);
        byte[] bytes;
        if (isAscii)
        {
            // ASCII 协议同时容忍 HEX 串（如 "24 54 45 ... 0D 0A"）与直接 ASCII 原文
            var asciiBytes = Encoding.UTF8.GetBytes(rawInput);
            if (Hex.TryParse(rawInput, out var hexBytes) && hexBytes.Length > 0 &&
                (hb.Length == 0 ||
                 (hexBytes.Length >= hb.Length && hexBytes.AsSpan(0, hb.Length).SequenceEqual(hb)) ||
                 !(asciiBytes.Length >= hb.Length && asciiBytes.AsSpan(0, hb.Length).SequenceEqual(hb))))
            {
                bytes = hexBytes;
            }
            else
            {
                bytes = asciiBytes;
            }
        }
        else
        {
            if (!Hex.TryParse(rawInput, out var hexBytes) || hexBytes.Length == 0)
                return Fail("HEX 格式无效（需成对十六进制字符）", Array.Empty<byte>(), segs, subFields);
            bytes = hexBytes;
        }

        var ckSize = Checksums.SizeOf(template.ChecksumAlg);
        var pos = 0;

        // 1. 帧头匹配
        if (hb.Length > 0)
        {
            if (bytes.Length < hb.Length || !bytes.AsSpan(0, hb.Length).SequenceEqual(hb))
            {
                var actualHead = bytes.AsSpan(0, Math.Min(bytes.Length, hb.Length)).ToArray();
                segs.Add(new FrameTestSegment("head", "帧头错误", Hex.Encode(actualHead), actualHead, 0, IsError: true));
                return Fail($"帧头不匹配（期望 {Hex.Encode(hb)}）", bytes, segs, subFields);
            }
            segs.Add(new FrameTestSegment("head", "帧头 Sync", Hex.Encode(hb), hb, 0));
            pos = hb.Length;
        }

        // 2. 帧尾定位
        var end = bytes.Length;
        if (fb.Length > 0)
        {
            if (end - pos < fb.Length || !bytes.AsSpan(end - fb.Length, fb.Length).SequenceEqual(fb))
                return Fail($"帧尾不匹配（期望 {Hex.Encode(fb)}）", bytes, segs, subFields);
            end -= fb.Length;
        }

        // 3. 预留校验域
        if (end - pos < ckSize)
            return Fail($"报文长度不足（需至少 {pos + ckSize + fb.Length} B）", bytes, segs, subFields);

        var actualCk = ckSize > 0 ? bytes[(end - ckSize)..end] : Array.Empty<byte>();
        var bodyEnd = end - ckSize;
        var bodyStart = pos;

        // 4. 字段链切分
        var fields = template.Fields ?? new List<FrameField>();
        var dataIdx = fields.FindIndex(f => f.Kind == "data");
        var afterDataLen = 0;
        if (dataIdx >= 0)
        {
            for (var i = dataIdx + 1; i < fields.Count; i++)
                afterDataLen += Math.Max(1, fields[i].Size);
        }

        var framingMode = string.IsNullOrEmpty(template.FramingMode) ? "length" : template.FramingMode;
        var honorLengthField = framingMode == "length";

        long? declaredLen = null;
        string declaredScope = "payload";
        int declaredOffset = 0;
        int cmdBytesTotal = 0;
        int payloadOffset = bodyStart;
        byte[] payloadBytes = Array.Empty<byte>();
        FrameField? dataField = null;
        var errors = new List<string>();

        foreach (var f in fields)
        {
            if (f.Kind == "data")
            {
                dataField = f;
                var pEnd = Math.Max(pos, bodyEnd - afterDataLen);
                payloadOffset = pos;
                payloadBytes = bytes[pos..pEnd];
                var label = string.IsNullOrWhiteSpace(f.Label)
                    ? $"载荷 ({payloadBytes.Length}B)"
                    : $"{f.Label} ({payloadBytes.Length}B)";
                var disp = isAscii
                    ? (payloadBytes.Length > 0 ? FormatAsciiDisplay(payloadBytes) : "—")
                    : (payloadBytes.Length > 0 ? Hex.Encode(payloadBytes) : "—");
                segs.Add(new FrameTestSegment("data", label, disp, payloadBytes, pos));
                pos = pEnd;
            }
            else
            {
                var sz = Math.Max(1, f.Size);
                if (pos + sz > bodyEnd)
                    return Fail($"段「{FieldShortName(f)}」越界（报文长度不足）", bytes, segs, subFields);

                var slice = bytes[pos..(pos + sz)];
                if (f.Kind == "cmd")
                    cmdBytesTotal += sz;

                if (f.Kind == "length" && honorLengthField)
                {
                    var val = ReadUnsignedInt(slice, f.BigEndian);
                    declaredLen = val;
                    declaredScope = FrameParser.NormalizeLengthScope(f.LengthScope);
                    declaredOffset = f.LengthOffset;
                    var label = string.IsNullOrWhiteSpace(f.Label) ? $"长度 ({val})" : $"{f.Label} ({val})";
                    segs.Add(new FrameTestSegment("length", label, Hex.Encode(slice), slice, pos));
                }
                else
                {
                    bool matchErr = false;
                    if (f.Kind != "length" && !string.IsNullOrWhiteSpace(f.MatchHex) && Hex.TryParse(f.MatchHex, out var mb) && mb.Length > 0)
                    {
                        if (mb.Length > slice.Length || !slice.AsSpan(0, mb.Length).SequenceEqual(mb))
                        {
                            matchErr = true;
                            errors.Add($"段「{FieldShortName(f)}」不匹配（期望 {Hex.Encode(mb)}，实际 {Hex.Encode(slice)}）");
                        }
                    }

                    var kind = f.Kind is "addr" or "cmd" or "fixed" ? f.Kind : "fixed";
                    var label = string.IsNullOrWhiteSpace(f.Label) ? FieldShortName(f) : f.Label;
                    segs.Add(new FrameTestSegment(kind, label, Hex.Encode(slice), slice, pos, IsError: matchErr));
                }
                pos += sz;
            }
        }

        // 5. 长度一致性校验
        if (declaredLen.HasValue)
        {
            var actualScopeLen = declaredScope switch
            {
                "total" => bytes.Length,
                "cmdAndPayload" => cmdBytesTotal + payloadBytes.Length,
                _ => payloadBytes.Length,
            };
            var expectedScopeLen = declaredLen.Value + declaredOffset;
            if (actualScopeLen != expectedScopeLen)
                errors.Add($"长度域不符（声明 {expectedScopeLen} B，实际 {actualScopeLen} B）");
        }
        else if (dataField is not null && !dataField.ScanToFooter &&
                 framingMode is not ("footer" or "timeout"))
        {
            if (payloadBytes.Length != dataField.DataFixedSize)
                errors.Add($"载荷定长不符（期望 {dataField.DataFixedSize} B，实际 {payloadBytes.Length} B）");
        }
        else if (dataField is null && pos != bodyEnd)
        {
            errors.Add($"总帧长不符（实际 {bytes.Length} B，期望 {pos + ckSize + fb.Length} B）");
        }

        // 6. 校验和真实验算
        string expectedCkHex = string.Empty;
        string actualCkHex = Hex.Encode(actualCk);
        bool? ckOk = null;

        if (ckSize > 0)
        {
            var ckInput = FrameParser.GetChecksumInput(
                template, bytes, hb.Length, ckSize, fb.Length, payloadOffset, payloadBytes.Length);
            var expectedCk = FrameParser.ComputeWireChecksum(template, ckInput);
            expectedCkHex = Hex.Encode(expectedCk);
            bool matched = expectedCk.AsSpan().SequenceEqual(actualCk);
            ckOk = matched;
            if (!matched)
                errors.Add($"校验不匹配（期望 {expectedCkHex}，实际 {actualCkHex}）");

            segs.Add(new FrameTestSegment(
                "checksum",
                $"{ChecksumShortName(template.Checksum)} {(matched ? "✓" : "✗")}",
                actualCkHex,
                actualCk,
                bodyEnd,
                IsError: !matched));
        }

        // 7. 帧尾分段
        if (fb.Length > 0)
            segs.Add(new FrameTestSegment("tail", "帧尾 Tail", Hex.Encode(fb), fb, end));

        // 8. 载荷子字段解码
        if (dataField?.SubFields is { Count: > 0 } && payloadBytes.Length > 0)
            subFields.AddRange(DecodeSubFields(dataField.SubFields, payloadBytes));

        var error = string.Join("；", errors);
        var ok = errors.Count == 0;
        var summary = ok ? $"校验通过 · {bytes.Length} B" : error;

        return new FrameTestResult(
            Ok: ok,
            Summary: summary,
            Error: error,
            TotalBytes: bytes.Length,
            RawBytes: bytes,
            ExpectedChecksumHex: expectedCkHex,
            ActualChecksumHex: actualCkHex,
            ChecksumOk: ckOk,
            Segments: segs,
            SubFields: subFields);
    }

    /// <summary>按模板的载荷子字段定义对原始载荷字节解码。</summary>
    public static List<DecodedSubField> DecodeSubFields(
        IEnumerable<PayloadSubField> definitions, ReadOnlySpan<byte> payload)
    {
        var result = new List<DecodedSubField>();
        foreach (var sf in definitions)
        {
            if (sf.Offset < 0 || sf.Offset >= payload.Length)
                continue;

            if (sf.DataType == "ascii")
            {
                var len = sf.Length > 0
                    ? Math.Min(sf.Length, payload.Length - sf.Offset)
                    : payload.Length - sf.Offset;
                if (len <= 0) continue;
                var slice = payload.Slice(sf.Offset, len);
                var text = Encoding.UTF8.GetString(slice).TrimEnd('\0');
                result.Add(new DecodedSubField(sf.Name, sf.DataType, Hex.Encode(slice), text, null, sf.Unit ?? ""));
                continue;
            }

            var width = sf.ByteWidth;
            if (width <= 0 || sf.Offset + width > payload.Length)
                continue;

            var span = payload.Slice(sf.Offset, width);
            double raw = sf.DataType switch
            {
                "u8" => span[0],
                "i8" => (sbyte)span[0],
                "u16" => sf.BigEndian ? BinaryPrimitives.ReadUInt16BigEndian(span) : BinaryPrimitives.ReadUInt16LittleEndian(span),
                "i16" => sf.BigEndian ? BinaryPrimitives.ReadInt16BigEndian(span) : BinaryPrimitives.ReadInt16LittleEndian(span),
                "u32" => sf.BigEndian ? BinaryPrimitives.ReadUInt32BigEndian(span) : BinaryPrimitives.ReadUInt32LittleEndian(span),
                "i32" => sf.BigEndian ? BinaryPrimitives.ReadInt32BigEndian(span) : BinaryPrimitives.ReadInt32LittleEndian(span),
                "f32" => sf.BigEndian ? BinaryPrimitives.ReadSingleBigEndian(span) : BinaryPrimitives.ReadSingleLittleEndian(span),
                _ => 0,
            };

            double scale = double.IsFinite(sf.Scale) ? sf.Scale : 1.0;
            double scaled = raw * scale;
            string valueText = FormatNumericValue(scaled, sf.DataType, scale);
            result.Add(new DecodedSubField(sf.Name, sf.DataType, Hex.Encode(span), valueText, scaled, sf.Unit ?? ""));
        }

        return result;
    }

    /// <summary>
    /// 将已解析成功帧的载荷子字段格式化为紧凑物理量摘要（如 "温度=25.60℃  电压=3.31V"），
    /// 供调试接收区行尾实时联动展示；模板无 SubFields 或帧校验未通过时返回空串。
    /// 内部直接走零中间记录、免 RawText HEX 编码快路径，仅分配最终摘要字符串。
    /// </summary>
    public static string FormatSubFieldSummary(FrameTemplate template, ParsedFrame frame)
    {
        if (template is null || frame is null || !frame.Ok)
            return string.Empty;

        var fields = template.Fields;
        if (fields is null || fields.Count == 0)
            return string.Empty;

        FrameField? dataField = null;
        for (var i = 0; i < fields.Count; i++)
        {
            if (fields[i].Kind == "data")
            {
                dataField = fields[i];
                break;
            }
        }

        if (dataField?.SubFields is not { Count: > 0 } subFields)
            return string.Empty;

        if (frame.PayloadOffset < 0 || frame.PayloadLength <= 0 ||
            frame.PayloadOffset + frame.PayloadLength > frame.Raw.Length)
            return string.Empty;

        return FormatSubFieldSummary(subFields, frame.Raw.AsSpan(frame.PayloadOffset, frame.PayloadLength));
    }

    /// <summary>
    /// 直接将载荷字节按子字段定义格式化为紧凑物理量摘要（跳过 <see cref="DecodedSubField"/> 与 RawText HEX 编码分配）。
    /// </summary>
    public static string FormatSubFieldSummary(IReadOnlyList<PayloadSubField> definitions, ReadOnlySpan<byte> payload)
    {
        if (definitions is null || definitions.Count == 0 || payload.IsEmpty)
            return string.Empty;

        StringBuilder? sb = null;
        Span<char> numBuf = stackalloc char[64];
        var emitted = 0;

        for (var i = 0; i < definitions.Count; i++)
        {
            var sf = definitions[i];
            if (sf.Offset < 0 || sf.Offset >= payload.Length)
                continue;

            if (sf.DataType == "ascii")
            {
                var len = sf.Length > 0
                    ? Math.Min(sf.Length, payload.Length - sf.Offset)
                    : payload.Length - sf.Offset;
                if (len <= 0) continue;

                var slice = payload.Slice(sf.Offset, len);
                var textSpan = Encoding.UTF8.GetString(slice).AsSpan().TrimEnd('\0');

                sb ??= new StringBuilder(definitions.Count * 18);
                if (emitted > 0) sb.Append("  ");
                sb.Append(sf.Name).Append('=').Append(textSpan);
                if (!string.IsNullOrWhiteSpace(sf.Unit))
                    sb.Append(sf.Unit);
                emitted++;
                continue;
            }

            var width = sf.ByteWidth;
            if (width <= 0 || sf.Offset + width > payload.Length)
                continue;

            var span = payload.Slice(sf.Offset, width);
            double raw = sf.DataType switch
            {
                "u8" => span[0],
                "i8" => (sbyte)span[0],
                "u16" => sf.BigEndian ? BinaryPrimitives.ReadUInt16BigEndian(span) : BinaryPrimitives.ReadUInt16LittleEndian(span),
                "i16" => sf.BigEndian ? BinaryPrimitives.ReadInt16BigEndian(span) : BinaryPrimitives.ReadInt16LittleEndian(span),
                "u32" => sf.BigEndian ? BinaryPrimitives.ReadUInt32BigEndian(span) : BinaryPrimitives.ReadUInt32LittleEndian(span),
                "i32" => sf.BigEndian ? BinaryPrimitives.ReadInt32BigEndian(span) : BinaryPrimitives.ReadInt32LittleEndian(span),
                "f32" => sf.BigEndian ? BinaryPrimitives.ReadSingleBigEndian(span) : BinaryPrimitives.ReadSingleLittleEndian(span),
                _ => 0,
            };

            double scale = double.IsFinite(sf.Scale) ? sf.Scale : 1.0;
            double scaled = raw * scale;

            sb ??= new StringBuilder(definitions.Count * 18);
            if (emitted > 0) sb.Append("  ");
            sb.Append(sf.Name).Append('=');
            if (TryFormatNumericValue(scaled, sf.DataType, scale, numBuf, out var written))
                sb.Append(numBuf[..written]);
            else
                sb.Append(FormatNumericValue(scaled, sf.DataType, scale));
            if (!string.IsNullOrWhiteSpace(sf.Unit))
                sb.Append(sf.Unit);
            emitted++;
        }

        return sb is null ? string.Empty : sb.ToString();
    }

    /// <summary>为给定模板自动构造一条合法的规范示例帧（返回大写空格分隔 HEX）。</summary>
    public static string BuildSampleHex(
        FrameTemplate template, byte[]? payloadOverride = null, byte[]? cmdOverride = null)
    {
        ArgumentNullException.ThrowIfNull(template);

        var hb = Hex.TryParse(template.Header, out var h) ? h : Array.Empty<byte>();
        var fb = Hex.TryParse(template.Footer, out var f) ? f : Array.Empty<byte>();
        var ckSize = Checksums.SizeOf(template.ChecksumAlg);
        var fields = template.Fields ?? new List<FrameField>();
        var isAscii = string.Equals(template.Format, "ascii", StringComparison.OrdinalIgnoreCase);

        // 1. 决定示例载荷
        byte[] samplePayload;
        if (payloadOverride is not null)
        {
            samplePayload = (byte[])payloadOverride.Clone();
        }
        else if (isAscii)
        {
            samplePayload = Encoding.UTF8.GetBytes("TEMP,25.31,58.2");
        }
        else
        {
            var dataField = fields.FirstOrDefault(x => x.Kind == "data");
            var mode = string.IsNullOrEmpty(template.FramingMode) ? "length" : template.FramingMode;
            var hasLength = mode == "length" && fields.Any(x => x.Kind == "length");
            int targetLen;
            if (dataField is null)
            {
                targetLen = 0;
            }
            else if (mode == "fixed" || (!hasLength && !dataField.ScanToFooter && mode is not ("footer" or "timeout")))
            {
                targetLen = Math.Max(0, dataField.DataFixedSize);
            }
            else if (dataField.SubFields is { Count: > 0 })
            {
                targetLen = Math.Max(4, dataField.SubFields.Max(sf => sf.Offset + Math.Max(1, sf.ByteWidth)));
            }
            else
            {
                targetLen = 4;
            }

            samplePayload = new byte[targetLen];
            for (var i = 0; i < targetLen; i++)
                samplePayload[i] = (byte)((0x10 + i * 0x11) & 0xFF);
        }

        // 2. 生成各非长度段字节
        var segBytes = new byte[fields.Count][];
        int cmdBytesTotal = 0;
        int bodyTotal = 0;
        int payloadOffsetInBody = 0;

        for (var i = 0; i < fields.Count; i++)
        {
            var field = fields[i];
            if (field.Kind == "data")
            {
                segBytes[i] = samplePayload;
            }
            else
            {
                var sz = Math.Max(1, field.Size);
                if (field.Kind == "length")
                {
                    segBytes[i] = new byte[sz];
                }
                else if (field.Kind == "cmd")
                {
                    cmdBytesTotal += sz;
                    if (cmdOverride is { Length: > 0 })
                    {
                        var buf = new byte[sz];
                        Array.Copy(cmdOverride, 0, buf, 0, Math.Min(cmdOverride.Length, sz));
                        segBytes[i] = buf;
                    }
                    else if (!string.IsNullOrWhiteSpace(field.MatchHex) && Hex.TryParse(field.MatchHex, out var cm) && cm.Length > 0)
                    {
                        var buf = new byte[sz];
                        Array.Copy(cm, 0, buf, 0, Math.Min(cm.Length, sz));
                        segBytes[i] = buf;
                    }
                    else
                    {
                        segBytes[i] = EncodeUnsignedInt(0x03, sz, template.DefaultBigEndian);
                    }
                }
                else // addr / fixed
                {
                    var buf = new byte[sz];
                    if (!string.IsNullOrWhiteSpace(field.MatchHex) && Hex.TryParse(field.MatchHex, out var mb) && mb.Length > 0)
                    {
                        Array.Copy(mb, 0, buf, 0, Math.Min(mb.Length, sz));
                    }
                    else if (field.Kind == "addr")
                    {
                        buf[0] = 0x01;
                    }
                    segBytes[i] = buf;
                }
            }
            bodyTotal += segBytes[i].Length;
        }

        var fullTotal = hb.Length + bodyTotal + ckSize + fb.Length;

        // 3. 回填长度域数值
        for (var i = 0; i < fields.Count; i++)
        {
            var field = fields[i];
            if (field.Kind != "length") continue;
            var sz = Math.Max(1, field.Size);
            long scopeLen = FrameParser.NormalizeLengthScope(field.LengthScope) switch
            {
                "total" => fullTotal,
                "cmdAndPayload" => cmdBytesTotal + samplePayload.Length,
                _ => samplePayload.Length,
            };
            var rawVal = Math.Max(0L, scopeLen - field.LengthOffset);
            segBytes[i] = EncodeUnsignedInt(rawVal, sz, field.BigEndian);
        }

        // 4. 拼接帧头 + 字段链并计算校验和
        var frame = new byte[fullTotal];
        int cursor = 0;
        Buffer.BlockCopy(hb, 0, frame, cursor, hb.Length);
        cursor += hb.Length;

        for (var i = 0; i < fields.Count; i++)
        {
            if (fields[i].Kind == "data")
                payloadOffsetInBody = cursor;
            Buffer.BlockCopy(segBytes[i], 0, frame, cursor, segBytes[i].Length);
            cursor += segBytes[i].Length;
        }

        if (ckSize > 0)
        {
            var ckInput = FrameParser.GetChecksumInput(
                template, frame, hb.Length, ckSize, fb.Length, payloadOffsetInBody, samplePayload.Length);
            var ck = FrameParser.ComputeWireChecksum(template, ckInput);
            Buffer.BlockCopy(ck, 0, frame, cursor, ck.Length);
            cursor += ck.Length;
        }

        if (fb.Length > 0)
            Buffer.BlockCopy(fb, 0, frame, cursor, fb.Length);

        return Hex.Encode(frame);
    }

    private static FrameTestResult Fail(
        string error,
        byte[] rawBytes,
        List<FrameTestSegment> segments,
        List<DecodedSubField> subFields) => new(
            Ok: false,
            Summary: error,
            Error: error,
            TotalBytes: rawBytes.Length,
            RawBytes: rawBytes,
            ExpectedChecksumHex: string.Empty,
            ActualChecksumHex: string.Empty,
            ChecksumOk: null,
            Segments: segments,
            SubFields: subFields);

    private static long ReadUnsignedInt(ReadOnlySpan<byte> bytes, bool bigEndian)
    {
        long v = 0;
        if (bigEndian)
        {
            for (var i = 0; i < bytes.Length; i++)
                v = (v << 8) | bytes[i];
        }
        else
        {
            for (var i = 0; i < bytes.Length; i++)
                v |= (long)bytes[i] << (8 * i);
        }
        return v;
    }

    private static byte[] EncodeUnsignedInt(long value, int size, bool bigEndian)
    {
        var buf = new byte[size];
        if (bigEndian)
        {
            for (var i = size - 1; i >= 0; i--)
            {
                buf[i] = (byte)(value & 0xFF);
                value >>= 8;
            }
        }
        else
        {
            for (var i = 0; i < size; i++)
            {
                buf[i] = (byte)(value & 0xFF);
                value >>= 8;
            }
        }
        return buf;
    }

    private static string FormatNumericValue(double val, string dataType, double scale)
    {
        Span<char> buf = stackalloc char[64];
        if (TryFormatNumericValue(val, dataType, scale, buf, out var written))
            return new string(buf[..written]);

        var fmt = ResolveNumericFormat(val, dataType, scale, out var roundedVal);
        return roundedVal.ToString(fmt, CultureInfo.InvariantCulture);
    }

    private static bool TryFormatNumericValue(double val, string dataType, double scale, Span<char> destination, out int charsWritten)
    {
        if (double.IsNaN(val) || double.IsInfinity(val))
            return val.TryFormat(destination, out charsWritten, default, CultureInfo.InvariantCulture);

        var fmt = ResolveNumericFormat(val, dataType, scale, out var roundedVal);
        return roundedVal.TryFormat(destination, out charsWritten, fmt, CultureInfo.InvariantCulture);
    }

    private static string ResolveNumericFormat(double val, string dataType, double scale, out double valueToFormat)
    {
        valueToFormat = val;
        if (dataType == "f32")
            return "G6";

        var decimals = InferScaleDecimals(scale);
        if (decimals == 0 && Math.Abs(val - Math.Round(val)) < 1e-9)
        {
            valueToFormat = Math.Round(val);
            return FixedDecimalFormats[0]; // "0"
        }

        var idx = Math.Clamp(Math.Max(1, decimals), 1, FixedDecimalFormats.Length - 1);
        return FixedDecimalFormats[idx];
    }

    private static int InferScaleDecimals(double scale)
    {
        // 常见缩放系数 O(1) 快速短路
        if (scale == 1.0) return 0;
        if (scale is 0.1 or 0.5) return 1;
        if (scale is 0.01 or 0.25) return 2;
        if (scale is 0.001 or 0.125) return 3;
        if (scale == 0.0001) return 4;

        Span<char> scaleBuf = stackalloc char[32];
        if (!scale.TryFormat(scaleBuf, out var len, "G15", CultureInfo.InvariantCulture))
            return 0;

        var scaleSpan = scaleBuf[..len];
        var expIdx = scaleSpan.IndexOfAny('E', 'e');
        if (expIdx >= 0)
        {
            var mantissa = scaleSpan[..expIdx];
            var dotM = mantissa.IndexOf('.');
            var mantissaDec = dotM >= 0 ? mantissa.Length - dotM - 1 : 0;
            if (int.TryParse(scaleSpan[(expIdx + 1)..], NumberStyles.Integer, CultureInfo.InvariantCulture, out var exp) && exp < 0)
                return Math.Min(6, mantissaDec - exp);
            return 0;
        }

        var dot = scaleSpan.IndexOf('.');
        return dot >= 0 ? Math.Min(6, scaleSpan.Length - dot - 1) : 0;
    }

    private static string FormatAsciiDisplay(ReadOnlySpan<byte> data)
    {
        var sb = new StringBuilder(data.Length);
        foreach (var b in data)
        {
            if (b is >= 0x20 and < 0x7F) sb.Append((char)b);
            else if (b == 0x0D) sb.Append(@"\r");
            else if (b == 0x0A) sb.Append(@"\n");
            else if (b == 0x09) sb.Append(@"\t");
            else sb.Append('.');
        }
        return sb.ToString();
    }

    private static string FieldShortName(FrameField f) => f.Kind switch
    {
        "addr" => "地址 Addr",
        "cmd" => "命令 Cmd",
        "fixed" => "固定域 Fixed",
        "length" => "长度 Len",
        "data" => "载荷 Data",
        _ => f.Kind,
    };

    private static string ChecksumShortName(string checksum) => checksum switch
    {
        "xor" => "XOR8",
        "sum8" => "Sum8",
        "crc8" => "CRC8",
        "crc16Modbus" => "CRC16-Modbus",
        "crc16Ccitt" => "CRC16-CCITT",
        "crc32" => "CRC32",
        _ => checksum,
    };
}
