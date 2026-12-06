using System.Text;
using System.Text.Unicode;

namespace SerialTool.Core;

/// <summary>串口/终端文本解码模式。</summary>
public enum TextEncodingMode
{
    /// <summary>自动判定：先零异常校验 UTF-8 合法性，非法时按 GBK 解码。</summary>
    Auto = 0,

    /// <summary>固定 UTF-8 解码。</summary>
    Utf8 = 1,

    /// <summary>固定 GBK（CP936）解码。</summary>
    Gbk = 2,
}

/// <summary>
/// 串口数据文本解码：真实设备常发 GBK 或 UTF-8 编码中文，单字节 ASCII 视图会拆成乱码。
/// 使用 <see cref="Utf8.IsValid"/> 零异常判定 UTF-8，非法时回落 GBK；支持无状态单包解码与有状态跨包解码。
/// </summary>
public static class TextDecode
{
    private static readonly Encoding GbkEncoding;

    static TextDecode()
    {
        // .NET 默认不含 GBK 等代码页编码，需注册 CodePages 提供程序
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
        GbkEncoding = Encoding.GetEncoding("GBK");
    }

    /// <summary>解码为可显示文本（自动 UTF-8/GBK）：控制字符与不可解字节显示 '.'（兼容历史单行视图语义）。</summary>
    public static string ToDisplay(ReadOnlySpan<byte> data)
        => ToDisplay(data, TextEncodingMode.Auto, preserveNewlines: false);

    /// <summary>按指定编码模式解码为可显示文本；<paramref name="preserveNewlines"/> 为 true 时保留换行（\r\n 规范为 \n）与 \t。</summary>
    public static string ToDisplay(ReadOnlySpan<byte> data, TextEncodingMode mode, bool preserveNewlines = false)
    {
        if (data.IsEmpty) return string.Empty;
        var decoded = DecodeBytes(data, mode);
        var pendingCr = false;
        return Sanitize(decoded, preserveNewlines, ref pendingCr);
    }

    internal static string DecodeBytes(ReadOnlySpan<byte> data, TextEncodingMode mode)
    {
        if (data.IsEmpty) return string.Empty;
        return mode switch
        {
            TextEncodingMode.Utf8 => Encoding.UTF8.GetString(data),
            TextEncodingMode.Gbk => GbkEncoding.GetString(data),
            _ => Utf8.IsValid(data) ? Encoding.UTF8.GetString(data) : GbkEncoding.GetString(data),
        };
    }

    internal static string Sanitize(string decoded, bool preserveNewlines, ref bool pendingCr)
    {
        if (decoded.Length == 0) return string.Empty;

        var sb = new StringBuilder(decoded.Length);
        if (!preserveNewlines)
        {
            pendingCr = false;
            foreach (var c in decoded)
            {
                sb.Append(char.IsControl(c) || c == '\uFFFD' ? '.' : c);
            }
            return sb.ToString();
        }

        for (var i = 0; i < decoded.Length; i++)
        {
            var c = decoded[i];
            if (pendingCr)
            {
                pendingCr = false;
                if (c == '\n') continue; // 跨包 \r + \n 仅产出单个 \n
            }

            if (c == '\r')
            {
                sb.Append('\n');
                if (i + 1 < decoded.Length)
                {
                    if (decoded[i + 1] == '\n') i++; // 同包 \r\n 规范为单个 \n
                }
                else
                {
                    pendingCr = true; // 末字符为 \r，若下包以 \n 开头则合并
                }
            }
            else if (c == '\n' || c == '\t')
            {
                sb.Append(c);
            }
            else if (char.IsControl(c) || c == '\uFFFD')
            {
                sb.Append('.');
            }
            else
            {
                sb.Append(c);
            }
        }
        return sb.ToString();
    }
}

/// <summary>
/// 有状态跨包文本解码器：缓存包尾被截断的 UTF-8（1–3 字节）或 GBK（1 字节）不完整多字节序列，
/// 拼入下包后完整还原中文，并跨包合并 \r\n 避免重复空行。非线程安全，由单接收流持有。
/// </summary>
public sealed class StreamTextDecoder
{
    private readonly byte[] _pending = new byte[4];
    private int _pendingLen;
    private bool _pendingCr;

