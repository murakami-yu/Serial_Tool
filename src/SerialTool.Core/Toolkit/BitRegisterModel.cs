using System.Buffers.Binary;
using System.Globalization;
using System.Text;

namespace SerialTool.Core.Toolkit;

/// <summary>寄存器位宽选项。</summary>
public enum BitWidth
{
    /// <summary>8 位（1 字节）。</summary>
    Bits8 = 8,

    /// <summary>16 位（2 字节）。</summary>
    Bits16 = 16,

    /// <summary>32 位（4 字节）。</summary>
    Bits32 = 32,

    /// <summary>64 位（8 字节）。</summary>
    Bits64 = 64,
}

/// <summary>寄存器位段提取结果。</summary>
/// <param name="HighBit">位段最高位索引（含，0-based）。</param>
/// <param name="LowBit">位段最低位索引（含，0-based）。</param>
/// <param name="Length">位段宽度（位）。</param>
/// <param name="Value">提取并右移对齐后的无符号整数值。</param>
/// <param name="HexValue">提取值的十六进制表示（带 0x 前缀）。</param>
/// <param name="BinValue">提取值的等宽二进制表示。</param>
/// <param name="MaskHex">位段在寄存器中的原位掩码（带 0x 前缀，按寄存器位宽补零）。</param>
/// <param name="CExpression">对应的 C 语言位段提取表达式，例如 <c>(val &gt;&gt; 4) &amp; 0xFU</c>。</param>
public sealed record BitFieldResult(
    int HighBit,
    int LowBit,
    int Length,
    ulong Value,
    string HexValue,
    string BinValue,
    string MaskHex,
    string CExpression)
{
    /// <summary>右移对齐后的位段宽度掩码（带 0x 前缀，例如 4 位为 <c>0xF</c>）。</summary>
    public string FieldMaskHex { get; init; } = string.Empty;
}

/// <summary>
/// 寄存器进制互转与位级操作纯算法模型：支持 8 / 16 / 32 / 64 位无符号及二补码有符号运算、
/// BIN / OCT / DEC / HEX 宽容解析与格式化、按位翻转/移位/字节序交换以及位段提取。
/// </summary>
public static class BitRegisterModel
{
    /// <summary>获取指定位宽的全 1 掩码。</summary>
    public static ulong GetMask(BitWidth width) => width switch
    {
        BitWidth.Bits8 => 0xFFUL,
        BitWidth.Bits16 => 0xFFFFUL,
        BitWidth.Bits32 => 0xFFFF_FFFFUL,
        BitWidth.Bits64 => 0xFFFF_FFFF_FFFF_FFFFUL,
        _ => throw new ArgumentOutOfRangeException(nameof(width), width, "不支持的寄存器位宽"),
    };

    /// <summary>按指定位宽截断原始无符号值。</summary>
    public static ulong Mask(ulong raw, BitWidth width) => raw & GetMask(width);

    /// <summary>按指定位宽对原始位模式执行二补码符号扩展。</summary>
    public static long ToSigned(ulong raw, BitWidth width) => width switch
    {
        BitWidth.Bits8 => (sbyte)(byte)raw,
        BitWidth.Bits16 => (short)(ushort)raw,
        BitWidth.Bits32 => (int)(uint)raw,
        BitWidth.Bits64 => unchecked((long)raw),
        _ => throw new ArgumentOutOfRangeException(nameof(width), width, "不支持的寄存器位宽"),
    };

    /// <summary>将有符号整数按指定位宽转换为二补码无符号位模式。</summary>
    public static ulong FromSigned(long signedValue, BitWidth width)
        => unchecked((ulong)signedValue) & GetMask(width);

    /// <summary>获取指定位宽下有符号二补码的合法取值闭区间。</summary>
    public static (long Min, long Max) GetSignedRange(BitWidth width) => width switch
    {
        BitWidth.Bits8 => (sbyte.MinValue, sbyte.MaxValue),
        BitWidth.Bits16 => (short.MinValue, short.MaxValue),
        BitWidth.Bits32 => (int.MinValue, int.MaxValue),
        BitWidth.Bits64 => (long.MinValue, long.MaxValue),
        _ => throw new ArgumentOutOfRangeException(nameof(width), width, "不支持的寄存器位宽"),
    };

