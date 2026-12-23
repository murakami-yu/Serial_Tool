//! Unix timestamp, ISO-8601 / civil datetime, 32/64-bit HEX endian, and 6/7-byte BCD RTC converter.
//!
//! 1:1 port of `SerialTool.Core/Toolkit/TimestampRtcConverter.cs` using zero-dependency
//! Howard Hinnant proleptic Gregorian civil-date math.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::hex;
use crate::toolkit::hardware_net::try_parse_toolkit_hex_bytes;

const MIN_UNIX_SECONDS: i64 = -62_135_596_800; // 0001-01-01T00:00:00Z
const MAX_UNIX_SECONDS: i64 = 253_402_300_799; // 9999-12-31T23:59:59Z
const MIN_UNIX_MILLIS: i64 = MIN_UNIX_SECONDS * 1000;
const MAX_UNIX_MILLIS: i64 = MAX_UNIX_SECONDS * 1000 + 999;

/// Embedded BCD RTC byte layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RtcBcdLayout {
    SixByteYmdHms = 0,
    SevenByteYmdDowHms = 1,
    SevenByteDs1307 = 2,
}

/// Timestamp HEX byte-order format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimestampHexKind {
    UInt32SecondsBigEndian = 0,
    UInt32SecondsLittleEndian = 1,
    Int64SecondsBigEndian = 2,
    Int64SecondsLittleEndian = 3,
    Int64MillisecondsBigEndian = 4,
    Int64MillisecondsLittleEndian = 5,
}

/// Lightweight UTC/offset timestamp value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTimeOffsetUtc {
    pub unix_ms: i64,
    pub offset_minutes: i32,
}

impl DateTimeOffsetUtc {
    #[must_use]
    pub fn from_ymd_hms_offset(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
        millis: u32,
        offset_minutes: i32,
    ) -> Option<Self> {
        if !(1..=9999).contains(&year) || !(1..=12).contains(&month) {
            return None;
        }
        let max_d = days_in_month(year, month);
        if day < 1 || day > max_d || hour > 23 || minute > 59 || second > 59 || millis > 999 {
            return None;
        }
        let days = days_from_civil(year, month, day);
        let local_secs = days * 86_400
            + i64::from(hour) * 3600
            + i64::from(minute) * 60
            + i64::from(second);
        let utc_secs = local_secs - i64::from(offset_minutes) * 60;
        let unix_ms = utc_secs * 1000 + i64::from(millis);
        Some(Self {
            unix_ms,
            offset_minutes,
        })
    }

