using System.Buffers.Binary;

namespace SerialTool.Core.Toolkit;

/// <summary>内置校验与 CRC 算法预设列表。</summary>
public enum ChecksumPreset
{
    /// <summary>逐字节异或校验（BCC）。</summary>
    Xor8 = 0,

    /// <summary>8 位无符号累加和（低 8 位）。</summary>
    Sum8 = 1,

    /// <summary>16 位无符号累加和（默认大端线上序）。</summary>
    Sum16BigEndian = 2,

    /// <summary>16 位无符号累加和（默认小端线上序）。</summary>
    Sum16LittleEndian = 3,

    /// <summary>8 位累加和二补码校验（(byte)(0 - Sum8)）。</summary>
    TwosComplement8 = 4,

    /// <summary>Modbus ASCII LRC 纵向冗余校验（8 位累加和二补码）。</summary>
    Lrc = 5,

    /// <summary>CRC-8/SMBUS（Poly=0x07, Init=0x00, RefIn=false, RefOut=false, XorOut=0x00）。</summary>
    Crc8Smbus = 6,

    /// <summary>CRC-8/MAXIM（Dallas 1-Wire，Poly=0x31, Init=0x00, RefIn=true, RefOut=true, XorOut=0x00）。</summary>
    Crc8Maxim = 7,

    /// <summary>CRC-8/ROHC（Poly=0x07, Init=0xFF, RefIn=true, RefOut=true, XorOut=0x00）。</summary>
    Crc8Rohc = 8,

    /// <summary>CRC-16/MODBUS（Poly=0x8005, Init=0xFFFF, RefIn=true, RefOut=true, XorOut=0x0000，线上小端）。</summary>
    Crc16Modbus = 9,

    /// <summary>CRC-16/CCITT-FALSE（Poly=0x1021, Init=0xFFFF, RefIn=false, RefOut=false, XorOut=0x0000）。</summary>
    Crc16CcittFalse = 10,

    /// <summary>CRC-16/XMODEM（Poly=0x1021, Init=0x0000, RefIn=false, RefOut=false, XorOut=0x0000）。</summary>
    Crc16Xmodem = 11,

    /// <summary>CRC-16/IBM（ARC，Poly=0x8005, Init=0x0000, RefIn=true, RefOut=true, XorOut=0x0000）。</summary>
    Crc16Ibm = 12,

    /// <summary>CRC-16/KERMIT（CCITT-TRUE，Poly=0x1021, Init=0x0000, RefIn=true, RefOut=true, XorOut=0x0000）。</summary>
    Crc16Kermit = 13,

    /// <summary>CRC-32/IEEE 802.3（Poly=0x04C11DB7, Init=0xFFFFFFFF, RefIn=true, RefOut=true, XorOut=0xFFFFFFFF）。</summary>
    Crc32Ieee = 14,

    /// <summary>CRC-32/MPEG-2（Poly=0x04C11DB7, Init=0xFFFFFFFF, RefIn=false, RefOut=false, XorOut=0x00000000）。</summary>
    Crc32Mpeg2 = 15,
}

/// <summary>Rocksoft 参数化 CRC 模型参数（支持 8 / 16 / 32 位）。</summary>
/// <param name="Width">位宽，仅支持 8、16 或 32。</param>
/// <param name="Polynomial">生成多项式（正常非反射表示，不含最高次项）。</param>
/// <param name="Init">移位寄存器初始值（非反射表示）。</param>
/// <param name="RefIn">输入字节是否按位反射（LSB-first）。</param>
/// <param name="RefOut">输出寄存器是否按位反射。</param>
/// <param name="XorOut">最终结果异或掩码。</param>
public readonly record struct CustomCrcParams(
    int Width,
    uint Polynomial,
    uint Init,
    bool RefIn,
    bool RefOut,
    uint XorOut);

/// <summary>单项校验或 CRC 计算结果行（含多字节序及完整帧拼接）。</summary>
public sealed record ChecksumRowResult(
    string Name,
    string Category,
    int BitWidth,
    string ValueHex,
    string BigEndianHex,
    string LittleEndianHex,
    bool DefaultWireIsBigEndian,
    string FullFrameBigEndian,
    string FullFrameLittleEndian)
{
    /// <summary>对应的内置算法预设；自定义 CRC 时为 null。</summary>
    public ChecksumPreset? Preset { get; init; }

    /// <summary>无符号整数形式的原始校验值。</summary>
    public uint RawValue { get; init; }

    /// <summary>按该算法默认线上字节序排列的校验字节 HEX。</summary>
    public string DefaultWireHex => DefaultWireIsBigEndian ? BigEndianHex : LittleEndianHex;

    /// <summary>按该算法默认线上字节序拼接在原始负载尾部的完整帧 HEX。</summary>
    public string DefaultFullFrame => DefaultWireIsBigEndian ? FullFrameBigEndian : FullFrameLittleEndian;
}

