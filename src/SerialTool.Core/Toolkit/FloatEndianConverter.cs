using System.Buffers.Binary;
using System.Globalization;

namespace SerialTool.Core.Toolkit;

/// <summary>2 字节（16 位）字节序模式。</summary>
public enum ByteOrder2
{
    /// <summary>大端序 AB（高字节在前）。</summary>
    AbBigEndian = 0,

    /// <summary>小端序 BA（低字节在前）。</summary>
    BaLittleEndian = 1,
}

/// <summary>4 字节（32 位）字节序模式（兼容 Modbus 四种常见字/字节序）。</summary>
public enum ByteOrder4
{
    /// <summary>大端序 ABCD（高字节在前）。</summary>
    AbcdBigEndian = 0,

    /// <summary>小端序 DCBA（低字节在前）。</summary>
    DcbaLittleEndian = 1,

    /// <summary>字交换小端 CDAB（低 16 位字在前，字内大端，常见于 Modbus 32 位浮点和整数）。</summary>
    CdabWordSwapLe = 2,

    /// <summary>字节交换大端 BADC（高 16 位字在前，字内低字节在前）。</summary>
    BadcByteSwapBe = 3,
}

/// <summary>8 字节（64 位）字节序模式。</summary>
public enum ByteOrder8
{
    /// <summary>大端序 ABCDEFGH。</summary>
    BigEndian = 0,

    /// <summary>小端序 HGFEDCBA。</summary>
    LittleEndian = 1,

    /// <summary>16 位字反序 GHEFCDAB（低 16 位字在前，字内大端）。</summary>
    WordSwapLe = 2,

    /// <summary>32 位双字交换 EFGHABCD（低 32 位在前，双字内大端）。</summary>
    DWordSwap = 3,
}

/// <summary>2 字节数据在指定字节序下的编解码结果。</summary>
public sealed record Int16OrderResult(
    ByteOrder2 Order,
    string OrderCode,
    string LabelZh,
    string HexBytes,
    short Int16Value,
    ushort UInt16Value)
{
    /// <summary>逻辑 16 位十六进制值（例如 <c>0x1234</c>）。</summary>
    public string RawHex => $"0x{UInt16Value:X4}";
}

/// <summary>4 字节数据在指定字节序下的编解码结果。</summary>
public sealed record Float32OrderResult(
    ByteOrder4 Order,
    string OrderCode,
    string LabelZh,
    string HexBytes,
    float Float32Value,
    string Float32Text,
    int Int32Value,
    uint UInt32Value)
{
    /// <summary>逻辑 32 位十六进制位模式（例如 <c>0x41C80000</c>）。</summary>
    public string RawHex => $"0x{UInt32Value:X8}";
}

/// <summary>8 字节数据在指定字节序下的编解码结果。</summary>
public sealed record Double64OrderResult(
    ByteOrder8 Order,
    string OrderCode,
    string LabelZh,
    string HexBytes,
    double Double64Value,
    string Double64Text,
    long Int64Value,
    ulong UInt64Value)
{
    /// <summary>逻辑 64 位十六进制位模式（例如 <c>0x4039000000000000</c>）。</summary>
    public string RawHex => $"0x{UInt64Value:X16}";
}

