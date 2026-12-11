using System.Buffers.Binary;
using System.Globalization;
using System.Text;
using SerialTool.Core.Checksum;

namespace SerialTool.Core.Toolkit;

/// <summary>Modbus 传输层协议类型。</summary>
public enum ModbusTransport
{
    /// <summary>Modbus RTU（串口二进制帧，末尾附 CRC-16/Modbus 小端校验）。</summary>
    Rtu = 0,

    /// <summary>Modbus TCP（前缀 7 字节 MBAP 头部，无 CRC）。</summary>
    Tcp = 1,
}

/// <summary>常用 Modbus 功能码。</summary>
public enum ModbusFunctionCode : byte
{
    /// <summary>0x01 读线圈。</summary>
    ReadCoils = 0x01,

    /// <summary>0x02 读离散输入。</summary>
    ReadDiscreteInputs = 0x02,

    /// <summary>0x03 读保持寄存器。</summary>
    ReadHoldingRegisters = 0x03,

    /// <summary>0x04 读输入寄存器。</summary>
    ReadInputRegisters = 0x04,

    /// <summary>0x05 写单个线圈。</summary>
    WriteSingleCoil = 0x05,

    /// <summary>0x06 写单个寄存器。</summary>
    WriteSingleRegister = 0x06,

    /// <summary>0x0F 写多个线圈。</summary>
    WriteMultipleCoils = 0x0F,

    /// <summary>0x10 写多个寄存器。</summary>
    WriteMultipleRegisters = 0x10,
}

/// <summary>Modbus 帧字段拆解明细项（供构造预览与反解表格共用）。</summary>
public sealed record ModbusFieldItem(
    string Name,
    string RawHex,
    string ValueDescription);

/// <summary>Modbus 帧构造请求参数。</summary>
public sealed record ModbusBuildRequest(
    ModbusTransport Transport,
    byte SlaveId,
    ModbusFunctionCode FunctionCode,
    ushort StartAddress,
    ushort Quantity = 1,
    ushort SingleValue = 0,
    bool SingleCoilOn = false,
    IReadOnlyList<bool>? CoilValues = null,
    IReadOnlyList<ushort>? RegisterValues = null,
    ushort TransactionId = 1);

/// <summary>Modbus 帧构造结果。</summary>
public sealed record ModbusBuildResult(
    bool IsSuccess,
    byte[] Frame,
    string FrameHex,
    string? CrcHex,
    string? MbapHeaderHex,
    IReadOnlyList<ModbusFieldItem> Fields,
    string? ErrorMessage);

/// <summary>Modbus 帧反解与校验结果。</summary>
public sealed record ModbusDecodeResult(
    bool IsValid,
    bool? CrcValid,
    string? ExpectedCrcHex,
    string? ActualCrcHex,
    byte SlaveId,
    byte FunctionCode,
    string FunctionNameZh,
    bool IsException,
    byte? ExceptionCode,
    string? ExceptionNameZh,
    string DirectionHint,
    IReadOnlyList<ModbusFieldItem> Fields,
    string? ErrorMessage);

/// <summary>
/// Modbus RTU / TCP 帧构造器、CRC-16/MBAP 校验与字段级反解工具。
/// </summary>
public static class ModbusHelper
{
    /// <summary>获取功能码中文名称。</summary>
    public static string GetFunctionNameZh(byte fc) => fc switch
    {
        0x01 => "读线圈 (Read Coils)",
        0x02 => "读离散输入 (Read Discrete Inputs)",
        0x03 => "读保持寄存器 (Read Holding Registers)",
        0x04 => "读输入寄存器 (Read Input Registers)",
        0x05 => "写单个线圈 (Write Single Coil)",
        0x06 => "写单个寄存器 (Write Single Register)",
        0x07 => "读异常状态 (Read Exception Status)",
        0x08 => "诊断 (Diagnostics)",
        0x0B => "获取通信事件计数器",
        0x0C => "获取通信事件记录",
        0x0F => "写多个线圈 (Write Multiple Coils)",
        0x10 => "写多个寄存器 (Write Multiple Registers)",
        0x11 => "报告从站 ID (Report Server ID)",
        0x14 => "读文件记录",
        0x15 => "写文件记录",
        0x16 => "屏蔽写寄存器 (Mask Write Register)",
        0x17 => "读写多个寄存器 (Read/Write Multiple Registers)",
        0x2B => "封装接口传输 (MEI)",
        _ => $"扩展/未知功能码 (0x{fc:X2})",
    };

    /// <summary>获取标准 Modbus 异常码（0x01..0x0B）中文说明。</summary>
    public static string GetExceptionNameZh(byte exceptionCode) => exceptionCode switch
    {
        0x01 => "非法功能码 (Illegal Function)",
        0x02 => "非法数据地址 (Illegal Data Address)",
        0x03 => "非法数据值 (Illegal Data Value)",
        0x04 => "从站设备故障 (Server Device Failure)",
        0x05 => "已确认处理中 (Acknowledge)",
        0x06 => "从站设备忙 (Server Device Busy)",
        0x07 => "否定确认 (Negative Acknowledge)",
        0x08 => "存储奇偶校验错误 (Memory Parity Error)",
        0x09 => "保留异常码 (Reserved)",
        0x0A => "网关路径不可用 (Gateway Path Unavailable)",
        0x0B => "网关目标设备无响应 (Gateway Target Device Failed to Respond)",
        _ => $"未知异常码 (0x{exceptionCode:X2})",
    };