/// <summary>
/// 通用校验和与 Rocksoft 参数化 CRC 计算引擎。
/// 覆盖 16 种常用嵌入式校验预设（XOR / SUM / 补码 / LRC / CRC-8 / CRC-16 / CRC-32）及完整自定义 CRC。
/// </summary>
public static class ChecksumCalculator
{
    private readonly record struct PresetSpec(
        ChecksumPreset Preset,
        string Name,
        string Category,
        int BitWidth,
        bool DefaultWireIsBigEndian,
        CustomCrcParams? CrcParams);

    private static readonly PresetSpec[] Specs =
    {
        new(ChecksumPreset.Xor8, "XOR-8 (BCC)", "基础校验", 8, true, null),
        new(ChecksumPreset.Sum8, "SUM-8", "基础校验", 8, true, null),
        new(ChecksumPreset.Sum16BigEndian, "SUM-16 (大端)", "基础校验", 16, true, null),
        new(ChecksumPreset.Sum16LittleEndian, "SUM-16 (小端)", "基础校验", 16, false, null),
        new(ChecksumPreset.TwosComplement8, "8 位补码校验", "基础校验", 8, true, null),
        new(ChecksumPreset.Lrc, "LRC (Modbus ASCII)", "基础校验", 8, true, null),
        new(ChecksumPreset.Crc8Smbus, "CRC-8/SMBUS", "CRC-8", 8, true, new CustomCrcParams(8, 0x07u, 0x00u, false, false, 0x00u)),
        new(ChecksumPreset.Crc8Maxim, "CRC-8/MAXIM", "CRC-8", 8, true, new CustomCrcParams(8, 0x31u, 0x00u, true, true, 0x00u)),
        new(ChecksumPreset.Crc8Rohc, "CRC-8/ROHC", "CRC-8", 8, true, new CustomCrcParams(8, 0x07u, 0xFFu, true, true, 0x00u)),
        new(ChecksumPreset.Crc16Modbus, "CRC-16/MODBUS", "CRC-16", 16, false, new CustomCrcParams(16, 0x8005u, 0xFFFFu, true, true, 0x0000u)),
        new(ChecksumPreset.Crc16CcittFalse, "CRC-16/CCITT-FALSE", "CRC-16", 16, true, new CustomCrcParams(16, 0x1021u, 0xFFFFu, false, false, 0x0000u)),
        new(ChecksumPreset.Crc16Xmodem, "CRC-16/XMODEM", "CRC-16", 16, true, new CustomCrcParams(16, 0x1021u, 0x0000u, false, false, 0x0000u)),
        new(ChecksumPreset.Crc16Ibm, "CRC-16/IBM (ARC)", "CRC-16", 16, false, new CustomCrcParams(16, 0x8005u, 0x0000u, true, true, 0x0000u)),
        new(ChecksumPreset.Crc16Kermit, "CRC-16/KERMIT", "CRC-16", 16, false, new CustomCrcParams(16, 0x1021u, 0x0000u, true, true, 0x0000u)),
        new(ChecksumPreset.Crc32Ieee, "CRC-32/IEEE", "CRC-32", 32, true, new CustomCrcParams(32, 0x04C11DB7u, 0xFFFFFFFFu, true, true, 0xFFFFFFFFu)),
        new(ChecksumPreset.Crc32Mpeg2, "CRC-32/MPEG-2", "CRC-32", 32, true, new CustomCrcParams(32, 0x04C11DB7u, 0xFFFFFFFFu, false, false, 0x00000000u)),
    };

