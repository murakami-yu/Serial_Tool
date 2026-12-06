using System.Buffers;

namespace SerialTool.Core;

/// <summary>
/// 接收区视图层过滤：命中 = 字节对齐 HEX 子序列匹配 或 显示文本包含。
/// 只影响视图渲染，数据缓冲与日志始终全量。
/// </summary>
public static class RxFilter
{
    /// <summary>规范化 HEX 匹配文本：去空格/逗号/横线/冒号分隔并转大写（与 Hex.Encode 输出同域）。</summary>
    public static string NormalizeHex(string text)
    {
        if (string.IsNullOrEmpty(text)) return string.Empty;

        char[]? rented = null;
        var buf = text.Length <= 256
            ? stackalloc char[256]
            : (rented = ArrayPool<char>.Shared.Rent(text.Length));

        try
        {
            var len = 0;
            foreach (var c in text)
            {
                if (!char.IsWhiteSpace(c) && c is not ',' and not '-' and not ':')
                    buf[len++] = char.ToUpperInvariant(c);
            }
            return len == 0 ? string.Empty : new string(buf[..len]);
        }
        finally
        {
            if (rented is not null)
                ArrayPool<char>.Shared.Return(rented);
        }
    }

    /// <summary>hay 是否命中过滤词（空/空白过滤词恒命中）。合法成对 HEX 过滤词在原始字节上执行字节对齐子序列匹配
    /// （消除跨字节半字节误命中并避免整行 HEX 编码分配）；奇数位、仅分隔符或含非 HEX 字符自动回退为纯文本匹配
    /// （大小写不敏感，与接收区文本显示内容比对）。</summary>
    public static bool IsMatch(string? needle, byte[] hay)
    {
        if (string.IsNullOrWhiteSpace(needle)) return true;
        if (hay is null || hay.Length == 0) return false;
        return CompiledRxFilter.Compile(needle).IsMatch(hay);
    }
}

/// <summary>
/// 预编译接收过滤器：一次性解析 HEX 目标字节与文本过滤词，供高频刷屏与增量计数零重复解析复用。
/// </summary>
public sealed class CompiledRxFilter
{
    private static readonly CompiledRxFilter EmptyInstance = new(string.Empty, null);

    private readonly string _needleText;
    private readonly byte[]? _needleBytes;

    private CompiledRxFilter(string needleText, byte[]? needleBytes)
    {
        _needleText = needleText;
        _needleBytes = needleBytes;
    }

    /// <summary>过滤词是否为空（为空时恒命中）。</summary>
    public bool IsEmpty => _needleText.Length == 0;

    /// <summary>编译过滤词（空或全空白返回共享空实例）。</summary>
    public static CompiledRxFilter Compile(string? needle)
    {
        if (string.IsNullOrWhiteSpace(needle))
            return EmptyInstance;

        var trimmed = needle.Trim();
        var hexBytes = Hex.TryParse(needle, out var parsed) && parsed.Length > 0 ? parsed : null;
        return new CompiledRxFilter(trimmed, hexBytes);
    }

    /// <summary>
    /// 判定原始字节（与可选已解码文本）是否命中当前过滤词。
    /// 若调用方已缓存 <paramref name="predecodedText"/> 则直接复用，避免重复文本解码。
    /// </summary>
    public bool IsMatch(ReadOnlySpan<byte> raw, string? predecodedText = null)
    {
        if (IsEmpty) return true;

        if (raw.IsEmpty)
            return !string.IsNullOrEmpty(predecodedText)
                && predecodedText.Contains(_needleText, StringComparison.OrdinalIgnoreCase);

        if (_needleBytes is { Length: > 0 } nb && raw.IndexOf(nb.AsSpan()) >= 0)
            return true;

        var text = predecodedText ?? TextDecode.ToDisplay(raw);
        return text.Contains(_needleText, StringComparison.OrdinalIgnoreCase);
    }
}
