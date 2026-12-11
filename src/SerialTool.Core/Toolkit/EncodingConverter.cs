using System.Runtime.CompilerServices;
using System.Text;

namespace SerialTool.Core.Toolkit;

/// <summary>编码互转工具支持的文本字符集。</summary>
public enum TextEncodingKind
{
    /// <summary>7 位 ASCII 编码（超出 0x7F 替换为 '?'）。</summary>
    Ascii = 0,

    /// <summary>无 BOM 的 UTF-8 编码。</summary>
    Utf8 = 1,

    /// <summary>简体中文 GBK（CP936）编码。</summary>
    Gbk = 2,
}

/// <summary>HEX 多格式输出样式。</summary>
public enum HexOutputFormat
{
    /// <summary>空格分隔大写 HEX，例如 <c>AA 55</c>。</summary>
    SpacedHex = 0,

    /// <summary>紧凑大写 HEX，例如 <c>AA55</c>。</summary>
    CompactHex = 1,

    /// <summary>带 0x 前缀与逗号分隔，例如 <c>0xAA, 0x55</c>。</summary>
    Prefix0x = 2,

    /// <summary>C 语言字节数组声明，例如 <c>const uint8_t data[2] = { 0xAA, 0x55 };</c>。</summary>
    CArray = 3,

    /// <summary>C 字符串转义序列（可打印 ASCII 与常见控制转义可读，其余输出 <c>\xHH</c>）。</summary>
    CEscape = 4,
}