    // 静态查表加速 10 种内置 CRC 预设
    private static readonly byte[] TableCrc8Poly07Normal = BuildNormalTable8(0x07);
    private static readonly byte[] TableCrc8Poly31Reflected = BuildReflectedTable8((byte)ReflectBits(0x31u, 8));
    private static readonly byte[] TableCrc8Poly07Reflected = BuildReflectedTable8((byte)ReflectBits(0x07u, 8));
    private static readonly ushort[] TableCrc16Poly8005Reflected = BuildReflectedTable16((ushort)ReflectBits(0x8005u, 16));
    private static readonly ushort[] TableCrc16Poly1021Normal = BuildNormalTable16(0x1021);
    private static readonly ushort[] TableCrc16Poly1021Reflected = BuildReflectedTable16((ushort)ReflectBits(0x1021u, 16));
    private static readonly uint[] TableCrc32Poly04C11DB7Reflected = BuildReflectedTable32(ReflectBits(0x04C11DB7u, 32));
    private static readonly uint[] TableCrc32Poly04C11DB7Normal = BuildNormalTable32(0x04C11DB7u);

    /// <summary>所有内置校验预设（固定顺序）。</summary>
    public static IReadOnlyList<ChecksumPreset> AllPresets { get; } = Array.AsReadOnly(Specs.Select(s => s.Preset).ToArray());

    /// <summary>所有内置 CRC 预设（可用于自定义 CRC 参数快速填充）。</summary>
    public static IReadOnlyList<ChecksumPreset> CrcPresets { get; } = Array.AsReadOnly(
        Specs.Where(s => s.CrcParams.HasValue).Select(s => s.Preset).ToArray());

    /// <summary>获取内置预设的展示名称。</summary>
    public static string GetPresetName(ChecksumPreset preset) => GetSpec(preset).Name;

    /// <summary>获取指定 CRC 预设对应的 Rocksoft 参数；若传入非 CRC 预设则抛出 <see cref="ArgumentException"/>。</summary>
    public static CustomCrcParams GetPresetParams(ChecksumPreset preset)
    {
        if (TryGetPresetParams(preset, out var parameters))
            return parameters;
        throw new ArgumentException($"预设 {preset} 不是 CRC 算法，无 Rocksoft 参数", nameof(preset));
    }

    /// <summary>尝试获取指定预设的 Rocksoft CRC 参数；非 CRC 预设返回 false。</summary>
    public static bool TryGetPresetParams(ChecksumPreset preset, out CustomCrcParams parameters)
    {
        var spec = GetSpec(preset);
        if (spec.CrcParams is { } crc)
        {
            parameters = crc;
            return true;
        }

        parameters = default;
        return false;
    }

    /// <summary>校验 Rocksoft 自定义 CRC 参数合法性，不合法时返回清晰中文错误说明。</summary>
    public static bool TryValidateCustomCrcParams(CustomCrcParams parameters, out string? error)
    {
        if (parameters.Width is not (8 or 16 or 32))
        {
            error = $"CRC 位宽必须为 8、16 或 32（当前：{parameters.Width}）";
            return false;
        }

        var mask = WidthMask(parameters.Width);
        if (parameters.Polynomial > mask)
        {
            error = $"多项式 0x{parameters.Polynomial:X} 超出 {parameters.Width} 位范围（最大 0x{mask:X}）";
            return false;
        }

        if (parameters.Init > mask)
        {
            error = $"初始值 Init 0x{parameters.Init:X} 超出 {parameters.Width} 位范围（最大 0x{mask:X}）";
            return false;
        }

        if (parameters.XorOut > mask)
        {
            error = $"输出异或值 XorOut 0x{parameters.XorOut:X} 超出 {parameters.Width} 位范围（最大 0x{mask:X}）";
            return false;
        }

        error = null;
        return true;
    }

    /// <summary>
    /// 按标准 Rocksoft 模型逐位计算自定义 8 / 16 / 32 位 CRC。
    /// 支持全部 <c>RefIn</c> / <c>RefOut</c> 组合；参数越界时抛出 <see cref="ArgumentOutOfRangeException"/>。
    /// </summary>
    public static uint ComputeCustomCrc(ReadOnlySpan<byte> data, CustomCrcParams parameters)
    {
        if (!TryValidateCustomCrcParams(parameters, out var error))
            throw new ArgumentOutOfRangeException(nameof(parameters), error);

        var width = parameters.Width;
        var mask = WidthMask(width);
        var topBit = 1u << (width - 1);
        var shift = width - 8;
        var poly = parameters.Polynomial & mask;
        var reg = parameters.Init & mask;

        for (var i = 0; i < data.Length; i++)
        {
            uint b = parameters.RefIn ? ReflectBits(data[i], 8) : data[i];
            reg ^= b << shift;

            for (var bit = 0; bit < 8; bit++)
            {
                if ((reg & topBit) != 0)
                    reg = ((reg << 1) ^ poly) & mask;
                else
                    reg = (reg << 1) & mask;
            }
        }

        if (parameters.RefOut)
            reg = ReflectBits(reg, width);

        return (reg ^ parameters.XorOut) & mask;
    }

