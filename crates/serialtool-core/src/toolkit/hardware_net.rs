//! Embedded hardware & network converters: RGB565, ADC/voltage divider, IPv4/CIDR, and MAC address.
//!
//! 1:1 port of `SerialTool.Core/Toolkit/HardwareNetworkConverter.cs`.

use crate::hex::{self, hex_val};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgb565Result {
    pub input_r: u8,
    pub input_g: u8,
    pub input_b: u8,
    pub input_rgb888_hex: String,
    pub value565: u16,
    pub hex565: String,
    pub big_endian_bytes_hex: String,
    pub little_endian_bytes_hex: String,
    pub c_macro: String,
    pub expanded_r: u8,
    pub expanded_g: u8,
    pub expanded_b: u8,
    pub expanded_rgb888_hex: String,
    pub has_quantization_loss: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdcCalculationResult {
    pub resolution_bits: i32,
    pub vref_v: f64,
    pub max_code: u64,
    pub lsb_mv: f64,
    pub lsb_uv: f64,
    pub raw_code: u64,
    pub raw_dec: String,
    pub raw_hex: String,
    pub pin_voltage_v: f64,
    pub pin_voltage_mv: f64,
    pub full_scale_percent: f64,
    pub has_divider: bool,
    pub divider_ratio: Option<f64>,
    pub input_voltage_v: Option<f64>,
    pub max_input_voltage_v: Option<f64>,
    pub divider_current_ma: Option<f64>,
    pub divider_current_ua: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ipv4AnalysisResult {
    pub ip_address: String,
    pub cidr_prefix: i32,
    pub bytes_big_endian: [u8; 4],
    pub big_endian_hex: String,
    pub little_endian_hex: String,
    pub uint32_big_endian: u32,
    pub uint32_big_endian_hex: String,
    pub uint32_little_endian: u32,
    pub uint32_little_endian_hex: String,
    pub subnet_mask: String,
    pub wildcard_mask: String,
    pub network_address: String,
    pub broadcast_address: String,
    pub first_host: String,
    pub last_host: String,
    pub usable_host_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacAddressResult {
    pub bytes: [u8; 6],
    pub colon_format: String,
    pub dash_format: String,
    pub dot_format: String,
    pub spaced_hex: String,
    pub compact_hex: String,
    pub c_array: String,
    pub is_multicast: bool,
    pub is_broadcast: bool,
    pub is_locally_administered: bool,
    pub transmission_type_zh: &'static str,
    pub administration_type_zh: &'static str,
}

pub struct HardwareNetworkConverter;

impl HardwareNetworkConverter {
    // ---------- RGB565 ----------

    #[must_use]
    pub const fn rgb888_to_rgb565(r: u8, g: u8, b: u8) -> u16 {
        (((r as u16) & 0xF8) << 8) | (((g as u16) & 0xFC) << 3) | ((b as u16) >> 3)
    }

    #[must_use]
    pub const fn rgb565_to_rgb888(rgb565: u16) -> (u8, u8, u8) {
        let r5 = (rgb565 >> 11) & 0x1F;
        let g6 = (rgb565 >> 5) & 0x3F;
        let b5 = rgb565 & 0x1F;
        let r = ((r5 << 3) | (r5 >> 2)) as u8;
        let g = ((g6 << 2) | (g6 >> 4)) as u8;
        let b = ((b5 << 3) | (b5 >> 2)) as u8;
        (r, g, b)
    }

    #[must_use]
    pub fn from_rgb888(r: u8, g: u8, b: u8) -> Rgb565Result {
        let val = Self::rgb888_to_rgb565(r, g, b);
        let (er, eg, eb) = Self::rgb565_to_rgb888(val);
        build_rgb565_result(r, g, b, val, er, eg, eb)
    }

    #[must_use]
    pub fn from_rgb565(rgb565: u16) -> Rgb565Result {
        let (er, eg, eb) = Self::rgb565_to_rgb888(rgb565);
        build_rgb565_result(er, eg, eb, rgb565, er, eg, eb)
    }

    pub fn try_parse_rgb888(input: Option<&str>) -> Result<Rgb565Result, String> {
        let Some(raw) = input else {
            return Err("请输入 RGB888 颜色值（如 #FF8800 或 255, 136, 0）".to_owned());
        };
        let s = raw.trim();
        if s.is_empty() {
            return Err("请输入 RGB888 颜色值（如 #FF8800 或 255, 136, 0）".to_owned());
        }
        let parts: Vec<&str> = s
            .split([',', ';', ' ', '\t', '，'])
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() == 3 {
            if let (Ok(r), Ok(g), Ok(b)) = (
                parts[0].parse::<u8>(),
                parts[1].parse::<u8>(),
                parts[2].parse::<u8>(),
            ) {
                return Ok(Self::from_rgb888(r, g, b));
            }
            return Err(format!("RGB 分量 \"{s}\" 无效（每个通道须为 0~255 的整数）"));
        }

        let hex_s = s
            .strip_prefix('#')
            .or_else(|| s.strip_prefix("0x"))
            .or_else(|| s.strip_prefix("0X"))
            .unwrap_or(s);
        if hex_s.len() == 6
            && let Ok(rgb) = u32::from_str_radix(hex_s, 16)
        {
            return Ok(Self::from_rgb888(
                ((rgb >> 16) & 0xFF) as u8,
                ((rgb >> 8) & 0xFF) as u8,
                (rgb & 0xFF) as u8,
            ));
        }

        Err(format!(
            "无法解析 RGB888 颜色 \"{s}\"（支持 #RRGGBB、RRGGBB 或 R, G, B）"
        ))
    }

    pub fn try_parse_rgb565(
        input: Option<&str>,
        little_endian_bytes: bool,
    ) -> Result<Rgb565Result, String> {
        let Some(raw) = input else {
            return Err("请输入 RGB565 数值（如 0xF800 或 F8 00）".to_owned());
        };
        let s = raw.trim();
        if s.is_empty() {
            return Err("请输入 RGB565 数值（如 0xF800 或 F8 00）".to_owned());
        }

        if let Some(hex_part) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))
            && !s.contains(' ')
            && !s.contains(',')
        {
            let u16_val = u16::from_str_radix(hex_part, 16)
                .map_err(|_| format!("RGB565 十六进制值 \"{s}\" 超出 0x0000~0xFFFF 范围"))?;
            let val = if little_endian_bytes {
                u16_val.swap_bytes()
            } else {
                u16_val
            };
            return Ok(Self::from_rgb565(val));
        }

        let bytes = try_parse_toolkit_hex_bytes(Some(s), false, false)
            .map_err(|e| format!("RGB565 解析失败：{e}"))?;
        if bytes.len() != 2 {
            return Err(format!(
                "RGB565 须为 2 个字节（4 位十六进制），当前为 {} 字节",
                bytes.len()
            ));
        }
        let val = if little_endian_bytes {
            u16::from_le_bytes([bytes[0], bytes[1]])
        } else {
            u16::from_be_bytes([bytes[0], bytes[1]])
        };
        Ok(Self::from_rgb565(val))
    }

    pub fn try_parse_color_auto(input: Option<&str>) -> Result<Rgb565Result, String> {
        let Some(raw) = input else {
            return Err("请输入颜色值（支持 #RRGGBB、R,G,B、0xXXXX 或 2 字节 HEX）".to_owned());
        };
        let s = raw.trim();
        if s.is_empty() {
            return Err("请输入颜色值（支持 #RRGGBB、R,G,B、0xXXXX 或 2 字节 HEX）".to_owned());
        }
        let parts_count = s
            .split([',', ';', ' ', '\t', '，'])
            .filter(|p| !p.is_empty())
            .count();
        if s.starts_with('#') || parts_count == 3 {
            return Self::try_parse_rgb888(Some(s));
        }
        if let Ok(r) = Self::try_parse_rgb565(Some(s), false) {
            return Ok(r);
        }
        if let Ok(r) = Self::try_parse_rgb888(Some(s)) {
            return Ok(r);
        }
        Err(format!(
            "无法识别颜色输入 \"{s}\"（支持 #RRGGBB、R,G,B、0xXXXX 或 2 字节 HEX）"
        ))
    }

    // ---------- ADC & Divider ----------

    pub fn try_adc_from_raw(
        resolution_bits: i32,
        vref_v: f64,
        raw_code: u64,
        r1_ohm: Option<f64>,
        r2_ohm: Option<f64>,
    ) -> Result<AdcCalculationResult, String> {
        let (max_code, has_divider, ratio) =
            validate_adc_common(resolution_bits, vref_v, r1_ohm, r2_ohm)?;
        if raw_code > max_code {
            return Err(format!(
                "ADC 原始码值 {raw_code} 超过 {resolution_bits} 位满量程最大值 {max_code}"
            ));
        }
        let pin_v = (raw_code as f64) * vref_v / (max_code as f64);
        Ok(build_adc_result(
            resolution_bits,
            vref_v,
            max_code,
            raw_code,
            pin_v,
            has_divider,
            ratio,
            r1_ohm,
            r2_ohm,
            None,
        ))
    }

    pub fn try_adc_from_pin_voltage(
        resolution_bits: i32,
        vref_v: f64,
        pin_voltage_v: f64,
        r1_ohm: Option<f64>,
        r2_ohm: Option<f64>,
    ) -> Result<AdcCalculationResult, String> {
        let (max_code, has_divider, ratio) =
            validate_adc_common(resolution_bits, vref_v, r1_ohm, r2_ohm)?;
        if !pin_voltage_v.is_finite() || pin_voltage_v < 0.0 {
            return Err("采样引脚电压不能为负数或非有效数值".to_owned());
        }
        if pin_voltage_v > vref_v * (1.0 + 1e-9) {
            return Err(format!(
                "采样引脚电压 {pin_voltage_v} V 超过参考电压 Vref（{vref_v} V）"
            ));
        }
        let clamped_pin = pin_voltage_v.min(vref_v);
        let raw = ((clamped_pin / vref_v * (max_code as f64)).round() as u64).min(max_code);
        Ok(build_adc_result(
            resolution_bits,
            vref_v,
            max_code,
            raw,
            clamped_pin,
            has_divider,
            ratio,
            r1_ohm,
            r2_ohm,
            None,
        ))
    }

    pub fn try_adc_from_input_voltage(
        resolution_bits: i32,
        vref_v: f64,
        input_voltage_v: f64,
        r1_ohm: f64,
        r2_ohm: f64,
    ) -> Result<AdcCalculationResult, String> {
        let (max_code, has_divider, ratio_opt) =
            validate_adc_common(resolution_bits, vref_v, Some(r1_ohm), Some(r2_ohm))?;
        let Some(ratio) = ratio_opt.filter(|_| has_divider) else {
            return Err("按输入电压反推须先启用分压并填写大于 0 的 R1 与 R2".to_owned());
        };
        if !input_voltage_v.is_finite() || input_voltage_v < 0.0 {
            return Err("实际输入电压 Vin 不能为负数或非有效数值".to_owned());
        }
        let pin_v = input_voltage_v * ratio;
        let max_vin = vref_v / ratio;
        if pin_v > vref_v * (1.0 + 1e-9) {
            return Err(format!(
                "分压后引脚电压 {pin_v:.4} V 超过参考电压 Vref（{vref_v} V），当前分压最大允许输入 {max_vin:.4} V"
            ));
        }
        let clamped_pin = pin_v.min(vref_v);
        let raw = ((clamped_pin / vref_v * (max_code as f64)).round() as u64).min(max_code);
        Ok(build_adc_result(
            resolution_bits,
            vref_v,
            max_code,
            raw,
            clamped_pin,
            true,
            Some(ratio),
            Some(r1_ohm),
            Some(r2_ohm),
            Some(input_voltage_v),
        ))
    }

    // ---------- IPv4 / CIDR ----------

    pub fn try_analyze_ipv4(ip_text: Option<&str>, cidr_prefix: i32) -> Result<Ipv4AnalysisResult, String> {
        if !(0..=32).contains(&cidr_prefix) {
            return Err(format!("CIDR 前缀长度 /{cidr_prefix} 超出合法范围（0~32）"));
        }
        let ip_be = parse_strict_ipv4(ip_text)?;
        Ok(build_ipv4_result(ip_be, cidr_prefix))
    }

    pub fn try_ipv4_from_hex_or_u32(
        input: Option<&str>,
        is_little_endian: bool,
        cidr_prefix: i32,
    ) -> Result<Ipv4AnalysisResult, String> {
        if !(0..=32).contains(&cidr_prefix) {
            return Err(format!("CIDR 前缀长度 /{cidr_prefix} 超出合法范围（0~32）"));
        }
        let Some(raw) = input else {
            return Err("请输入 4 字节 HEX（如 C0 A8 01 64）或 32 位无符号整数".to_owned());
        };
        let s = raw.trim();
        if s.is_empty() {
            return Err("请输入 4 字节 HEX（如 C0 A8 01 64）或 32 位无符号整数".to_owned());
        }

        let has_hex_prefix = s.starts_with("0x") || s.starts_with("0X");
        let has_seps = s.contains([' ', ',', ':', '-', '\t', '{', '}']);
        let has_hex_alpha = s.bytes().any(|b| matches!(b, b'a'..=b'f' | b'A'..=b'F'));

        let raw_val: u32 = if has_hex_prefix && !has_seps {
            u32::from_str_radix(&s[2..], 16).map_err(|_| {
                format!("十六进制值 \"{s}\" 无效或超出 32 位无符号范围（0x00000000~0xFFFFFFFF）")
            })?
        } else if has_seps || has_hex_alpha || (s.len() == 8 && s.starts_with('0')) {
            let bytes = try_parse_toolkit_hex_bytes(Some(s), false, false)
                .map_err(|e| format!("IPv4 HEX 解析失败：{e}"))?;
            if bytes.len() != 4 {
                return Err(format!("IPv4 字节流须为 4 字节，当前为 {} 字节", bytes.len()));
            }
            u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
        } else {
            s.parse::<u32>()
                .map_err(|_| format!("数值 \"{s}\" 无效或超出 32 位无符号范围（0~4294967295）"))?
        };

        let ip_be = if is_little_endian {
            raw_val.swap_bytes()
        } else {
            raw_val
        };
        Ok(build_ipv4_result(ip_be, cidr_prefix))
    }

    // ---------- MAC Address ----------

    pub fn try_convert_mac(input: Option<&str>) -> Result<MacAddressResult, String> {
        let bytes = try_parse_toolkit_hex_bytes(input, true, true)?;
        if bytes.len() != 6 {
            return Err(format!(
                "MAC 地址须包含 6 个字节（12 位十六进制），当前解析到 {} 字节",
                bytes.len()
            ));
        }
        let b: [u8; 6] = bytes.try_into().unwrap();
        let colon = format!(
            "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
            b[0], b[1], b[2], b[3], b[4], b[5]
        );
        let dash = format!(
            "{:02X}-{:02X}-{:02X}-{:02X}-{:02X}-{:02X}",
            b[0], b[1], b[2], b[3], b[4], b[5]
        );
        let dot = format!(
            "{:02X}{:02X}.{:02X}{:02X}.{:02X}{:02X}",
            b[0], b[1], b[2], b[3], b[4], b[5]
        );
        let spaced = hex::encode(&b);
        let compact = format!(
            "{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
            b[0], b[1], b[2], b[3], b[4], b[5]
        );
        let c_array = format!(
            "{{ 0x{:02X}, 0x{:02X}, 0x{:02X}, 0x{:02X}, 0x{:02X}, 0x{:02X} }}",
            b[0], b[1], b[2], b[3], b[4], b[5]
        );

        let is_broadcast = b == [0xFF; 6];
        let is_multicast = (b[0] & 0x01) != 0;
        let is_local = (b[0] & 0x02) != 0;

        let tx_zh = if is_broadcast {
            "广播 (Broadcast)"
        } else if is_multicast {
            "组播 (Multicast)"
        } else {
            "单播 (Unicast)"
        };
        let admin_zh = if is_local {
            "本地管理 (LAA)"
        } else {
            "全局唯一 (UAA / OUI)"
        };

        Ok(MacAddressResult {
            bytes: b,
            colon_format: colon,
            dash_format: dash,
            dot_format: dot,
            spaced_hex: spaced,
            compact_hex: compact,
            c_array,
            is_multicast,
            is_broadcast,
            is_locally_administered: is_local,
            transmission_type_zh: tx_zh,
            administration_type_zh: admin_zh,
        })
    }
}

fn build_rgb565_result(
    in_r: u8,
    in_g: u8,
    in_b: u8,
    val565: u16,
    ex_r: u8,
    ex_g: u8,
    ex_b: u8,
) -> Rgb565Result {
    let hi = (val565 >> 8) as u8;
    let lo = (val565 & 0xFF) as u8;
    Rgb565Result {
        input_r: in_r,
        input_g: in_g,
        input_b: in_b,
        input_rgb888_hex: format!("#{in_r:02X}{in_g:02X}{in_b:02X}"),
        value565: val565,
        hex565: format!("0x{val565:04X}"),
        big_endian_bytes_hex: format!("{hi:02X} {lo:02X}"),
        little_endian_bytes_hex: format!("{lo:02X} {hi:02X}"),
        c_macro: format!("RGB565({in_r}, {in_g}, {in_b})"),
        expanded_r: ex_r,
        expanded_g: ex_g,
        expanded_b: ex_b,
        expanded_rgb888_hex: format!("#{ex_r:02X}{ex_g:02X}{ex_b:02X}"),
        has_quantization_loss: in_r != ex_r || in_g != ex_g || in_b != ex_b,
    }
}

fn validate_adc_common(
    resolution_bits: i32,
    vref_v: f64,
    r1_ohm: Option<f64>,
    r2_ohm: Option<f64>,
) -> Result<(u64, bool, Option<f64>), String> {
    if !(8..=24).contains(&resolution_bits) {
        return Err(format!("ADC 分辨率 {resolution_bits} 位超出范围（仅支持 8~24 位）"));
    }
    if !vref_v.is_finite() || vref_v <= 0.0 {
        return Err("参考电压 Vref 须大于 0 V".to_owned());
    }
    let max_code = (1u64 << resolution_bits) - 1;
    if r1_ohm.is_some() || r2_ohm.is_some() {
        let (Some(r1), Some(r2)) = (r1_ohm, r2_ohm) else {
            return Err("分压电阻 R1（上拉）与 R2（下拉）均须大于 0 Ω".to_owned());
        };
        if !r1.is_finite() || !r2.is_finite() || r1 <= 0.0 || r2 <= 0.0 {
            return Err("分压电阻 R1（上拉）与 R2（下拉）均须大于 0 Ω".to_owned());
        }
        let sum = r1 + r2;
        if !sum.is_finite() || sum <= 0.0 {
            return Err("分压电阻阻值之和溢出，请检查输入".to_owned());
        }
        return Ok((max_code, true, Some(r2 / sum)));
    }
    Ok((max_code, false, None))
}

#[allow(clippy::too_many_arguments)]
fn build_adc_result(
    resolution_bits: i32,
    vref_v: f64,
    max_code: u64,
    raw_code: u64,
    pin_voltage_v: f64,
    has_divider: bool,
    divider_ratio: Option<f64>,
    r1_ohm: Option<f64>,
    r2_ohm: Option<f64>,
    explicit_input_voltage_v: Option<f64>,
) -> AdcCalculationResult {
    let lsb_v = vref_v / (max_code as f64);
    let hex_digits = ((resolution_bits + 3) / 4) as usize;
    let raw_hex = format!("0x{raw_code:0hex_digits$X}");

    let (input_v, max_input_v, cur_ma, cur_ua) = if has_divider
        && let (Some(ratio), Some(r1), Some(r2)) = (divider_ratio, r1_ohm, r2_ohm)
    {
        let vin = explicit_input_voltage_v.unwrap_or(pin_voltage_v / ratio);
        let total_r = r1 + r2;
        (
            Some(vin),
            Some(vref_v / ratio),
            Some(vin / total_r * 1000.0),
            Some(vin / total_r * 1_000_000.0),
        )
    } else {
        (None, None, None, None)
    };

    AdcCalculationResult {
        resolution_bits,
        vref_v,
        max_code,
        lsb_mv: lsb_v * 1000.0,
        lsb_uv: lsb_v * 1_000_000.0,
        raw_code,
        raw_dec: raw_code.to_string(),
        raw_hex,
        pin_voltage_v,
        pin_voltage_mv: pin_voltage_v * 1000.0,
        full_scale_percent: (raw_code as f64) / (max_code as f64) * 100.0,
        has_divider,
        divider_ratio,
        input_voltage_v: input_v,
        max_input_voltage_v: max_input_v,
        divider_current_ma: cur_ma,
        divider_current_ua: cur_ua,
    }
}

fn build_ipv4_result(ip_be: u32, cidr_prefix: i32) -> Ipv4AnalysisResult {
    let ip_le = ip_be.swap_bytes();
    let bytes_be = ip_be.to_be_bytes();
    let bytes_le = ip_be.to_le_bytes();

    let mask: u32 = if cidr_prefix == 0 {
        0
    } else {
        u32::MAX << (32 - cidr_prefix)
    };
    let wildcard = !mask;
    let network = ip_be & mask;
    let broadcast = network | wildcard;

    let (first_host, last_host, usable_hosts) = if cidr_prefix == 32 {
        (ip_be, ip_be, 1u64)
    } else if cidr_prefix == 31 {
        (network, broadcast, 2u64)
    } else {
        (
            network.wrapping_add(1),
            broadcast.wrapping_sub(1),
            (1u64 << (32 - cidr_prefix)) - 2,
        )
    };

    Ipv4AnalysisResult {
        ip_address: format_ipv4(ip_be),
        cidr_prefix,
        bytes_big_endian: bytes_be,
        big_endian_hex: hex::encode(&bytes_be),
        little_endian_hex: hex::encode(&bytes_le),
        uint32_big_endian: ip_be,
        uint32_big_endian_hex: format!("0x{ip_be:08X}"),
        uint32_little_endian: ip_le,
        uint32_little_endian_hex: format!("0x{ip_le:08X}"),
        subnet_mask: format_ipv4(mask),
        wildcard_mask: format_ipv4(wildcard),
        network_address: format_ipv4(network),
        broadcast_address: format_ipv4(broadcast),
        first_host: format_ipv4(first_host),
        last_host: format_ipv4(last_host),
        usable_host_count: usable_hosts,
    }
}

fn parse_strict_ipv4(ip_text: Option<&str>) -> Result<u32, String> {
    let Some(raw) = ip_text else {
        return Err("请输入 IPv4 地址（如 192.168.1.100）".to_owned());
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入 IPv4 地址（如 192.168.1.100）".to_owned());
    }
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() != 4 {
        return Err(format!(
            "IPv4 地址 \"{trimmed}\" 格式错误（须为 4 段点分十进制，如 192.168.1.100）"
        ));
    }
    let mut acc = 0u32;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!(
                "IPv4 第 {} 段 \"{part}\" 无效（每段须为 0~255 的十进制整数）",
                i + 1
            ));
        }
        let octet: u8 = part.parse().map_err(|_| {
            format!(
                "IPv4 第 {} 段 \"{part}\" 无效（每段须为 0~255 的十进制整数）",
                i + 1
            )
        })?;
        acc = (acc << 8) | u32::from(octet);
    }
    Ok(acc)
}

