using System.Globalization;

namespace SerialTool.Core.Toolkit;

/// <summary>ASCII 速查表筛选模式。</summary>
public enum AsciiFilterMode
{
    /// <summary>全部 128 个字符（0x00..0x7F）。</summary>
    All = 0,

    /// <summary>仅控制字符（0x00..0x1F 与 0x7F，共 33 个）。</summary>
    ControlOnly = 1,

    /// <summary>仅可打印字符（0x20..0x7E，共 95 个）。</summary>
    PrintableOnly = 2,
}

/// <summary>ASCII 码表条目（覆盖 0x00..0x7F）。</summary>
public sealed record AsciiEntry(
    byte Code,
    string Dec,
    string Hex,
    string Bin,
    string Symbol,
    string CEscape,
    string DescriptionZh,
    bool IsControl)
{
    /// <summary>不含 0x 前缀的大写双位十六进制字节表示（如 <c>0D</c>）。</summary>
    public string HexByte => $"{Code:X2}";
}

/// <summary>标准 7-bit ASCII 码表静态数据与多维度实时检索工具（0x00..0x7F，共 128 项）。</summary>
public static class AsciiTableData
{
    /// <summary>完整 128 项 ASCII 码表（0x00..0x7F，按编码升序）。</summary>
    public static IReadOnlyList<AsciiEntry> All { get; } = BuildTable();

    /// <summary>仅控制字符列表（33 项：0x00..0x1F 与 0x7F）。</summary>
    public static IReadOnlyList<AsciiEntry> Controls { get; } = All.Where(static e => e.IsControl).ToArray();

    /// <summary>仅可打印字符列表（95 项：0x20..0x7E）。</summary>
    public static IReadOnlyList<AsciiEntry> Printables { get; } = All.Where(static e => !e.IsControl).ToArray();

    /// <summary>
    /// 按筛选模式与关键字检索 ASCII 条目。
    /// 支持匹配十进制、十六进制（如 <c>0x0D</c>、<c>0D</c>、<c>0xD</c>）、二进制、助记符/字符、C 转义序列及中文说明。
    /// </summary>
    public static IReadOnlyList<AsciiEntry> Filter(string? query, AsciiFilterMode mode = AsciiFilterMode.All)
    {
        var source = mode switch
        {
            AsciiFilterMode.ControlOnly => Controls,
            AsciiFilterMode.PrintableOnly => Printables,
            _ => All,
        };

        if (string.IsNullOrEmpty(query))
            return source;

        // 单个空格视为精确搜索 0x20 (SP)
        if (query == " ")
            return source.Where(static e => e.Code == 0x20).ToArray();

        var q = query.Trim();
        if (q.Length == 0)
            return source;

        byte? parsedHexCode = null;
        if (q.StartsWith("0x", StringComparison.OrdinalIgnoreCase) && q.Length > 2 && q.Length <= 4)
        {
            if (byte.TryParse(q.AsSpan(2), NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var b) && b <= 0x7F)
                parsedHexCode = b;
        }

        var result = new List<AsciiEntry>(source.Count);
        for (var i = 0; i < source.Count; i++)
        {
            var e = source[i];
            if (parsedHexCode.HasValue && e.Code == parsedHexCode.Value)
            {
                result.Add(e);
                continue;
            }

            if (e.Dec.Contains(q, StringComparison.OrdinalIgnoreCase)
                || e.Hex.Contains(q, StringComparison.OrdinalIgnoreCase)
                || e.Bin.Contains(q, StringComparison.OrdinalIgnoreCase)
                || e.Symbol.Contains(q, StringComparison.OrdinalIgnoreCase)
                || e.CEscape.Contains(q, StringComparison.OrdinalIgnoreCase)
                || e.DescriptionZh.Contains(q, StringComparison.OrdinalIgnoreCase))
            {
                result.Add(e);
            }
        }

        return result;
    }

    private static AsciiEntry[] BuildTable()
    {
        var items = new AsciiEntry[128];
        for (var code = 0; code < 128; code++)
        {
            var b = (byte)code;
            var dec = code.ToString(CultureInfo.InvariantCulture);
            var hex = $"0x{code:X2}";
            var bin = Convert.ToString(code, 2).PadLeft(8, '0');
            var (symbol, cEscape, descZh, isControl) = Describe(b);
            items[code] = new AsciiEntry(b, dec, hex, bin, symbol, cEscape, descZh, isControl);
        }

        return items;
    }