    /// <summary>宽容解析单个 16 位无符号数值（支持十进制或 0x 前缀十六进制）。</summary>
    public static bool TryParseUInt16Token(string? text, out ushort value, out string? error)
    {
        value = 0;
        error = null;
        if (string.IsNullOrWhiteSpace(text))
        {
            error = "数值不能为空";
            return false;
        }

        var token = text.Trim();
        if (token.StartsWith("0x", StringComparison.OrdinalIgnoreCase))
        {
            if (ushort.TryParse(token.AsSpan(2), NumberStyles.HexNumber, CultureInfo.InvariantCulture, out value))
                return true;

            error = $"十六进制数值 \"{token}\" 无效或超出 0x0000~0xFFFF 范围";
            return false;
        }

        if (ushort.TryParse(token, NumberStyles.Integer, CultureInfo.InvariantCulture, out value))
            return true;

        error = $"数值 \"{token}\" 无效或超出 0~65535 范围";
        return false;
    }

    /// <summary>宽容解析多个寄存器值（逗号/空格/分号/换行分隔，单项支持十进制或 0x 十六进制）。</summary>
    public static bool TryParseRegisterValues(string? text, out ushort[] values, out string? error)
    {
        values = Array.Empty<ushort>();
        error = null;

        if (string.IsNullOrWhiteSpace(text))
        {
            error = "请输入至少 1 个寄存器写入值（支持十进制或 0x 十六进制，以逗号或空格分隔）";
            return false;
        }

        var tokens = text.Split([' ', ',', ';', '\t', '\r', '\n', '，', '；'], StringSplitOptions.RemoveEmptyEntries);
        if (tokens.Length == 0)
        {
            error = "请输入至少 1 个寄存器写入值";
            return false;
        }

        var list = new ushort[tokens.Length];
        for (var i = 0; i < tokens.Length; i++)
        {
            if (!TryParseUInt16Token(tokens[i], out var v, out var itemErr))
            {
                error = $"第 {i + 1} 个寄存器值无效：{itemErr}";
                return false;
            }

            list[i] = v;
        }

        values = list;
        return true;
    }

    /// <summary>
    /// 宽容解析多个线圈状态（支持逗号/空格分隔的 <c>1/0/true/false/on/off</c>，
    /// 或无分隔符的连续二进制位串如 <c>10110010</c>）。
    /// </summary>
    public static bool TryParseCoilValues(string? text, out bool[] values, out string? error)
    {
        values = Array.Empty<bool>();
        error = null;

        if (string.IsNullOrWhiteSpace(text))
        {
            error = "请输入至少 1 个线圈状态（如 1 0 1 1 或 1011）";
            return false;
        }

        var trimmed = text.Trim();
        var tokens = trimmed.Split([' ', ',', ';', '\t', '\r', '\n', '，', '；'], StringSplitOptions.RemoveEmptyEntries);
        if (tokens.Length == 1 && tokens[0].Length > 1 && IsBinaryBitString(tokens[0]))
        {
            var bits = new bool[tokens[0].Length];
            for (var i = 0; i < tokens[0].Length; i++)
                bits[i] = tokens[0][i] == '1';
            values = bits;
            return true;
        }

        var list = new bool[tokens.Length];
        for (var i = 0; i < tokens.Length; i++)
        {
            var t = tokens[i];
            if (t.Equals("1", StringComparison.Ordinal)
                || t.Equals("true", StringComparison.OrdinalIgnoreCase)
                || t.Equals("on", StringComparison.OrdinalIgnoreCase))
            {
                list[i] = true;
            }
            else if (t.Equals("0", StringComparison.Ordinal)
                || t.Equals("false", StringComparison.OrdinalIgnoreCase)
                || t.Equals("off", StringComparison.OrdinalIgnoreCase))
            {
                list[i] = false;
            }
            else
            {
                error = $"第 {i + 1} 个线圈值 \"{t}\" 无效（请使用 1/0、ON/OFF 或 true/false）";
                return false;
            }
        }

        values = list;
        return true;
    }