/// <summary>IEEE-754 单精度（Float32）与双精度（Double64）位级拆解结果。</summary>
/// <param name="IsDouble">true 表示 Double64（1/11/52），false 表示 Float32（1/8/23）。</param>
/// <param name="SignBit">符号位（0 为正，1 为负）。</param>
/// <param name="RawExponent">原始偏置阶码无符号值。</param>
/// <param name="UnbiasedExponent">实际无偏指数（规格化为 RawExponent - Bias，非规格化为 1 - Bias，零为 0，无穷/NaN 为 Bias + 1）。</param>
/// <param name="RawMantissa">原始尾数位无符号值。</param>
/// <param name="SignBits">1 位符号二进制串。</param>
/// <param name="ExponentBits">8 位或 11 位阶码二进制串。</param>
/// <param name="MantissaBits">23 位或 52 位尾数二进制串。</param>
/// <param name="Classification">标准英文分类：<c>Normal</c> / <c>Subnormal</c> / <c>Zero</c> / <c>+Infinity</c> / <c>-Infinity</c> / <c>NaN</c>。</param>
public sealed record Ieee754Breakdown(
    bool IsDouble,
    int SignBit,
    uint RawExponent,
    int UnbiasedExponent,
    ulong RawMantissa,
    string SignBits,
    string ExponentBits,
    string MantissaBits,
    string Classification)
{
    /// <summary>指数偏置量（Float32 为 127，Double64 为 1023）。</summary>
    public int Bias => IsDouble ? 1023 : 127;

    /// <summary>中文分类说明。</summary>
    public string ClassificationZh => Classification switch
    {
        "Normal" => "规格化数",
        "Subnormal" => "非规格化数",
        "Zero" => SignBit == 1 ? "负零 (-0)" : "零 (+0)",
        "+Infinity" => "正无穷 (+∞)",
        "-Infinity" => "负无穷 (-∞)",
        "NaN" => "非数值 (NaN)",
        _ => Classification,
    };
}

/// <summary>
/// 浮点与多字节序互转引擎：支持 2 / 4 / 8 字节整型与 IEEE-754 浮点在多种字节序间的双向转换，
/// 以及 Float32 / Double64 的符号位、阶码与尾数位级拆解。
/// </summary>
public static class FloatEndianConverter
{
    private static readonly (ByteOrder2 Order, string Code, string Label)[] Orders2 =
    {
        (ByteOrder2.AbBigEndian, "AB", "AB (大端 BE)"),
        (ByteOrder2.BaLittleEndian, "BA", "BA (小端 LE)"),
    };

    private static readonly (ByteOrder4 Order, string Code, string Label)[] Orders4 =
    {
        (ByteOrder4.AbcdBigEndian, "ABCD", "ABCD (大端 BE)"),
        (ByteOrder4.DcbaLittleEndian, "DCBA", "DCBA (小端 LE)"),
        (ByteOrder4.CdabWordSwapLe, "CDAB", "CDAB (字交换 LE)"),
        (ByteOrder4.BadcByteSwapBe, "BADC", "BADC (字节交换 BE)"),
    };

    private static readonly (ByteOrder8 Order, string Code, string Label)[] Orders8 =
    {
        (ByteOrder8.BigEndian, "ABCDEFGH", "ABCDEFGH (大端 BE)"),
        (ByteOrder8.LittleEndian, "HGFEDCBA", "HGFEDCBA (小端 LE)"),
        (ByteOrder8.WordSwapLe, "GHEFCDAB", "GHEFCDAB (16位字反序)"),
        (ByteOrder8.DWordSwap, "EFGHABCD", "EFGHABCD (32位双字交换)"),
    };

    /// <summary>宽容解析固定字节数（2 / 4 / 8）的 HEX 文本（兼容 0x 前缀、C 数组与注释）。</summary>
    public static bool TryParseFixedBytes(string? hexInput, int expectedLength, out byte[] bytes, out string? error)
    {
        bytes = Array.Empty<byte>();
        if (expectedLength is not (2 or 4 or 8))
        {
            error = $"仅支持 2、4 或 8 字节宽度（请求：{expectedLength}）";
            return false;
        }

        if (!EncodingConverter.TryParseHex(hexInput, out var parsed, out error))
            return false;

        if (parsed.Length != expectedLength)
        {
            error = $"需要恰好 {expectedLength} 字节 HEX 数据（当前解析到 {parsed.Length} 字节）";
            return false;
        }

        bytes = parsed;
        return true;
    }

    // ==================== 2 字节（16-bit）====================

    /// <summary>将 2 字节按指定字节序解码为有符号 16 位整数。</summary>
    public static short DecodeInt16(ReadOnlySpan<byte> bytes, ByteOrder2 order)
        => unchecked((short)DecodeUInt16(bytes, order));