    /// <summary>格式化为等宽二进制字符串（默认每 4 位以空格分组）。</summary>
    public static string FormatBin(ulong raw, BitWidth width, bool grouped = true)
    {
        var bits = ValidateWidthBits(width);
        var masked = raw & GetMask(width);
        var groups = bits / 4;
        var sb = new StringBuilder(grouped ? bits + groups - 1 : bits);
        for (var i = bits - 1; i >= 0; i--)
        {
            if (grouped && i != bits - 1 && (i + 1) % 4 == 0)
                sb.Append(' ');
            sb.Append(((masked >> i) & 1UL) != 0 ? '1' : '0');
        }

        return sb.ToString();
    }

    /// <summary>格式化为无符号八进制字符串。</summary>
    public static string FormatOct(ulong raw, BitWidth width)
    {
        var masked = raw & GetMask(width);
        if (masked == 0)
            return "0";

        Span<char> buf = stackalloc char[22];
        var idx = buf.Length;
        while (masked != 0)
        {
            buf[--idx] = (char)('0' + (int)(masked & 7UL));
            masked >>= 3;
        }

        return new string(buf[idx..]);
    }

    /// <summary>格式化为十进制字符串（支持无符号或二补码有符号）。</summary>
    public static string FormatDec(ulong raw, BitWidth width, bool signed = false)
    {
        if (signed)
            return ToSigned(raw, width).ToString(CultureInfo.InvariantCulture);
        return Mask(raw, width).ToString(CultureInfo.InvariantCulture);
    }

    /// <summary>格式化为大写十六进制字符串（默认按位宽补齐前导零）。</summary>
    public static string FormatHex(ulong raw, BitWidth width, bool withPrefix = false, bool padded = true)
    {
        var bits = ValidateWidthBits(width);
        var masked = raw & GetMask(width);
        var digits = padded
            ? masked.ToString($"X{bits / 4}", CultureInfo.InvariantCulture)
            : masked.ToString("X", CultureInfo.InvariantCulture);
        return withPrefix ? $"0x{digits}" : digits;
    }

    /// <summary>宽容解析二进制文本（允许空格、下划线与 <c>0b</c>/<c>0B</c> 前缀）。</summary>
    public static bool TryParseBin(string? text, BitWidth width, out ulong raw, out string? error)
    {
        raw = 0;
        error = null;
        var bits = ValidateWidthBits(width);
        if (string.IsNullOrWhiteSpace(text))
        {
            error = "二进制输入不能为空";
            return false;
        }

        var span = StripPrefix(text.AsSpan().Trim(), 'b', 'B');
        ulong acc = 0;
        var digitCount = 0;
        var significantBits = 0;

        for (var i = 0; i < span.Length; i++)
        {
            var c = span[i];
            if (c is ' ' or '_' or '\t')
                continue;

            if (c is not ('0' or '1'))
            {
                error = $"非法二进制字符 '{c}'（仅允许 0 / 1）";
                return false;
            }

            digitCount++;
            if (significantBits > 0 || c == '1')
            {
                significantBits++;
                if (significantBits > bits)
                {
                    error = $"二进制数值超出 {bits} 位范围";
                    return false;
                }
            }

            acc = (acc << 1) | (c == '1' ? 1UL : 0UL);
        }

        if (digitCount == 0)
        {
            error = "缺少有效二进制数字";
            return false;
        }

        raw = acc & GetMask(width);
        return true;
    }

