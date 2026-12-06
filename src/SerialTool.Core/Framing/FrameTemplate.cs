using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using SerialTool.Core.Checksum;

namespace SerialTool.Core.Framing;

/// <summary>
/// 载荷内嵌子字段定义（用于实时报文测试台与物理量解码）。
/// </summary>
public sealed class PayloadSubField
{
    [JsonPropertyName("name")] public string Name { get; set; } = "field";

    /// <summary>数据类型：u8 / i8 / u16 / i16 / u32 / i32 / f32 / ascii。</summary>
    [JsonPropertyName("dataType")] public string DataType { get; set; } = "u16";

    /// <summary>在载荷（data 段）内的起始字节偏移（0 起）。</summary>
    [JsonPropertyName("offset")] public int Offset { get; set; }

    /// <summary>ascii 类型时的字节长度（0 = 读取至载荷末尾）。</summary>
    [JsonPropertyName("length")] public int Length { get; set; }

    /// <summary>多字节数值字节序（true = 大端）。</summary>
    [JsonPropertyName("bigEndian")] public bool BigEndian { get; set; } = true;

    /// <summary>物理量缩放系数（实际值 = 原始值 × Scale）。</summary>
    [JsonPropertyName("scale")] public double Scale { get; set; } = 1.0;

    /// <summary>物理量单位（如 °C、V、%）。</summary>
    [JsonPropertyName("unit")] public string Unit { get; set; } = "";

    /// <summary>该类型占用的固定字节宽度（ascii 为 Length，0 表示变长至末尾）。</summary>
    [JsonIgnore]
    public int ByteWidth => DataType switch
    {
        "u8" or "i8" => 1,
        "u16" or "i16" => 2,
        "u32" or "i32" or "f32" => 4,
        "ascii" => Math.Max(0, Length),
        _ => 0,
    };
}

/// <summary>
/// 帧结构中的一个字段。
/// 帧结构 = 帧头 + 字段链（按序） + 校验域 + 帧尾，字段链覆盖真实协议的任意布局：
/// 例如 Modbus 写帧 01 10 [addr2][qty2][len1] data CRC —— 长度域在帧中间。
/// </summary>
public sealed class FrameField
{
    /// <summary>字段类型：addr=地址域 / cmd=命令域 / fixed=固定域（寄存器地址等）/ length=长度域 / data=数据域。</summary>
    [JsonPropertyName("kind")] public string Kind { get; set; } = "data";

    /// <summary>字段可读标签（可选，用于解剖图与测试台展示）。</summary>
    [JsonPropertyName("label")] public string Label { get; set; } = "";

    /// <summary>addr / cmd / fixed / length 的字节数（1~4）。</summary>
    [JsonPropertyName("size")] public int Size { get; set; }

    /// <summary>addr / fixed / cmd 可选固定匹配 HEX（空串表示匹配任意字节）。</summary>
    [JsonPropertyName("matchHex")] public string MatchHex { get; set; } = "";

    /// <summary>length 字段的字节序（true=大端）。</summary>
    [JsonPropertyName("bigEndian")] public bool BigEndian { get; set; }

    /// <summary>长度域统计口径：payload（仅载荷）/ cmdAndPayload（命令+载荷）/ total（整帧总长）。</summary>
    [JsonPropertyName("lengthScope")] public string LengthScope { get; set; } = "payload";

    /// <summary>长度域偏移补偿（实际统计口径字节数 = 长度域读出值 + LengthOffset）。</summary>
    [JsonPropertyName("lengthOffset")] public int LengthOffset { get; set; }

    /// <summary>data 无长度域时的固定长度（配合 kind=data 且不扫描帧尾使用）。</summary>
    [JsonPropertyName("dataFixedSize")] public int DataFixedSize { get; set; }

    /// <summary>true = data 长度由帧尾扫描界定（无长度域协议，如 EM：... data CRC ED）。</summary>
    [JsonPropertyName("scanToFooter")] public bool ScanToFooter { get; set; }

