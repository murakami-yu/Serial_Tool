using System.Buffers.Binary;
using System.Globalization;

namespace SerialTool.Core.Toolkit;

/// <summary>嵌入式 BCD RTC 字节流排布格式。</summary>
public enum RtcBcdLayout
{
    /// <summary>6 字节常规序：YY MM DD HH MM SS（年份 2000–2099）。</summary>
    SixByteYmdHms = 0,

    /// <summary>7 字节含星期（ISO / STM32 风格）：YY MM DD DOW HH MM SS（DOW: 01=周一 .. 07=周日）。</summary>
    SevenByteYmdDowHms = 1,

    /// <summary>7 字节 DS1307/DS3231 寄存器序：SS MM HH DOW DD MM YY（DOW: 01=周日 .. 07=周六）。</summary>
    SevenByteDs1307 = 2,
}

/// <summary>时间戳 HEX 字节流格式。</summary>
public enum TimestampHexKind
{
    /// <summary>32 位无符号 Unix 秒（大端）。</summary>
    UInt32SecondsBigEndian = 0,

    /// <summary>32 位无符号 Unix 秒（小端）。</summary>
    UInt32SecondsLittleEndian = 1,

    /// <summary>64 位有符号 Unix 秒（大端）。</summary>
    Int64SecondsBigEndian = 2,

    /// <summary>64 位有符号 Unix 秒（小端）。</summary>
    Int64SecondsLittleEndian = 3,

    /// <summary>64 位有符号 Unix 毫秒（大端）。</summary>
    Int64MillisecondsBigEndian = 4,

    /// <summary>64 位有符号 Unix 毫秒（小端）。</summary>
    Int64MillisecondsLittleEndian = 5,
}

/// <summary>嵌入式 BCD RTC 拆解字段（年/月/日/星期/时/分/秒）。</summary>
public sealed record RtcBcdBreakdown(
    int Year,
    int Month,
    int Day,
    int IsoDayOfWeek,
    int Ds1307DayOfWeek,
    string DayOfWeekZh,
    int Hour,
    int Minute,
    int Second);

/// <summary>时间戳与嵌入式 RTC 全格式同步转换快照。</summary>
public sealed record TimestampSnapshot(
    long UnixSeconds,
    long UnixMilliseconds,
    DateTimeOffset LocalTime,
    DateTimeOffset UtcTime,
    string LocalTimeText,
    string LocalTimeWithMsText,
    string UtcTimeText,
    string Iso8601Utc,
    string Iso8601Local,
    bool IsUInt32SecondsInRange,
    string? Hex32SecondsBigEndian,
    string? Hex32SecondsLittleEndian,
    string Hex64SecondsBigEndian,
    string Hex64SecondsLittleEndian,
    string Hex64MillisecondsBigEndian,
    string Hex64MillisecondsLittleEndian,
    bool IsBcdRtcInRange,
    byte[]? Bcd6Bytes,
    string? Bcd6Hex,
    byte[]? Bcd7Bytes,
    string? Bcd7Hex,
    byte[]? Bcd7Ds1307Bytes,
    string? Bcd7Ds1307Hex,
    RtcBcdBreakdown? BcdBreakdown,
    string? WarningMessage = null);

/// <summary>
/// Unix 时间戳、ISO-8601 / 本地 / UTC 时间、32/64 位 HEX 字节序与嵌入式 BCD RTC 字节流双向转换器。
/// </summary>
public static class TimestampRtcConverter
{
    private static readonly long MinUnixSeconds = DateTimeOffset.MinValue.ToUnixTimeSeconds();
    private static readonly long MaxUnixSeconds = DateTimeOffset.MaxValue.ToUnixTimeSeconds();
    private static readonly long MinUnixMilliseconds = DateTimeOffset.MinValue.ToUnixTimeMilliseconds();
    private static readonly long MaxUnixMilliseconds = DateTimeOffset.MaxValue.ToUnixTimeMilliseconds();