    /// <summary>将 2 字节按指定字节序解码为无符号 16 位整数。</summary>
    public static ushort DecodeUInt16(ReadOnlySpan<byte> bytes, ByteOrder2 order)
    {
        ValidateLength(bytes, 2);
        return order switch
        {
            ByteOrder2.AbBigEndian => BinaryPrimitives.ReadUInt16BigEndian(bytes),
            ByteOrder2.BaLittleEndian => BinaryPrimitives.ReadUInt16LittleEndian(bytes),
            _ => throw new ArgumentOutOfRangeException(nameof(order), order, "不支持的 2 字节序"),
        };
    }

    /// <summary>将有符号 16 位整数按指定字节序编码为 2 字节。</summary>
    public static byte[] EncodeInt16(short value, ByteOrder2 order)
        => EncodeUInt16(unchecked((ushort)value), order);

    /// <summary>将无符号 16 位整数按指定字节序编码为 2 字节。</summary>
    public static byte[] EncodeUInt16(ushort value, ByteOrder2 order)
    {
        var result = new byte[2];
        switch (order)
        {
            case ByteOrder2.AbBigEndian:
                BinaryPrimitives.WriteUInt16BigEndian(result, value);
                break;
            case ByteOrder2.BaLittleEndian:
                BinaryPrimitives.WriteUInt16LittleEndian(result, value);
                break;
            default:
                throw new ArgumentOutOfRangeException(nameof(order), order, "不支持的 2 字节序");
        }

        return result;
    }

    /// <summary>将 2 字节输入按 AB / BA 两种字节序一次性解码。</summary>
    public static IReadOnlyList<Int16OrderResult> DecodeAll16(ReadOnlySpan<byte> bytes)
    {
        ValidateLength(bytes, 2);
        var wireHex = Hex.Encode(bytes);
        var list = new Int16OrderResult[Orders2.Length];
        for (var i = 0; i < Orders2.Length; i++)
        {
            var (order, code, label) = Orders2[i];
            var u16 = DecodeUInt16(bytes, order);
            list[i] = new Int16OrderResult(order, code, label, wireHex, unchecked((short)u16), u16);
        }

        return list;
    }

    /// <summary>将有符号 16 位整数编码为 AB / BA 两种字节序对照表。</summary>
    public static IReadOnlyList<Int16OrderResult> EncodeAll16(short value)
        => EncodeAll16(unchecked((ushort)value));

    /// <summary>将无符号 16 位整数编码为 AB / BA 两种字节序对照表。</summary>
    public static IReadOnlyList<Int16OrderResult> EncodeAll16(ushort value)
    {
        var s16 = unchecked((short)value);
        var list = new Int16OrderResult[Orders2.Length];
        for (var i = 0; i < Orders2.Length; i++)
        {
            var (order, code, label) = Orders2[i];
            var wire = EncodeUInt16(value, order);
            list[i] = new Int16OrderResult(order, code, label, Hex.Encode(wire), s16, value);
        }

        return list;
    }

    // ==================== 4 字节（32-bit）====================

    /// <summary>将 4 字节按指定字节序解码为无符号 32 位整数。</summary>
    public static uint DecodeUInt32(ReadOnlySpan<byte> bytes, ByteOrder4 order)
    {
        ValidateLength(bytes, 4);
        Span<byte> be = stackalloc byte[4];
        Reorder4ToBigEndian(bytes, order, be);
        return BinaryPrimitives.ReadUInt32BigEndian(be);
    }

    /// <summary>将 4 字节按指定字节序解码为有符号 32 位整数。</summary>
    public static int DecodeInt32(ReadOnlySpan<byte> bytes, ByteOrder4 order)
        => unchecked((int)DecodeUInt32(bytes, order));

    /// <summary>将 4 字节按指定字节序解码为 IEEE-754 单精度浮点数。</summary>
    public static float DecodeFloat32(ReadOnlySpan<byte> bytes, ByteOrder4 order)
        => BitConverter.UInt32BitsToSingle(DecodeUInt32(bytes, order));

    /// <summary>将无符号 32 位整数按指定字节序编码为 4 字节。</summary>
    public static byte[] EncodeUInt32(uint value, ByteOrder4 order)
    {
        Span<byte> be = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32BigEndian(be, value);
        var wire = new byte[4];
        Reorder4FromBigEndian(be, order, wire);
        return wire;
    }