    /// <summary>尝试计算自定义 CRC 并生成完整结果行（含大小端与完整帧拼接）。</summary>
    public static bool TryComputeCustomCrc(
        ReadOnlySpan<byte> data,
        CustomCrcParams parameters,
        out ChecksumRowResult? result,
        out string? error,
        string name = "自定义 CRC",
        bool defaultWireIsBigEndian = true)
    {
        if (!TryValidateCustomCrcParams(parameters, out error))
        {
            result = null;
            return false;
        }

        var value = ComputeCustomCrc(data, parameters);
        var payloadHex = Hex.Encode(data);
        result = BuildRow(
            preset: null,
            name: string.IsNullOrWhiteSpace(name) ? "自定义 CRC" : name,
            category: $"自定义 CRC-{parameters.Width}",
            bitWidth: parameters.Width,
            value: value,
            defaultWireIsBigEndian: defaultWireIsBigEndian,
            payloadHex: payloadHex);
        return true;
    }

    /// <summary>计算自定义 CRC 并返回完整结果行。</summary>
    public static ChecksumRowResult ComputeCustomCrcRow(
        ReadOnlySpan<byte> data,
        CustomCrcParams parameters,
        string name = "自定义 CRC",
        bool defaultWireIsBigEndian = true)
    {
        var value = ComputeCustomCrc(data, parameters);
        return BuildRow(
            preset: null,
            name: string.IsNullOrWhiteSpace(name) ? "自定义 CRC" : name,
            category: $"自定义 CRC-{parameters.Width}",
            bitWidth: parameters.Width,
            value: value,
            defaultWireIsBigEndian: defaultWireIsBigEndian,
            payloadHex: Hex.Encode(data));
    }

    /// <summary>计算单个内置预设的无符号校验值。</summary>
    public static uint ComputePresetValue(ChecksumPreset preset, ReadOnlySpan<byte> data) => preset switch
    {
        ChecksumPreset.Xor8 => ComputeXor8(data),
        ChecksumPreset.Sum8 => ComputeSum8(data),
        ChecksumPreset.Sum16BigEndian or ChecksumPreset.Sum16LittleEndian => ComputeSum16(data),
        ChecksumPreset.TwosComplement8 or ChecksumPreset.Lrc => unchecked((byte)(0 - ComputeSum8(data))),
        ChecksumPreset.Crc8Smbus => ComputeCrc8Normal(data, 0x00, TableCrc8Poly07Normal),
        ChecksumPreset.Crc8Maxim => ComputeCrc8Reflected(data, 0x00, TableCrc8Poly31Reflected),
        ChecksumPreset.Crc8Rohc => ComputeCrc8Reflected(data, 0xFF, TableCrc8Poly07Reflected),
        ChecksumPreset.Crc16Modbus => ComputeCrc16Reflected(data, 0xFFFF, TableCrc16Poly8005Reflected),
        ChecksumPreset.Crc16CcittFalse => ComputeCrc16Normal(data, 0xFFFF, TableCrc16Poly1021Normal),
        ChecksumPreset.Crc16Xmodem => ComputeCrc16Normal(data, 0x0000, TableCrc16Poly1021Normal),
        ChecksumPreset.Crc16Ibm => ComputeCrc16Reflected(data, 0x0000, TableCrc16Poly8005Reflected),
        ChecksumPreset.Crc16Kermit => ComputeCrc16Reflected(data, 0x0000, TableCrc16Poly1021Reflected),
        ChecksumPreset.Crc32Ieee => ComputeCrc32Reflected(data, 0xFFFFFFFFu, 0xFFFFFFFFu, TableCrc32Poly04C11DB7Reflected),
        ChecksumPreset.Crc32Mpeg2 => ComputeCrc32Normal(data, 0xFFFFFFFFu, 0x00000000u, TableCrc32Poly04C11DB7Normal),
        _ => throw new ArgumentOutOfRangeException(nameof(preset), preset, "不支持的校验预设"),
    };