    /// <summary>按请求参数构造完整 Modbus RTU / TCP 帧。</summary>
    public static ModbusBuildResult BuildFrame(ModbusBuildRequest request)
    {
        ArgumentNullException.ThrowIfNull(request);

        if (request.Transport == ModbusTransport.Rtu && request.SlaveId > 247)
            return BuildError($"从站地址 {request.SlaveId} 超出 Modbus RTU 合法范围（0~247，0 为广播地址）");

        var pduFields = new List<ModbusFieldItem>(8);
        byte[] pdu;

        switch (request.FunctionCode)
        {
            case ModbusFunctionCode.ReadCoils:
            case ModbusFunctionCode.ReadDiscreteInputs:
                if (request.Quantity < 1 || request.Quantity > 2000)
                    return BuildError($"读取数量 {request.Quantity} 超出范围（功能码 0x{(byte)request.FunctionCode:X2} 允许 1~2000）");

                pdu = new byte[5];
                pdu[0] = (byte)request.FunctionCode;
                BinaryPrimitives.WriteUInt16BigEndian(pdu.AsSpan(1, 2), request.StartAddress);
                BinaryPrimitives.WriteUInt16BigEndian(pdu.AsSpan(3, 2), request.Quantity);

                pduFields.Add(new("功能码 (FC)", $"{pdu[0]:X2}", $"0x{pdu[0]:X2} {GetFunctionNameZh(pdu[0])}"));
                pduFields.Add(new("起始地址", Hex.Encode(pdu.AsSpan(1, 2)), $"0x{request.StartAddress:X4} ({request.StartAddress})"));
                pduFields.Add(new("读取数量", Hex.Encode(pdu.AsSpan(3, 2)), $"{request.Quantity} (0x{request.Quantity:X4})"));
                break;

            case ModbusFunctionCode.ReadHoldingRegisters:
            case ModbusFunctionCode.ReadInputRegisters:
                if (request.Quantity < 1 || request.Quantity > 125)
                    return BuildError($"读取寄存器数量 {request.Quantity} 超出范围（功能码 0x{(byte)request.FunctionCode:X2} 允许 1~125）");

                pdu = new byte[5];
                pdu[0] = (byte)request.FunctionCode;
                BinaryPrimitives.WriteUInt16BigEndian(pdu.AsSpan(1, 2), request.StartAddress);
                BinaryPrimitives.WriteUInt16BigEndian(pdu.AsSpan(3, 2), request.Quantity);

                pduFields.Add(new("功能码 (FC)", $"{pdu[0]:X2}", $"0x{pdu[0]:X2} {GetFunctionNameZh(pdu[0])}"));
                pduFields.Add(new("起始地址", Hex.Encode(pdu.AsSpan(1, 2)), $"0x{request.StartAddress:X4} ({request.StartAddress})"));
                pduFields.Add(new("寄存器数量", Hex.Encode(pdu.AsSpan(3, 2)), $"{request.Quantity} 个寄存器 (0x{request.Quantity:X4})"));
                break;

            case ModbusFunctionCode.WriteSingleCoil:
            {
                var coilWord = request.SingleCoilOn ? (ushort)0xFF00 : (ushort)0x0000;
                pdu = new byte[5];
                pdu[0] = (byte)ModbusFunctionCode.WriteSingleCoil;
                BinaryPrimitives.WriteUInt16BigEndian(pdu.AsSpan(1, 2), request.StartAddress);
                BinaryPrimitives.WriteUInt16BigEndian(pdu.AsSpan(3, 2), coilWord);

                pduFields.Add(new("功能码 (FC)", "05", $"0x05 {GetFunctionNameZh(0x05)}"));
                pduFields.Add(new("线圈地址", Hex.Encode(pdu.AsSpan(1, 2)), $"0x{request.StartAddress:X4} ({request.StartAddress})"));
                pduFields.Add(new("写入状态", Hex.Encode(pdu.AsSpan(3, 2)), request.SingleCoilOn ? "0xFF00 (ON / 闭合)" : "0x0000 (OFF / 断开)"));
                break;
            }

            case ModbusFunctionCode.WriteSingleRegister:
                pdu = new byte[5];
                pdu[0] = (byte)ModbusFunctionCode.WriteSingleRegister;
                BinaryPrimitives.WriteUInt16BigEndian(pdu.AsSpan(1, 2), request.StartAddress);
                BinaryPrimitives.WriteUInt16BigEndian(pdu.AsSpan(3, 2), request.SingleValue);

                pduFields.Add(new("功能码 (FC)", "06", $"0x06 {GetFunctionNameZh(0x06)}"));
                pduFields.Add(new("寄存器地址", Hex.Encode(pdu.AsSpan(1, 2)), $"0x{request.StartAddress:X4} ({request.StartAddress})"));
                pduFields.Add(new("写入值", Hex.Encode(pdu.AsSpan(3, 2)), $"0x{request.SingleValue:X4} (无符号 {request.SingleValue} / 有符号 {(short)request.SingleValue})"));
                break;

            case ModbusFunctionCode.WriteMultipleCoils:
            {
                var coils = request.CoilValues;
                if (coils is null || coils.Count == 0)
                    return BuildError("写多个线圈（0x0F）须至少提供 1 个线圈状态");
                if (coils.Count > 1968)
                    return BuildError($"写入线圈数量 {coils.Count} 超出范围（功能码 0x0F 允许 1~1968）");

                var qty = (ushort)coils.Count;
                var byteCount = (byte)((coils.Count + 7) / 8);
                pdu = new byte[6 + byteCount];
                pdu[0] = (byte)ModbusFunctionCode.WriteMultipleCoils;
                BinaryPrimitives.WriteUInt16BigEndian(pdu.AsSpan(1, 2), request.StartAddress);
                BinaryPrimitives.WriteUInt16BigEndian(pdu.AsSpan(3, 2), qty);
                pdu[5] = byteCount;

                for (var i = 0; i < coils.Count; i++)
                {
                    if (coils[i])
                        pdu[6 + (i / 8)] |= (byte)(1 << (i % 8));
                }

                pduFields.Add(new("功能码 (FC)", "0F", $"0x0F {GetFunctionNameZh(0x0F)}"));
                pduFields.Add(new("起始地址", Hex.Encode(pdu.AsSpan(1, 2)), $"0x{request.StartAddress:X4} ({request.StartAddress})"));
                pduFields.Add(new("线圈数量", Hex.Encode(pdu.AsSpan(3, 2)), $"{qty} 个线圈"));
                pduFields.Add(new("字节数", $"{byteCount:X2}", $"{byteCount} 字节"));
                pduFields.Add(new("线圈数据", Hex.Encode(pdu.AsSpan(6)), FormatCoilBitsSummary(pdu.AsSpan(6), qty)));
                break;
            }

            case ModbusFunctionCode.WriteMultipleRegisters:
            {
                var regs = request.RegisterValues;
                if (regs is null || regs.Count == 0)
                    return BuildError("写多个寄存器（0x10）须至少提供 1 个寄存器值");
                if (regs.Count > 123)
                    return BuildError($"写入寄存器数量 {regs.Count} 超出范围（功能码 0x10 允许 1~123）");

                var qty = (ushort)regs.Count;
                var byteCount = (byte)(regs.Count * 2);
                pdu = new byte[6 + byteCount];
                pdu[0] = (byte)ModbusFunctionCode.WriteMultipleRegisters;
                BinaryPrimitives.WriteUInt16BigEndian(pdu.AsSpan(1, 2), request.StartAddress);
                BinaryPrimitives.WriteUInt16BigEndian(pdu.AsSpan(3, 2), qty);
                pdu[5] = byteCount;

                for (var i = 0; i < regs.Count; i++)
                    BinaryPrimitives.WriteUInt16BigEndian(pdu.AsSpan(6 + i * 2, 2), regs[i]);

                pduFields.Add(new("功能码 (FC)", "10", $"0x10 {GetFunctionNameZh(0x10)}"));
                pduFields.Add(new("起始地址", Hex.Encode(pdu.AsSpan(1, 2)), $"0x{request.StartAddress:X4} ({request.StartAddress})"));
                pduFields.Add(new("寄存器数量", Hex.Encode(pdu.AsSpan(3, 2)), $"{qty} 个寄存器"));
                pduFields.Add(new("字节数", $"{byteCount:X2}", $"{byteCount} 字节"));
                for (var i = 0; i < regs.Count; i++)
                {
                    var v = regs[i];
                    pduFields.Add(new($"寄存器[{i}] (地址 0x{(ushort)(request.StartAddress + i):X4})",
                        Hex.Encode(pdu.AsSpan(6 + i * 2, 2)),
                        $"0x{v:X4} (无符号 {v} / 有符号 {(short)v})"));
                }

                break;
            }

            default:
                return BuildError($"暂不支持构造功能码 0x{(byte)request.FunctionCode:X2}");
        }

        var fields = new List<ModbusFieldItem>(pduFields.Count + 5);
        if (request.Transport == ModbusTransport.Rtu)
        {
            var frame = new byte[1 + pdu.Length + 2];
            frame[0] = request.SlaveId;
            pdu.CopyTo(frame, 1);
            Checksums.Compute(ChecksumAlgorithm.Crc16Modbus, frame.AsSpan(0, 1 + pdu.Length), frame.AsSpan(1 + pdu.Length, 2));

            var crcHex = Hex.Encode(frame.AsSpan(^2));
            var crcVal = BinaryPrimitives.ReadUInt16LittleEndian(frame.AsSpan(^2));

            fields.Add(new("从站地址 (Slave ID)", $"{request.SlaveId:X2}",
                request.SlaveId == 0 ? "0 (广播地址)" : $"{request.SlaveId} (0x{request.SlaveId:X2})"));
            fields.AddRange(pduFields);
            fields.Add(new("CRC-16/Modbus (小端)", crcHex, $"线序 {crcHex}（校验值 0x{crcVal:X4}）"));

            return new ModbusBuildResult(
                IsSuccess: true,
                Frame: frame,
                FrameHex: Hex.Encode(frame),
                CrcHex: crcHex,
                MbapHeaderHex: null,
                Fields: fields,
                ErrorMessage: null);
        }
        else
        {
            var mbapLength = (ushort)(1 + pdu.Length);
            var frame = new byte[7 + pdu.Length];
            BinaryPrimitives.WriteUInt16BigEndian(frame.AsSpan(0, 2), request.TransactionId);
            BinaryPrimitives.WriteUInt16BigEndian(frame.AsSpan(2, 2), 0x0000);
            BinaryPrimitives.WriteUInt16BigEndian(frame.AsSpan(4, 2), mbapLength);
            frame[6] = request.SlaveId;
            pdu.CopyTo(frame, 7);

            var mbapHex = Hex.Encode(frame.AsSpan(0, 7));

            fields.Add(new("事务标识 (Transaction ID)", Hex.Encode(frame.AsSpan(0, 2)), $"0x{request.TransactionId:X4} ({request.TransactionId})"));
            fields.Add(new("协议标识 (Protocol ID)", "00 00", "0x0000 (Modbus TCP)"));
            fields.Add(new("后续长度 (Length)", Hex.Encode(frame.AsSpan(4, 2)), $"{mbapLength} 字节（含 Unit ID 与 PDU）"));
            fields.Add(new("单元标识 (Unit ID)", $"{request.SlaveId:X2}", $"{request.SlaveId} (0x{request.SlaveId:X2})"));
            fields.AddRange(pduFields);

            return new ModbusBuildResult(
                IsSuccess: true,
                Frame: frame,
                FrameHex: Hex.Encode(frame),
                CrcHex: null,
                MbapHeaderHex: mbapHex,
                Fields: fields,
                ErrorMessage: null);
        }
    }