    /// <summary>data 载荷内嵌子字段列表（供测试台与物理量解码使用）。</summary>
    [JsonPropertyName("subFields")] public List<PayloadSubField> SubFields { get; set; } = new();
}

/// <summary>协议帧模板（JSON 可编辑）。</summary>
public sealed class FrameTemplate
{
    [JsonPropertyName("name")] public string Name { get; set; } = "新协议";

    /// <summary>编码格式：binary / ascii。</summary>
    [JsonPropertyName("format")] public string Format { get; set; } = "binary";

    /// <summary>定界模式：length / fixed / footer / timeout。</summary>
    [JsonPropertyName("framingMode")] public string FramingMode { get; set; } = "length";

    /// <summary>默认字节序（true = 大端 BE，false = 小端 LE）。</summary>
    [JsonPropertyName("defaultBigEndian")] public bool DefaultBigEndian { get; set; } = true;

    /// <summary>超时定界模式下的空闲分帧毫秒数。</summary>
    [JsonPropertyName("timeoutMs")] public int TimeoutMs { get; set; } = 20;

    /// <summary>帧头，HEX 文本，如 "AA 55"（至少 1 字节）。</summary>
    [JsonPropertyName("header")] public string Header { get; set; } = "AA 55";

    /// <summary>帧尾，HEX 文本，空串表示无（无长度域协议必须配置帧尾）。</summary>
    [JsonPropertyName("footer")] public string Footer { get; set; } = "";

    /// <summary>字段链（帧头之后、校验域之前的结构）。</summary>
    [JsonPropertyName("fields")] public List<FrameField> Fields { get; set; } = new();

    /// <summary>校验算法：none / xor / sum8 / crc8 / crc16Modbus / crc16Ccitt / crc32。</summary>
    [JsonPropertyName("checksum")] public string Checksum { get; set; } = "crc16Modbus";

    /// <summary>校验值线上字节序：true = 高字节在前（CRCh CRCl），false = 低字节在前（Modbus 标准）。</summary>
    [JsonPropertyName("checksumBigEndian")] public bool ChecksumBigEndian { get; set; } = true;

    /// <summary>校验范围：all（帧头至校验前）/ afterHeader（帧头后至校验前）/ payload（仅载荷）。</summary>
    [JsonPropertyName("checksumScope")] public string ChecksumScope { get; set; } = "all";

    /// <summary>帧长上限（防假帧头导致超长等待），默认 512。</summary>
    [JsonPropertyName("maxFrameLength")] public int MaxFrameLength { get; set; } = 512;

    /// <summary>示例测试报文（HEX 或 ASCII）。</summary>
    [JsonPropertyName("sampleHex")] public string SampleHex { get; set; } = "";

    /// <summary>是否参与多模板并行解析。</summary>
    [JsonPropertyName("enabled")] public bool Enabled { get; set; } = true;

    [JsonIgnore]
    public ChecksumAlgorithm ChecksumAlg => Checksum switch
    {
        "xor" => ChecksumAlgorithm.Xor,
        "sum8" => ChecksumAlgorithm.Sum8,
        "crc8" => ChecksumAlgorithm.Crc8,
        "crc16Modbus" => ChecksumAlgorithm.Crc16Modbus,
        "crc16Ccitt" => ChecksumAlgorithm.Crc16CcittFalse,
        "crc32" => ChecksumAlgorithm.Crc32,
        _ => ChecksumAlgorithm.None,
    };