    private static (string Symbol, string CEscape, string DescZh, bool IsControl) Describe(byte code) => code switch
    {
        0x00 => ("NUL", @"\0", "NUL — 空字符（字符串终止符）", true),
        0x01 => ("SOH", @"\x01", "SOH — 标题开始", true),
        0x02 => ("STX", @"\x02", "STX — 正文开始", true),
        0x03 => ("ETX", @"\x03", "ETX — 正文结束（Ctrl+C 中断）", true),
        0x04 => ("EOT", @"\x04", "EOT — 传输结束（Ctrl+D）", true),
        0x05 => ("ENQ", @"\x05", "ENQ — 询问请求", true),
        0x06 => ("ACK", @"\x06", "ACK — 确认应答", true),
        0x07 => ("BEL", @"\a", "BEL — 响铃警报", true),
        0x08 => ("BS", @"\b", "BS — 退格", true),
        0x09 => ("HT", @"\t", "HT — 水平制表符 (TAB)", true),
        0x0A => ("LF", @"\n", "LF — 换行", true),
        0x0B => ("VT", @"\v", "VT — 垂直制表符", true),
        0x0C => ("FF", @"\f", "FF — 换页 / 清屏", true),
        0x0D => ("CR", @"\r", "CR — 回车", true),
        0x0E => ("SO", @"\x0E", "SO — 移出（切换扩展字符集）", true),
        0x0F => ("SI", @"\x0F", "SI — 移入（恢复标准字符集）", true),
        0x10 => ("DLE", @"\x10", "DLE — 数据链路转义", true),
        0x11 => ("DC1", @"\x11", "DC1 — 设备控制 1 (XON 继续传输)", true),
        0x12 => ("DC2", @"\x12", "DC2 — 设备控制 2", true),
        0x13 => ("DC3", @"\x13", "DC3 — 设备控制 3 (XOFF 暂停传输)", true),
        0x14 => ("DC4", @"\x14", "DC4 — 设备控制 4", true),
        0x15 => ("NAK", @"\x15", "NAK — 否认应答", true),
        0x16 => ("SYN", @"\x16", "SYN — 同步空闲", true),
        0x17 => ("ETB", @"\x17", "ETB — 传输块结束", true),
        0x18 => ("CAN", @"\x18", "CAN — 取消", true),
        0x19 => ("EM", @"\x19", "EM — 介质结束", true),
        0x1A => ("SUB", @"\x1A", "SUB — 替换字符（Ctrl+Z）", true),
        0x1B => ("ESC", @"\x1B", "ESC — 转义（ANSI/VT 控制序列起始）", true),
        0x1C => ("FS", @"\x1C", "FS — 文件分隔符", true),
        0x1D => ("GS", @"\x1D", "GS — 组分隔符", true),
        0x1E => ("RS", @"\x1E", "RS — 记录分隔符", true),
        0x1F => ("US", @"\x1F", "US — 单元分隔符", true),

        0x20 => ("SP", " ", "SP — 空格", false),
        0x21 => ("!", "!", "感叹号", false),
        0x22 => ("\"", "\\\"", "双引号", false),
        0x23 => ("#", "#", "井号", false),
        0x24 => ("$", "$", "美元符号", false),
        0x25 => ("%", "%", "百分号", false),
        0x26 => ("&", "&", "与号 (Ampersand)", false),
        0x27 => ("'", @"\'", "单引号 / 撇号", false),
        0x28 => ("(", "(", "左圆括号", false),
        0x29 => (")", ")", "右圆括号", false),
        0x2A => ("*", "*", "星号 / 乘号", false),
        0x2B => ("+", "+", "加号", false),
        0x2C => (",", ",", "逗号", false),
        0x2D => ("-", "-", "连字符 / 减号", false),
        0x2E => (".", ".", "句点 / 小数点", false),
        0x2F => ("/", "/", "正斜杠 / 除号", false),

        >= 0x30 and <= 0x39 => (((char)code).ToString(), ((char)code).ToString(), $"数字 {(char)code}", false),

        0x3A => (":", ":", "冒号", false),
        0x3B => (";", ";", "分号", false),
        0x3C => ("<", "<", "小于号", false),
        0x3D => ("=", "=", "等于号", false),
        0x3E => (">", ">", "大于号", false),
        0x3F => ("?", "?", "问号", false),
        0x40 => ("@", "@", "At 符号", false),

        >= 0x41 and <= 0x5A => (((char)code).ToString(), ((char)code).ToString(), $"大写字母 {(char)code}", false),

        0x5B => ("[", "[", "左方括号", false),
        0x5C => ("\\", @"\\", "反斜杠", false),
        0x5D => ("]", "]", "右方括号", false),
        0x5E => ("^", "^", "脱字符 / 异或符号", false),
        0x5F => ("_", "_", "下划线", false),
        0x60 => ("`", "`", "反引号", false),

        >= 0x61 and <= 0x7A => (((char)code).ToString(), ((char)code).ToString(), $"小写字母 {(char)code}", false),

        0x7B => ("{", "{", "左花括号", false),
        0x7C => ("|", "|", "竖线 / 管道符", false),
        0x7D => ("}", "}", "右花括号", false),
        0x7E => ("~", "~", "波浪号 / 取反符", false),

        0x7F => ("DEL", @"\x7F", "DEL — 删除字符", true),

        _ => throw new ArgumentOutOfRangeException(nameof(code)),
    };
}