    /// <summary>快捷构造读指令（0x01 / 0x02 / 0x03 / 0x04）。</summary>
    public static ModbusBuildResult BuildRead(
        ModbusTransport transport,
        byte slaveId,
        ModbusFunctionCode functionCode,
        ushort startAddress,
        ushort quantity,
        ushort transactionId = 1)
        => BuildFrame(new ModbusBuildRequest(transport, slaveId, functionCode, startAddress, Quantity: quantity, TransactionId: transactionId));

    /// <summary>快捷构造写单线圈指令（0x05）。</summary>
    public static ModbusBuildResult BuildWriteSingleCoil(
        ModbusTransport transport,
        byte slaveId,
        ushort address,
        bool on,
        ushort transactionId = 1)
        => BuildFrame(new ModbusBuildRequest(transport, slaveId, ModbusFunctionCode.WriteSingleCoil, address, SingleCoilOn: on, TransactionId: transactionId));

    /// <summary>快捷构造写单寄存器指令（0x06）。</summary>
    public static ModbusBuildResult BuildWriteSingleRegister(
        ModbusTransport transport,
        byte slaveId,
        ushort address,
        ushort value,
        ushort transactionId = 1)
        => BuildFrame(new ModbusBuildRequest(transport, slaveId, ModbusFunctionCode.WriteSingleRegister, address, SingleValue: value, TransactionId: transactionId));

    /// <summary>快捷构造写多线圈指令（0x0F）。</summary>
    public static ModbusBuildResult BuildWriteMultipleCoils(
        ModbusTransport transport,
        byte slaveId,
        ushort startAddress,
        IReadOnlyList<bool> coils,
        ushort transactionId = 1)
        => BuildFrame(new ModbusBuildRequest(transport, slaveId, ModbusFunctionCode.WriteMultipleCoils, startAddress, CoilValues: coils, TransactionId: transactionId));