    /// <summary>校验模板合法性，非法抛 FormatException（带原因）。</summary>
    public void Validate()
    {
        if (Hex.TryParse(Header, out var h) is false || h.Length == 0)
            throw new FormatException("帧头必须至少 1 字节合法 HEX");
        if (Hex.TryParse(Footer, out _) is false)
            throw new FormatException("帧尾 HEX 非法");
        if (!string.IsNullOrEmpty(Format) && Format is not ("binary" or "ascii" or "bin"))
            throw new FormatException($"未知编码格式: {Format}");
        if (!string.IsNullOrEmpty(FramingMode) && FramingMode is not ("length" or "fixed" or "footer" or "timeout"))
            throw new FormatException($"未知定界模式: {FramingMode}");
        if (!string.IsNullOrEmpty(ChecksumScope) && ChecksumScope is not ("all" or "afterHeader" or "payload" or "withHeader" or "payloadOnly"))
            throw new FormatException($"未知校验范围: {ChecksumScope}");
        if (TimeoutMs < 0)
            throw new FormatException("超时时间不能为负");
        if (Fields.Count == 0)
            throw new FormatException("字段链不能为空");
        if (Fields.Count(f => f.Kind == "length") > 1)
            throw new FormatException("长度域至多一个");
        if (Fields.Count(f => f.Kind == "data") > 1)
            throw new FormatException("数据域至多一个");
        foreach (var f in Fields)
        {
            if (f.Kind is not ("addr" or "cmd" or "fixed" or "length" or "data"))
                throw new FormatException($"未知字段类型: {f.Kind}");
            if (f.Kind != "data" && (f.Size < 1 || f.Size > 4))
                throw new FormatException($"{f.Kind} 字段字节数需 1~4");
            if (!string.IsNullOrWhiteSpace(f.MatchHex))
            {
                if (!Hex.TryParse(f.MatchHex, out var mb))
                    throw new FormatException($"{f.Kind} 固定匹配 HEX 非法");
                if (f.Kind != "data" && mb.Length > f.Size)
                    throw new FormatException($"{f.Kind} 固定匹配字节数超过字段宽度");
            }
            if (f.Kind == "length" && !string.IsNullOrEmpty(f.LengthScope) &&
                f.LengthScope is not ("payload" or "cmdAndPayload" or "total" or "cmdPayload" or "full"))
            {
                throw new FormatException($"未知长度口径: {f.LengthScope}");
            }
            if (f.SubFields is not null)
            {
                foreach (var sf in f.SubFields)
                {
                    if (sf.Offset < 0)
                        throw new FormatException($"子字段 {sf.Name} 偏移不能为负");
                    if (sf.DataType is not ("u8" or "i8" or "u16" or "i16" or "u32" or "i32" or "f32" or "ascii"))
                        throw new FormatException($"子字段 {sf.Name} 类型非法: {sf.DataType}");
                }
            }
        }
        var data = Fields.FirstOrDefault(f => f.Kind == "data");
        var hasLength = Fields.Any(f => f.Kind == "length");
        if (FramingMode == "footer" && string.IsNullOrWhiteSpace(Footer))
            throw new FormatException("帧尾定界模式需要配置帧尾");
        if (data is not null)
        {
            if (data.ScanToFooter && string.IsNullOrWhiteSpace(Footer))
                throw new FormatException("帧尾扫描模式需要配置帧尾");
            if (!hasLength && !data.ScanToFooter && FramingMode is not ("footer" or "timeout") && data.DataFixedSize < 0)
                throw new FormatException("无长度域时数据域需定长或扫描帧尾");
        }
        if (MaxFrameLength is < 16 or > 4096)
            throw new FormatException("帧长上限需在 16~4096 之间");
    }

