//! IEEE-754 Float32 / Double64 & 16/32/64-bit integer multi-endian converter and bit-level dissector.
//!
//! 1:1 port of `SerialTool.Core/Toolkit/FloatEndianConverter.cs`.

use crate::hex;
use crate::toolkit::encoding::EncodingConverter;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteOrder2 {
    AbBigEndian = 0,
    BaLittleEndian = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteOrder4 {
    AbcdBigEndian = 0,
    DcbaLittleEndian = 1,
    CdabWordSwapLe = 2,
    BadcByteSwapBe = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteOrder8 {
    BigEndian = 0,
    LittleEndian = 1,
    WordSwapLe = 2,
    DWordSwap = 3,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Int16OrderResult {
    pub order: ByteOrder2,
    pub order_code: &'static str,
    pub label_zh: &'static str,
    pub hex_bytes: String,
    pub int16_value: i16,
    pub uint16_value: u16,
}

impl Int16OrderResult {
    #[must_use]
    pub fn raw_hex(&self) -> String {
        format!("0x{:04X}", self.uint16_value)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Float32OrderResult {
    pub order: ByteOrder4,
    pub order_code: &'static str,
    pub label_zh: &'static str,
    pub hex_bytes: String,
    pub float32_value: f32,
    pub float32_text: String,
    pub int32_value: i32,
    pub uint32_value: u32,
}

impl Float32OrderResult {
    #[must_use]
    pub fn raw_hex(&self) -> String {
        format!("0x{:08X}", self.uint32_value)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Double64OrderResult {
    pub order: ByteOrder8,
    pub order_code: &'static str,
    pub label_zh: &'static str,
    pub hex_bytes: String,
    pub double64_value: f64,
    pub double64_text: String,
    pub int64_value: i64,
    pub uint64_value: u64,
}

impl Double64OrderResult {
    #[must_use]
    pub fn raw_hex(&self) -> String {
        format!("0x{:016X}", self.uint64_value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ieee754Breakdown {
    pub is_double: bool,
    pub sign_bit: i32,
    pub raw_exponent: u32,
    pub unbiased_exponent: i32,
    pub raw_mantissa: u64,
    pub sign_bits: &'static str,
    pub exponent_bits: String,
    pub mantissa_bits: String,
    pub classification: &'static str,
}

impl Ieee754Breakdown {
    #[must_use]
    pub const fn bias(&self) -> i32 {
        if self.is_double { 1023 } else { 127 }
    }

    #[must_use]
    pub const fn classification_zh(&self) -> &'static str {
        match self.classification.as_bytes() {
            b"Normal" => "规格化数",
            b"Subnormal" => "非规格化数",
            b"Zero" => if self.sign_bit == 1 { "负零 (-0)" } else { "零 (+0)" },
            b"+Infinity" => "正无穷 (+∞)",
            b"-Infinity" => "负无穷 (-∞)",
            b"NaN" => "非数值 (NaN)",
            _ => self.classification,
        }
    }
}

const ORDERS2: &[(ByteOrder2, &str, &str)] = &[
    (ByteOrder2::AbBigEndian, "AB", "AB (大端 BE)"),
    (ByteOrder2::BaLittleEndian, "BA", "BA (小端 LE)"),
];

const ORDERS4: &[(ByteOrder4, &str, &str)] = &[
    (ByteOrder4::AbcdBigEndian, "ABCD", "ABCD (大端 BE)"),
    (ByteOrder4::DcbaLittleEndian, "DCBA", "DCBA (小端 LE)"),
    (ByteOrder4::CdabWordSwapLe, "CDAB", "CDAB (字交换 LE)"),
    (ByteOrder4::BadcByteSwapBe, "BADC", "BADC (字节交换 BE)"),
];

const ORDERS8: &[(ByteOrder8, &str, &str)] = &[
    (ByteOrder8::BigEndian, "ABCDEFGH", "ABCDEFGH (大端 BE)"),
    (ByteOrder8::LittleEndian, "HGFEDCBA", "HGFEDCBA (小端 LE)"),
    (ByteOrder8::WordSwapLe, "GHEFCDAB", "GHEFCDAB (16位字反序)"),
    (ByteOrder8::DWordSwap, "EFGHABCD", "EFGHABCD (32位双字交换)"),
];

pub struct FloatEndianConverter;

impl FloatEndianConverter {
    pub fn try_parse_fixed_bytes(hex_input: Option<&str>, expected_length: usize) -> Result<Vec<u8>, String> {
        if !matches!(expected_length, 2 | 4 | 8) {
            return Err(format!("仅支持 2、4 或 8 字节宽度（请求：{expected_length}）"));
        }
        let parsed = EncodingConverter::try_parse_hex(hex_input)?;
        if parsed.len() != expected_length {
            return Err(format!(
                "需要恰好 {expected_length} 字节 HEX 数据（当前解析到 {} 字节）",
                parsed.len()
            ));
        }
        Ok(parsed)
    }

    // ---------- 16-bit ----------

    #[must_use]
    pub fn decode_uint16(bytes: &[u8], order: ByteOrder2) -> u16 {
        assert_eq!(bytes.len(), 2);
        let arr = [bytes[0], bytes[1]];
        match order {
            ByteOrder2::AbBigEndian => u16::from_be_bytes(arr),
            ByteOrder2::BaLittleEndian => u16::from_le_bytes(arr),
        }
    }

    #[must_use]
    pub fn decode_int16(bytes: &[u8], order: ByteOrder2) -> i16 {
        Self::decode_uint16(bytes, order) as i16
    }

    #[must_use]
    pub fn encode_uint16(value: u16, order: ByteOrder2) -> [u8; 2] {
        match order {
            ByteOrder2::AbBigEndian => value.to_be_bytes(),
            ByteOrder2::BaLittleEndian => value.to_le_bytes(),
        }
    }

    #[must_use]
    pub fn encode_int16(value: i16, order: ByteOrder2) -> [u8; 2] {
        Self::encode_uint16(value as u16, order)
    }

    #[must_use]
    pub fn decode_all_16(bytes: &[u8]) -> Vec<Int16OrderResult> {
        assert_eq!(bytes.len(), 2);
        let wire_hex = hex::encode(bytes);
        ORDERS2
            .iter()
            .map(|&(order, code, label)| {
                let u = Self::decode_uint16(bytes, order);
                Int16OrderResult {
                    order,
                    order_code: code,
                    label_zh: label,
                    hex_bytes: wire_hex.clone(),
                    int16_value: u as i16,
                    uint16_value: u,
                }
            })
            .collect()
    }

    #[must_use]
    pub fn encode_all_16_i16(value: i16) -> Vec<Int16OrderResult> {
        Self::encode_all_16_u16(value as u16)
    }

    #[must_use]
    pub fn encode_all_16_u16(value: u16) -> Vec<Int16OrderResult> {
        ORDERS2
            .iter()
            .map(|&(order, code, label)| {
                let wire = Self::encode_uint16(value, order);
                Int16OrderResult {
                    order,
                    order_code: code,
                    label_zh: label,
                    hex_bytes: hex::encode(&wire),
                    int16_value: value as i16,
                    uint16_value: value,
                }
            })
            .collect()
    }

    // ---------- 32-bit ----------

    #[must_use]
    pub fn decode_uint32(bytes: &[u8], order: ByteOrder4) -> u32 {
        assert_eq!(bytes.len(), 4);
        let be = reorder4_to_be([bytes[0], bytes[1], bytes[2], bytes[3]], order);
        u32::from_be_bytes(be)
    }

    #[must_use]
    pub fn decode_int32(bytes: &[u8], order: ByteOrder4) -> i32 {
        Self::decode_uint32(bytes, order) as i32
    }

    #[must_use]
    pub fn decode_float32(bytes: &[u8], order: ByteOrder4) -> f32 {
        f32::from_bits(Self::decode_uint32(bytes, order))
    }

    #[must_use]
    pub fn encode_uint32(value: u32, order: ByteOrder4) -> [u8; 4] {
        reorder4_from_be(value.to_be_bytes(), order)
    }

    #[must_use]
    pub fn encode_int32(value: i32, order: ByteOrder4) -> [u8; 4] {
        Self::encode_uint32(value as u32, order)
    }

    #[must_use]
    pub fn encode_float32(value: f32, order: ByteOrder4) -> [u8; 4] {
        Self::encode_uint32(value.to_bits(), order)
    }

    #[must_use]
    pub fn decode_all_32(bytes: &[u8]) -> Vec<Float32OrderResult> {
        assert_eq!(bytes.len(), 4);
        let wire_hex = hex::encode(bytes);
        ORDERS4
            .iter()
            .map(|&(order, code, label)| {
                let u = Self::decode_uint32(bytes, order);
                let f = f32::from_bits(u);
                Float32OrderResult {
                    order,
                    order_code: code,
                    label_zh: label,
                    hex_bytes: wire_hex.clone(),
                    float32_value: f,
                    float32_text: format_f32(f),
                    int32_value: u as i32,
                    uint32_value: u,
                }
            })
            .collect()
    }

    #[must_use]
    pub fn encode_all_32_f32(value: f32) -> Vec<Float32OrderResult> {
        Self::encode_all_32_u32(value.to_bits())
    }

    #[must_use]
    pub fn encode_all_32_u32(value: u32) -> Vec<Float32OrderResult> {
        let f = f32::from_bits(value);
        let f_text = format_f32(f);
        ORDERS4
            .iter()
            .map(|&(order, code, label)| {
                let wire = Self::encode_uint32(value, order);
                Float32OrderResult {
                    order,
                    order_code: code,
                    label_zh: label,
                    hex_bytes: hex::encode(&wire),
                    float32_value: f,
                    float32_text: f_text.clone(),
                    int32_value: value as i32,
                    uint32_value: value,
                }
            })
            .collect()
    }

    // ---------- 64-bit ----------

    #[must_use]
    pub fn decode_uint64(bytes: &[u8], order: ByteOrder8) -> u64 {
        assert_eq!(bytes.len(), 8);
        let arr: [u8; 8] = bytes.try_into().unwrap();
        u64::from_be_bytes(reorder8_to_be(arr, order))
    }

    #[must_use]
    pub fn decode_int64(bytes: &[u8], order: ByteOrder8) -> i64 {
        Self::decode_uint64(bytes, order) as i64
    }

    #[must_use]
    pub fn decode_double64(bytes: &[u8], order: ByteOrder8) -> f64 {
        f64::from_bits(Self::decode_uint64(bytes, order))
    }

    #[must_use]
    pub fn encode_uint64(value: u64, order: ByteOrder8) -> [u8; 8] {
        reorder8_from_be(value.to_be_bytes(), order)
    }

    #[must_use]
    pub fn encode_int64(value: i64, order: ByteOrder8) -> [u8; 8] {
        Self::encode_uint64(value as u64, order)
    }

    #[must_use]
    pub fn encode_double64(value: f64, order: ByteOrder8) -> [u8; 8] {
        Self::encode_uint64(value.to_bits(), order)
    }

    #[must_use]
    pub fn decode_all_64(bytes: &[u8]) -> Vec<Double64OrderResult> {
        assert_eq!(bytes.len(), 8);
        let wire_hex = hex::encode(bytes);
        ORDERS8
            .iter()
            .map(|&(order, code, label)| {
                let u = Self::decode_uint64(bytes, order);
                let d = f64::from_bits(u);
                Double64OrderResult {
                    order,
                    order_code: code,
                    label_zh: label,
                    hex_bytes: wire_hex.clone(),
                    double64_value: d,
                    double64_text: format_f64(d),
                    int64_value: u as i64,
                    uint64_value: u,
                }
            })
            .collect()
    }

    #[must_use]
    pub fn encode_all_64_f64(value: f64) -> Vec<Double64OrderResult> {
        Self::encode_all_64_u64(value.to_bits())
    }

    #[must_use]
    pub fn encode_all_64_u64(value: u64) -> Vec<Double64OrderResult> {
        let d = f64::from_bits(value);
        let d_text = format_f64(d);
        ORDERS8
            .iter()
            .map(|&(order, code, label)| {
                let wire = Self::encode_uint64(value, order);
                Double64OrderResult {
                    order,
                    order_code: code,
                    label_zh: label,
                    hex_bytes: hex::encode(&wire),
                    double64_value: d,
                    double64_text: d_text.clone(),
                    int64_value: value as i64,
                    uint64_value: value,
                }
            })
            .collect()
    }

    // ---------- IEEE-754 Breakdown ----------

    #[must_use]
    pub fn analyze_float32(value: f32) -> Ieee754Breakdown {
        let bits = value.to_bits();
        let sign_bit = ((bits >> 31) & 1) as i32;
        let raw_exp = (bits >> 23) & 0xFF;
        let raw_mantissa = u64::from(bits & 0x7F_FFFF);

        let (unbiased_exp, classification) = if raw_exp == 0xFF {
            let cls = if raw_mantissa != 0 {
                "NaN"
            } else if sign_bit == 0 {
                "+Infinity"
            } else {
                "-Infinity"
            };
            (128, cls)
        } else if raw_exp == 0 {
            if raw_mantissa == 0 {
                (0, "Zero")
            } else {
                (-126, "Subnormal")
            }
        } else {
            (raw_exp as i32 - 127, "Normal")
        };

        Ieee754Breakdown {
            is_double: false,
            sign_bit,
            raw_exponent: raw_exp,
            unbiased_exponent: unbiased_exp,
            raw_mantissa,
            sign_bits: if sign_bit == 0 { "0" } else { "1" },
            exponent_bits: to_fixed_binary(u64::from(raw_exp), 8),
            mantissa_bits: to_fixed_binary(raw_mantissa, 23),
            classification,
        }
    }

    #[must_use]
    pub fn analyze_double64(value: f64) -> Ieee754Breakdown {
        let bits = value.to_bits();
        let sign_bit = ((bits >> 63) & 1) as i32;
        let raw_exp = ((bits >> 52) & 0x7FF) as u32;
        let raw_mantissa = bits & 0x000F_FFFF_FFFF_FFFF;

        let (unbiased_exp, classification) = if raw_exp == 0x7FF {
            let cls = if raw_mantissa != 0 {
                "NaN"
            } else if sign_bit == 0 {
                "+Infinity"
            } else {
                "-Infinity"
            };
            (1024, cls)
        } else if raw_exp == 0 {
            if raw_mantissa == 0 {
                (0, "Zero")
            } else {
                (-1022, "Subnormal")
            }
        } else {
            (raw_exp as i32 - 1023, "Normal")
        };

        Ieee754Breakdown {
            is_double: true,
            sign_bit,
            raw_exponent: raw_exp,
            unbiased_exponent: unbiased_exp,
            raw_mantissa,
            sign_bits: if sign_bit == 0 { "0" } else { "1" },
            exponent_bits: to_fixed_binary(u64::from(raw_exp), 11),
            mantissa_bits: to_fixed_binary(raw_mantissa, 52),
            classification,
        }
    }
}

const fn reorder4_to_be(w: [u8; 4], order: ByteOrder4) -> [u8; 4] {
    match order {
        ByteOrder4::AbcdBigEndian => w,
        ByteOrder4::DcbaLittleEndian => [w[3], w[2], w[1], w[0]],
        ByteOrder4::CdabWordSwapLe => [w[2], w[3], w[0], w[1]],
        ByteOrder4::BadcByteSwapBe => [w[1], w[0], w[3], w[2]],
    }
}

const fn reorder4_from_be(be: [u8; 4], order: ByteOrder4) -> [u8; 4] {
    reorder4_to_be(be, order) // all 4 permutations are involutions!
}

const fn reorder8_to_be(w: [u8; 8], order: ByteOrder8) -> [u8; 8] {
    match order {
        ByteOrder8::BigEndian => w,
        ByteOrder8::LittleEndian => [w[7], w[6], w[5], w[4], w[3], w[2], w[1], w[0]],
        ByteOrder8::WordSwapLe => [w[6], w[7], w[4], w[5], w[2], w[3], w[0], w[1]],
        ByteOrder8::DWordSwap => [w[4], w[5], w[6], w[7], w[0], w[1], w[2], w[3]],
    }
}

const fn reorder8_from_be(be: [u8; 8], order: ByteOrder8) -> [u8; 8] {
    reorder8_to_be(be, order) // all 4 permutations are involutions!
}

fn format_f32(v: f32) -> String {
    if v.is_nan() {
        return "NaN".to_owned();
    }
    if v.is_infinite() {
        return if v.is_sign_positive() { "+Infinity" } else { "-Infinity" }.to_owned();
    }
    if v.to_bits() == 0x8000_0000 {
        return "-0".to_owned();
    }
    format!("{v}")
}

fn format_f64(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_owned();
    }
    if v.is_infinite() {
        return if v.is_sign_positive() { "+Infinity" } else { "-Infinity" }.to_owned();
    }
    if v.to_bits() == 0x8000_0000_0000_0000 {
        return "-0".to_owned();
    }
    format!("{v}")
}

fn to_fixed_binary(value: u64, bit_count: usize) -> String {
    let mut s = String::with_capacity(bit_count);
    for i in (0..bit_count).rev() {
        s.push(if ((value >> i) & 1) != 0 { '1' } else { '0' });
    }
    s
}
