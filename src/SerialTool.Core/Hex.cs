using System.Text;

namespace SerialTool.Core;

/// <summary>HEX 输入诊断错误类型。</summary>
public enum HexErrorKind
{
    /// <summary>非十六进制字符（如 G-Z、符号、中文等）。</summary>
    InvalidChar,

    /// <summary>末尾奇数位未补齐。</summary>
    OddNibble,
}

/// <summary>HEX 文本中需要划红线下划线标记的字符区间（0-based）。</summary>
public readonly record struct HexErrorSpan(int Start, int Length, HexErrorKind Kind);

/// <summary>HEX 自动格式化结果（含重排后的光标位置）。</summary>
public readonly record struct HexFormatResult(string Text, int CaretIndex);

/// <summary>HEX 实时诊断结果（区分非法字符红警与末尾奇数位待补齐）。</summary>
public readonly record struct HexDiagnostic(
    bool IsValid,
    bool HasInvalidChar,
    bool HasOddNibble,
    int ByteCount,
    string? ErrorMessage,
    IReadOnlyList<HexErrorSpan> ErrorSpans);

/// <summary>HEX / ASCII 数据转换、实时自动格式化与字符级诊断工具（发送解析与接收显示共用）。</summary>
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

    /// <summary>
    /// 将 HEX 输入按“每 2 个非分隔字符以单个空格分隔”自动重排并映射光标位置。
    /// 保留字母原始大小写与显式换行；非法字符（如 g-z）保留原位以便后续下划线与红警提示。
    /// </summary>
    /// <param name="input">原始输入文本。</param>
    /// <param name="caretIndex">当前光标位置（0-based）。</param>
    /// <param name="keepTrailingSpace">
    /// 当用户刚刚手动键入空格时为 true：若当前行末尾恰好成对，保留该单个尾随空格；
    /// 删除/粘贴/自动同步时为 false，自动清理多余尾随空格。
    /// </param>
    public static HexFormatResult FormatInput(string? input, int caretIndex, bool keepTrailingSpace = false)
    {
        if (string.IsNullOrEmpty(input))
            return new HexFormatResult(string.Empty, 0);

        caretIndex = Math.Clamp(caretIndex, 0, input.Length);
        var sb = new StringBuilder(input.Length + input.Length / 2 + 2);
        var newCaret = 0;
        var caretResolved = false;

        var pos = 0;
        while (pos <= input.Length)
        {
            // 找到当前行尾（\r\n、\n 或 \r）
            var lineStart = pos;
            var lineEnd = pos;
            while (lineEnd < input.Length && input[lineEnd] is not ('\r' or '\n'))
                lineEnd++;

            var nlEnd = lineEnd;
            if (nlEnd < input.Length)
            {
                if (input[nlEnd] == '\r' && nlEnd + 1 < input.Length && input[nlEnd + 1] == '\n')
                    nlEnd += 2;
                else
                    nlEnd += 1;
            }

            var outLineStart = sb.Length;
            var caretInThisLine = !caretResolved && caretIndex >= lineStart && caretIndex <= lineEnd;
            var payloadCount = 0;
            var payloadBeforeCaret = 0;
            var lastPayloadIdx = -1;

            for (var i = lineStart; i < lineEnd; i++)
            {
                var c = input[i];
                if (IsInlineSeparator(c)) continue;

                if (payloadCount > 0 && (payloadCount & 1) == 0)
                    sb.Append(' ');
                sb.Append(c);

                if (caretInThisLine && i < caretIndex)
                    payloadBeforeCaret++;
                payloadCount++;
                lastPayloadIdx = i;
            }

            // 仅当用户手动输入空格且本行末尾正好成对（偶数个非分隔字符）且原始行尾含分隔符时保留单个尾随空格
            var rawLineHasTrailingSep = lastPayloadIdx >= 0 && lastPayloadIdx < lineEnd - 1;
            var keptTrailingSpace = keepTrailingSpace && payloadCount > 0 && (payloadCount & 1) == 0 && rawLineHasTrailingSep;
            if (keptTrailingSpace)
                sb.Append(' ');

            if (caretInThisLine)
            {
                var k = payloadBeforeCaret;
                var caretInLine = k == 0 ? 0 : k + (k - 1) / 2;

                if (keepTrailingSpace)
                {
                    if (keptTrailingSpace && k == payloadCount && caretIndex > lastPayloadIdx + 1)
                    {
                        caretInLine++;
                    }
                    else if (k > 0 && (k & 1) == 0)
                    {
                        // 用户在 "aa| bb" 处手动按空格时，光标自然跳到空格后 "aa |bb"
                        var absIdx = outLineStart + caretInLine;
                        if (absIdx < sb.Length && sb[absIdx] == ' ')
                            caretInLine++;
                    }
                }

                newCaret = outLineStart + caretInLine;
                caretResolved = true;
            }

            // 保留原始换行符
            if (nlEnd > lineEnd)
            {
                sb.Append(input, lineEnd, nlEnd - lineEnd);
                if (!caretResolved && caretIndex > lineEnd && caretIndex < nlEnd)
                {
                    newCaret = sb.Length;
                    caretResolved = true;
                }
            }

            if (nlEnd >= input.Length)
            {
                // 若输入末尾恰好是换行且光标停在最末位
                if (!caretResolved)
                    newCaret = sb.Length;
                break;
            }

            pos = nlEnd;
        }

        return new HexFormatResult(sb.ToString(), Math.Clamp(newCaret, 0, sb.Length));
    }

    /// <summary>
    /// 字符级 HEX 诊断：仅定位第一处错误（优先首个连续非法字符区间如 "gg"，无非法字符时为末尾奇数未补齐位），
    /// 修复当前错误后自动揭示下一处错误。
    /// 区分 HasInvalidChar（触发红色警告）与 HasOddNibble（仅下划线提示待补齐，不触发整框红警闪烁）。
    /// </summary>
    public static HexDiagnostic Diagnose(string? input)
    {
        if (string.IsNullOrEmpty(input))
            return new HexDiagnostic(true, false, false, 0, null, Array.Empty<HexErrorSpan>());

        HexErrorSpan? firstInvalidSpan = null;
        string? firstInvalidErr = null;
        var hasInvalid = false;

        var totalPayload = 0;
        var totalValidHex = 0;
        var lastPayloadIdx = -1;

        var linePayload = 0;
        var lineLastPayloadIdx = -1;
        var firstOddLineTailIdx = -1;

        var invalidRunStart = -1;

        void FlushInvalidRun(int endExclusive)
        {
            if (invalidRunStart < 0) return;
            firstInvalidSpan ??= new HexErrorSpan(invalidRunStart, endExclusive - invalidRunStart, HexErrorKind.InvalidChar);
            invalidRunStart = -1;
        }

        void FinishLine()
        {
            if ((linePayload & 1) != 0 && lineLastPayloadIdx >= 0 && firstOddLineTailIdx < 0)
                firstOddLineTailIdx = lineLastPayloadIdx;
            linePayload = 0;
            lineLastPayloadIdx = -1;
        }

        for (var i = 0; i < input.Length; i++)
        {
            var c = input[i];
            if (c is '\r' or '\n')
            {
                FlushInvalidRun(i);
                FinishLine();
                continue;
            }

            if (IsInlineSeparator(c))
            {
                FlushInvalidRun(i);
                continue;
            }

            totalPayload++;
            linePayload++;
            lastPayloadIdx = i;
            lineLastPayloadIdx = i;

            if (HexVal(c) >= 0)
            {
                FlushInvalidRun(i);
                totalValidHex++;
            }
            else
            {
                hasInvalid = true;
                if (firstInvalidSpan is null && invalidRunStart < 0)
                    invalidRunStart = i;
                if (firstInvalidErr is null)
                {
                    var pos = i + 1;
                    var display = char.IsControl(c) ? $"U+{(int)c:X4}" : $"'{c}'";
                    firstInvalidErr = $"第 {pos} 个字符 {display} 不是合法十六进制字符（0-9/A-F）";
                }
            }
        }

        FlushInvalidRun(input.Length);
        FinishLine();

        if (totalPayload == 0)
            return new HexDiagnostic(true, false, false, 0, null, Array.Empty<HexErrorSpan>());

        var hasOdd = (totalPayload & 1) != 0;
        var byteCount = hasInvalid ? totalValidHex / 2 : totalPayload / 2;

        // 只暴露第一处错误：优先首个非法字符区间；无非法字符且总位数为奇数时标记首个奇数位末尾字符
        if (hasInvalid && firstInvalidSpan is { } invSpan)
        {
            return new HexDiagnostic(
                IsValid: false,
                HasInvalidChar: true,
                HasOddNibble: hasOdd,
                ByteCount: byteCount,
                ErrorMessage: firstInvalidErr,
                ErrorSpans: new[] { invSpan });
        }

        if (hasOdd)
        {
            var oddIdx = firstOddLineTailIdx >= 0 ? firstOddLineTailIdx : lastPayloadIdx;
            var errMsg = $"第 {oddIdx + 1} 个字符处为奇数个十六进制位（共 {totalPayload} 位，需成对输入）";
            return new HexDiagnostic(
                IsValid: false,
                HasInvalidChar: false,
                HasOddNibble: true,
                ByteCount: byteCount,
                ErrorMessage: errMsg,
                ErrorSpans: oddIdx >= 0 ? new[] { new HexErrorSpan(oddIdx, 1, HexErrorKind.OddNibble) } : Array.Empty<HexErrorSpan>());
        }

        return new HexDiagnostic(true, false, false, byteCount, null, Array.Empty<HexErrorSpan>());
    }

    private static bool IsSeparator(char c)
        => char.IsWhiteSpace(c) || c is ',' or '-' or ':';

    private static bool IsInlineSeparator(char c)
        => c is not ('\r' or '\n') && (char.IsWhiteSpace(c) || c is ',' or '-' or ':');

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