fn format_ipv4(ip_be: u32) -> String {
    format!(
        "{}.{}.{}.{}",
        (ip_be >> 24) & 0xFF,
        (ip_be >> 16) & 0xFF,
        (ip_be >> 8) & 0xFF,
        ip_be & 0xFF
    )
}

/// Shared tolerant HEX parser for Toolkit protocol/hardware modules.
pub(crate) fn try_parse_toolkit_hex_bytes(
    input: Option<&str>,
    allow_dots: bool,
    allow_c_array_wrapper: bool,
) -> Result<Vec<u8>, String> {
    let Some(raw) = input else {
        return Ok(Vec::new());
    };
    let mut s = raw.trim();
    if s.is_empty() {
        return Ok(Vec::new());
    }
    if allow_c_array_wrapper {
        let l = s.find('{');
        let r = s.rfind('}');
        match (l, r) {
            (Some(lo), Some(hi)) if hi > lo => s = &s[lo + 1..hi],
            (Some(_), _) | (_, Some(_)) => return Err("C 数组花括号不匹配".to_owned()),
            (None, None) => {}
        }
    }

    let chars: Vec<char> = s.chars().collect();
    let mut digits = Vec::with_capacity(chars.len());
    let mut prev_was_hex = false;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        let is_sep = matches!(c, ' ' | ',' | '-' | ':' | ';' | '\t' | '\r' | '\n')
            || (allow_dots && c == '.')
            || c.is_whitespace();
        if is_sep {
            prev_was_hex = false;
            i += 1;
            continue;
        }
        if !prev_was_hex && c == '0' && i + 1 < chars.len() && matches!(chars[i + 1], 'x' | 'X') {
            if i + 2 >= chars.len() || hex_val(chars[i + 2]) < 0 {
                return Err("存在不完整的 0x 十六进制前缀".to_owned());
            }
            i += 2;
            continue;
        }
        let v = hex_val(c);
        if v < 0 {
            return Err(format!("非法十六进制字符 '{c}'（仅允许 0-9 / A-F）"));
        }
        digits.push(v as u8);
        prev_was_hex = true;
        i += 1;
    }

    if (digits.len() & 1) != 0 {
        return Err(format!(
            "十六进制位数为奇数（共 {} 位，需成对输入）",
            digits.len()
        ));
    }

    Ok(digits
        .chunks_exact(2)
        .map(|pair| (pair[0] << 4) | pair[1])
        .collect())
}