    #[must_use]
    pub fn unix_seconds(self) -> i64 {
        self.unix_ms.div_euclid(1000)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtcBcdBreakdown {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub iso_day_of_week: u32,
    pub ds1307_day_of_week: u32,
    pub day_of_week_zh: &'static str,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimestampSnapshot {
    pub unix_seconds: i64,
    pub unix_milliseconds: i64,
    pub local_time_text: String,
    pub local_time_with_ms_text: String,
    pub utc_time_text: String,
    pub iso8601_utc: String,
    pub iso8601_local: String,
    pub is_uint32_seconds_in_range: bool,
    pub hex32_seconds_big_endian: Option<String>,
    pub hex32_seconds_little_endian: Option<String>,
    pub hex64_seconds_big_endian: String,
    pub hex64_seconds_little_endian: String,
    pub hex64_milliseconds_big_endian: String,
    pub hex64_milliseconds_little_endian: String,
    pub is_bcd_rtc_in_range: bool,
    pub bcd6_bytes: Option<[u8; 6]>,
    pub bcd6_hex: Option<String>,
    pub bcd7_bytes: Option<[u8; 7]>,
    pub bcd7_hex: Option<String>,
    pub bcd7_ds1307_bytes: Option<[u8; 7]>,
    pub bcd7_ds1307_hex: Option<String>,
    pub bcd_breakdown: Option<RtcBcdBreakdown>,
    pub warning_message: Option<String>,
}

pub struct TimestampRtcConverter;

impl TimestampRtcConverter {
    /// Current system wall clock snapshot (UTC offset 0 by default; UI can supply local offset minutes).
    #[must_use]
    pub fn from_now(use_utc_for_bcd: bool) -> TimestampSnapshot {
        let unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        Self::from_datetime_offset(
            DateTimeOffsetUtc {
                unix_ms,
                offset_minutes: 0,
            },
            use_utc_for_bcd,
            None,
        )
    }

    #[must_use]
    pub fn from_datetime_offset(
        value: DateTimeOffsetUtc,
        use_utc_for_bcd: bool,
        warning_message: Option<String>,
    ) -> TimestampSnapshot {
        let unix_ms = value.unix_ms;
        let unix_sec = unix_ms.div_euclid(1000);
        let ms_part = unix_ms.rem_euclid(1000) as u32;

        let utc = decompose_civil(unix_sec);
        let local_sec = unix_sec + i64::from(value.offset_minutes) * 60;
        let local = decompose_civil(local_sec);

        let local_text = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            local.year, local.month, local.day, local.hour, local.minute, local.second
        );
        let local_ms_text = format!("{local_text}.{ms_part:03}");
        let utc_text = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            utc.year, utc.month, utc.day, utc.hour, utc.minute, utc.second
        );
        let iso_utc = if ms_part == 0 {
            format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
                utc.year, utc.month, utc.day, utc.hour, utc.minute, utc.second
            )
        } else {
            format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{ms_part:03}Z",
                utc.year, utc.month, utc.day, utc.hour, utc.minute, utc.second
            )
        };
        let off_sign = if value.offset_minutes >= 0 { '+' } else { '-' };
        let off_abs = value.offset_minutes.unsigned_abs();
        let iso_local = if ms_part == 0 {
            format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{off_sign}{:02}:{:02}",
                local.year,
                local.month,
                local.day,
                local.hour,
                local.minute,
                local.second,
                off_abs / 60,
                off_abs % 60
            )
        } else {
            format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{ms_part:03}{off_sign}{:02}:{:02}",
                local.year,
                local.month,
                local.day,
                local.hour,
                local.minute,
                local.second,
                off_abs / 60,
                off_abs % 60
            )
        };

        let in_u32 = (0..=i64::from(u32::MAX)).contains(&unix_sec);
        let (hex32_be, hex32_le) = if in_u32 {
            let u = unix_sec as u32;
            (
                Some(hex::encode(&u.to_be_bytes())),
                Some(hex::encode(&u.to_le_bytes())),
            )
        } else {
            (None, None)
        };

        let hex64_sec_be = hex::encode(&unix_sec.to_be_bytes());
        let hex64_sec_le = hex::encode(&unix_sec.to_le_bytes());
        let hex64_ms_be = hex::encode(&unix_ms.to_be_bytes());
        let hex64_ms_le = hex::encode(&unix_ms.to_le_bytes());

        let bcd_t = if use_utc_for_bcd { utc } else { local };
        let in_bcd = (2000..=2099).contains(&bcd_t.year);
        let (bcd6, bcd6_hex, bcd7, bcd7_hex, bcd7_ds, bcd7_ds_hex, breakdown) = if in_bcd {
            let yy = to_bcd_byte((bcd_t.year - 2000) as u32);
            let mm = to_bcd_byte(bcd_t.month);
            let dd = to_bcd_byte(bcd_t.day);
            let hh = to_bcd_byte(bcd_t.hour);
            let mi = to_bcd_byte(bcd_t.minute);
            let ss = to_bcd_byte(bcd_t.second);
            let b6 = [yy, mm, dd, hh, mi, ss];
            let b7 = [yy, mm, dd, to_bcd_byte(bcd_t.iso_dow), hh, mi, ss];
            let b7_ds = [ss, mi, hh, to_bcd_byte(bcd_t.ds1307_dow), dd, mm, yy];
            let bd = RtcBcdBreakdown {
                year: bcd_t.year,
                month: bcd_t.month,
                day: bcd_t.day,
                iso_day_of_week: bcd_t.iso_dow,
                ds1307_day_of_week: bcd_t.ds1307_dow,
                day_of_week_zh: iso_dow_to_zh(bcd_t.iso_dow),
                hour: bcd_t.hour,
                minute: bcd_t.minute,
                second: bcd_t.second,
            };
            (
                Some(b6),
                Some(hex::encode(&b6)),
                Some(b7),
                Some(hex::encode(&b7)),
                Some(b7_ds),
                Some(hex::encode(&b7_ds)),
                Some(bd),
            )
        } else {
            (None, None, None, None, None, None, None)
        };

        TimestampSnapshot {
            unix_seconds: unix_sec,
            unix_milliseconds: unix_ms,
            local_time_text: local_text,
            local_time_with_ms_text: local_ms_text,
            utc_time_text: utc_text,
            iso8601_utc: iso_utc,
            iso8601_local: iso_local,
            is_uint32_seconds_in_range: in_u32,
            hex32_seconds_big_endian: hex32_be,
            hex32_seconds_little_endian: hex32_le,
            hex64_seconds_big_endian: hex64_sec_be,
            hex64_seconds_little_endian: hex64_sec_le,
            hex64_milliseconds_big_endian: hex64_ms_be,
            hex64_milliseconds_little_endian: hex64_ms_le,
            is_bcd_rtc_in_range: in_bcd,
            bcd6_bytes: bcd6,
            bcd6_hex,
            bcd7_bytes: bcd7,
            bcd7_hex,
            bcd7_ds1307_bytes: bcd7_ds,
            bcd7_ds1307_hex: bcd7_ds_hex,
            bcd_breakdown: breakdown,
            warning_message,
        }
    }

    pub fn try_from_unix_seconds(
        unix_seconds: i64,
        use_utc_for_bcd: bool,
    ) -> Result<TimestampSnapshot, String> {
        if !(MIN_UNIX_SECONDS..=MAX_UNIX_SECONDS).contains(&unix_seconds) {
            return Err(format!(
                "Unix 秒时间戳 {unix_seconds} 超出有效范围（{MIN_UNIX_SECONDS} ~ {MAX_UNIX_SECONDS}）"
            ));
        }
        Ok(Self::from_datetime_offset(
            DateTimeOffsetUtc {
                unix_ms: unix_seconds * 1000,
                offset_minutes: 0,
            },
            use_utc_for_bcd,
            None,
        ))
    }

    pub fn try_from_unix_seconds_str(
        text: Option<&str>,
        use_utc_for_bcd: bool,
    ) -> Result<TimestampSnapshot, String> {
        let secs = parse_i64_token(text, "Unix 秒时间戳")?;
        Self::try_from_unix_seconds(secs, use_utc_for_bcd)
    }

    pub fn try_from_unix_milliseconds(
        unix_ms: i64,
        use_utc_for_bcd: bool,
    ) -> Result<TimestampSnapshot, String> {
        if !(MIN_UNIX_MILLIS..=MAX_UNIX_MILLIS).contains(&unix_ms) {
            return Err(format!(
                "Unix 毫秒时间戳 {unix_ms} 超出有效范围（{MIN_UNIX_MILLIS} ~ {MAX_UNIX_MILLIS}）"
            ));
        }
        Ok(Self::from_datetime_offset(
            DateTimeOffsetUtc {
                unix_ms,
                offset_minutes: 0,
            },
            use_utc_for_bcd,
            None,
        ))
    }

    pub fn try_from_unix_milliseconds_str(
        text: Option<&str>,
        use_utc_for_bcd: bool,
    ) -> Result<TimestampSnapshot, String> {
        let ms = parse_i64_token(text, "Unix 毫秒时间戳")?;
        Self::try_from_unix_milliseconds(ms, use_utc_for_bcd)
    }

    pub fn try_from_datetime_text(
        text: Option<&str>,
        assume_utc_when_no_offset: bool,
        use_utc_for_bcd: bool,
    ) -> Result<TimestampSnapshot, String> {
        let Some(raw) = text else {
            return Err("日期时间文本不能为空".to_owned());
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("日期时间文本不能为空".to_owned());
        }
        let dto = parse_datetime_text(trimmed, assume_utc_when_no_offset).ok_or_else(|| {
            format!("无法解析日期时间 \"{trimmed}\"（示例：2026-04-15 14:30:00 或 2026-04-15T06:30:00Z）")
        })?;
        Ok(Self::from_datetime_offset(dto, use_utc_for_bcd, None))
    }

    pub fn try_from_hex_bytes(
        bytes: &[u8],
        kind: TimestampHexKind,
        use_utc_for_bcd: bool,
    ) -> Result<TimestampSnapshot, String> {
        let expected = match kind {
            TimestampHexKind::UInt32SecondsBigEndian
            | TimestampHexKind::UInt32SecondsLittleEndian => 4,
            _ => 8,
        };
        if bytes.len() != expected {
            return Err(format!(
                "{} 需要 {expected} 字节，当前为 {} 字节",
                hex_kind_name_zh(kind),
                bytes.len()
            ));
        }
        match kind {
            TimestampHexKind::UInt32SecondsBigEndian => {
                let v = u32::from_be_bytes(bytes.try_into().unwrap());
                Self::try_from_unix_seconds(i64::from(v), use_utc_for_bcd)
            }
            TimestampHexKind::UInt32SecondsLittleEndian => {
                let v = u32::from_le_bytes(bytes.try_into().unwrap());
                Self::try_from_unix_seconds(i64::from(v), use_utc_for_bcd)
            }
            TimestampHexKind::Int64SecondsBigEndian => {
                let v = i64::from_be_bytes(bytes.try_into().unwrap());
                Self::try_from_unix_seconds(v, use_utc_for_bcd)
            }
            TimestampHexKind::Int64SecondsLittleEndian => {
                let v = i64::from_le_bytes(bytes.try_into().unwrap());
                Self::try_from_unix_seconds(v, use_utc_for_bcd)
            }
            TimestampHexKind::Int64MillisecondsBigEndian => {
                let v = i64::from_be_bytes(bytes.try_into().unwrap());
                Self::try_from_unix_milliseconds(v, use_utc_for_bcd)
            }
            TimestampHexKind::Int64MillisecondsLittleEndian => {
                let v = i64::from_le_bytes(bytes.try_into().unwrap());
                Self::try_from_unix_milliseconds(v, use_utc_for_bcd)
            }
        }
    }

    pub fn try_from_hex_str(
        hex_text: Option<&str>,
        kind: TimestampHexKind,
        use_utc_for_bcd: bool,
    ) -> Result<TimestampSnapshot, String> {
        let bytes = try_parse_toolkit_hex_bytes(hex_text, false, false)?;
        if bytes.is_empty() {
            return Err("请输入 HEX 字节流".to_owned());
        }
        Self::try_from_hex_bytes(&bytes, kind, use_utc_for_bcd)
    }

    pub fn try_from_bcd_bytes(
        bytes: &[u8],
        layout: RtcBcdLayout,
        assume_utc: bool,
    ) -> Result<TimestampSnapshot, String> {
        let expected_len = if layout == RtcBcdLayout::SixByteYmdHms { 6 } else { 7 };
        if bytes.len() != expected_len {
            return Err(format!(
                "{} 需要 {expected_len} 字节，当前为 {} 字节",
                layout_desc_zh(layout),
                bytes.len()
            ));
        }

        let (yy, month, day, dow, hour, minute, second) = match layout {
            RtcBcdLayout::SixByteYmdHms => (
                decode_bcd_byte(bytes[0], 1, "年(YY)")?,
                decode_bcd_byte(bytes[1], 2, "月(MM)")?,
                decode_bcd_byte(bytes[2], 3, "日(DD)")?,
                None,
                decode_bcd_byte(bytes[3], 4, "时(HH)")?,
                decode_bcd_byte(bytes[4], 5, "分(MM)")?,
                decode_bcd_byte(bytes[5], 6, "秒(SS)")?,
            ),
            RtcBcdLayout::SevenByteYmdDowHms => (
                decode_bcd_byte(bytes[0], 1, "年(YY)")?,
                decode_bcd_byte(bytes[1], 2, "月(MM)")?,
                decode_bcd_byte(bytes[2], 3, "日(DD)")?,
                Some(decode_bcd_byte(bytes[3], 4, "星期(DOW)")?),
                decode_bcd_byte(bytes[4], 5, "时(HH)")?,
                decode_bcd_byte(bytes[5], 6, "分(MM)")?,
                decode_bcd_byte(bytes[6], 7, "秒(SS)")?,
            ),
            RtcBcdLayout::SevenByteDs1307 => (
                decode_bcd_byte(bytes[6], 7, "年(YY)")?,
                decode_bcd_byte(bytes[5], 6, "月(MM)")?,
                decode_bcd_byte(bytes[4], 5, "日(DD)")?,
                Some(decode_bcd_byte(bytes[3], 4, "星期(DOW)")?),
                decode_bcd_byte(bytes[2], 3, "时(HH)")?,
                decode_bcd_byte(bytes[1], 2, "分(MM)")?,
                decode_bcd_byte(bytes[0], 1, "秒(SS)")?,
            ),
        };

        let year = 2000 + yy as i32;
        if !(1..=12).contains(&month) {
            return Err(format!("月份 {month:02} 超出合法范围（01~12）"));
        }
        let max_days = days_in_month(year, month);
        if day < 1 || day > max_days {
            return Err(format!(
                "日期 {year:04}-{month:02}-{day:02} 非法（{year} 年 {month} 月仅有 {max_days} 天）"
            ));
        }
        if let Some(d) = dow
            && !(1..=7).contains(&d)
        {
            return Err(format!("星期值 {d:02} 超出合法范围（01~07）"));
        }
        if hour > 23 {
            return Err(format!("小时 {hour:02} 超出合法范围（00~23）"));
        }
        if minute > 59 {
            return Err(format!("分钟 {minute:02} 超出合法范围（00~59）"));
        }
        if second > 59 {
            return Err(format!("秒数 {second:02} 超出合法范围（00~59）"));
        }

        let dto = DateTimeOffsetUtc::from_ymd_hms_offset(
            year,
            month,
            day,
            hour,
            minute,
            second,
            0,
            0,
        )
        .ok_or_else(|| "无效日期时间".to_owned())?;

        let civil = decompose_civil(dto.unix_seconds());
        let warning = dow.and_then(|d| {
            let expected = if layout == RtcBcdLayout::SevenByteDs1307 {
                civil.ds1307_dow
            } else {
                civil.iso_dow
            };
            if d != expected {
                Some(format!(
                    "提示：输入的星期值 {d:02} 与 {year:04}-{month:02}-{day:02} 实际星期（{}，应为 {expected:02}）不一致",
                    iso_dow_to_zh(civil.iso_dow)
                ))
            } else {
                None
            }
        });

        Ok(Self::from_datetime_offset(dto, assume_utc, warning))
    }

    pub fn try_from_bcd_str(
        hex_text: Option<&str>,
        layout: RtcBcdLayout,
        assume_utc: bool,
    ) -> Result<TimestampSnapshot, String> {
        let bytes = try_parse_toolkit_hex_bytes(hex_text, false, false)?;
        if bytes.is_empty() {
            return Err("请输入 BCD RTC HEX 字节流".to_owned());
        }
        Self::try_from_bcd_bytes(&bytes, layout, assume_utc)
    }
}