    /// <summary>宽容解析八进制文本（允许空格、下划线与 <c>0o</c>/<c>0O</c> 前缀）。</summary>
    public static bool TryParseOct(string? text, BitWidth width, out ulong raw, out string? error)
    {
        raw = 0;
        error = null;
        var bits = ValidateWidthBits(width);
        var mask = GetMask(width);
        if (string.IsNullOrWhiteSpace(text))
        {
            error = "八进制输入不能为空";
            return false;
        }

        var span = StripPrefix(text.AsSpan().Trim(), 'o', 'O');
        ulong acc = 0;
        var digitCount = 0;

        for (var i = 0; i < span.Length; i++)
        {
            var c = span[i];
            if (c is ' ' or '_' or '\t')
                continue;

            if (c is < '0' or > '7')
            {
                error = $"非法八进制字符 '{c}'（仅允许 0-7）";
                return false;
            }

            digitCount++;
            var d = (ulong)(c - '0');
            if (acc > (ulong.MaxValue - d) / 8UL)
            {
                error = $"八进制数值超出 {bits} 位范围";
                return false;
            }

            acc = acc * 8UL + d;
            if (acc > mask)
            {
                error = $"八进制数值超出 {bits} 位范围（最大 0x{mask:X}）";
                return false;
            }
        }

        if (digitCount == 0)
        {
            error = "缺少有效八进制数字";
            return false;
        }

        raw = acc;
        return true;
    }

    /// <summary>宽容解析十进制文本（允许千分位逗号/下划线/空格，按无符号或有符号校验范围）。</summary>
    public static bool TryParseDec(string? text, BitWidth width, bool signed, out ulong raw, out string? error)
    {
        raw = 0;
        error = null;
        var bits = ValidateWidthBits(width);
        if (string.IsNullOrWhiteSpace(text))
        {
            error = "十进制输入不能为空";
            return false;
        }

        var cleaned = new StringBuilder(text.Length);
        var trimmed = text.Trim();
        for (var i = 0; i < trimmed.Length; i++)
        {
            var c = trimmed[i];
            if (c is '_' or ',' or ' ' or '\t')
                continue;
            cleaned.Append(c);
        }

        var normalized = cleaned.ToString();
        if (normalized.Length == 0 || normalized is "+" or "-")
        {
            error = "缺少有效十进制数字";
            return false;
        }

        if (signed)
        {
            var (min, max) = GetSignedRange(width);
            if (!long.TryParse(normalized, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out var sVal))
            {
                error = $"十进制数值格式无效或超出 {bits} 位有符号范围（{min} ~ {max}）";
                return false;
            }

            if (sVal < min || sVal > max)
            {
                error = $"十进制数值 {sVal} 超出 {bits} 位有符号范围（{min} ~ {max}）";
                return false;
            }

            raw = FromSigned(sVal, width);
            return true;
        }

        if (normalized[0] == '-')
        {
            error = "无符号模式下不支持负数（请切换至有符号模式）";
            return false;
        }

        var unsignedStr = normalized[0] == '+' ? normalized[1..] : normalized;
        var maxUnsigned = GetMask(width);
        if (!ulong.TryParse(unsignedStr, NumberStyles.None, CultureInfo.InvariantCulture, out var uVal))
        {
            error = $"十进制数值格式无效或超出 {bits} 位无符号范围（0 ~ {maxUnsigned}）";
            return false;
        }

        if (uVal > maxUnsigned)
        {
            error = $"十进制数值 {uVal} 超出 {bits} 位无符号范围（0 ~ {maxUnsigned}）";
            return false;
        }

        raw = uVal;
        return true;
    }

