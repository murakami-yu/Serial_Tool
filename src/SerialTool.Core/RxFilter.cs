namespace SerialTool.Core;

/// <summary>
/// 接收区视图层过滤：命中 = 规范化 HEX 串包含 或 显示文本包含。
/// 只影响视图渲染，数据缓冲与日志始终全量。
/// </summary>
public static class RxFilter
{
    /// <summary>规范化 HEX 匹配文本：去空格/逗号/横线/冒号分隔并转大写（与 Hex.Encode 输出同域）。</summary>
    public static string NormalizeHex(string text)
    {
        var sb = new System.Text.StringBuilder(text.Length);
        foreach (var c in text)
        {
            if (!char.IsWhiteSpace(c) && c is not ',' and not '-' and not ':')
                sb.Append(c);
        }
        return sb.ToString().ToUpperInvariant();
    }

    /// <summary>hay 是否命中过滤词（空/空白过滤词恒命中）。合法成对 HEX 过滤词在原始字节上执行字节对齐子序列匹配
    /// （消除跨字节半字节误命中并避免整行 HEX 编码分配）；奇数位、仅分隔符或含非 HEX 字符自动回退为纯文本匹配
    /// （大小写不敏感，与接收区文本显示内容比对）。</summary>
    public static bool IsMatch(string? needle, byte[] hay)
    {
        if (string.IsNullOrWhiteSpace(needle)) return true;
        if (hay is null || hay.Length == 0) return false;

        if (Hex.TryParse(needle, out var needleBytes) && needleBytes.Length > 0)
        {
            if (hay.AsSpan().IndexOf(needleBytes.AsSpan()) >= 0) return true;
        }

        return TextDecode.ToDisplay(hay).Contains(needle.Trim(), StringComparison.OrdinalIgnoreCase);
    }
}