#[derive(Debug, Clone, Copy)]
struct CivilDateTime {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    iso_dow: u32,    // 1=Mon .. 7=Sun
    ds1307_dow: u32, // 1=Sun .. 7=Sat
}

/// Howard Hinnant's exact days-from-civil (1970-01-01 = 0).
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Howard Hinnant's exact civil-from-days (1970-01-01 = 0).
fn decompose_civil(unix_secs: i64) -> CivilDateTime {
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400) as u32;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (mp + if mp < 10 { 3 } else { -9 }) as u32;
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;

    // 1970-01-01 was Thursday (ISO=4, DS1307=5)
    let iso_dow = ((days + 3).rem_euclid(7) + 1) as u32;
    let ds1307_dow = if iso_dow == 7 { 1 } else { iso_dow + 1 };

    CivilDateTime {
        year,
        month: m,
        day: d,
        hour,
        minute,
        second,
        iso_dow,
        ds1307_dow,
    }
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap_year(year) { 29 } else { 28 },
        _ => 0,
    }
}

fn to_bcd_byte(v: u32) -> u8 {
    (((v / 10) << 4) | (v % 10)) as u8
}

fn decode_bcd_byte(b: u8, pos1: usize, field: &str) -> Result<u32, String> {
    let hi = b >> 4;
    let lo = b & 0x0F;
    if hi > 9 || lo > 9 {
        return Err(format!(
            "第 {pos1} 字节 0x{b:02X}（{field}）包含非法 BCD 半字节（0xA~0xF）"
        ));
    }
    Ok(u32::from(hi) * 10 + u32::from(lo))
}