    private static readonly string[] DateTimeFormats =
    [
        "yyyy-MM-dd HH:mm:ss.fff",
        "yyyy-MM-dd HH:mm:ss",
        "yyyy-MM-dd HH:mm",
        "yyyy-MM-dd",
        "yyyy/MM/dd HH:mm:ss.fff",
        "yyyy/MM/dd HH:mm:ss",
        "yyyy/MM/dd HH:mm",
        "yyyy/MM/dd",
        "yyyy-MM-ddTHH:mm:ss.fffK",
        "yyyy-MM-ddTHH:mm:ssK",
        "yyyy-MM-ddTHH:mm:ss.fff",
        "yyyy-MM-ddTHH:mm:ss",
    ];

    /// <summary>获取当前系统时间的全格式快照。</summary>
    public static TimestampSnapshot FromNow(bool useUtcForBcd = false)
        => FromDateTimeOffset(DateTimeOffset.Now, useUtcForBcd);

    /// <summary>从 <see cref="DateTimeOffset"/> 构建全格式快照。</summary>
    public static TimestampSnapshot FromDateTimeOffset(DateTimeOffset value, bool useUtcForBcd = false, string? warningMessage = null)
    {
        var utc = value.ToUniversalTime();
        var local = value.ToLocalTime();
        var unixSec = utc.ToUnixTimeSeconds();
        var unixMs = utc.ToUnixTimeMilliseconds();

        var localText = local.ToString("yyyy-MM-dd HH:mm:ss", CultureInfo.InvariantCulture);
        var localMsText = local.ToString("yyyy-MM-dd HH:mm:ss.fff", CultureInfo.InvariantCulture);
        var utcText = utc.ToString("yyyy-MM-dd HH:mm:ss", CultureInfo.InvariantCulture);
        var isoUtc = utc.Millisecond == 0
            ? utc.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", CultureInfo.InvariantCulture)
            : utc.ToString("yyyy-MM-dd'T'HH:mm:ss.fff'Z'", CultureInfo.InvariantCulture);
        var isoLocal = local.Millisecond == 0
            ? local.ToString("yyyy-MM-dd'T'HH:mm:sszzz", CultureInfo.InvariantCulture)
            : local.ToString("yyyy-MM-dd'T'HH:mm:ss.fffzzz", CultureInfo.InvariantCulture);

        var inU32 = unixSec >= 0 && unixSec <= uint.MaxValue;
        string? hex32Be = null;
        string? hex32Le = null;
        if (inU32)
        {
            Span<byte> buf4 = stackalloc byte[4];
            BinaryPrimitives.WriteUInt32BigEndian(buf4, (uint)unixSec);
            hex32Be = Hex.Encode(buf4);
            BinaryPrimitives.WriteUInt32LittleEndian(buf4, (uint)unixSec);
            hex32Le = Hex.Encode(buf4);
        }

        Span<byte> buf8 = stackalloc byte[8];
        BinaryPrimitives.WriteInt64BigEndian(buf8, unixSec);
        var hex64SecBe = Hex.Encode(buf8);
        BinaryPrimitives.WriteInt64LittleEndian(buf8, unixSec);
        var hex64SecLe = Hex.Encode(buf8);

        BinaryPrimitives.WriteInt64BigEndian(buf8, unixMs);
        var hex64MsBe = Hex.Encode(buf8);
        BinaryPrimitives.WriteInt64LittleEndian(buf8, unixMs);
        var hex64MsLe = Hex.Encode(buf8);

        var bcdTime = useUtcForBcd ? utc : local;
        var inBcd = bcdTime.Year >= 2000 && bcdTime.Year <= 2099;
        byte[]? bcd6 = null;
        string? bcd6Hex = null;
        byte[]? bcd7 = null;
        string? bcd7Hex = null;
        byte[]? bcd7Ds = null;
        string? bcd7DsHex = null;
        RtcBcdBreakdown? breakdown = null;

        if (inBcd)
        {
            bcd6 = EncodeBcd(bcdTime, RtcBcdLayout.SixByteYmdHms);
            bcd6Hex = Hex.Encode(bcd6);
            bcd7 = EncodeBcd(bcdTime, RtcBcdLayout.SevenByteYmdDowHms);
            bcd7Hex = Hex.Encode(bcd7);
            bcd7Ds = EncodeBcd(bcdTime, RtcBcdLayout.SevenByteDs1307);
            bcd7DsHex = Hex.Encode(bcd7Ds);
            var isoDow = ToIsoDayOfWeek(bcdTime.DayOfWeek);
            var dsDow = ToDs1307DayOfWeek(bcdTime.DayOfWeek);
            breakdown = new RtcBcdBreakdown(
                bcdTime.Year,
                bcdTime.Month,
                bcdTime.Day,
                isoDow,
                dsDow,
                DayOfWeekToZh(bcdTime.DayOfWeek),
                bcdTime.Hour,
                bcdTime.Minute,
                bcdTime.Second);
        }

        return new TimestampSnapshot(
            UnixSeconds: unixSec,
            UnixMilliseconds: unixMs,
            LocalTime: local,
            UtcTime: utc,
            LocalTimeText: localText,
            LocalTimeWithMsText: localMsText,
            UtcTimeText: utcText,
            Iso8601Utc: isoUtc,
            Iso8601Local: isoLocal,
            IsUInt32SecondsInRange: inU32,
            Hex32SecondsBigEndian: hex32Be,
            Hex32SecondsLittleEndian: hex32Le,
            Hex64SecondsBigEndian: hex64SecBe,
            Hex64SecondsLittleEndian: hex64SecLe,
            Hex64MillisecondsBigEndian: hex64MsBe,
            Hex64MillisecondsLittleEndian: hex64MsLe,
            IsBcdRtcInRange: inBcd,
            Bcd6Bytes: bcd6,
            Bcd6Hex: bcd6Hex,
            Bcd7Bytes: bcd7,
            Bcd7Hex: bcd7Hex,
            Bcd7Ds1307Bytes: bcd7Ds,
            Bcd7Ds1307Hex: bcd7DsHex,
            BcdBreakdown: breakdown,
            WarningMessage: warningMessage);
    }