    /// <summary>快捷构造写多寄存器指令（0x10）。</summary>
    public static ModbusBuildResult BuildWriteMultipleRegisters(
        ModbusTransport transport,
        byte slaveId,
        ushort startAddress,
        IReadOnlyList<ushort> registers,
        ushort transactionId = 1)
        => BuildFrame(new ModbusBuildRequest(transport, slaveId, ModbusFunctionCode.WriteMultipleRegisters, startAddress, RegisterValues: registers, TransactionId: transactionId));

    /// <summary>宽容解析 HEX 文本并执行 Modbus 帧反解与校验。</summary>
    public static ModbusDecodeResult DecodeFrameHex(string? hexText, ModbusTransport transport)
    {
        if (!ToolkitHexParser.TryParseBytes(hexText, out var bytes, out var err))
        {
            return new ModbusDecodeResult(
                IsValid: false,
                CrcValid: null,
                ExpectedCrcHex: null,
                ActualCrcHex: null,
                SlaveId: 0,
                FunctionCode: 0,
                FunctionNameZh: "—",
                IsException: false,
                ExceptionCode: null,
                ExceptionNameZh: null,
                DirectionHint: "无效输入",
                Fields: Array.Empty<ModbusFieldItem>(),
                ErrorMessage: err);
        }

        if (bytes.Length == 0)
        {
            return new ModbusDecodeResult(
                IsValid: false,
                CrcValid: null,
                ExpectedCrcHex: null,
                ActualCrcHex: null,
                SlaveId: 0,
                FunctionCode: 0,
                FunctionNameZh: "—",
                IsException: false,
                ExceptionCode: null,
                ExceptionNameZh: null,
                DirectionHint: "空帧",
                Fields: Array.Empty<ModbusFieldItem>(),
                ErrorMessage: "请输入待解析的 Modbus 帧 HEX 数据");
        }

        return DecodeFrame(bytes, transport);
    }

    /// <summary>反解并校验 Modbus RTU 或 TCP 原始字节帧（自动识别请求 / 响应 / 异常响应）。</summary>
    public static ModbusDecodeResult DecodeFrame(ReadOnlySpan<byte> frame, ModbusTransport transport)
    {
        var fields = new List<ModbusFieldItem>(10);
        var errors = new List<string>(2);

        bool? crcValid = null;
        string? expectedCrcHex = null;
        string? actualCrcHex = null;
        byte slaveId;
        ReadOnlySpan<byte> pdu;

        if (transport == ModbusTransport.Rtu)
        {
            if (frame.Length < 4)
            {
                return new ModbusDecodeResult(
                    IsValid: false,
                    CrcValid: false,
                    ExpectedCrcHex: null,
                    ActualCrcHex: null,
                    SlaveId: frame.Length > 0 ? frame[0] : (byte)0,
                    FunctionCode: frame.Length > 1 ? frame[1] : (byte)0,
                    FunctionNameZh: frame.Length > 1 ? GetFunctionNameZh((byte)(frame[1] & 0x7F)) : "—",
                    IsException: frame.Length > 1 && (frame[1] & 0x80) != 0,
                    ExceptionCode: null,
                    ExceptionNameZh: null,
                    DirectionHint: "帧不完整",
                    Fields: Array.Empty<ModbusFieldItem>(),
                    ErrorMessage: $"Modbus RTU 帧长度不足（至少需要 4 字节，当前 {frame.Length} 字节）");
            }

            Span<byte> expectCrc = stackalloc byte[2];
            Checksums.Compute(ChecksumAlgorithm.Crc16Modbus, frame[..^2], expectCrc);
            var actualCrc = frame[^2..];
            expectedCrcHex = Hex.Encode(expectCrc);
            actualCrcHex = Hex.Encode(actualCrc);
            crcValid = actualCrc.SequenceEqual(expectCrc);

            if (!crcValid.Value)
                errors.Add($"CRC-16 校验失败：实际 {actualCrcHex}，期望 {expectedCrcHex}");

            slaveId = frame[0];
            if (slaveId > 247)
                errors.Add($"从站地址 {slaveId} 超出 RTU 规范范围（0~247）");

            pdu = frame[1..^2];
            fields.Add(new("从站地址 (Slave ID)", $"{slaveId:X2}",
                slaveId == 0 ? "0 (广播地址)" : $"{slaveId} (0x{slaveId:X2})"));
        }
        else
        {
            if (frame.Length < 8)
            {
                return new ModbusDecodeResult(
                    IsValid: false,
                    CrcValid: null,
                    ExpectedCrcHex: null,
                    ActualCrcHex: null,
                    SlaveId: frame.Length > 6 ? frame[6] : (byte)0,
                    FunctionCode: frame.Length > 7 ? frame[7] : (byte)0,
                    FunctionNameZh: "—",
                    IsException: false,
                    ExceptionCode: null,
                    ExceptionNameZh: null,
                    DirectionHint: "帧不完整",
                    Fields: Array.Empty<ModbusFieldItem>(),
                    ErrorMessage: $"Modbus TCP 帧长度不足（至少需要 8 字节，当前 {frame.Length} 字节）");
            }

            var transId = BinaryPrimitives.ReadUInt16BigEndian(frame[0..2]);
            var protoId = BinaryPrimitives.ReadUInt16BigEndian(frame[2..4]);
            var mbapLen = BinaryPrimitives.ReadUInt16BigEndian(frame[4..6]);
            slaveId = frame[6];
            pdu = frame[7..];

            fields.Add(new("事务标识 (Transaction ID)", Hex.Encode(frame[0..2]), $"0x{transId:X4} ({transId})"));
            fields.Add(new("协议标识 (Protocol ID)", Hex.Encode(frame[2..4]),
                protoId == 0 ? "0x0000 (Modbus TCP)" : $"0x{protoId:X4}（非法，应为 0x0000）"));
            fields.Add(new("后续长度 (Length)", Hex.Encode(frame[4..6]),
                $"{mbapLen} 字节（实际后续 {frame.Length - 6} 字节）"));
            fields.Add(new("单元标识 (Unit ID)", $"{slaveId:X2}", $"{slaveId} (0x{slaveId:X2})"));

            if (protoId != 0)
                errors.Add($"MBAP 协议标识应为 0x0000，当前为 0x{protoId:X4}");
            if (mbapLen != frame.Length - 6)
                errors.Add($"MBAP 长度字段不匹配：头部声明 {mbapLen} 字节，实际后续为 {frame.Length - 6} 字节");
        }

        var rawFc = pdu[0];
        var isException = (rawFc & 0x80) != 0;
        var baseFc = (byte)(rawFc & 0x7F);
        var fcName = GetFunctionNameZh(baseFc);
        byte? exceptionCode = null;
        string? exceptionName = null;
        string directionHint;

        if (isException)
        {
            directionHint = "异常响应 (Exception)";
            fields.Add(new("异常功能码", $"{rawFc:X2}", $"0x{rawFc:X2}（原功能码 0x{baseFc:X2} {fcName} | 0x80）"));
            if (pdu.Length != 2)
            {
                errors.Add($"异常响应 PDU 长度应为 2 字节，当前为 {pdu.Length} 字节");
                if (pdu.Length > 1)
                {
                    exceptionCode = pdu[1];
                    exceptionName = GetExceptionNameZh(pdu[1]);
                    fields.Add(new("异常码", $"{pdu[1]:X2}", $"0x{pdu[1]:X2} {exceptionName}"));
                }
            }
            else
            {
                exceptionCode = pdu[1];
                exceptionName = GetExceptionNameZh(pdu[1]);
                fields.Add(new("异常码", $"{pdu[1]:X2}", $"0x{pdu[1]:X2} {exceptionName}"));
            }
        }
        else
        {
            fields.Add(new("功能码 (FC)", $"{rawFc:X2}", $"0x{rawFc:X2} {fcName}"));
            directionHint = DecodeNormalPdu(rawFc, pdu, fields, errors);
        }

        if (transport == ModbusTransport.Rtu && actualCrcHex is not null && expectedCrcHex is not null)
        {
            var actualVal = BinaryPrimitives.ReadUInt16LittleEndian(frame[^2..]);
            fields.Add(new("CRC-16/Modbus (小端)", actualCrcHex,
                crcValid == true
                    ? $"校验通过（线序 {actualCrcHex}，值 0x{actualVal:X4}）"
                    : $"校验失败（实际 {actualCrcHex}，期望 {expectedCrcHex}）"));
        }

        var errorMessage = errors.Count > 0 ? string.Join("；", errors) : null;
        return new ModbusDecodeResult(
            IsValid: errors.Count == 0,
            CrcValid: crcValid,
            ExpectedCrcHex: expectedCrcHex,
            ActualCrcHex: actualCrcHex,
            SlaveId: slaveId,
            FunctionCode: baseFc,
            FunctionNameZh: fcName,
            IsException: isException,
            ExceptionCode: exceptionCode,
            ExceptionNameZh: exceptionName,
            DirectionHint: directionHint,
            Fields: fields,
            ErrorMessage: errorMessage);
    }