fn iso_dow_to_zh(iso_dow: u32) -> &'static str {
    match iso_dow {
        1 => "周一",
        2 => "周二",
        3 => "周三",
        4 => "周四",
        5 => "周五",
        6 => "周六",
        7 => "周日",
        _ => "",
    }
}

fn hex_kind_name_zh(kind: TimestampHexKind) -> &'static str {
    match kind {
        TimestampHexKind::UInt32SecondsBigEndian => "32位 Unix 秒 (大端)",
        TimestampHexKind::UInt32SecondsLittleEndian => "32位 Unix 秒 (小端)",
        TimestampHexKind::Int64SecondsBigEndian => "64位 Unix 秒 (大端)",
        TimestampHexKind::Int64SecondsLittleEndian => "64位 Unix 秒 (小端)",
        TimestampHexKind::Int64MillisecondsBigEndian => "64位 Unix 毫秒 (大端)",
        TimestampHexKind::Int64MillisecondsLittleEndian => "64位 Unix 毫秒 (小端)",
    }
}

fn layout_desc_zh(layout: RtcBcdLayout) -> &'static str {
    match layout {
        RtcBcdLayout::SixByteYmdHms => "6 字节 BCD RTC (YY MM DD HH MM SS)",
        RtcBcdLayout::SevenByteYmdDowHms => "7 字节 BCD RTC (YY MM DD DOW HH MM SS)",
        RtcBcdLayout::SevenByteDs1307 => "7 字节 DS1307 BCD RTC (SS MM HH DOW DD MM YY)",
    }
}