    /// <summary>从 Unix 秒（<see cref="long"/>）构建全格式快照。</summary>
    public static bool TryFromUnixSeconds(long unixSeconds, out TimestampSnapshot? result, out string? error, bool useUtcForBcd = false)
    {
        if (unixSeconds < MinUnixSeconds || unixSeconds > MaxUnixSeconds)
        {
            result = null;
            error = $"Unix 秒时间戳 {unixSeconds} 超出有效范围（{MinUnixSeconds} ~ {MaxUnixSeconds}）";
            return false;
        }

        result = FromDateTimeOffset(DateTimeOffset.FromUnixTimeSeconds(unixSeconds), useUtcForBcd);
        error = null;
        return true;
    }

    /// <summary>宽容解析 Unix 秒文本（支持十进制、下划线分隔或 0x 前缀十六进制）。</summary>
    public static bool TryFromUnixSeconds(string? text, out TimestampSnapshot? result, out string? error, bool useUtcForBcd = false)
    {
        result = null;
        if (!TryParseInt64Token(text, "Unix 秒时间戳", out var unixSeconds, out error))
            return false;

        return TryFromUnixSeconds(unixSeconds, out result, out error, useUtcForBcd);
    }

    /// <summary>从 Unix 毫秒（<see cref="long"/>）构建全格式快照。</summary>
    public static bool TryFromUnixMilliseconds(long unixMilliseconds, out TimestampSnapshot? result, out string? error, bool useUtcForBcd = false)
    {
        if (unixMilliseconds < MinUnixMilliseconds || unixMilliseconds > MaxUnixMilliseconds)
        {
            result = null;
            error = $"Unix 毫秒时间戳 {unixMilliseconds} 超出有效范围（{MinUnixMilliseconds} ~ {MaxUnixMilliseconds}）";
            return false;
        }

        result = FromDateTimeOffset(DateTimeOffset.FromUnixTimeMilliseconds(unixMilliseconds), useUtcForBcd);
        error = null;
        return true;
    }