    /// <summary>计算单个内置预设并返回完整结果行。</summary>
    public static ChecksumRowResult ComputePreset(ChecksumPreset preset, ReadOnlySpan<byte> data)
    {
        var spec = GetSpec(preset);
        var value = ComputePresetValue(preset, data);
        return BuildRow(spec.Preset, spec.Name, spec.Category, spec.BitWidth, value, spec.DefaultWireIsBigEndian, Hex.Encode(data));
    }

    /// <summary>按固定顺序一次性计算全部内置校验与 CRC 预设的结果行。</summary>
    public static IReadOnlyList<ChecksumRowResult> ComputeAllPresets(ReadOnlySpan<byte> data)
    {
        var payloadHex = Hex.Encode(data);
        var rows = new ChecksumRowResult[Specs.Length];
        for (var i = 0; i < Specs.Length; i++)
        {
            var spec = Specs[i];
            var value = ComputePresetValue(spec.Preset, data);
            rows[i] = BuildRow(spec.Preset, spec.Name, spec.Category, spec.BitWidth, value, spec.DefaultWireIsBigEndian, payloadHex);
        }

        return rows;
    }

    private static PresetSpec GetSpec(ChecksumPreset preset)
    {
        var idx = (int)preset;
        if ((uint)idx < (uint)Specs.Length && Specs[idx].Preset == preset)
            return Specs[idx];
        throw new ArgumentOutOfRangeException(nameof(preset), preset, "不支持的校验预设");
    }

    private static ChecksumRowResult BuildRow(
        ChecksumPreset? preset,
        string name,
        string category,
        int bitWidth,
        uint value,
        bool defaultWireIsBigEndian,
        string payloadHex)
    {
        var byteLen = bitWidth / 8;
        Span<byte> beBytes = stackalloc byte[4];
        Span<byte> leBytes = stackalloc byte[4];

        switch (bitWidth)
        {
            case 8:
                beBytes[0] = (byte)value;
                leBytes[0] = (byte)value;
                break;
            case 16:
                BinaryPrimitives.WriteUInt16BigEndian(beBytes, (ushort)value);
                BinaryPrimitives.WriteUInt16LittleEndian(leBytes, (ushort)value);
                break;
            case 32:
                BinaryPrimitives.WriteUInt32BigEndian(beBytes, value);
                BinaryPrimitives.WriteUInt32LittleEndian(leBytes, value);
                break;
            default:
                throw new ArgumentOutOfRangeException(nameof(bitWidth), bitWidth, "仅支持 8 / 16 / 32 位宽");
        }

        var hexDigits = byteLen * 2;
        var valueHex = $"0x{value.ToString($"X{hexDigits}")}";
        var beHex = Hex.Encode(beBytes[..byteLen]);
        var leHex = Hex.Encode(leBytes[..byteLen]);
        var fullBe = payloadHex.Length == 0 ? beHex : $"{payloadHex} {beHex}";
        var fullLe = payloadHex.Length == 0 ? leHex : $"{payloadHex} {leHex}";

        return new ChecksumRowResult(
            Name: name,
            Category: category,
            BitWidth: bitWidth,
            ValueHex: valueHex,
            BigEndianHex: beHex,
            LittleEndianHex: leHex,
            DefaultWireIsBigEndian: defaultWireIsBigEndian,
            FullFrameBigEndian: fullBe,
            FullFrameLittleEndian: fullLe)
        {
            Preset = preset,
            RawValue = value,
        };
    }

    private static uint WidthMask(int width) => width switch
    {
        8 => 0xFFu,
        16 => 0xFFFFu,
        32 => 0xFFFF_FFFFu,
        _ => throw new ArgumentOutOfRangeException(nameof(width)),
    };

    private static uint ReflectBits(uint value, int width)
    {
        uint reflected = 0;
        for (var i = 0; i < width; i++)
        {
            reflected = (reflected << 1) | (value & 1u);
            value >>= 1;
        }

        return reflected;
    }

    private static byte ComputeXor8(ReadOnlySpan<byte> data)
    {
        byte acc = 0;
        for (var i = 0; i < data.Length; i++)
            acc ^= data[i];
        return acc;
    }

    private static byte ComputeSum8(ReadOnlySpan<byte> data)
    {
        byte acc = 0;
        for (var i = 0; i < data.Length; i++)
            acc = unchecked((byte)(acc + data[i]));
        return acc;
    }