    /// <summary>将有符号 32 位整数按指定字节序编码为 4 字节。</summary>
    public static byte[] EncodeInt32(int value, ByteOrder4 order)
        => EncodeUInt32(unchecked((uint)value), order);

    /// <summary>将 IEEE-754 单精度浮点数按指定字节序编码为 4 字节。</summary>
    public static byte[] EncodeFloat32(float value, ByteOrder4 order)
        => EncodeUInt32(BitConverter.SingleToUInt32Bits(value), order);

    /// <summary>将 4 字节输入按 ABCD / DCBA / CDAB / BADC 四种字节序一次性解码。</summary>
    public static IReadOnlyList<Float32OrderResult> DecodeAll32(ReadOnlySpan<byte> bytes)
    {
        ValidateLength(bytes, 4);
        var wireHex = Hex.Encode(bytes);
        var list = new Float32OrderResult[Orders4.Length];
        for (var i = 0; i < Orders4.Length; i++)
        {
            var (order, code, label) = Orders4[i];
            var u32 = DecodeUInt32(bytes, order);
            var f32 = BitConverter.UInt32BitsToSingle(u32);
            list[i] = new Float32OrderResult(order, code, label, wireHex, f32, FormatFloat32(f32), unchecked((int)u32), u32);
        }

        return list;
    }

    /// <summary>将单精度浮点数编码为 ABCD / DCBA / CDAB / BADC 四种字节序对照表。</summary>
    public static IReadOnlyList<Float32OrderResult> EncodeAll32(float value)
        => EncodeAll32(BitConverter.SingleToUInt32Bits(value));

    /// <summary>将有符号 32 位整数编码为四种字节序对照表。</summary>
    public static IReadOnlyList<Float32OrderResult> EncodeAll32(int value)
        => EncodeAll32(unchecked((uint)value));

    /// <summary>将无符号 32 位整数编码为四种字节序对照表。</summary>
    public static IReadOnlyList<Float32OrderResult> EncodeAll32(uint value)
    {
        var f32 = BitConverter.UInt32BitsToSingle(value);
        var f32Text = FormatFloat32(f32);
        var i32 = unchecked((int)value);
        var list = new Float32OrderResult[Orders4.Length];
        for (var i = 0; i < Orders4.Length; i++)
        {
            var (order, code, label) = Orders4[i];
            var wire = EncodeUInt32(value, order);
            list[i] = new Float32OrderResult(order, code, label, Hex.Encode(wire), f32, f32Text, i32, value);
        }

        return list;
    }

    // ==================== 8 字节（64-bit）====================

    /// <summary>将 8 字节按指定字节序解码为无符号 64 位整数。</summary>
    public static ulong DecodeUInt64(ReadOnlySpan<byte> bytes, ByteOrder8 order)
    {
        ValidateLength(bytes, 8);
        Span<byte> be = stackalloc byte[8];
        Reorder8ToBigEndian(bytes, order, be);
        return BinaryPrimitives.ReadUInt64BigEndian(be);
    }

    /// <summary>将 8 字节按指定字节序解码为有符号 64 位整数。</summary>
    public static long DecodeInt64(ReadOnlySpan<byte> bytes, ByteOrder8 order)
        => unchecked((long)DecodeUInt64(bytes, order));

    /// <summary>将 8 字节按指定字节序解码为 IEEE-754 双精度浮点数。</summary>
    public static double DecodeDouble64(ReadOnlySpan<byte> bytes, ByteOrder8 order)
        => BitConverter.UInt64BitsToDouble(DecodeUInt64(bytes, order));

    /// <summary>将无符号 64 位整数按指定字节序编码为 8 字节。</summary>
    public static byte[] EncodeUInt64(ulong value, ByteOrder8 order)
    {
        Span<byte> be = stackalloc byte[8];
        BinaryPrimitives.WriteUInt64BigEndian(be, value);
        var wire = new byte[8];
        Reorder8FromBigEndian(be, order, wire);
        return wire;
    }

    /// <summary>将有符号 64 位整数按指定字节序编码为 8 字节。</summary>
    public static byte[] EncodeInt64(long value, ByteOrder8 order)
        => EncodeUInt64(unchecked((ulong)value), order);