    /// <summary>宽容解析 Unix 毫秒文本（支持十进制、下划线分隔或 0x 前缀十六进制）。</summary>
    public static bool TryFromUnixMilliseconds(string? text, out TimestampSnapshot? result, out string? error, bool useUtcForBcd = false)
    {
        result = null;
        if (!TryParseInt64Token(text, "Unix 毫秒时间戳", out var unixMs, out error))
            return false;

        return TryFromUnixMilliseconds(unixMs, out result, out error, useUtcForBcd);
    }

    /// <summary>
    /// 宽容解析日期时间文本（ISO-8601、<c>yyyy-MM-dd HH:mm:ss</c>、<c>yyyy/MM/dd HH:mm:ss</c> 等）。
    /// 当文本不含时区偏移时，由 <paramref name="assumeUtcWhenNoOffset"/> 决定按 UTC 还是本地时间解释。
    /// </summary>
    public static bool TryFromDateTimeText(
        string? text,
        out TimestampSnapshot? result,
        out string? error,
        bool assumeUtcWhenNoOffset = false,
        bool useUtcForBcd = false)
    {
        result = null;
        error = null;

        if (string.IsNullOrWhiteSpace(text))
        {
            error = "日期时间文本不能为空";
            return false;
        }

        var trimmed = text.Trim();
        var styles = DateTimeStyles.AllowWhiteSpaces
            | (assumeUtcWhenNoOffset ? DateTimeStyles.AssumeUniversal : DateTimeStyles.AssumeLocal);

        if (DateTimeOffset.TryParseExact(trimmed, DateTimeFormats, CultureInfo.InvariantCulture, styles, out var exactDto))
        {
            result = FromDateTimeOffset(exactDto, useUtcForBcd);
            return true;
        }

        if (DateTimeOffset.TryParse(trimmed, CultureInfo.InvariantCulture, styles, out var dto))
        {
            result = FromDateTimeOffset(dto, useUtcForBcd);
            return true;
        }

        error = $"无法解析日期时间 \"{trimmed}\"（示例：2026-04-15 14:30:00 或 2026-04-15T06:30:00Z）";
        return false;
    }

    /// <summary>从 4 字节（32-bit Unix 秒）或 8 字节（64-bit Unix 秒/毫秒）原始字节流解析时间戳。</summary>
    public static bool TryFromHexBytes(
        ReadOnlySpan<byte> bytes,
        TimestampHexKind kind,
        out TimestampSnapshot? result,
        out string? error,
        bool useUtcForBcd = false)
    {
        result = null;
        error = null;

        var expectedLen = kind is TimestampHexKind.UInt32SecondsBigEndian or TimestampHexKind.UInt32SecondsLittleEndian
            ? 4
            : 8;

        if (bytes.Length != expectedLen)
        {
            error = $"{GetHexKindNameZh(kind)} 需要 {expectedLen} 字节，当前为 {bytes.Length} 字节";
            return false;
        }

        return kind switch
        {
            TimestampHexKind.UInt32SecondsBigEndian =>
                TryFromUnixSeconds(BinaryPrimitives.ReadUInt32BigEndian(bytes), out result, out error, useUtcForBcd),
            TimestampHexKind.UInt32SecondsLittleEndian =>
                TryFromUnixSeconds(BinaryPrimitives.ReadUInt32LittleEndian(bytes), out result, out error, useUtcForBcd),
            TimestampHexKind.Int64SecondsBigEndian =>
                TryFromUnixSeconds(BinaryPrimitives.ReadInt64BigEndian(bytes), out result, out error, useUtcForBcd),
            TimestampHexKind.Int64SecondsLittleEndian =>
                TryFromUnixSeconds(BinaryPrimitives.ReadInt64LittleEndian(bytes), out result, out error, useUtcForBcd),
            TimestampHexKind.Int64MillisecondsBigEndian =>
                TryFromUnixMilliseconds(BinaryPrimitives.ReadInt64BigEndian(bytes), out result, out error, useUtcForBcd),
            TimestampHexKind.Int64MillisecondsLittleEndian =>
                TryFromUnixMilliseconds(BinaryPrimitives.ReadInt64LittleEndian(bytes), out result, out error, useUtcForBcd),
            _ => Fail($"不支持的时间戳 HEX 格式：{kind}", out result, out error),
        };
    }