    /// <summary>v2 兼容默认模板集（保持历史索引与帧结构兼容，并补充 FramingMode / SampleHex / SubFields）。</summary>
    public static List<FrameTemplate> Samples()
    {
        var list = new List<FrameTemplate>
        {
            new()
            {
                Name = "Modbus 读请求(03) 定长",
                Format = "binary",
                FramingMode = "fixed",
                DefaultBigEndian = true,
                Header = "01",
                Fields =
                {
                    new FrameField { Kind = "cmd", Label = "功能码", Size = 1 },
                    new FrameField { Kind = "fixed", Label = "起址与数量", Size = 4 },      // 起始地址 + 寄存器数量
                    new FrameField { Kind = "data", Label = "数据", DataFixedSize = 0 },
                },
                Checksum = "crc16Modbus",
                ChecksumBigEndian = true,
                ChecksumScope = "all",
            },
            new()
            {
                Name = "Modbus 写请求(10) 长度域在帧中间",
                Format = "binary",
                FramingMode = "length",
                DefaultBigEndian = true,
                Header = "01",
                Fields =
                {
                    new FrameField { Kind = "cmd", Label = "功能码", Size = 1 },
                    new FrameField { Kind = "fixed", Label = "起址与数量", Size = 4 },      // 起始地址 + 寄存器数量
                    new FrameField { Kind = "length", Label = "字节数", Size = 1 },         // byteCount = 数据字节数
                    new FrameField { Kind = "data", Label = "写入数据" },
                },
                Checksum = "crc16Modbus",
                ChecksumBigEndian = true,
                ChecksumScope = "all",
            },
            new()
            {
                Name = "Modbus 读响应(03) 长度域",
                Format = "binary",
                FramingMode = "length",
                DefaultBigEndian = true,
                Header = "01",
                Fields =
                {
                    new FrameField { Kind = "cmd", Label = "功能码", Size = 1 },
                    new FrameField { Kind = "length", Label = "字节数", Size = 1 },
                    new FrameField
                    {
                        Kind = "data",
                        Label = "寄存器数据",
                        SubFields =
                        {
                            new PayloadSubField { Name = "reg0", DataType = "u16", Offset = 0, BigEndian = true, Scale = 0.1, Unit = "°C" },
                        },
                    },
                },
                Checksum = "crc16Modbus",
                ChecksumBigEndian = true,
                ChecksumScope = "all",
            },
            new()
            {
                Name = "EM 协议 帧尾扫描",
                Format = "binary",
                FramingMode = "footer",
                DefaultBigEndian = true,
                Header = "EA",
                Fields =
                {
                    new FrameField { Kind = "fixed", Label = "源/目的地址", Size = 2 },      // src<<8 | dst
                    new FrameField { Kind = "cmd", Label = "命令", Size = 1 },
                    new FrameField { Kind = "data", Label = "载荷", ScanToFooter = true },
                },
                Checksum = "crc16Modbus",
                ChecksumBigEndian = true,
                ChecksumScope = "all",
                Footer = "ED",
            },
        };

        list[0].SampleHex = FrameTester.BuildSampleHex(list[0], Array.Empty<byte>(), new byte[] { 0x03 });
        list[1].SampleHex = FrameTester.BuildSampleHex(list[1], new byte[] { 0xAA, 0xBB, 0xCC, 0xDD }, new byte[] { 0x10 });
        list[2].SampleHex = FrameTester.BuildSampleHex(list[2], new byte[] { 0x00, 0xFA }, new byte[] { 0x03 });
        list[3].SampleHex = FrameTester.BuildSampleHex(list[3], new byte[] { 0x11, 0x22, 0x33 }, new byte[] { 0x05 });
        return list;
    }