    /// <summary>将 IEEE-754 双精度浮点数按指定字节序编码为 8 字节。</summary>
    public static byte[] EncodeDouble64(double value, ByteOrder8 order)
        => EncodeUInt64(BitConverter.DoubleToUInt64Bits(value), order);

    /// <summary>将 8 字节输入按 BigEndian / LittleEndian / WordSwapLe / DWordSwap 四种字节序一次性解码。</summary>
    public static IReadOnlyList<Double64OrderResult> DecodeAll64(ReadOnlySpan<byte> bytes)
    {
        ValidateLength(bytes, 8);
        var wireHex = Hex.Encode(bytes);
        var list = new Double64OrderResult[Orders8.Length];
        for (var i = 0; i < Orders8.Length; i++)
        {
            var (order, code, label) = Orders8[i];
            var u64 = DecodeUInt64(bytes, order);
            var d64 = BitConverter.UInt64BitsToDouble(u64);
            list[i] = new Double64OrderResult(order, code, label, wireHex, d64, FormatDouble64(d64), unchecked((long)u64), u64);
        }

        return list;
    }

    /// <summary>将双精度浮点数编码为四种 8 字节序对照表。</summary>
    public static IReadOnlyList<Double64OrderResult> EncodeAll64(double value)
        => EncodeAll64(BitConverter.DoubleToUInt64Bits(value));

    /// <summary>将有符号 64 位整数编码为四种 8 字节序对照表。</summary>
    public static IReadOnlyList<Double64OrderResult> EncodeAll64(long value)
        => EncodeAll64(unchecked((ulong)value));

    /// <summary>将无符号 64 位整数编码为四种 8 字节序对照表。</summary>
    public static IReadOnlyList<Double64OrderResult> EncodeAll64(ulong value)
    {
        var d64 = BitConverter.UInt64BitsToDouble(value);
        var d64Text = FormatDouble64(d64);
        var i64 = unchecked((long)value);
        var list = new Double64OrderResult[Orders8.Length];
        for (var i = 0; i < Orders8.Length; i++)
        {
            var (order, code, label) = Orders8[i];
            var wire = EncodeUInt64(value, order);
            list[i] = new Double64OrderResult(order, code, label, Hex.Encode(wire), d64, d64Text, i64, value);
        }

        return list;
    }

    // ==================== IEEE-754 位级拆解 ====================

    /// <summary>拆解 Float32 的 IEEE-754 符号位（1 位）、阶码（8 位，偏置 127）与尾数（23 位）。</summary>
    public static Ieee754Breakdown AnalyzeFloat32(float value)
        => AnalyzeFloat32Bits(BitConverter.SingleToUInt32Bits(value));

    /// <summary>将 4 字节按指定字节序解码后拆解为 IEEE-754 Float32 位结构。</summary>
    public static Ieee754Breakdown AnalyzeFloat32(ReadOnlySpan<byte> bytes, ByteOrder4 order = ByteOrder4.AbcdBigEndian)
        => AnalyzeFloat32Bits(DecodeUInt32(bytes, order));

    /// <summary>拆解 Double64 的 IEEE-754 符号位（1 位）、阶码（11 位，偏置 1023）与尾数（52 位）。</summary>
    public static Ieee754Breakdown AnalyzeDouble64(double value)
        => AnalyzeDouble64Bits(BitConverter.DoubleToUInt64Bits(value));

    /// <summary>将 8 字节按指定字节序解码后拆解为 IEEE-754 Double64 位结构。</summary>
    public static Ieee754Breakdown AnalyzeDouble64(ReadOnlySpan<byte> bytes, ByteOrder8 order = ByteOrder8.BigEndian)
        => AnalyzeDouble64Bits(DecodeUInt64(bytes, order));