    /// <summary>宽容解析 HEX 文本并按指定 32/64 位字节序还原时间戳。</summary>
    public static bool TryFromHexBytes(
        string? hexText,
        TimestampHexKind kind,
        out TimestampSnapshot? result,
        out string? error,
        bool useUtcForBcd = false)
    {
        result = null;
        if (!ToolkitHexParser.TryParseBytes(hexText, out var bytes, out error))
            return false;

        if (bytes.Length == 0)
        {
            error = "请输入 HEX 字节流";
            return false;
        }

        return TryFromHexBytes(bytes, kind, out result, out error, useUtcForBcd);
    }

    /// <summary>从嵌入式 BCD RTC 原始字节流解析时间（校验非法 BCD 半字节 0xA~0xF 与合法年月日/星期/时分秒）。</summary>
    public static bool TryFromBcdBytes(
        ReadOnlySpan<byte> bytes,
        RtcBcdLayout layout,
        out TimestampSnapshot? result,
        out string? error,
        bool assumeUtc = false)
    {
        result = null;
        error = null;

        var expectedLen = layout == RtcBcdLayout.SixByteYmdHms ? 6 : 7;
        if (bytes.Length != expectedLen)
        {
            error = $"{GetLayoutDescriptionZh(layout)} 需要 {expectedLen} 字节，当前为 {bytes.Length} 字节";
            return false;
        }

        int yy, month, day, hour, minute, second;
        int? dow = null;

        switch (layout)
        {
            case RtcBcdLayout.SixByteYmdHms:
                if (!TryDecodeBcdByte(bytes[0], 1, "年(YY)", out yy, out error)
                    || !TryDecodeBcdByte(bytes[1], 2, "月(MM)", out month, out error)
                    || !TryDecodeBcdByte(bytes[2], 3, "日(DD)", out day, out error)
                    || !TryDecodeBcdByte(bytes[3], 4, "时(HH)", out hour, out error)
                    || !TryDecodeBcdByte(bytes[4], 5, "分(MM)", out minute, out error)
                    || !TryDecodeBcdByte(bytes[5], 6, "秒(SS)", out second, out error))
                    return false;
                break;

            case RtcBcdLayout.SevenByteYmdDowHms:
                if (!TryDecodeBcdByte(bytes[0], 1, "年(YY)", out yy, out error)
                    || !TryDecodeBcdByte(bytes[1], 2, "月(MM)", out month, out error)
                    || !TryDecodeBcdByte(bytes[2], 3, "日(DD)", out day, out error)
                    || !TryDecodeBcdByte(bytes[3], 4, "星期(DOW)", out var isoDowVal, out error)
                    || !TryDecodeBcdByte(bytes[4], 5, "时(HH)", out hour, out error)
                    || !TryDecodeBcdByte(bytes[5], 6, "分(MM)", out minute, out error)
                    || !TryDecodeBcdByte(bytes[6], 7, "秒(SS)", out second, out error))
                    return false;
                dow = isoDowVal;
                break;

            case RtcBcdLayout.SevenByteDs1307:
                if (!TryDecodeBcdByte(bytes[0], 1, "秒(SS)", out second, out error)
                    || !TryDecodeBcdByte(bytes[1], 2, "分(MM)", out minute, out error)
                    || !TryDecodeBcdByte(bytes[2], 3, "时(HH)", out hour, out error)
                    || !TryDecodeBcdByte(bytes[3], 4, "星期(DOW)", out var dsDowVal, out error)
                    || !TryDecodeBcdByte(bytes[4], 5, "日(DD)", out day, out error)
                    || !TryDecodeBcdByte(bytes[5], 6, "月(MM)", out month, out error)
                    || !TryDecodeBcdByte(bytes[6], 7, "年(YY)", out yy, out error))
                    return false;
                dow = dsDowVal;
                break;

            default:
                error = $"不支持的 BCD RTC 排布格式：{layout}";
                return false;
        }

        var year = 2000 + yy;
        if (month < 1 || month > 12)
        {
            error = $"月份 {month:D2} 超出合法范围（01~12）";
            return false;
        }

        var maxDays = DateTime.DaysInMonth(year, month);
        if (day < 1 || day > maxDays)
        {
            error = $"日期 {year:D4}-{month:D2}-{day:D2} 非法（{year} 年 {month} 月仅有 {maxDays} 天）";
            return false;
        }

        if (dow.HasValue && (dow.Value < 1 || dow.Value > 7))
        {
            error = $"星期值 {dow.Value:D2} 超出合法范围（01~07）";
            return false;
        }

        if (hour < 0 || hour > 23)
        {
            error = $"小时 {hour:D2} 超出合法范围（00~23）";
            return false;
        }

        if (minute < 0 || minute > 59)
        {
            error = $"分钟 {minute:D2} 超出合法范围（00~59）";
            return false;
        }

        if (second < 0 || second > 59)
        {
            error = $"秒数 {second:D2} 超出合法范围（00~59）";
            return false;
        }

        var dt = new DateTime(year, month, day, hour, minute, second, DateTimeKind.Unspecified);
        var offset = assumeUtc ? TimeSpan.Zero : TimeZoneInfo.Local.GetUtcOffset(dt);
        var dto = new DateTimeOffset(dt, offset);

        string? warning = null;
        if (dow.HasValue)
        {
            var expectedDow = layout == RtcBcdLayout.SevenByteDs1307
                ? ToDs1307DayOfWeek(dt.DayOfWeek)
                : ToIsoDayOfWeek(dt.DayOfWeek);
            if (dow.Value != expectedDow)
            {
                warning = $"提示：输入的星期值 {dow.Value:D2} 与 {year:D4}-{month:D2}-{day:D2} 实际星期（{DayOfWeekToZh(dt.DayOfWeek)}，应为 {expectedDow:D2}）不一致";
            }
        }

        result = FromDateTimeOffset(dto, useUtcForBcd: assumeUtc, warningMessage: warning);
        return true;
    }