    /// <summary>宽容解析十六进制文本（允许空格、下划线与 <c>0x</c>/<c>0X</c> 前缀）。</summary>
    public static bool TryParseHex(string? text, BitWidth width, out ulong raw, out string? error)
    {
        raw = 0;
        error = null;
        var bits = ValidateWidthBits(width);
        var mask = GetMask(width);
        if (string.IsNullOrWhiteSpace(text))
        {
            error = "十六进制输入不能为空";
            return false;
        }

        var span = StripPrefix(text.AsSpan().Trim(), 'x', 'X');
        ulong acc = 0;
        var digitCount = 0;

        for (var i = 0; i < span.Length; i++)
        {
            var c = span[i];
            if (c is ' ' or '_' or '\t')
                continue;

            var d = c switch
            {
                >= '0' and <= '9' => c - '0',
                >= 'a' and <= 'f' => c - 'a' + 10,
                >= 'A' and <= 'F' => c - 'A' + 10,
                _ => -1,
            };

            if (d < 0)
            {
                error = $"非法十六进制字符 '{c}'（仅允许 0-9 / A-F）";
                return false;
            }

            digitCount++;
            if (acc > (ulong.MaxValue - (ulong)d) / 16UL)
            {
                error = $"十六进制数值超出 {bits} 位范围";
                return false;
            }

            acc = (acc << 4) | (uint)d;
            if (acc > mask)
            {
                error = $"十六进制数值超出 {bits} 位范围（最大 0x{mask:X}）";
                return false;
            }
        }

        if (digitCount == 0)
        {
            error = "缺少有效十六进制数字";
            return false;
        }

        raw = acc;
        return true;
    }

    /// <summary>读取指定位索引的状态（true 表示 1，false 表示 0）。</summary>
    public static bool GetBit(ulong raw, int bitIndex, BitWidth width)
    {
        ValidateBitIndex(bitIndex, width);
        return ((raw >> bitIndex) & 1UL) != 0;
    }

    /// <summary>翻转指定位索引（0 ↔ 1）并按当前位宽掩码返回。</summary>
    public static ulong FlipBit(ulong raw, int bitIndex, BitWidth width)
    {
        ValidateBitIndex(bitIndex, width);
        return (raw ^ (1UL << bitIndex)) & GetMask(width);
    }

    /// <summary>将指定位索引设置为 1 或 0 并按当前位宽掩码返回。</summary>
    public static ulong SetBit(ulong raw, int bitIndex, bool value, BitWidth width)
    {
        ValidateBitIndex(bitIndex, width);
        var bit = 1UL << bitIndex;
        var updated = value ? (raw | bit) : (raw & ~bit);
        return updated & GetMask(width);
    }

    /// <summary>清零全部位（返回 0）。</summary>
    public static ulong ClearAll() => 0UL;

    /// <summary>将当前位宽内全部位置 1。</summary>
    public static ulong SetAll(BitWidth width) => GetMask(width);

    /// <summary>按当前位宽执行按位取反（~）。</summary>
    public static ulong BitwiseNot(ulong raw, BitWidth width) => (~raw) & GetMask(width);

    /// <summary>按当前位宽执行逻辑左移。</summary>
    public static ulong ShiftLeft(ulong raw, BitWidth width, int count = 1)
    {
        if (count < 0)
            throw new ArgumentOutOfRangeException(nameof(count), count, "移位位数不能为负数");

        var bits = ValidateWidthBits(width);
        if (count >= bits)
            return 0UL;

        return ((raw & GetMask(width)) << count) & GetMask(width);
    }

    /// <summary>按当前位宽执行逻辑右移（高位补 0）。</summary>
    public static ulong ShiftRightLogical(ulong raw, BitWidth width, int count = 1)
    {
        if (count < 0)
            throw new ArgumentOutOfRangeException(nameof(count), count, "移位位数不能为负数");

        var bits = ValidateWidthBits(width);
        if (count >= bits)
            return 0UL;

        return (raw & GetMask(width)) >> count;
    }

    /// <summary>在选定位宽内执行字节序翻转（8 位保持不变，16/32/64 位按字节反转）。</summary>
    public static ulong EndianSwap(ulong raw, BitWidth width) => width switch
    {
        BitWidth.Bits8 => raw & 0xFFUL,
        BitWidth.Bits16 => BinaryPrimitives.ReverseEndianness((ushort)raw),
        BitWidth.Bits32 => BinaryPrimitives.ReverseEndianness((uint)raw),
        BitWidth.Bits64 => BinaryPrimitives.ReverseEndianness(raw),
        _ => throw new ArgumentOutOfRangeException(nameof(width), width, "不支持的寄存器位宽"),
    };