    private static string DecodeNormalPdu(byte fc, ReadOnlySpan<byte> pdu, List<ModbusFieldItem> fields, List<string> errors)
    {
        switch (fc)
        {
            case 0x01:
            case 0x02:
                return DecodeReadBitsPdu(pdu, fields, errors);

            case 0x03:
            case 0x04:
                return DecodeReadRegistersPdu(pdu, fields, errors);

            case 0x05:
                return DecodeWriteSingleCoilPdu(pdu, fields, errors);

            case 0x06:
                return DecodeWriteSingleRegisterPdu(pdu, fields, errors);

            case 0x0F:
                return DecodeWriteMultipleCoilsPdu(pdu, fields, errors);

            case 0x10:
                return DecodeWriteMultipleRegistersPdu(pdu, fields, errors);

            default:
                if (pdu.Length > 1)
                    fields.Add(new("数据载荷", Hex.Encode(pdu[1..]), $"{pdu.Length - 1} 字节原始数据"));
                return "通用 / 扩展帧";
        }
    }

    private static string DecodeReadBitsPdu(ReadOnlySpan<byte> pdu, List<ModbusFieldItem> fields, List<string> errors)
    {
        // 响应: [FC][ByteCount][Data...] (ByteCount == pdu.Length - 2, >= 1)
        // 请求: [FC][StartHi][StartLo][QtyHi][QtyLo] (length == 5, Qty in 1..2000)
        var looksLikeRequest = pdu.Length == 5;
        var looksLikeResponse = pdu.Length >= 3 && pdu[1] >= 1 && pdu[1] == pdu.Length - 2;

        if (looksLikeRequest)
        {
            var start = BinaryPrimitives.ReadUInt16BigEndian(pdu[1..3]);
            var qty = BinaryPrimitives.ReadUInt16BigEndian(pdu[3..5]);
            if (qty >= 1 && qty <= 2000)
            {
                fields.Add(new("起始地址", Hex.Encode(pdu[1..3]), $"0x{start:X4} ({start})"));
                fields.Add(new("读取数量", Hex.Encode(pdu[3..5]), $"{qty} (0x{qty:X4})"));
                return looksLikeResponse ? "请求 (Request，注：长度亦符合 3 字节响应)" : "请求 (Request)";
            }

            if (!looksLikeResponse)
            {
                fields.Add(new("起始地址", Hex.Encode(pdu[1..3]), $"0x{start:X4} ({start})"));
                fields.Add(new("读取数量", Hex.Encode(pdu[3..5]), $"{qty}（超出 1~2000）"));
                errors.Add($"读位数量 {qty} 超出合法范围（1~2000）");
                return "请求 (Request)";
            }
        }

        if (looksLikeResponse)
        {
            var byteCount = pdu[1];
            var data = pdu[2..];
            fields.Add(new("字节数", $"{byteCount:X2}", $"{byteCount} 字节（最多 {byteCount * 8} 位）"));
            fields.Add(new("位状态数据", Hex.Encode(data), FormatCoilBitsSummary(data, byteCount * 8)));
            return "响应 (Response)";
        }

        if (pdu.Length > 1)
            fields.Add(new("原始载荷", Hex.Encode(pdu[1..]), $"{pdu.Length - 1} 字节"));
        errors.Add($"功能码 0x{pdu[0]:X2} PDU 长度（{pdu.Length} 字节）与请求/响应格式不匹配");
        return "格式异常";
    }