    /// <summary>解码一段流式字节并暂存包尾不完整多字节序列。</summary>
    public string Decode(ReadOnlySpan<byte> data, TextEncodingMode mode, bool preserveNewlines = true)
    {
        if (data.IsEmpty) return string.Empty;

        byte[]? rented = null;
        ReadOnlySpan<byte> work;
        if (_pendingLen == 0)
        {
            work = data;
        }
        else
        {
            rented = new byte[_pendingLen + data.Length];
            _pending.AsSpan(0, _pendingLen).CopyTo(rented);
            data.CopyTo(rented.AsSpan(_pendingLen));
            _pendingLen = 0;
            work = rented;
        }

        int tailLen;
        TextEncodingMode resolvedMode;

        switch (mode)
        {
            case TextEncodingMode.Utf8:
                tailLen = CountIncompleteUtf8Tail(work);
                resolvedMode = TextEncodingMode.Utf8;
                break;

            case TextEncodingMode.Gbk:
                tailLen = CountIncompleteGbkTail(work);
                resolvedMode = TextEncodingMode.Gbk;
                break;

            default: // Auto
            {
                var utf8Tail = CountIncompleteUtf8Tail(work);
                if (utf8Tail > 0 && Utf8.IsValid(work[..^utf8Tail]))
                {
                    tailLen = utf8Tail;
                    resolvedMode = TextEncodingMode.Utf8;
                }
                else if (Utf8.IsValid(work))
                {
                    tailLen = 0;
                    resolvedMode = TextEncodingMode.Utf8;
                }
                else
                {
                    tailLen = CountIncompleteGbkTail(work);
                    resolvedMode = TextEncodingMode.Gbk;
                }
                break;
            }
        }

        if (tailLen > 0)
        {
            work[^tailLen..].CopyTo(_pending);
            _pendingLen = tailLen;
        }

        var complete = work[..^tailLen];
        if (complete.IsEmpty) return string.Empty;

        var decoded = TextDecode.DecodeBytes(complete, resolvedMode);
        return TextDecode.Sanitize(decoded, preserveNewlines, ref _pendingCr);
    }

    /// <summary>冲刷残留的未闭合尾部字节（断开连接或切换编码时调用）。</summary>
    public string Flush(TextEncodingMode mode, bool preserveNewlines = true)
    {
        if (_pendingLen == 0)
        {
            _pendingCr = false;
            return string.Empty;
        }

        var len = _pendingLen;
        _pendingLen = 0;
        var decoded = TextDecode.DecodeBytes(_pending.AsSpan(0, len), mode);
        var text = TextDecode.Sanitize(decoded, preserveNewlines, ref _pendingCr);
        _pendingCr = false;
        return text;
    }

    /// <summary>清空内部跨包残留状态（清空接收区/断开/切换编码时调用）。</summary>
    public void Reset()
    {
        _pendingLen = 0;
        _pendingCr = false;
    }

    /// <summary>检测末尾是否存在合法但尚未收齐的 UTF-8 多字节前缀（返回 0–3）。</summary>
    private static int CountIncompleteUtf8Tail(ReadOnlySpan<byte> data)
    {
        if (data.IsEmpty) return 0;
        var last = data[^1];
        if (last < 0x80) return 0;

        // 最多回看 3 字节：合法 4 字节 UTF-8 序列收齐后不再是不完整尾部
        var maxBack = Math.Min(3, data.Length);
        var leadOffset = -1;
        for (var back = 1; back <= maxBack; back++)
        {
            var b = data[^back];
            if ((b & 0xC0) != 0x80)
            {
                leadOffset = back;
                break;
            }
        }

        if (leadOffset < 0) return 0; // 连续 3+ 个续字节，无合法首字节

        var leadIdx = data.Length - leadOffset;
        var lead = data[leadIdx];
        var avail = leadOffset;

        if (lead is >= 0xC2 and <= 0xDF)
        {
            return avail < 2 ? avail : 0;
        }
        if (lead is >= 0xE0 and <= 0xEF)
        {
            if (avail >= 3) return 0;
            if (avail == 2)
            {
                var b1 = data[leadIdx + 1];
                if (lead == 0xE0 && b1 < 0xA0) return 0;
                if (lead == 0xED && b1 > 0x9F) return 0;
            }
            return avail;
        }
        if (lead is >= 0xF0 and <= 0xF4)
        {
            if (avail >= 4) return 0;
            if (avail >= 2)
            {
                var b1 = data[leadIdx + 1];
                if (lead == 0xF0 && b1 < 0x90) return 0;
                if (lead == 0xF4 && b1 > 0x8F) return 0;
            }
            return avail;
        }

        return 0;
    }

    /// <summary>正向扫描检测末尾是否存在悬空的 GBK 双字节首字节（0x81–0xFE），返回 0 或 1。</summary>
    private static int CountIncompleteGbkTail(ReadOnlySpan<byte> data)
    {
        var i = 0;
        while (i < data.Length)
        {
            var b = data[i];
            if (b is >= 0x81 and <= 0xFE)
            {
                if (i + 1 >= data.Length)
                    return 1;
                var b2 = data[i + 1];
                i += (b2 is >= 0x40 and <= 0xFE && b2 != 0x7F) ? 2 : 1;
            }
            else
            {
                i++;
            }
        }
        return 0;
    }
}