    private static ushort ComputeSum16(ReadOnlySpan<byte> data)
    {
        ushort acc = 0;
        for (var i = 0; i < data.Length; i++)
            acc = unchecked((ushort)(acc + data[i]));
        return acc;
    }

    private static byte ComputeCrc8Normal(ReadOnlySpan<byte> data, byte init, byte[] table)
    {
        var crc = init;
        for (var i = 0; i < data.Length; i++)
            crc = table[crc ^ data[i]];
        return crc;
    }

    private static byte ComputeCrc8Reflected(ReadOnlySpan<byte> data, byte init, byte[] table)
    {
        var crc = init;
        for (var i = 0; i < data.Length; i++)
            crc = table[crc ^ data[i]];
        return crc;
    }

    private static ushort ComputeCrc16Normal(ReadOnlySpan<byte> data, ushort init, ushort[] table)
    {
        var crc = init;
        for (var i = 0; i < data.Length; i++)
            crc = (ushort)((crc << 8) ^ table[(crc >> 8) ^ data[i]]);
        return crc;
    }

    private static ushort ComputeCrc16Reflected(ReadOnlySpan<byte> data, ushort init, ushort[] table)
    {
        var crc = init;
        for (var i = 0; i < data.Length; i++)
            crc = (ushort)((crc >> 8) ^ table[(crc ^ data[i]) & 0xFF]);
        return crc;
    }

    private static uint ComputeCrc32Normal(ReadOnlySpan<byte> data, uint init, uint xorOut, uint[] table)
    {
        var crc = init;
        for (var i = 0; i < data.Length; i++)
            crc = (crc << 8) ^ table[((crc >> 24) ^ data[i]) & 0xFF];
        return crc ^ xorOut;
    }

    private static uint ComputeCrc32Reflected(ReadOnlySpan<byte> data, uint init, uint xorOut, uint[] table)
    {
        var crc = init;
        for (var i = 0; i < data.Length; i++)
            crc = (crc >> 8) ^ table[(crc ^ data[i]) & 0xFF];
        return crc ^ xorOut;
    }

    private static byte[] BuildNormalTable8(byte poly)
    {
        var table = new byte[256];
        for (var i = 0; i < 256; i++)
        {
            var c = (byte)i;
            for (var k = 0; k < 8; k++)
                c = (byte)((c & 0x80) != 0 ? (c << 1) ^ poly : c << 1);
            table[i] = c;
        }

        return table;
    }

    private static byte[] BuildReflectedTable8(byte reflectedPoly)
    {
        var table = new byte[256];
        for (var i = 0; i < 256; i++)
        {
            var c = (byte)i;
            for (var k = 0; k < 8; k++)
                c = (byte)((c & 1) != 0 ? (c >> 1) ^ reflectedPoly : c >> 1);
            table[i] = c;
        }

        return table;
    }

    private static ushort[] BuildNormalTable16(ushort poly)
    {
        var table = new ushort[256];
        for (var i = 0; i < 256; i++)
        {
            var c = (ushort)(i << 8);
            for (var k = 0; k < 8; k++)
                c = (ushort)((c & 0x8000) != 0 ? (c << 1) ^ poly : c << 1);
            table[i] = c;
        }

        return table;
    }

    private static ushort[] BuildReflectedTable16(ushort reflectedPoly)
    {
        var table = new ushort[256];
        for (var i = 0; i < 256; i++)
        {
            var c = (ushort)i;
            for (var k = 0; k < 8; k++)
                c = (ushort)((c & 1) != 0 ? (c >> 1) ^ reflectedPoly : c >> 1);
            table[i] = c;
        }

        return table;
    }

    private static uint[] BuildNormalTable32(uint poly)
    {
        var table = new uint[256];
        for (var i = 0; i < 256; i++)
        {
            var c = (uint)i << 24;
            for (var k = 0; k < 8; k++)
                c = (c & 0x8000_0000u) != 0 ? (c << 1) ^ poly : c << 1;
            table[i] = c;
        }

        return table;
    }

    private static uint[] BuildReflectedTable32(uint reflectedPoly)
    {
        var table = new uint[256];
        for (var i = 0; i < 256; i++)
        {
            var c = (uint)i;
            for (var k = 0; k < 8; k++)
                c = (c & 1u) != 0 ? (c >> 1) ^ reflectedPoly : c >> 1;
            table[i] = c;
        }

        return table;
    }
}
