namespace SerialTool.Core;

/// <summary>HEX / ASCII 数据转换工具（发送解析与接收显示共用）。</summary>
public static class Hex
{
    /// <summary>
    /// 宽容解析 HEX 文本：容忍空格/换行/逗号/横线/冒号分隔；
    /// 空文本解析为空数组；奇数位或非法字符返回 false。
    /// </summary>
    public static bool TryParse(string? text, out byte[] bytes)
        => TryParse(text, out bytes, out _);

    /// <summary>
    /// 宽容解析 HEX 文本并返回详细中文诊断（含 1-based 出错字符位点）：
    /// 容忍空格/换行/逗号/横线/冒号分隔；空文本或仅分隔符解析为空数组（error 为 null）。
    /// </summary>
    public static bool TryParse(string? input, out byte[] bytes, out string? error)
    {
        bytes = Array.Empty<byte>();
        error = null;
        if (string.IsNullOrEmpty(input)) return true;

        var hexCount = 0;
        var lastHexPos = 0;
        for (var i = 0; i < input.Length; i++)
        {
            var c = input[i];
            if (IsSeparator(c)) continue;
            if (HexVal(c) < 0)
            {
                var pos = i + 1;
                var display = char.IsControl(c) ? $"U+{(int)c:X4}" : $"'{c}'";
                error = $"第 {pos} 个字符 {display} 不是合法十六进制字符（0-9/A-F）";
                return false;
            }
            hexCount++;
            lastHexPos = i + 1;
        }

        if (hexCount == 0) return true;
        if ((hexCount & 1) != 0)
        {
            error = $"第 {lastHexPos} 个字符处为奇数个十六进制位（共 {hexCount} 位，需成对输入）";
            return false;
        }

        var result = new byte[hexCount / 2];
        var bi = 0;
        var high = -1;
        for (var i = 0; i < input.Length; i++)
        {
            var c = input[i];
            if (IsSeparator(c)) continue;
            var v = HexVal(c);
            if (high < 0)
            {
                high = v;
            }
            else
            {
                result[bi++] = (byte)((high << 4) | v);
                high = -1;
            }
        }

        bytes = result;
        return true;
    }

    private static bool IsSeparator(char c)
        => char.IsWhiteSpace(c) || c is ',' or '-' or ':';

    private static int HexVal(char c) => c switch
    {
        >= '0' and <= '9' => c - '0',
        >= 'a' and <= 'f' => c - 'a' + 10,
        >= 'A' and <= 'F' => c - 'A' + 10,
        _ => -1,
    };

    /// <summary>编码为 "AA 55 01" 形式（大写、空格分隔）。</summary>
    public static string Encode(ReadOnlySpan<byte> data)
    {
        if (data.Length == 0) return string.Empty;
        var chars = new char[data.Length * 3 - 1];
        const string digits = "0123456789ABCDEF";
        for (var i = 0; i < data.Length; i++)
        {
            var b = data[i];
            chars[i * 3] = digits[b >> 4];
            chars[i * 3 + 1] = digits[b & 0x0F];
            if (i < data.Length - 1) chars[i * 3 + 2] = ' ';
        }
        return new string(chars);
    }

    /// <summary>按可打印 ASCII 显示，不可见字符（0x20-0x7E 之外）显示为 '.'。</summary>
    public static string ToAscii(ReadOnlySpan<byte> data)
    {
        if (data.Length == 0) return string.Empty;
        var chars = new char[data.Length];
        for (var i = 0; i < data.Length; i++)
            chars[i] = data[i] is >= 0x20 and < 0x7F ? (char)data[i] : '.';
        return new string(chars);
    }
}
