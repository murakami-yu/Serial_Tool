//! 16-preset checksum & Rocksoft parameterized custom CRC calculator (8/16/32-bit).
//!
//! 1:1 port of `SerialTool.Core/Toolkit/ChecksumCalculator.cs`.

use crate::hex;

/// 16 built-in embedded checksum & CRC presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChecksumPreset {
    Xor8 = 0,
    Sum8 = 1,
    Sum16BigEndian = 2,
    Sum16LittleEndian = 3,
    TwosComplement8 = 4,
    Lrc = 5,
    Crc8Smbus = 6,
    Crc8Maxim = 7,
    Crc8Rohc = 8,
    Crc16Modbus = 9,
    Crc16CcittFalse = 10,
    Crc16Xmodem = 11,
    Crc16Ibm = 12,
    Crc16Kermit = 13,
    Crc32Ieee = 14,
    Crc32Mpeg2 = 15,
}

/// Rocksoft parameterized CRC model (8 / 16 / 32 bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CustomCrcParams {
    pub width: u8,
    pub polynomial: u32,
    pub init: u32,
    pub ref_in: bool,
    pub ref_out: bool,
    pub xor_out: u32,
}

/// Single checksum/CRC result row with big/little endian wire formats and full-frame preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksumRowResult {
    pub preset: Option<ChecksumPreset>,
    pub raw_value: u32,
    pub name: String,
    pub category: String,
    pub bit_width: u8,
    pub value_hex: String,
    pub big_endian_hex: String,
    pub little_endian_hex: String,
    pub default_wire_is_big_endian: bool,
    pub full_frame_big_endian: String,
    pub full_frame_little_endian: String,
}

impl ChecksumRowResult {
    #[must_use]
    pub fn default_wire_hex(&self) -> &str {
        if self.default_wire_is_big_endian {
            &self.big_endian_hex
        } else {
            &self.little_endian_hex
        }
    }

    #[must_use]
    pub fn default_full_frame(&self) -> &str {
        if self.default_wire_is_big_endian {
            &self.full_frame_big_endian
        } else {
            &self.full_frame_little_endian
        }
    }
}

struct PresetSpec {
    preset: ChecksumPreset,
    name: &'static str,
    category: &'static str,
    bit_width: u8,
    default_wire_is_big_endian: bool,
    crc_params: Option<CustomCrcParams>,
}