/// <summary>
/// 编码互转纯算法引擎：支持 ASCII / UTF-8 / GBK 文本与字节互转、宽容 HEX 解析（兼容 C 数组与注释）、
/// 多格式 HEX 导出、C 字符串反转义以及 Base64 编解码。
/// </summary>
public static class EncodingConverter
{
    private static readonly Encoding Utf8NoBom = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: false);
    private static readonly Encoding GbkEncoding;

    static EncodingConverter()
    {
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
        GbkEncoding = Encoding.GetEncoding("GBK");
    }

    /// <summary>获取指定文本编码枚举对应的 <see cref="Encoding"/> 实例。</summary>
    public static Encoding GetEncoding(TextEncodingKind kind) => kind switch
    {
        TextEncodingKind.Ascii => Encoding.ASCII,
        TextEncodingKind.Utf8 => Utf8NoBom,
        TextEncodingKind.Gbk => GbkEncoding,
        _ => throw new ArgumentOutOfRangeException(nameof(kind), kind, "不支持的文本编码类型"),
    };

    /// <summary>将文本按指定字符集编码为字节数组；空或 null 返回空数组。</summary>
    public static byte[] TextToBytes(string? text, TextEncodingKind encoding)
    {
        if (string.IsNullOrEmpty(text))
            return Array.Empty<byte>();
        return GetEncoding(encoding).GetBytes(text);
    }

    /// <summary>
    /// 将字节序列按指定字符集解码为文本。
    /// 当 <paramref name="replaceControlChars"/> 为 true 时，将不可见控制字符（保留 \r、\n、\t）及无效替换符 U+FFFD 替换为 '.'。
    /// </summary>
    public static string BytesToText(ReadOnlySpan<byte> data, TextEncodingKind encoding, bool replaceControlChars = false)
    {
        if (data.IsEmpty)
            return string.Empty;

        var decoded = GetEncoding(encoding).GetString(data);
        if (!replaceControlChars)
            return decoded;

        return SanitizeForPreview(decoded, preserveNewlines: true);
    }

    /// <summary>生成可打印预览文本，控制字符（可选保留换行与制表符）及无效替换符 U+FFFD 显示为 '.'。</summary>
    public static string BytesToPrintablePreview(ReadOnlySpan<byte> data, TextEncodingKind encoding, bool preserveNewlines = true)
    {
        if (data.IsEmpty)
            return string.Empty;

        var decoded = GetEncoding(encoding).GetString(data);
        return SanitizeForPreview(decoded, preserveNewlines);
    }

    /// <summary>将字节序列格式化为指定样式的 HEX 或 C 代码字符串。</summary>
    public static string FormatBytes(ReadOnlySpan<byte> data, HexOutputFormat format) => format switch
    {
        HexOutputFormat.SpacedHex => Hex.Encode(data),
        HexOutputFormat.CompactHex => data.IsEmpty ? string.Empty : Convert.ToHexString(data),
        HexOutputFormat.Prefix0x => FormatPrefix0x(data),
        HexOutputFormat.CArray => FormatCArray(data),
        HexOutputFormat.CEscape => FormatCEscape(data),
        _ => throw new ArgumentOutOfRangeException(nameof(format), format, "不支持的 HEX 输出格式"),
    };

    /// <summary>将字节序列格式化为 C 语言 <c>const uint8_t</c> 数组定义。</summary>
    public static string FormatCArray(ReadOnlySpan<byte> data, string variableName = "data")
    {
        var name = string.IsNullOrWhiteSpace(variableName) ? "data" : variableName.Trim();
        if (data.IsEmpty)
            return $"const uint8_t {name}[0] = {{}};";

        var sb = new StringBuilder(32 + data.Length * 6);
        sb.Append("const uint8_t ").Append(name).Append('[').Append(data.Length).Append("] = { ");
        AppendPrefix0xList(sb, data);
        sb.Append(" };");
        return sb.ToString();
    }

    /// <summary>
    /// 宽容解析 HEX 文本：兼容空格、换行、逗号、冒号、横线、分号、0x/0X 前缀、
    /// C 数组包装（如 <c>const uint8_t data[2] = { 0xAA, 0x55 };</c>）以及 C 单行/块注释（<c>//</c> 与 <c>/* */</c>）。
    /// 空文本或仅含空白/注释返回 true 且输出空数组。
    /// </summary>
    public static bool TryParseHex(string? input, out byte[] bytes)
        => TryParseHex(input, out bytes, out _);

    /// <summary>
    /// 宽容解析 HEX 文本并返回清晰中文错误诊断。
    /// </summary>
    public static bool TryParseHex(string? input, out byte[] bytes, out string? error)
    {
        bytes = Array.Empty<byte>();
        error = null;
        if (string.IsNullOrWhiteSpace(input))
            return true;

        // 1. 剥离 C 风格 // 与 /* */ 注释
        if (!TryStripCComments(input, out var uncommented, out error))
            return false;

        var body = uncommented.AsSpan().Trim();
        if (body.IsEmpty)
            return true;

        // 2. 剥离可选的 C / C# 数组声明包装（例如 const uint8_t data[N] = { ... }; 或 { ... };）
        if (!TryUnwrapCArray(body, out body, out error))
            return false;

        if (body.IsEmpty)
            return true;

        // 3. 按分隔符拆分为记号并逐个解析
        var result = new List<byte>(Math.Max(16, body.Length / 2));
        var i = 0;
        while (i < body.Length)
        {
            while (i < body.Length && IsHexTokenSeparator(body[i]))
                i++;
            if (i >= body.Length)
                break;

            var start = i;
            while (i < body.Length && !IsHexTokenSeparator(body[i]))
                i++;

            var token = body[start..i];
            var hasPrefix = token.Length >= 2 && token[0] == '0' && token[1] is 'x' or 'X';
            var digits = hasPrefix ? token[2..] : token;

            if (hasPrefix && digits.IsEmpty)
            {
                error = $"存在不完整的十六进制前缀 \"{token.ToString()}\"，缺少十六进制数字";
                return false;
            }

            for (var k = 0; k < digits.Length; k++)
            {
                var c = digits[k];
                if (HexVal(c) < 0)
                {
                    var display = char.IsControl(c) ? $"U+{(int)c:X4}" : $"'{c}'";
                    error = $"非法十六进制标记 \"{token.ToString()}\"：包含非法字符 {display}（仅允许 0-9 / A-F）";
                    return false;
                }
            }

            if (hasPrefix && digits.Length == 1)
            {
                // C 数组中常见的单数字 0x 字节字面量，如 0x0、0xA
                result.Add((byte)HexVal(digits[0]));
                continue;
            }

            if ((digits.Length & 1) != 0)
            {
                error = $"标记 \"{token.ToString()}\" 包含奇数个十六进制位（共 {digits.Length} 位，需成对输入）";
                return false;
            }

            for (var k = 0; k < digits.Length; k += 2)
            {
                var hi = HexVal(digits[k]);
                var lo = HexVal(digits[k + 1]);
                result.Add((byte)((hi << 4) | lo));
            }
        }

        bytes = result.Count == 0 ? Array.Empty<byte>() : result.ToArray();
        return true;
    }

    /// <summary>将字节序列编码为标准 Base64 字符串；空序列返回空字符串。</summary>
    public static string BytesToBase64(ReadOnlySpan<byte> data)
        => data.IsEmpty ? string.Empty : Convert.ToBase64String(data);

    /// <summary>宽容解码 Base64 文本（忽略空格与换行）；失败时返回清晰中文错误说明。</summary>
    public static bool TryBase64ToBytes(string? base64, out byte[] bytes, out string? error)
    {
        bytes = Array.Empty<byte>();
        error = null;
        if (string.IsNullOrWhiteSpace(base64))
            return true;

        var sb = new StringBuilder(base64.Length);
        for (var i = 0; i < base64.Length; i++)
        {
            var c = base64[i];
            if (!char.IsWhiteSpace(c))
                sb.Append(c);
        }

        if (sb.Length == 0)
            return true;

        var compact = sb.ToString();
        if ((compact.Length & 3) != 0)
        {
            error = $"Base64 长度无效（有效字符共 {compact.Length} 个，应为 4 的倍数）";
            return false;
        }

        try
        {
            bytes = Convert.FromBase64String(compact);
            return true;
        }
        catch (FormatException)
        {
            error = "Base64 格式无效：包含非法字符或填充符 '=' 位置错误";
            return false;
        }
    }

    /// <summary>
    /// 解析 C 风格转义字符串为字节数组（支持 <c>\r</c>、<c>\n</c>、<c>\t</c>、<c>\0</c>、<c>\\</c>、<c>\"</c>、<c>\'</c>、<c>\xHH</c>），
    /// 普通文本字符按 <paramref name="encoding"/> 编码；格式错误时抛出 <see cref="FormatException"/>。
    /// </summary>
    public static byte[] UnescapeCString(string? input, TextEncodingKind encoding = TextEncodingKind.Utf8)
    {
        if (!TryUnescapeCString(input, out var bytes, out var error, encoding))
            throw new FormatException(error ?? "C 转义字符串格式无效");
        return bytes;
    }

    /// <summary>
    /// 尝试解析 C 风格转义字符串为字节数组（支持 <c>\r</c>、<c>\n</c>、<c>\t</c>、<c>\0</c>、<c>\\</c>、<c>\"</c>、<c>\'</c>、<c>\xHH</c>），
    /// 失败时返回中文错误诊断。
    /// </summary>
    public static bool TryUnescapeCString(
        string? input,
        out byte[] bytes,
        out string? error,
        TextEncodingKind encoding = TextEncodingKind.Utf8)
    {
        bytes = Array.Empty<byte>();
        error = null;
        if (string.IsNullOrEmpty(input))
            return true;

        var enc = GetEncoding(encoding);
        var result = new List<byte>(input.Length);
        var literalStart = 0;

        void FlushLiteral(int endExclusive)
        {
            if (endExclusive <= literalStart)
                return;
            var slice = input.AsSpan(literalStart, endExclusive - literalStart);
            var byteCount = enc.GetByteCount(slice);
            if (byteCount == 0)
                return;
            var chunk = new byte[byteCount];
            enc.GetBytes(slice, chunk);
            result.AddRange(chunk);
        }

        var i = 0;
        while (i < input.Length)
        {
            if (input[i] != '\\')
            {
                i++;
                continue;
            }

            FlushLiteral(i);

            if (i + 1 >= input.Length)
            {
                error = $"第 {i + 1} 个字符处存在未闭合的反斜杠转义符 '\\'";
                return false;
            }

            var next = input[i + 1];
            switch (next)
            {
                case 'r':
                    result.Add((byte)'\r');
                    i += 2;
                    break;
                case 'n':
                    result.Add((byte)'\n');
                    i += 2;
                    break;
                case 't':
                    result.Add((byte)'\t');
                    i += 2;
                    break;
                case '0':
                    result.Add(0x00);
                    i += 2;
                    break;
                case '\\':
                    result.Add((byte)'\\');
                    i += 2;
                    break;
                case '"':
                    result.Add((byte)'"');
                    i += 2;
                    break;
                case '\'':
                    result.Add((byte)'\'');
                    i += 2;
                    break;
                case 'x':
                case 'X':
                    if (i + 3 >= input.Length)
                    {
                        error = $"第 {i + 1} 个字符处的 \\{next} 转义需要 2 位十六进制数字";
                        return false;
                    }

                    var hi = HexVal(input[i + 2]);
                    var lo = HexVal(input[i + 3]);
                    if (hi < 0 || lo < 0)
                    {
                        error = $"第 {i + 1} 个字符处的转义序列 \"\\{next}{input[i + 2]}{input[i + 3]}\" 不是合法的两位十六进制字节";
                        return false;
                    }

                    result.Add((byte)((hi << 4) | lo));
                    i += 4;
                    break;
                default:
                    error = $"第 {i + 1} 个字符处存在不支持的转义序列 \"\\{next}\"";
                    return false;
            }

            literalStart = i;
        }

        FlushLiteral(input.Length);
        bytes = result.Count == 0 ? Array.Empty<byte>() : result.ToArray();
        return true;
    }

    private static string FormatPrefix0x(ReadOnlySpan<byte> data)
    {
        if (data.IsEmpty)
            return string.Empty;

        var sb = new StringBuilder(data.Length * 6);
        AppendPrefix0xList(sb, data);
        return sb.ToString();
    }

    private static void AppendPrefix0xList(StringBuilder sb, ReadOnlySpan<byte> data)
    {
        const string hexDigits = "0123456789ABCDEF";
        for (var i = 0; i < data.Length; i++)
        {
            if (i > 0)
                sb.Append(", ");
            var b = data[i];
            sb.Append("0x");
            sb.Append(hexDigits[b >> 4]);
            sb.Append(hexDigits[b & 0x0F]);
        }
    }

    private static string FormatCEscape(ReadOnlySpan<byte> data)
    {
        if (data.IsEmpty)
            return string.Empty;

        const string hexDigits = "0123456789ABCDEF";
        var sb = new StringBuilder(data.Length * 4);
        for (var i = 0; i < data.Length; i++)
        {
            var b = data[i];
            switch (b)
            {
                case 0x00:
                    sb.Append("\\0");
                    break;
                case 0x09:
                    sb.Append("\\t");
                    break;
                case 0x0A:
                    sb.Append("\\n");
                    break;
                case 0x0D:
                    sb.Append("\\r");
                    break;
                case 0x22:
                    sb.Append("\\\"");
                    break;
                case 0x5C:
                    sb.Append("\\\\");
                    break;
                case >= 0x20 and <= 0x7E:
                    sb.Append((char)b);
                    break;
                default:
                    sb.Append("\\x");
                    sb.Append(hexDigits[b >> 4]);
                    sb.Append(hexDigits[b & 0x0F]);
                    break;
            }
        }

        return sb.ToString();
    }

    private static string SanitizeForPreview(string decoded, bool preserveNewlines)
    {
        var sb = new StringBuilder(decoded.Length);
        for (var i = 0; i < decoded.Length; i++)
        {
            var c = decoded[i];
            if (preserveNewlines && c is '\r' or '\n' or '\t')
                sb.Append(c);
            else if (char.IsControl(c) || c == '\uFFFD')
                sb.Append('.');
            else
                sb.Append(c);
        }

        return sb.ToString();
    }

    private static bool TryStripCComments(string input, out string result, out string? error)
    {
        error = null;
        if (!input.Contains("//", StringComparison.Ordinal) && !input.Contains("/*", StringComparison.Ordinal))
        {
            result = input;
            return true;
        }

        var sb = new StringBuilder(input.Length);
        var i = 0;
        while (i < input.Length)
        {
            if (i + 1 < input.Length && input[i] == '/' && input[i + 1] == '/')
            {
                i += 2;
                while (i < input.Length && input[i] is not ('\r' or '\n'))
                    i++;
                sb.Append(' ');
                continue;
            }

            if (i + 1 < input.Length && input[i] == '/' && input[i + 1] == '*')
            {
                var closeIdx = input.IndexOf("*/", i + 2, StringComparison.Ordinal);
                if (closeIdx < 0)
                {
                    result = string.Empty;
                    error = $"第 {i + 1} 个字符处的块注释 /* 未闭合（缺少 */）";
                    return false;
                }

                sb.Append(' ');
                i = closeIdx + 2;
                continue;
            }

            sb.Append(input[i]);
            i++;
        }

        result = sb.ToString();
        return true;
    }

    private static bool TryUnwrapCArray(ReadOnlySpan<char> input, out ReadOnlySpan<char> inner, out string? error)
    {
        error = null;
        inner = input;

        var firstOpen = input.IndexOf('{');
        var lastClose = input.LastIndexOf('}');

        if (firstOpen < 0 && lastClose < 0)
            return true;

        if (firstOpen < 0 || lastClose < 0 || lastClose < firstOpen)
        {
            error = firstOpen >= 0 ? "花括号未闭合（缺少 '}'）" : "存在多余的闭合花括号 '}'";
            return false;
        }

        // 检查闭合花括号之后仅允许空白与分号
        var suffix = input[(lastClose + 1)..].Trim();
        for (var i = 0; i < suffix.Length; i++)
        {
            if (suffix[i] is not (';' or ' ' or '\t' or '\r' or '\n'))
            {
                error = $"花括号后存在无法识别的尾随文本 \"{suffix.ToString()}\"";
                return false;
            }
        }

        // 检查首个 '{' 之前：为空，或为合法的 C/C# 数组声明头（含 '='）
        var prefix = input[..firstOpen].Trim();
        if (!prefix.IsEmpty)
        {
            var eqIdx = prefix.IndexOf('=');
            if (eqIdx < 0)
            {
                error = $"花括号前存在无效前缀 \"{prefix.ToString()}\"（如需 C 数组格式请包含 '=' 声明头）";
                return false;
            }

            var decl = prefix[..eqIdx].Trim();
            if (decl.IsEmpty)
            {
                error = "数组声明缺少变量名";
                return false;
            }

            for (var i = 0; i < decl.Length; i++)
            {
                var c = decl[i];
                if (!char.IsLetterOrDigit(c) && c is not ('_' or ' ' or '\t' or '\r' or '\n' or '[' or ']' or '*'))
                {
                    error = $"数组声明头包含非法字符 '{c}'";
                    return false;
                }
            }
        }

        inner = input[(firstOpen + 1)..lastClose].Trim();
        return true;
    }

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static bool IsHexTokenSeparator(char c)
        => c is ' ' or '\t' or '\r' or '\n' or '\v' or '\f' or ',' or ':' or '-' or ';' or '{' or '}'
           || (c > 0x7F && char.IsWhiteSpace(c));

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    private static int HexVal(char c) => c switch
    {
        >= '0' and <= '9' => c - '0',
        >= 'a' and <= 'f' => c - 'a' + 10,
        >= 'A' and <= 'F' => c - 'A' + 10,
        _ => -1,
    };
}