    private static Ieee754Breakdown AnalyzeFloat32Bits(uint bits)
    {
        var signBit = (int)((bits >> 31) & 1u);
        var rawExp = (bits >> 23) & 0xFFu;
        var rawMantissa = (ulong)(bits & 0x7F_FFFFu);

        string classification;
        int unbiasedExp;
        if (rawExp == 0xFFu)
        {
            unbiasedExp = 128;
            classification = rawMantissa != 0
                ? "NaN"
                : (signBit == 0 ? "+Infinity" : "-Infinity");
        }
        else if (rawExp == 0u)
        {
            if (rawMantissa == 0)
            {
                unbiasedExp = 0;
                classification = "Zero";
            }
            else
            {
                unbiasedExp = -126;
                classification = "Subnormal";
            }
        }
        else
        {
            unbiasedExp = (int)rawExp - 127;
            classification = "Normal";
        }

        return new Ieee754Breakdown(
            IsDouble: false,
            SignBit: signBit,
            RawExponent: rawExp,
            UnbiasedExponent: unbiasedExp,
            RawMantissa: rawMantissa,
            SignBits: signBit == 0 ? "0" : "1",
            ExponentBits: ToFixedBinary(rawExp, 8),
            MantissaBits: ToFixedBinary(rawMantissa, 23),
            Classification: classification);
    }

    private static Ieee754Breakdown AnalyzeDouble64Bits(ulong bits)
    {
        var signBit = (int)((bits >> 63) & 1UL);
        var rawExp = (uint)((bits >> 52) & 0x7FFUL);
        var rawMantissa = bits & 0x000F_FFFF_FFFF_FFFFUL;

        string classification;
        int unbiasedExp;
        if (rawExp == 0x7FFu)
        {
            unbiasedExp = 1024;
            classification = rawMantissa != 0
                ? "NaN"
                : (signBit == 0 ? "+Infinity" : "-Infinity");
        }
        else if (rawExp == 0u)
        {
            if (rawMantissa == 0)
            {
                unbiasedExp = 0;
                classification = "Zero";
            }
            else
            {
                unbiasedExp = -1022;
                classification = "Subnormal";
            }
        }
        else
        {
            unbiasedExp = (int)rawExp - 1023;
            classification = "Normal";
        }

        return new Ieee754Breakdown(
            IsDouble: true,
            SignBit: signBit,
            RawExponent: rawExp,
            UnbiasedExponent: unbiasedExp,
            RawMantissa: rawMantissa,
            SignBits: signBit == 0 ? "0" : "1",
            ExponentBits: ToFixedBinary(rawExp, 11),
            MantissaBits: ToFixedBinary(rawMantissa, 52),
            Classification: classification);
    }

    private static void Reorder4ToBigEndian(ReadOnlySpan<byte> wire, ByteOrder4 order, Span<byte> be)
    {
        switch (order)
        {
            case ByteOrder4.AbcdBigEndian:
                be[0] = wire[0];
                be[1] = wire[1];
                be[2] = wire[2];
                be[3] = wire[3];
                break;
            case ByteOrder4.DcbaLittleEndian:
                be[0] = wire[3];
                be[1] = wire[2];
                be[2] = wire[1];
                be[3] = wire[0];
                break;
            case ByteOrder4.CdabWordSwapLe:
                be[0] = wire[2];
                be[1] = wire[3];
                be[2] = wire[0];
                be[3] = wire[1];
                break;
            case ByteOrder4.BadcByteSwapBe:
                be[0] = wire[1];
                be[1] = wire[0];
                be[2] = wire[3];
                be[3] = wire[2];
                break;
            default:
                throw new ArgumentOutOfRangeException(nameof(order), order, "不支持的 4 字节序");
        }
    }

    private static void Reorder4FromBigEndian(ReadOnlySpan<byte> be, ByteOrder4 order, Span<byte> wire)
    {
        switch (order)
        {
            case ByteOrder4.AbcdBigEndian:
                wire[0] = be[0];
                wire[1] = be[1];
                wire[2] = be[2];
                wire[3] = be[3];
                break;
            case ByteOrder4.DcbaLittleEndian:
                wire[0] = be[3];
                wire[1] = be[2];
                wire[2] = be[1];
                wire[3] = be[0];
                break;
            case ByteOrder4.CdabWordSwapLe:
                wire[0] = be[2];
                wire[1] = be[3];
                wire[2] = be[0];
                wire[3] = be[1];
                break;
            case ByteOrder4.BadcByteSwapBe:
                wire[0] = be[1];
                wire[1] = be[0];
                wire[2] = be[3];
                wire[3] = be[2];
                break;
            default:
                throw new ArgumentOutOfRangeException(nameof(order), order, "不支持的 4 字节序");
        }
    }