    /// <summary>
    /// 提取寄存器位段 <c>[highBit:lowBit]</c>（含两端），返回提取值、掩码与 C 位提取表达式；
    /// 索引非法时抛出 <see cref="ArgumentOutOfRangeException"/>。
    /// </summary>
    public static BitFieldResult ExtractBitField(ulong raw, BitWidth width, int highBit, int lowBit)
    {
        if (!TryExtractBitField(raw, width, highBit, lowBit, out var result, out var error) || result is null)
            throw new ArgumentOutOfRangeException(nameof(highBit), error ?? "位段范围无效");
        return result;
    }

    /// <summary>尝试提取寄存器位段 <c>[highBit:lowBit]</c>，范围非法时返回中文诊断。</summary>
    public static bool TryExtractBitField(
        ulong raw,
        BitWidth width,
        int highBit,
        int lowBit,
        out BitFieldResult? result,
        out string? error)
    {
        var bits = ValidateWidthBits(width);
        var maxBit = bits - 1;
        if (lowBit < 0 || lowBit > maxBit || highBit < 0 || highBit > maxBit)
        {
            result = null;
            error = $"位索引超出 {bits} 位寄存器范围（有效范围：0 ~ {maxBit}）";
            return false;
        }

        if (highBit < lowBit)
        {
            result = null;
            error = $"高位索引（{highBit}）不能小于低位索引（{lowBit}）";
            return false;
        }

        var length = highBit - lowBit + 1;
        var fieldMask = length == 64 ? ulong.MaxValue : ((1UL << length) - 1UL);
        var registerMask = (fieldMask << lowBit) & GetMask(width);
        var value = ((raw & GetMask(width)) >> lowBit) & fieldMask;

        var valueHexDigits = (length + 3) / 4;
        var hexValue = $"0x{value.ToString($"X{valueHexDigits}", CultureInfo.InvariantCulture)}";

        var binChars = new char[length];
        for (var i = 0; i < length; i++)
            binChars[length - 1 - i] = ((value >> i) & 1UL) != 0 ? '1' : '0';
        var binValue = new string(binChars);

        var maskHex = $"0x{registerMask.ToString($"X{bits / 4}", CultureInfo.InvariantCulture)}";
        var fieldMaskHex = $"0x{fieldMask.ToString("X", CultureInfo.InvariantCulture)}";
        var suffix = width == BitWidth.Bits64 ? "ULL" : "U";
        var cExpression = lowBit == 0
            ? $"val & {fieldMaskHex}{suffix}"
            : $"(val >> {lowBit}) & {fieldMaskHex}{suffix}";

        result = new BitFieldResult(
            HighBit: highBit,
            LowBit: lowBit,
            Length: length,
            Value: value,
            HexValue: hexValue,
            BinValue: binValue,
            MaskHex: maskHex,
            CExpression: cExpression)
        {
            FieldMaskHex = fieldMaskHex,
        };
        error = null;
        return true;
    }

    private static ReadOnlySpan<char> StripPrefix(ReadOnlySpan<char> span, char lower, char upper)
    {
        if (span.Length >= 2 && span[0] == '0' && (span[1] == lower || span[1] == upper))
            return span[2..];
        return span;
    }

    private static int ValidateWidthBits(BitWidth width) => width switch
    {
        BitWidth.Bits8 => 8,
        BitWidth.Bits16 => 16,
        BitWidth.Bits32 => 32,
        BitWidth.Bits64 => 64,
        _ => throw new ArgumentOutOfRangeException(nameof(width), width, "不支持的寄存器位宽"),
    };

    private static void ValidateBitIndex(int bitIndex, BitWidth width)
    {
        var bits = ValidateWidthBits(width);
        if ((uint)bitIndex >= (uint)bits)
            throw new ArgumentOutOfRangeException(nameof(bitIndex), bitIndex, $"位索引必须在 0 ~ {bits - 1} 之间");
    }
}
