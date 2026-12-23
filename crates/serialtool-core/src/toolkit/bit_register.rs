//! 8/16/32/64-bit register radix converter, bit manipulation, and bit-field extractor.
//!
//! 1:1 port of `SerialTool.Core/Toolkit/BitRegisterModel.cs`.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum BitWidth {
    Bits8 = 8,
    Bits16 = 16,
    Bits32 = 32,
    Bits64 = 64,
}

impl BitWidth {
    #[must_use]
    pub const fn bits(self) -> usize {
        self as usize
    }

    #[must_use]
    pub const fn from_bits(bits: i32) -> Self {
        match bits {
            8 => Self::Bits8,
            16 => Self::Bits16,
            64 => Self::Bits64,
            _ => Self::Bits32,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitFieldResult {
    pub high_bit: usize,
    pub low_bit: usize,
    pub length: usize,
    pub value: u64,
    pub hex_value: String,
    pub bin_value: String,
    pub mask_hex: String,
    pub field_mask_hex: String,
    pub c_expression: String,
}

pub struct BitRegisterModel;

impl BitRegisterModel {
    #[must_use]
    pub const fn get_mask(width: BitWidth) -> u64 {
        match width {
            BitWidth::Bits8 => 0xFF,
            BitWidth::Bits16 => 0xFFFF,
            BitWidth::Bits32 => 0xFFFF_FFFF,
            BitWidth::Bits64 => u64::MAX,
        }
    }

    #[must_use]
    pub const fn mask(raw: u64, width: BitWidth) -> u64 {
        raw & Self::get_mask(width)
    }

    #[must_use]
    pub const fn to_signed(raw: u64, width: BitWidth) -> i64 {
        match width {
            BitWidth::Bits8 => (raw as u8) as i8 as i64,
            BitWidth::Bits16 => (raw as u16) as i16 as i64,
            BitWidth::Bits32 => (raw as u32) as i32 as i64,
            BitWidth::Bits64 => raw as i64,
        }
    }

    #[must_use]
    pub const fn from_signed(signed_value: i64, width: BitWidth) -> u64 {
        (signed_value as u64) & Self::get_mask(width)
    }

    #[must_use]
    pub const fn get_signed_range(width: BitWidth) -> (i64, i64) {
        match width {
            BitWidth::Bits8 => (i8::MIN as i64, i8::MAX as i64),
            BitWidth::Bits16 => (i16::MIN as i64, i16::MAX as i64),
            BitWidth::Bits32 => (i32::MIN as i64, i32::MAX as i64),
            BitWidth::Bits64 => (i64::MIN, i64::MAX),
        }
    }

    #[must_use]
    pub fn format_bin(raw: u64, width: BitWidth, grouped: bool) -> String {
        let bits = width.bits();
        let masked = raw & Self::get_mask(width);
        let mut out = String::with_capacity(bits + bits / 4);
        for i in (0..bits).rev() {
            if grouped && i != bits - 1 && (i + 1) % 4 == 0 {
                out.push(' ');
            }
            out.push(if ((masked >> i) & 1) != 0 { '1' } else { '0' });
        }
        out
    }

    #[must_use]
    pub fn format_oct(raw: u64, width: BitWidth) -> String {
        let masked = raw & Self::get_mask(width);
        format!("{masked:o}")
    }

    #[must_use]
    pub fn format_dec(raw: u64, width: BitWidth, signed: bool) -> String {
        if signed {
            Self::to_signed(raw, width).to_string()
        } else {
            Self::mask(raw, width).to_string()
        }
    }

    #[must_use]
    pub fn format_hex(raw: u64, width: BitWidth, with_prefix: bool, padded: bool) -> String {
        let digits = width.bits() / 4;
        let masked = raw & Self::get_mask(width);
        let body = if padded {
            format!("{masked:0digits$X}")
        } else {
            format!("{masked:X}")
        };
        if with_prefix {
            format!("0x{body}")
        } else {
            body
        }
    }

    pub fn try_parse_bin(text: Option<&str>, width: BitWidth) -> Result<u64, String> {
        let bits = width.bits();
        let Some(raw_text) = text else {
            return Err("二进制输入不能为空".to_owned());
        };
        let trimmed = raw_text.trim();
        if trimmed.is_empty() {
            return Err("二进制输入不能为空".to_owned());
        }
        let s = strip_prefix(trimmed, 'b', 'B');
        let mut acc = 0u64;
        let mut digit_count = 0usize;
        let mut sig_bits = 0usize;
        for c in s.chars() {
            if matches!(c, ' ' | '_' | '\t') {
                continue;
            }
            if !matches!(c, '0' | '1') {
                return Err(format!("非法二进制字符 '{c}'（仅允许 0 / 1）"));
            }
            digit_count += 1;
            if sig_bits > 0 || c == '1' {
                sig_bits += 1;
                if sig_bits > bits {
                    return Err(format!("二进制数值超出 {bits} 位范围"));
                }
            }
            acc = (acc << 1) | u64::from(c == '1');
        }
        if digit_count == 0 {
            return Err("缺少有效二进制数字".to_owned());
        }
        Ok(acc & Self::get_mask(width))
    }

    pub fn try_parse_oct(text: Option<&str>, width: BitWidth) -> Result<u64, String> {
        let bits = width.bits();
        let mask = Self::get_mask(width);
        let Some(raw_text) = text else {
            return Err("八进制输入不能为空".to_owned());
        };
        let trimmed = raw_text.trim();
        if trimmed.is_empty() {
            return Err("八进制输入不能为空".to_owned());
        }
        let s = strip_prefix(trimmed, 'o', 'O');
        let mut acc = 0u64;
        let mut digit_count = 0usize;
        for c in s.chars() {
            if matches!(c, ' ' | '_' | '\t') {
                continue;
            }
            if !('0'..='7').contains(&c) {
                return Err(format!("非法八进制字符 '{c}'（仅允许 0-7）"));
            }
            digit_count += 1;
            let d = u64::from((c as u8) - b'0');
            if acc > (u64::MAX - d) / 8 {
                return Err(format!("八进制数值超出 {bits} 位范围"));
            }
            acc = acc * 8 + d;
            if acc > mask {
                return Err(format!("八进制数值超出 {bits} 位范围（最大 0x{mask:X}）"));
            }
        }
        if digit_count == 0 {
            return Err("缺少有效八进制数字".to_owned());
        }
        Ok(acc)
    }

    pub fn try_parse_dec(text: Option<&str>, width: BitWidth, signed: bool) -> Result<u64, String> {
        let bits = width.bits();
        let Some(raw_text) = text else {
            return Err("十进制输入不能为空".to_owned());
        };
        let trimmed = raw_text.trim();
        if trimmed.is_empty() {
            return Err("十进制输入不能为空".to_owned());
        }
        let normalized: String = trimmed
            .chars()
            .filter(|c| !matches!(c, '_' | ',' | ' ' | '\t'))
            .collect();
        if normalized.is_empty() || normalized == "+" || normalized == "-" {
            return Err("缺少有效十进制数字".to_owned());
        }

        if signed {
            let (min, max) = Self::get_signed_range(width);
            let s_val: i64 = normalized.parse().map_err(|_| {
                format!("十进制数值格式无效或超出 {bits} 位有符号范围（{min} ~ {max}）")
            })?;
            if s_val < min || s_val > max {
                return Err(format!(
                    "十进制数值 {s_val} 超出 {bits} 位有符号范围（{min} ~ {max}）"
                ));
            }
            return Ok(Self::from_signed(s_val, width));
        }

        if normalized.starts_with('-') {
            return Err("无符号模式下不支持负数（请切换至有符号模式）".to_owned());
        }
        let unsigned_str = normalized.strip_prefix('+').unwrap_or(&normalized);
        let max_u = Self::get_mask(width);
        let u_val: u64 = unsigned_str.parse().map_err(|_| {
            format!("十进制数值格式无效或超出 {bits} 位无符号范围（0 ~ {max_u}）")
        })?;
        if u_val > max_u {
            return Err(format!(
                "十进制数值 {u_val} 超出 {bits} 位无符号范围（0 ~ {max_u}）"
            ));
        }
        Ok(u_val)
    }

    pub fn try_parse_hex(text: Option<&str>, width: BitWidth) -> Result<u64, String> {
        let bits = width.bits();
        let mask = Self::get_mask(width);
        let Some(raw_text) = text else {
            return Err("十六进制输入不能为空".to_owned());
        };
        let trimmed = raw_text.trim();
        if trimmed.is_empty() {
            return Err("十六进制输入不能为空".to_owned());
        }
        let s = strip_prefix(trimmed, 'x', 'X');
        let mut acc = 0u64;
        let mut digit_count = 0usize;
        for c in s.chars() {
            if matches!(c, ' ' | '_' | '\t') {
                continue;
            }
            let Some(d) = c.to_digit(16) else {
                return Err(format!("非法十六进制字符 '{c}'（仅允许 0-9 / A-F）"));
            };
            digit_count += 1;
            let d = u64::from(d);
            if acc > (u64::MAX - d) / 16 {
                return Err(format!("十六进制数值超出 {bits} 位范围"));
            }
            acc = (acc << 4) | d;
            if acc > mask {
                return Err(format!("十六进制数值超出 {bits} 位范围（最大 0x{mask:X}）"));
            }
        }
        if digit_count == 0 {
            return Err("缺少有效十六进制数字".to_owned());
        }
        Ok(acc)
    }

    #[must_use]
    pub fn get_bit(raw: u64, bit_index: usize, width: BitWidth) -> bool {
        assert!(bit_index < width.bits());
        ((raw >> bit_index) & 1) != 0
    }

    #[must_use]
    pub fn flip_bit(raw: u64, bit_index: usize, width: BitWidth) -> u64 {
        assert!(bit_index < width.bits());
        (raw ^ (1u64 << bit_index)) & Self::get_mask(width)
    }

    #[must_use]
    pub fn set_bit(raw: u64, bit_index: usize, value: bool, width: BitWidth) -> u64 {
        assert!(bit_index < width.bits());
        let bit = 1u64 << bit_index;
        let updated = if value { raw | bit } else { raw & !bit };
        updated & Self::get_mask(width)
    }

    #[must_use]
    pub const fn clear_all() -> u64 {
        0
    }

    #[must_use]
    pub const fn set_all(width: BitWidth) -> u64 {
        Self::get_mask(width)
    }

    #[must_use]
    pub const fn bitwise_not(raw: u64, width: BitWidth) -> u64 {
        (!raw) & Self::get_mask(width)
    }

    #[must_use]
    pub fn shift_left(raw: u64, width: BitWidth, count: usize) -> u64 {
        if count >= width.bits() {
            return 0;
        }
        ((raw & Self::get_mask(width)) << count) & Self::get_mask(width)
    }

    #[must_use]
    pub fn shift_right_logical(raw: u64, width: BitWidth, count: usize) -> u64 {
        if count >= width.bits() {
            return 0;
        }
        (raw & Self::get_mask(width)) >> count
    }

    #[must_use]
    pub const fn endian_swap(raw: u64, width: BitWidth) -> u64 {
        match width {
            BitWidth::Bits8 => raw & 0xFF,
            BitWidth::Bits16 => (raw as u16).swap_bytes() as u64,
            BitWidth::Bits32 => (raw as u32).swap_bytes() as u64,
            BitWidth::Bits64 => raw.swap_bytes(),
        }
    }

    pub fn try_extract_bit_field(
        raw: u64,
        width: BitWidth,
        high_bit: usize,
        low_bit: usize,
    ) -> Result<BitFieldResult, String> {
        let bits = width.bits();
        let max_bit = bits - 1;
        if low_bit > max_bit || high_bit > max_bit {
            return Err(format!("位索引超出 {bits} 位寄存器范围（有效范围：0 ~ {max_bit}）"));
        }
        if high_bit < low_bit {
            return Err(format!("高位索引（{high_bit}）不能小于低位索引（{low_bit}）"));
        }

        let length = high_bit - low_bit + 1;
        let field_mask = if length == 64 {
            u64::MAX
        } else {
            (1u64 << length) - 1
        };
        let register_mask = (field_mask << low_bit) & Self::get_mask(width);
        let value = ((raw & Self::get_mask(width)) >> low_bit) & field_mask;

        let val_digits = length.div_ceil(4);
        let hex_value = format!("0x{value:0val_digits$X}");

        let mut bin_value = String::with_capacity(length);
        for i in (0..length).rev() {
            bin_value.push(if ((value >> i) & 1) != 0 { '1' } else { '0' });
        }

        let mask_digits = bits / 4;
        let mask_hex = format!("0x{register_mask:0mask_digits$X}");
        let field_mask_hex = format!("0x{field_mask:X}");
        let suffix = if width == BitWidth::Bits64 { "ULL" } else { "U" };
        let c_expression = if low_bit == 0 {
            format!("val & {field_mask_hex}{suffix}")
        } else {
            format!("(val >> {low_bit}) & {field_mask_hex}{suffix}")
        };

        Ok(BitFieldResult {
            high_bit,
            low_bit,
            length,
            value,
            hex_value,
            bin_value,
            mask_hex,
            field_mask_hex,
            c_expression,
        })
    }
}

fn strip_prefix(s: &str, lower: char, upper: char) -> &str {
    let b = s.as_bytes();
    if b.len() >= 2 && b[0] == b'0' && (b[1] == lower as u8 || b[1] == upper as u8) {
        &s[2..]
    } else {
        s
    }
}