    private static string DecodeReadRegistersPdu(ReadOnlySpan<byte> pdu, List<ModbusFieldItem> fields, List<string> errors)
    {
        // 请求长度恒为 5（奇数），响应长度恒为 2 + 2*N（偶数），无二义性
        if (pdu.Length == 5)
        {
            var start = BinaryPrimitives.ReadUInt16BigEndian(pdu[1..3]);
            var qty = BinaryPrimitives.ReadUInt16BigEndian(pdu[3..5]);
            fields.Add(new("起始地址", Hex.Encode(pdu[1..3]), $"0x{start:X4} ({start})"));
            fields.Add(new("寄存器数量", Hex.Encode(pdu[3..5]), $"{qty} 个寄存器 (0x{qty:X4})"));
            if (qty < 1 || qty > 125)
                errors.Add($"读寄存器数量 {qty} 超出合法范围（1~125）");
            return "请求 (Request)";
        }

        if (pdu.Length >= 4 && pdu[1] >= 2 && (pdu[1] & 1) == 0 && pdu.Length == 2 + pdu[1])
        {
            var byteCount = pdu[1];
            var regCount = byteCount / 2;
            fields.Add(new("字节数", $"{byteCount:X2}", $"{byteCount} 字节（{regCount} 个寄存器）"));
            for (var i = 0; i < regCount; i++)
            {
                var slice = pdu.Slice(2 + i * 2, 2);
                var val = BinaryPrimitives.ReadUInt16BigEndian(slice);
                fields.Add(new($"寄存器[{i}]", Hex.Encode(slice), $"0x{val:X4} (无符号 {val} / 有符号 {(short)val})"));
            }

            return "响应 (Response)";
        }

        if (pdu.Length > 1)
            fields.Add(new("原始载荷", Hex.Encode(pdu[1..]), $"{pdu.Length - 1} 字节"));
        errors.Add($"功能码 0x{pdu[0]:X2} PDU 长度（{pdu.Length} 字节）或字节计数字段不合法");
        return "格式异常";
    }

    private static string DecodeWriteSingleCoilPdu(ReadOnlySpan<byte> pdu, List<ModbusFieldItem> fields, List<string> errors)
    {
        if (pdu.Length != 5)
        {
            if (pdu.Length > 1)
                fields.Add(new("原始载荷", Hex.Encode(pdu[1..]), $"{pdu.Length - 1} 字节"));
            errors.Add($"写单线圈（0x05）PDU 长度应为 5 字节，当前为 {pdu.Length} 字节");
            return "格式异常";
        }

        var addr = BinaryPrimitives.ReadUInt16BigEndian(pdu[1..3]);
        var val = BinaryPrimitives.ReadUInt16BigEndian(pdu[3..5]);
        fields.Add(new("线圈地址", Hex.Encode(pdu[1..3]), $"0x{addr:X4} ({addr})"));

        if (val == 0xFF00)
        {
            fields.Add(new("线圈值", "FF 00", "0xFF00 (ON / 闭合)"));
        }
        else if (val == 0x0000)
        {
            fields.Add(new("线圈值", "00 00", "0x0000 (OFF / 断开)"));
        }
        else
        {
            fields.Add(new("线圈值", Hex.Encode(pdu[3..5]), $"0x{val:X4}（非法，仅允许 0xFF00 或 0x0000）"));
            errors.Add($"写单线圈值 0x{val:X4} 非法（仅允许 0xFF00 或 0x0000）");
        }

        return "请求 / 响应 (回显帧)";
    }

    private static string DecodeWriteSingleRegisterPdu(ReadOnlySpan<byte> pdu, List<ModbusFieldItem> fields, List<string> errors)
    {
        if (pdu.Length != 5)
        {
            if (pdu.Length > 1)
                fields.Add(new("原始载荷", Hex.Encode(pdu[1..]), $"{pdu.Length - 1} 字节"));
            errors.Add($"写单寄存器（0x06）PDU 长度应为 5 字节，当前为 {pdu.Length} 字节");
            return "格式异常";
        }

        var addr = BinaryPrimitives.ReadUInt16BigEndian(pdu[1..3]);
        var val = BinaryPrimitives.ReadUInt16BigEndian(pdu[3..5]);
        fields.Add(new("寄存器地址", Hex.Encode(pdu[1..3]), $"0x{addr:X4} ({addr})"));
        fields.Add(new("寄存器值", Hex.Encode(pdu[3..5]), $"0x{val:X4} (无符号 {val} / 有符号 {(short)val})"));
        return "请求 / 响应 (回显帧)";
    }