    /// <summary>v32 协议工作室 5 套精选预置模板（含完整示例帧与载荷子字段定义）。</summary>
    public static List<FrameTemplate> DefaultPresets()
    {
        var modbusReadResp = new FrameTemplate
        {
            Name = "Modbus-RTU 读响应 (03)",
            Enabled = true,
            Format = "binary",
            FramingMode = "length",
            DefaultBigEndian = true,
            TimeoutMs = 20,
            Header = "01",
            Footer = "",
            MaxFrameLength = 256,
            Checksum = "crc16Modbus",
            ChecksumBigEndian = false,
            ChecksumScope = "all",
            Fields =
            {
                new FrameField { Kind = "cmd", Label = "功能码", Size = 1 },
                new FrameField { Kind = "length", Label = "字节数", Size = 1, BigEndian = true, LengthScope = "payload", LengthOffset = 0 },
                new FrameField
                {
                    Kind = "data",
                    Label = "寄存器数据",
                    SubFields =
                    {
                        new PayloadSubField { Name = "reg0", DataType = "u16", Offset = 0, BigEndian = true, Scale = 0.1, Unit = "°C" },
                        new PayloadSubField { Name = "reg1", DataType = "u16", Offset = 2, BigEndian = true, Scale = 0.01, Unit = "V" },
                    },
                },
            },
        };
        modbusReadResp.SampleHex = FrameTester.BuildSampleHex(
            modbusReadResp, new byte[] { 0x00, 0xFA, 0x01, 0x2C }, new byte[] { 0x03 });

        var modbusReadReq = new FrameTemplate
        {
            Name = "Modbus-RTU 读请求 (03)",
            Enabled = true,
            Format = "binary",
            FramingMode = "fixed",
            DefaultBigEndian = true,
            TimeoutMs = 20,
            Header = "01",
            Footer = "",
            MaxFrameLength = 64,
            Checksum = "crc16Modbus",
            ChecksumBigEndian = false,
            ChecksumScope = "all",
            Fields =
            {
                new FrameField { Kind = "cmd", Label = "功能码", Size = 1 },
                new FrameField
                {
                    Kind = "data",
                    Label = "寄存器区间",
                    DataFixedSize = 4,
                    SubFields =
                    {
                        new PayloadSubField { Name = "startAddr", DataType = "u16", Offset = 0, BigEndian = true, Scale = 1.0, Unit = "" },
                        new PayloadSubField { Name = "regCount", DataType = "u16", Offset = 2, BigEndian = true, Scale = 1.0, Unit = "reg" },
                    },
                },
            },
        };
        modbusReadReq.SampleHex = FrameTester.BuildSampleHex(
            modbusReadReq, new byte[] { 0x00, 0x00, 0x00, 0x02 }, new byte[] { 0x03 });

        var aa55Telemetry = new FrameTemplate
        {
            Name = "AA55 传感器遥测帧",
            Enabled = true,
            Format = "binary",
            FramingMode = "length",
            DefaultBigEndian = true,
            TimeoutMs = 20,
            Header = "AA 55",
            Footer = "",
            MaxFrameLength = 128,
            Checksum = "crc16Ccitt",
            ChecksumBigEndian = true,
            ChecksumScope = "all",
            Fields =
            {
                new FrameField { Kind = "length", Label = "帧长", Size = 1, BigEndian = true, LengthScope = "cmdAndPayload", LengthOffset = 0 },
                new FrameField { Kind = "cmd", Label = "命令", Size = 1 },
                new FrameField
                {
                    Kind = "data",
                    Label = "遥测载荷",
                    SubFields =
                    {
                        new PayloadSubField { Name = "temp", DataType = "i16", Offset = 0, BigEndian = true, Scale = 0.01, Unit = "°C" },
                        new PayloadSubField { Name = "humi", DataType = "u8", Offset = 2, BigEndian = true, Scale = 0.5, Unit = "%" },
                        new PayloadSubField { Name = "vbat", DataType = "u16", Offset = 3, BigEndian = true, Scale = 0.001, Unit = "V" },
                    },
                },
            },
        };
        aa55Telemetry.SampleHex = FrameTester.BuildSampleHex(
            aa55Telemetry, new byte[] { 0x09, 0xE3, 0x74, 0x0E, 0x7E }, new byte[] { 0x81 });

        var emFooter = new FrameTemplate
        {
            Name = "EM 帧尾定界协议",
            Enabled = false,
            Format = "binary",
            FramingMode = "footer",
            DefaultBigEndian = false,
            TimeoutMs = 20,
            Header = "EA",
            Footer = "ED",
            MaxFrameLength = 256,
            Checksum = "crc16Modbus",
            ChecksumBigEndian = false,
            ChecksumScope = "afterHeader",
            Fields =
            {
                new FrameField { Kind = "addr", Label = "设备地址", Size = 1, MatchHex = "01" },
                new FrameField { Kind = "cmd", Label = "命令", Size = 1 },
                new FrameField
                {
                    Kind = "data",
                    Label = "载荷",
                    ScanToFooter = true,
                    SubFields =
                    {
                        new PayloadSubField { Name = "status", DataType = "u8", Offset = 0, BigEndian = false, Scale = 1.0, Unit = "" },
                        new PayloadSubField { Name = "adc", DataType = "u16", Offset = 1, BigEndian = false, Scale = 0.001, Unit = "V" },
                    },
                },
            },
        };
        emFooter.SampleHex = FrameTester.BuildSampleHex(
            emFooter, new byte[] { 0x01, 0x7E, 0x0E }, new byte[] { 0x12 });

        var nmeaAscii = new FrameTemplate
        {
            Name = "NMEA / ASCII 行协议",
            Enabled = false,
            Format = "ascii",
            FramingMode = "footer",
            DefaultBigEndian = true,
            TimeoutMs = 30,
            Header = "24",
            Footer = "0D 0A",
            MaxFrameLength = 512,
            Checksum = "xor",
            ChecksumBigEndian = true,
            ChecksumScope = "afterHeader",
            Fields =
            {
                new FrameField
                {
                    Kind = "data",
                    Label = "ASCII 正文",
                    ScanToFooter = true,
                    SubFields =
                    {
                        new PayloadSubField { Name = "sentence", DataType = "ascii", Offset = 0, Length = 0, BigEndian = true, Scale = 1.0, Unit = "" },
                    },
                },
            },
        };
        nmeaAscii.SampleHex = FrameTester.BuildSampleHex(
            nmeaAscii, Encoding.UTF8.GetBytes("TEMP,25.31,58.2"));

        return new List<FrameTemplate>
        {
            modbusReadResp,
            modbusReadReq,
            aa55Telemetry,
            emFooter,
            nmeaAscii,
        };
    }