    /// <summary>宽容解析 BCD RTC HEX 文本（容忍空格、逗号、短横线、冒号与 0x 前缀）。</summary>
    public static bool TryFromBcdBytes(
        string? hexText,
        RtcBcdLayout layout,
        out TimestampSnapshot? result,
        out string? error,
        bool assumeUtc = false)
    {
        result = null;
        if (!ToolkitHexParser.TryParseBytes(hexText, out var bytes, out error))
            return false;

        if (bytes.Length == 0)
        {
            error = "请输入 BCD RTC HEX 字节流";
            return false;
        }

        return TryFromBcdBytes(bytes, layout, out result, out error, assumeUtc);
    }

    /// <summary>将指定时间编码为嵌入式 BCD RTC 字节数组；年份不在 2000–2099 范围时返回 null。</summary>
    public static byte[]? FormatBcdBytes(DateTimeOffset time, RtcBcdLayout layout, bool useUtc = false)
    {
        var t = useUtc ? time.ToUniversalTime() : time.ToLocalTime();
        if (t.Year < 2000 || t.Year > 2099)
            return null;

        return EncodeBcd(t, layout);
    }

    private static byte[] EncodeBcd(DateTimeOffset t, RtcBcdLayout layout)
    {
        var yy = ToBcdByte(t.Year - 2000);
        var mm = ToBcdByte(t.Month);
        var dd = ToBcdByte(t.Day);
        var hh = ToBcdByte(t.Hour);
        var mi = ToBcdByte(t.Minute);
        var ss = ToBcdByte(t.Second);

        return layout switch
        {
            RtcBcdLayout.SixByteYmdHms => [yy, mm, dd, hh, mi, ss],
            RtcBcdLayout.SevenByteYmdDowHms => [yy, mm, dd, ToBcdByte(ToIsoDayOfWeek(t.DayOfWeek)), hh, mi, ss],
            RtcBcdLayout.SevenByteDs1307 => [ss, mi, hh, ToBcdByte(ToDs1307DayOfWeek(t.DayOfWeek)), dd, mm, yy],
            _ => throw new ArgumentOutOfRangeException(nameof(layout)),
        };
    }