    private static string DecodeWriteMultipleCoilsPdu(ReadOnlySpan<byte> pdu, List<ModbusFieldItem> fields, List<string> errors)
    {
        if (pdu.Length == 5)
        {
            var start = BinaryPrimitives.ReadUInt16BigEndian(pdu[1..3]);
            var qty = BinaryPrimitives.ReadUInt16BigEndian(pdu[3..5]);
            fields.Add(new("起始地址", Hex.Encode(pdu[1..3]), $"0x{start:X4} ({start})"));
            fields.Add(new("写入数量", Hex.Encode(pdu[3..5]), $"{qty} 个线圈"));
            if (qty < 1 || qty > 1968)
                errors.Add($"写入线圈数量 {qty} 超出范围（1~1968）");
            return "响应 (Response)";
        }

        if (pdu.Length >= 7)
        {
            var start = BinaryPrimitives.ReadUInt16BigEndian(pdu[1..3]);
            var qty = BinaryPrimitives.ReadUInt16BigEndian(pdu[3..5]);
            var byteCount = pdu[5];
            var expectedBytes = (qty + 7) / 8;

            fields.Add(new("起始地址", Hex.Encode(pdu[1..3]), $"0x{start:X4} ({start})"));
            fields.Add(new("线圈数量", Hex.Encode(pdu[3..5]), $"{qty} 个线圈"));
            fields.Add(new("字节数", $"{byteCount:X2}", $"{byteCount} 字节"));
            fields.Add(new("线圈数据", Hex.Encode(pdu[6..]), FormatCoilBitsSummary(pdu[6..], Math.Min((int)qty, (pdu.Length - 6) * 8))));

            if (qty < 1 || qty > 1968)
                errors.Add($"写入线圈数量 {qty} 超出范围（1~1968）");
            if (byteCount != expectedBytes || pdu.Length != 6 + byteCount)
                errors.Add($"写多线圈字节数不匹配：声明 {byteCount} 字节，理论需 {expectedBytes} 字节，实际载荷 {pdu.Length - 6} 字节");

            return "请求 (Request)";
        }

        if (pdu.Length > 1)
            fields.Add(new("原始载荷", Hex.Encode(pdu[1..]), $"{pdu.Length - 1} 字节"));
        errors.Add($"写多线圈（0x0F）PDU 长度（{pdu.Length} 字节）不合法");
        return "格式异常";
    }

    private static string DecodeWriteMultipleRegistersPdu(ReadOnlySpan<byte> pdu, List<ModbusFieldItem> fields, List<string> errors)
    {
        if (pdu.Length == 5)
        {
            var start = BinaryPrimitives.ReadUInt16BigEndian(pdu[1..3]);
            var qty = BinaryPrimitives.ReadUInt16BigEndian(pdu[3..5]);
            fields.Add(new("起始地址", Hex.Encode(pdu[1..3]), $"0x{start:X4} ({start})"));
            fields.Add(new("写入数量", Hex.Encode(pdu[3..5]), $"{qty} 个寄存器"));
            if (qty < 1 || qty > 123)
                errors.Add($"写入寄存器数量 {qty} 超出范围（1~123）");
            return "响应 (Response)";
        }

        if (pdu.Length >= 8)
        {
            var start = BinaryPrimitives.ReadUInt16BigEndian(pdu[1..3]);
            var qty = BinaryPrimitives.ReadUInt16BigEndian(pdu[3..5]);
            var byteCount = pdu[5];
            var expectedBytes = qty * 2;

            fields.Add(new("起始地址", Hex.Encode(pdu[1..3]), $"0x{start:X4} ({start})"));
            fields.Add(new("寄存器数量", Hex.Encode(pdu[3..5]), $"{qty} 个寄存器"));
            fields.Add(new("字节数", $"{byteCount:X2}", $"{byteCount} 字节"));

            var availRegs = (pdu.Length - 6) / 2;
            for (var i = 0; i < availRegs; i++)
            {
                var slice = pdu.Slice(6 + i * 2, 2);
                var val = BinaryPrimitives.ReadUInt16BigEndian(slice);
                fields.Add(new($"寄存器[{i}] (地址 0x{(ushort)(start + i):X4})", Hex.Encode(slice),
                    $"0x{val:X4} (无符号 {val} / 有符号 {(short)val})"));
            }

            if (qty < 1 || qty > 123)
                errors.Add($"写入寄存器数量 {qty} 超出范围（1~123）");
            if (byteCount != expectedBytes || pdu.Length != 6 + byteCount)
                errors.Add($"写多寄存器字节数不匹配：声明 {byteCount} 字节，理论需 {expectedBytes} 字节，实际载荷 {pdu.Length - 6} 字节");

            return "请求 (Request)";
        }

        if (pdu.Length > 1)
            fields.Add(new("原始载荷", Hex.Encode(pdu[1..]), $"{pdu.Length - 1} 字节"));
        errors.Add($"写多寄存器（0x10）PDU 长度（{pdu.Length} 字节）不合法");
        return "格式异常";
    }

    private static string FormatCoilBitsSummary(ReadOnlySpan<byte> data, int bitCount)
    {
        if (bitCount <= 0 || data.IsEmpty)
            return "无位数据";

        var shown = Math.Min(bitCount, 32);
        var sb = new StringBuilder(shown * 2 + 16);
        sb.Append("LSB→MSB: ");
        for (var i = 0; i < shown; i++)
        {
            if (i > 0 && (i % 8) == 0)
                sb.Append(' ');
            var bit = (data[i / 8] >> (i % 8)) & 1;
            sb.Append(bit == 1 ? '1' : '0');
        }

        if (bitCount > shown)
            sb.Append($" ...（共 {bitCount} 位）");

        return sb.ToString();
    }

    private static bool IsBinaryBitString(string s)
    {
        for (var i = 0; i < s.Length; i++)
        {
            if (s[i] is not ('0' or '1'))
                return false;
        }

        return true;
    }

    private static ModbusBuildResult BuildError(string message) => new(
        IsSuccess: false,
        Frame: Array.Empty<byte>(),
        FrameHex: string.Empty,
        CrcHex: null,
        MbapHeaderHex: null,
        Fields: Array.Empty<ModbusFieldItem>(),
        ErrorMessage: message);
}