    /// <summary>v1 模板（长度域紧跟帧头模型）迁移为 v2 字段链。</summary>
    public static FrameTemplate? MigrateV1(JsonElement el)
    {
        if (el.TryGetProperty("fields", out _)) return null; // 已是 v2
        if (!el.TryGetProperty("lengthBytes", out _)) return null;

        int lengthBytes = el.TryGetProperty("lengthBytes", out var lb) && lb.ValueKind == JsonValueKind.Number ? lb.GetInt32() : 1;
        int cmdBytes = el.TryGetProperty("cmdBytes", out var cb) && cb.ValueKind == JsonValueKind.Number ? cb.GetInt32() : 1;
        int fixedPayload = el.TryGetProperty("fixedPayloadLength", out var fp) && fp.ValueKind == JsonValueKind.Number ? fp.GetInt32() : 0;
        bool lenBig = el.TryGetProperty("lengthBigEndian", out var be) && be.ValueKind == JsonValueKind.True;
        bool ckBig = el.TryGetProperty("checksumBigEndian", out var cb2) && cb2.ValueKind == JsonValueKind.True;

        var t = new FrameTemplate
        {
            Name = el.TryGetProperty("name", out var n) ? n.GetString() ?? "迁移" : "迁移",
            Header = el.TryGetProperty("header", out var h) ? h.GetString() ?? "AA 55" : "AA 55",
            Footer = el.TryGetProperty("footer", out var f) ? f.GetString() ?? "" : "",
            Checksum = el.TryGetProperty("checksum", out var c) ? c.GetString() ?? "crc16Modbus" : "crc16Modbus",
            ChecksumBigEndian = ckBig,
            MaxFrameLength = el.TryGetProperty("maxFrameLength", out var m) && m.ValueKind == JsonValueKind.Number ? m.GetInt32() : 512,
            FramingMode = lengthBytes > 0 ? "length" : "fixed",
        };
        if (cmdBytes > 0)
            t.Fields.Add(new FrameField { Kind = "cmd", Size = cmdBytes });
        if (lengthBytes > 0)
            t.Fields.Add(new FrameField { Kind = "length", Size = lengthBytes, BigEndian = lenBig });
        t.Fields.Add(lengthBytes > 0
            ? new FrameField { Kind = "data" }
            : new FrameField { Kind = "data", DataFixedSize = fixedPayload });
        return t;
    }
}