    private static byte ToBcdByte(int value)
        => (byte)(((value / 10) << 4) | (value % 10));

    private static bool TryDecodeBcdByte(byte b, int position1Based, string fieldName, out int value, out string? error)
    {
        var hi = b >> 4;
        var lo = b & 0x0F;
        if (hi > 9 || lo > 9)
        {
            value = 0;
            error = $"第 {position1Based} 字节 0x{b:X2}（{fieldName}）包含非法 BCD 半字节（0xA~0xF）";
            return false;
        }

        value = hi * 10 + lo;
        error = null;
        return true;
    }

    private static int ToIsoDayOfWeek(DayOfWeek dow)
        => dow == DayOfWeek.Sunday ? 7 : (int)dow;

    private static int ToDs1307DayOfWeek(DayOfWeek dow)
        => (int)dow + 1;

    private static string DayOfWeekToZh(DayOfWeek dow) => dow switch
    {
        DayOfWeek.Monday => "周一",
        DayOfWeek.Tuesday => "周二",
        DayOfWeek.Wednesday => "周三",
        DayOfWeek.Thursday => "周四",
        DayOfWeek.Friday => "周五",
        DayOfWeek.Saturday => "周六",
        DayOfWeek.Sunday => "周日",
        _ => string.Empty,
    };

    private static string GetHexKindNameZh(TimestampHexKind kind) => kind switch
    {
        TimestampHexKind.UInt32SecondsBigEndian => "32位 Unix 秒 (大端)",
        TimestampHexKind.UInt32SecondsLittleEndian => "32位 Unix 秒 (小端)",
        TimestampHexKind.Int64SecondsBigEndian => "64位 Unix 秒 (大端)",
        TimestampHexKind.Int64SecondsLittleEndian => "64位 Unix 秒 (小端)",
        TimestampHexKind.Int64MillisecondsBigEndian => "64位 Unix 毫秒 (大端)",
        TimestampHexKind.Int64MillisecondsLittleEndian => "64位 Unix 毫秒 (小端)",
        _ => kind.ToString(),
    };

    private static string GetLayoutDescriptionZh(RtcBcdLayout layout) => layout switch
    {
        RtcBcdLayout.SixByteYmdHms => "6 字节 BCD RTC (YY MM DD HH MM SS)",
        RtcBcdLayout.SevenByteYmdDowHms => "7 字节 BCD RTC (YY MM DD DOW HH MM SS)",
        RtcBcdLayout.SevenByteDs1307 => "7 字节 DS1307 BCD RTC (SS MM HH DOW DD MM YY)",
        _ => layout.ToString(),
    };

    private static bool TryParseInt64Token(string? text, string label, out long value, out string? error)
    {
        value = 0;
        error = null;

        if (string.IsNullOrWhiteSpace(text))
        {
            error = $"{label}不能为空";
            return false;
        }

        var cleaned = text.Trim().Replace("_", string.Empty, StringComparison.Ordinal).Replace(" ", string.Empty, StringComparison.Ordinal);
        if (cleaned.StartsWith("0x", StringComparison.OrdinalIgnoreCase))
        {
            if (long.TryParse(cleaned.AsSpan(2), NumberStyles.HexNumber, CultureInfo.InvariantCulture, out value))
                return true;

            error = $"{label}十六进制数值 \"{text.Trim()}\" 无效或超出 64 位范围";
            return false;
        }

        if (long.TryParse(cleaned, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out value))
            return true;

        error = $"{label} \"{text.Trim()}\" 不是合法整数";
        return false;
    }

    private static bool Fail(string message, out TimestampSnapshot? result, out string? error)
    {
        result = null;
        error = message;
        return false;
    }
}