const SPECS: &[PresetSpec] = &[
    PresetSpec { preset: ChecksumPreset::Xor8, name: "XOR-8 (BCC)", category: "基础校验", bit_width: 8, default_wire_is_big_endian: true, crc_params: None },
    PresetSpec { preset: ChecksumPreset::Sum8, name: "SUM-8", category: "基础校验", bit_width: 8, default_wire_is_big_endian: true, crc_params: None },
    PresetSpec { preset: ChecksumPreset::Sum16BigEndian, name: "SUM-16 (大端)", category: "基础校验", bit_width: 16, default_wire_is_big_endian: true, crc_params: None },
    PresetSpec { preset: ChecksumPreset::Sum16LittleEndian, name: "SUM-16 (小端)", category: "基础校验", bit_width: 16, default_wire_is_big_endian: false, crc_params: None },
    PresetSpec { preset: ChecksumPreset::TwosComplement8, name: "8 位补码校验", category: "基础校验", bit_width: 8, default_wire_is_big_endian: true, crc_params: None },
    PresetSpec { preset: ChecksumPreset::Lrc, name: "LRC (Modbus ASCII)", category: "基础校验", bit_width: 8, default_wire_is_big_endian: true, crc_params: None },
    PresetSpec { preset: ChecksumPreset::Crc8Smbus, name: "CRC-8/SMBUS", category: "CRC-8", bit_width: 8, default_wire_is_big_endian: true, crc_params: Some(CustomCrcParams { width: 8, polynomial: 0x07, init: 0x00, ref_in: false, ref_out: false, xor_out: 0x00 }) },
    PresetSpec { preset: ChecksumPreset::Crc8Maxim, name: "CRC-8/MAXIM", category: "CRC-8", bit_width: 8, default_wire_is_big_endian: true, crc_params: Some(CustomCrcParams { width: 8, polynomial: 0x31, init: 0x00, ref_in: true, ref_out: true, xor_out: 0x00 }) },
    PresetSpec { preset: ChecksumPreset::Crc8Rohc, name: "CRC-8/ROHC", category: "CRC-8", bit_width: 8, default_wire_is_big_endian: true, crc_params: Some(CustomCrcParams { width: 8, polynomial: 0x07, init: 0xFF, ref_in: true, ref_out: true, xor_out: 0x00 }) },
    PresetSpec { preset: ChecksumPreset::Crc16Modbus, name: "CRC-16/MODBUS", category: "CRC-16", bit_width: 16, default_wire_is_big_endian: false, crc_params: Some(CustomCrcParams { width: 16, polynomial: 0x8005, init: 0xFFFF, ref_in: true, ref_out: true, xor_out: 0x0000 }) },
    PresetSpec { preset: ChecksumPreset::Crc16CcittFalse, name: "CRC-16/CCITT-FALSE", category: "CRC-16", bit_width: 16, default_wire_is_big_endian: true, crc_params: Some(CustomCrcParams { width: 16, polynomial: 0x1021, init: 0xFFFF, ref_in: false, ref_out: false, xor_out: 0x0000 }) },
    PresetSpec { preset: ChecksumPreset::Crc16Xmodem, name: "CRC-16/XMODEM", category: "CRC-16", bit_width: 16, default_wire_is_big_endian: true, crc_params: Some(CustomCrcParams { width: 16, polynomial: 0x1021, init: 0x0000, ref_in: false, ref_out: false, xor_out: 0x0000 }) },
    PresetSpec { preset: ChecksumPreset::Crc16Ibm, name: "CRC-16/IBM (ARC)", category: "CRC-16", bit_width: 16, default_wire_is_big_endian: false, crc_params: Some(CustomCrcParams { width: 16, polynomial: 0x8005, init: 0x0000, ref_in: true, ref_out: true, xor_out: 0x0000 }) },
    PresetSpec { preset: ChecksumPreset::Crc16Kermit, name: "CRC-16/KERMIT", category: "CRC-16", bit_width: 16, default_wire_is_big_endian: false, crc_params: Some(CustomCrcParams { width: 16, polynomial: 0x1021, init: 0x0000, ref_in: true, ref_out: true, xor_out: 0x0000 }) },
    PresetSpec { preset: ChecksumPreset::Crc32Ieee, name: "CRC-32/IEEE", category: "CRC-32", bit_width: 32, default_wire_is_big_endian: true, crc_params: Some(CustomCrcParams { width: 32, polynomial: 0x04C1_1DB7, init: 0xFFFF_FFFF, ref_in: true, ref_out: true, xor_out: 0xFFFF_FFFF }) },
    PresetSpec { preset: ChecksumPreset::Crc32Mpeg2, name: "CRC-32/MPEG-2", category: "CRC-32", bit_width: 32, default_wire_is_big_endian: true, crc_params: Some(CustomCrcParams { width: 32, polynomial: 0x04C1_1DB7, init: 0xFFFF_FFFF, ref_in: false, ref_out: false, xor_out: 0x0000_0000 }) },
];

pub const ALL_PRESETS: &[ChecksumPreset] = &[
    ChecksumPreset::Xor8,
    ChecksumPreset::Sum8,
    ChecksumPreset::Sum16BigEndian,
    ChecksumPreset::Sum16LittleEndian,
    ChecksumPreset::TwosComplement8,
    ChecksumPreset::Lrc,
    ChecksumPreset::Crc8Smbus,
    ChecksumPreset::Crc8Maxim,
    ChecksumPreset::Crc8Rohc,
    ChecksumPreset::Crc16Modbus,
    ChecksumPreset::Crc16CcittFalse,
    ChecksumPreset::Crc16Xmodem,
    ChecksumPreset::Crc16Ibm,
    ChecksumPreset::Crc16Kermit,
    ChecksumPreset::Crc32Ieee,
    ChecksumPreset::Crc32Mpeg2,
];