    private static void Reorder8ToBigEndian(ReadOnlySpan<byte> wire, ByteOrder8 order, Span<byte> be)
    {
        switch (order)
        {
            case ByteOrder8.BigEndian:
                wire.CopyTo(be);
                break;
            case ByteOrder8.LittleEndian:
                for (var i = 0; i < 8; i++)
                    be[i] = wire[7 - i];
                break;
            case ByteOrder8.WordSwapLe:
                // G H E F C D A B -> A B C D E F G H
                be[0] = wire[6];
                be[1] = wire[7];
                be[2] = wire[4];
                be[3] = wire[5];
                be[4] = wire[2];
                be[5] = wire[3];
                be[6] = wire[0];
                be[7] = wire[1];
                break;
            case ByteOrder8.DWordSwap:
                // E F G H A B C D -> A B C D E F G H
                be[0] = wire[4];
                be[1] = wire[5];
                be[2] = wire[6];
                be[3] = wire[7];
                be[4] = wire[0];
                be[5] = wire[1];
                be[6] = wire[2];
                be[7] = wire[3];
                break;
            default:
                throw new ArgumentOutOfRangeException(nameof(order), order, "不支持的 8 字节序");
        }
    }

    private static void Reorder8FromBigEndian(ReadOnlySpan<byte> be, ByteOrder8 order, Span<byte> wire)
    {
        switch (order)
        {
            case ByteOrder8.BigEndian:
                be.CopyTo(wire);
                break;
            case ByteOrder8.LittleEndian:
                for (var i = 0; i < 8; i++)
                    wire[i] = be[7 - i];
                break;
            case ByteOrder8.WordSwapLe:
                // A B C D E F G H -> G H E F C D A B
                wire[0] = be[6];
                wire[1] = be[7];
                wire[2] = be[4];
                wire[3] = be[5];
                wire[4] = be[2];
                wire[5] = be[3];
                wire[6] = be[0];
                wire[7] = be[1];
                break;
            case ByteOrder8.DWordSwap:
                // A B C D E F G H -> E F G H A B C D
                wire[0] = be[4];
                wire[1] = be[5];
                wire[2] = be[6];
                wire[3] = be[7];
                wire[4] = be[0];
                wire[5] = be[1];
                wire[6] = be[2];
                wire[7] = be[3];
                break;
            default:
                throw new ArgumentOutOfRangeException(nameof(order), order, "不支持的 8 字节序");
        }
    }

    private static string FormatFloat32(float value)
    {
        if (float.IsNaN(value)) return "NaN";
        if (float.IsPositiveInfinity(value)) return "+Infinity";
        if (float.IsNegativeInfinity(value)) return "-Infinity";
        if (BitConverter.SingleToUInt32Bits(value) == 0x8000_0000u) return "-0";
        return value.ToString("G", CultureInfo.InvariantCulture);
    }

    private static string FormatDouble64(double value)
    {
        if (double.IsNaN(value)) return "NaN";
        if (double.IsPositiveInfinity(value)) return "+Infinity";
        if (double.IsNegativeInfinity(value)) return "-Infinity";
        if (BitConverter.DoubleToUInt64Bits(value) == 0x8000_0000_0000_0000UL) return "-0";
        return value.ToString("G", CultureInfo.InvariantCulture);
    }

    private static string ToFixedBinary(ulong value, int bitCount)
    {
        var chars = new char[bitCount];
        for (var i = 0; i < bitCount; i++)
            chars[bitCount - 1 - i] = ((value >> i) & 1UL) != 0 ? '1' : '0';
        return new string(chars);
    }

    private static void ValidateLength(ReadOnlySpan<byte> bytes, int expected)
    {
        if (bytes.Length != expected)
            throw new ArgumentException($"输入字节长度必须恰好为 {expected} 字节（当前：{bytes.Length}）", nameof(bytes));
    }
}