fn parse_i64_token(text: Option<&str>, label: &str) -> Result<i64, String> {
    let Some(raw) = text else {
        return Err(format!("{label}不能为空"));
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("{label}不能为空"));
    }
    let cleaned: String = trimmed.chars().filter(|&c| c != '_' && c != ' ').collect();
    if let Some(hex_part) = cleaned
        .strip_prefix("0x")
        .or_else(|| cleaned.strip_prefix("0X"))
    {
        return i64::from_str_radix(hex_part, 16)
            .map_err(|_| format!("{label}十六进制数值 \"{trimmed}\" 无效或超出 64 位范围"));
    }
    cleaned
        .parse::<i64>()
        .map_err(|_| format!("{label} \"{trimmed}\" 不是合法整数"))
}

fn parse_datetime_text(s: &str, _assume_utc: bool) -> Option<DateTimeOffsetUtc> {
    // Support YYYY-MM-DD[T| ]HH:MM[:SS[.fff]][Z|+HH:MM|-HH:MM] and YYYY/MM/DD ...
    let bytes = s.as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    let sep = bytes[4];
    if sep != b'-' && sep != b'/' || bytes[7] != sep {
        return None;
    }
    let year: i32 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day: u32 = s[8..10].parse().ok()?;

    let rest = s[10..].trim();
    if rest.is_empty() {
        return DateTimeOffsetUtc::from_ymd_hms_offset(year, month, day, 0, 0, 0, 0, 0);
    }

    let time_part = rest.strip_prefix(['T', 't']).unwrap_or(rest).trim();
    // Separate timezone suffix (`Z`, `+HH:MM`, `-HH:MM`)
    let (core_time, offset_minutes) = if let Some(stripped) = time_part.strip_suffix(['Z', 'z']) {
        (stripped, 0i32)
    } else if let Some(sign_pos) = time_part.rfind(['+', '-']) {
        let tz = &time_part[sign_pos..];
        let sign = if tz.starts_with('-') { -1 } else { 1 };
        let tz_body = &tz[1..];
        let (th, tm) = if let Some((h, m)) = tz_body.split_once(':') {
            (h.parse::<i32>().ok()?, m.parse::<i32>().ok()?)
        } else if tz_body.len() == 4 {
            (tz_body[0..2].parse::<i32>().ok()?, tz_body[2..4].parse::<i32>().ok()?)
        } else {
            return None;
        };
        (&time_part[..sign_pos], sign * (th * 60 + tm))
    } else {
        (time_part, 0i32)
    };

    let (hms, millis) = if let Some((left, frac)) = core_time.split_once('.') {
        let mut padded = frac.chars().take(3).collect::<String>();
        while padded.len() < 3 {
            padded.push('0');
        }
        (left, padded.parse::<u32>().ok()?)
    } else {
        (core_time, 0u32)
    };

    let parts: Vec<&str> = hms.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let hour: u32 = parts[0].parse().ok()?;
    let minute: u32 = parts[1].parse().ok()?;
    let second: u32 = if parts.len() == 3 {
        parts[2].parse().ok()?
    } else {
        0
    };

    DateTimeOffsetUtc::from_ymd_hms_offset(
        year,
        month,
        day,
        hour,
        minute,
        second,
        millis,
        offset_minutes,
    )
}