pub const CRC_PRESETS: &[ChecksumPreset] = &[
    ChecksumPreset::Crc8Smbus,
    ChecksumPreset::Crc8Maxim,
    ChecksumPreset::Crc8Rohc,
    ChecksumPreset::Crc16Modbus,
    ChecksumPreset::Crc16CcittFalse,
    ChecksumPreset::Crc16Xmodem,
    ChecksumPreset::Crc16Ibm,
    ChecksumPreset::Crc16Kermit,
    ChecksumPreset::Crc32Ieee,
    ChecksumPreset::Crc32Mpeg2,
];

const fn reflect_bits(mut value: u32, width: u8) -> u32 {
    let mut reflected = 0u32;
    let mut i = 0u8;
    while i < width {
        reflected = (reflected << 1) | (value & 1);
        value >>= 1;
        i += 1;
    }
    reflected
}

const fn build_normal_table8(poly: u8) -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u8;
        let mut k = 0;
        while k < 8 {
            c = if (c & 0x80) != 0 { (c << 1) ^ poly } else { c << 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

const fn build_reflected_table8(reflected_poly: u8) -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u8;
        let mut k = 0;
        while k < 8 {
            c = if (c & 1) != 0 { (c >> 1) ^ reflected_poly } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

const fn build_normal_table16(poly: u16) -> [u16; 256] {
    let mut t = [0u16; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = (i as u16) << 8;
        let mut k = 0;
        while k < 8 {
            c = if (c & 0x8000) != 0 { (c << 1) ^ poly } else { c << 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

const fn build_reflected_table16(reflected_poly: u16) -> [u16; 256] {
    let mut t = [0u16; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u16;
        let mut k = 0;
        while k < 8 {
            c = if (c & 1) != 0 { (c >> 1) ^ reflected_poly } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

const fn build_normal_table32(poly: u32) -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = (i as u32) << 24;
        let mut k = 0;
        while k < 8 {
            c = if (c & 0x8000_0000) != 0 { (c << 1) ^ poly } else { c << 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

const fn build_reflected_table32(reflected_poly: u32) -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if (c & 1) != 0 { (c >> 1) ^ reflected_poly } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

static TABLE_CRC8_07_NORMAL: [u8; 256] = build_normal_table8(0x07);
static TABLE_CRC8_31_REF: [u8; 256] = build_reflected_table8(reflect_bits(0x31, 8) as u8);
static TABLE_CRC8_07_REF: [u8; 256] = build_reflected_table8(reflect_bits(0x07, 8) as u8);
static TABLE_CRC16_8005_REF: [u16; 256] = build_reflected_table16(reflect_bits(0x8005, 16) as u16);
static TABLE_CRC16_1021_NORMAL: [u16; 256] = build_normal_table16(0x1021);
static TABLE_CRC16_1021_REF: [u16; 256] = build_reflected_table16(reflect_bits(0x1021, 16) as u16);
static TABLE_CRC32_REF: [u32; 256] = build_reflected_table32(reflect_bits(0x04C1_1DB7, 32));
static TABLE_CRC32_NORMAL: [u32; 256] = build_normal_table32(0x04C1_1DB7);

pub struct ChecksumCalculator;

impl ChecksumCalculator {
    #[must_use]
    pub fn preset_name(preset: ChecksumPreset) -> &'static str {
        SPECS[preset as usize].name
    }

    #[must_use]
    pub fn try_get_preset_params(preset: ChecksumPreset) -> Option<CustomCrcParams> {
        SPECS[preset as usize].crc_params
    }

    pub fn validate_custom_crc_params(params: CustomCrcParams) -> Result<(), String> {
        if !matches!(params.width, 8 | 16 | 32) {
            return Err(format!("CRC 位宽必须为 8、16 或 32（当前：{}）", params.width));
        }
        let mask = width_mask(params.width);
        if params.polynomial > mask {
            return Err(format!(
                "多项式 0x{:X} 超出 {} 位范围（最大 0x{mask:X}）",
                params.polynomial, params.width
            ));
        }
        if params.init > mask {
            return Err(format!(
                "初始值 Init 0x{:X} 超出 {} 位范围（最大 0x{mask:X}）",
                params.init, params.width
            ));
        }
        if params.xor_out > mask {
            return Err(format!(
                "输出异或值 XorOut 0x{:X} 超出 {} 位范围（最大 0x{mask:X}）",
                params.xor_out, params.width
            ));
        }
        Ok(())
    }

    pub fn try_compute_custom_crc_value(data: &[u8], params: CustomCrcParams) -> Result<u32, String> {
        Self::validate_custom_crc_params(params)?;
        let width = params.width;
        let mask = width_mask(width);
        let top_bit = 1u32 << (width - 1);
        let shift = width - 8;
        let poly = params.polynomial & mask;
        let mut reg = params.init & mask;

        for &raw_b in data {
            let b = if params.ref_in {
                reflect_bits(u32::from(raw_b), 8)
            } else {
                u32::from(raw_b)
            };
            reg ^= b << shift;
            for _ in 0..8 {
                if (reg & top_bit) != 0 {
                    reg = (reg.wrapping_shl(1) ^ poly) & mask;
                } else {
                    reg = reg.wrapping_shl(1) & mask;
                }
            }
        }

        if params.ref_out {
            reg = reflect_bits(reg, width);
        }
        Ok((reg ^ params.xor_out) & mask)
    }

    pub fn try_compute_custom_crc_row(
        data: &[u8],
        params: CustomCrcParams,
        name: &str,
        default_wire_is_big_endian: bool,
    ) -> Result<ChecksumRowResult, String> {
        let value = Self::try_compute_custom_crc_value(data, params)?;
        let payload_hex = hex::encode(data);
        let label = if name.trim().is_empty() { "自定义 CRC" } else { name };
        Ok(build_row(
            None,
            label,
            &format!("自定义 CRC-{}", params.width),
            params.width,
            value,
            default_wire_is_big_endian,
            &payload_hex,
        ))
    }

    #[must_use]
    pub fn compute_preset_value(preset: ChecksumPreset, data: &[u8]) -> u32 {
        match preset {
            ChecksumPreset::Xor8 => u32::from(data.iter().fold(0u8, |a, &b| a ^ b)),
            ChecksumPreset::Sum8 => u32::from(data.iter().fold(0u8, |a, &b| a.wrapping_add(b))),
            ChecksumPreset::Sum16BigEndian | ChecksumPreset::Sum16LittleEndian => {
                u32::from(data.iter().fold(0u16, |a, &b| a.wrapping_add(u16::from(b))))
            }
            ChecksumPreset::TwosComplement8 | ChecksumPreset::Lrc => {
                let s = data.iter().fold(0u8, |a, &b| a.wrapping_add(b));
                u32::from(0u8.wrapping_sub(s))
            }
            ChecksumPreset::Crc8Smbus => u32::from(crc8_table(data, 0x00, &TABLE_CRC8_07_NORMAL)),
            ChecksumPreset::Crc8Maxim => u32::from(crc8_table(data, 0x00, &TABLE_CRC8_31_REF)),
            ChecksumPreset::Crc8Rohc => u32::from(crc8_table(data, 0xFF, &TABLE_CRC8_07_REF)),
            ChecksumPreset::Crc16Modbus => u32::from(crc16_ref(data, 0xFFFF, &TABLE_CRC16_8005_REF)),
            ChecksumPreset::Crc16CcittFalse => u32::from(crc16_norm(data, 0xFFFF, &TABLE_CRC16_1021_NORMAL)),
            ChecksumPreset::Crc16Xmodem => u32::from(crc16_norm(data, 0x0000, &TABLE_CRC16_1021_NORMAL)),
            ChecksumPreset::Crc16Ibm => u32::from(crc16_ref(data, 0x0000, &TABLE_CRC16_8005_REF)),
            ChecksumPreset::Crc16Kermit => u32::from(crc16_ref(data, 0x0000, &TABLE_CRC16_1021_REF)),
            ChecksumPreset::Crc32Ieee => crc32_ref(data, 0xFFFF_FFFF, 0xFFFF_FFFF, &TABLE_CRC32_REF),
            ChecksumPreset::Crc32Mpeg2 => crc32_norm(data, 0xFFFF_FFFF, 0x0000_0000, &TABLE_CRC32_NORMAL),
        }
    }

    #[must_use]
    pub fn compute_preset(preset: ChecksumPreset, data: &[u8]) -> ChecksumRowResult {
        let spec = &SPECS[preset as usize];
        let val = Self::compute_preset_value(preset, data);
        build_row(
            Some(spec.preset),
            spec.name,
            spec.category,
            spec.bit_width,
            val,
            spec.default_wire_is_big_endian,
            &hex::encode(data),
        )
    }

    #[must_use]
    pub fn compute_all_presets(data: &[u8]) -> Vec<ChecksumRowResult> {
        let payload_hex = hex::encode(data);
        SPECS
            .iter()
            .map(|spec| {
                let val = Self::compute_preset_value(spec.preset, data);
                build_row(
                    Some(spec.preset),
                    spec.name,
                    spec.category,
                    spec.bit_width,
                    val,
                    spec.default_wire_is_big_endian,
                    &payload_hex,
                )
            })
            .collect()
    }
}

const fn width_mask(width: u8) -> u32 {
    match width {
        8 => 0xFF,
        16 => 0xFFFF,
        _ => 0xFFFF_FFFF,
    }
}

fn build_row(
    preset: Option<ChecksumPreset>,
    name: &str,
    category: &str,
    bit_width: u8,
    value: u32,
    default_wire_is_big_endian: bool,
    payload_hex: &str,
) -> ChecksumRowResult {
    let byte_len = usize::from(bit_width / 8);
    let mut be = [0u8; 4];
    let mut le = [0u8; 4];
    match bit_width {
        8 => {
            be[0] = value as u8;
            le[0] = value as u8;
        }
        16 => {
            be[..2].copy_from_slice(&(value as u16).to_be_bytes());
            le[..2].copy_from_slice(&(value as u16).to_le_bytes());
        }
        _ => {
            be.copy_from_slice(&value.to_be_bytes());
            le.copy_from_slice(&value.to_le_bytes());
        }
    }
    let hex_digits = byte_len * 2;
    let value_hex = format!("0x{value:0hex_digits$X}");
    let be_hex = hex::encode(&be[..byte_len]);
    let le_hex = hex::encode(&le[..byte_len]);
    let full_be = if payload_hex.is_empty() {
        be_hex.clone()
    } else {
        format!("{payload_hex} {be_hex}")
    };
    let full_le = if payload_hex.is_empty() {
        le_hex.clone()
    } else {
        format!("{payload_hex} {le_hex}")
    };

    ChecksumRowResult {
        preset,
        raw_value: value,
        name: name.to_owned(),
        category: category.to_owned(),
        bit_width,
        value_hex,
        big_endian_hex: be_hex,
        little_endian_hex: le_hex,
        default_wire_is_big_endian,
        full_frame_big_endian: full_be,
        full_frame_little_endian: full_le,
    }
}

fn crc8_table(data: &[u8], init: u8, table: &[u8; 256]) -> u8 {
    let mut crc = init;
    for &b in data {
        crc = table[(crc ^ b) as usize];
    }
    crc
}

fn crc16_norm(data: &[u8], init: u16, table: &[u16; 256]) -> u16 {
    let mut crc = init;
    for &b in data {
        crc = (crc << 8) ^ table[((crc >> 8) ^ u16::from(b)) as usize];
    }
    crc
}

fn crc16_ref(data: &[u8], init: u16, table: &[u16; 256]) -> u16 {
    let mut crc = init;
    for &b in data {
        crc = (crc >> 8) ^ table[((crc ^ u16::from(b)) & 0xFF) as usize];
    }
    crc
}

fn crc32_norm(data: &[u8], init: u32, xor_out: u32, table: &[u32; 256]) -> u32 {
    let mut crc = init;
    for &b in data {
        crc = (crc << 8) ^ table[(((crc >> 24) ^ u32::from(b)) & 0xFF) as usize];
    }
    crc ^ xor_out
}

fn crc32_ref(data: &[u8], init: u32, xor_out: u32, table: &[u32; 256]) -> u32 {
    let mut crc = init;
    for &b in data {
        crc = (crc >> 8) ^ table[((crc ^ u32::from(b)) & 0xFF) as usize];
    }
    crc ^ xor_out
}
