//! `Config/tools_settings.json` (`PascalCase` object, all 34 fields) — Toolkit preferences only.
//! Strictly never persists raw user text or HEX drafts.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const TOOLS_SETTINGS_FILE_NAME: &str = "tools_settings.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ToolsSettingsDto {
    // Navigation & sub-tabs
    pub selected_tool_index: Option<i32>,
    pub time_ascii_sub_tab: Option<i32>,
    pub protocol_uart_sub_tab: Option<i32>,
    pub hardware_net_sub_tab: Option<i32>,

    // Tool 1: Encoding
    pub encode_charset_index: Option<i32>,
    pub encode_hex_format_index: Option<i32>,

    // Tool 2: Checksum & custom Rocksoft CRC
    pub checksum_input_is_hex: Option<bool>,
    pub checksum_text_charset_index: Option<i32>,
    pub custom_crc_expanded: Option<bool>,
    pub custom_crc_width: Option<i32>,
    pub custom_crc_poly: Option<String>,
    pub custom_crc_init: Option<String>,
    pub custom_crc_ref_in: Option<bool>,
    pub custom_crc_ref_out: Option<bool>,
    pub custom_crc_xor_out: Option<String>,

    // Tool 3: Bit & Register
    pub bit_width_index: Option<i32>,
    pub bit_signed: Option<bool>,

    // Tool 4: Float & Endian
    pub float_byte_width_index: Option<i32>,

    // Tool 5: Time & ASCII
    pub rtc_seven_byte_mode: Option<bool>,
    pub ascii_filter_mode: Option<i32>,

    // Tool 6: Modbus & UART timing
    pub modbus_transport_index: Option<i32>,
    pub uart_baud_rate: Option<f64>,
    pub uart_data_bits: Option<i32>,
    pub uart_parity_index: Option<i32>,
    pub uart_stop_bits_index: Option<i32>,
    pub uart_frame_bytes: Option<i32>,
    pub mcu_clock_mhz: Option<f64>,
    pub mcu_oversampling: Option<i32>,

    // Tool 7: Hardware & Network (exact C# acronym casing: AdcR1KOhm / AdcR2KOhm)
    pub adc_resolution_bits: Option<i32>,
    pub adc_vref: Option<f64>,
    #[serde(rename = "AdcR1KOhm")]
    pub adc_r1_kohm: Option<f64>,
    #[serde(rename = "AdcR2KOhm")]
    pub adc_r2_kohm: Option<f64>,
    pub adc_divider_enabled: Option<bool>,
    pub ip_cidr_prefix: Option<i32>,

    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for ToolsSettingsDto {
    fn default() -> Self {
        Self {
            selected_tool_index: Some(0),
            time_ascii_sub_tab: Some(0),
            protocol_uart_sub_tab: Some(0),
            hardware_net_sub_tab: Some(0),
            encode_charset_index: Some(1),
            encode_hex_format_index: Some(0),
            checksum_input_is_hex: Some(true),
            checksum_text_charset_index: Some(1),
            custom_crc_expanded: Some(false),
            custom_crc_width: Some(16),
            custom_crc_poly: Some("8005".to_string()),
            custom_crc_init: Some("FFFF".to_string()),
            custom_crc_ref_in: Some(true),
            custom_crc_ref_out: Some(true),
            custom_crc_xor_out: Some("0000".to_string()),
            bit_width_index: Some(2),
            bit_signed: Some(false),
            float_byte_width_index: Some(1),
            rtc_seven_byte_mode: Some(false),
            ascii_filter_mode: Some(0),
            modbus_transport_index: Some(0),
            uart_baud_rate: Some(115_200.0),
            uart_data_bits: Some(8),
            uart_parity_index: Some(0),
            uart_stop_bits_index: Some(0),
            uart_frame_bytes: Some(16),
            mcu_clock_mhz: Some(72.0),
            mcu_oversampling: Some(16),
            adc_resolution_bits: Some(12),
            adc_vref: Some(3.3),
            adc_r1_kohm: Some(10.0),
            adc_r2_kohm: Some(10.0),
            adc_divider_enabled: Some(false),
            ip_cidr_prefix: Some(24),
            extra: BTreeMap::new(),
        }
    }
}

impl ToolsSettingsDto {
    /// Normalize and clamp all 34 fields identically to `SerialTool.App.Services.ToolsSettings`.
    #[must_use]
    pub fn normalized(&self) -> Self {
        let def = Self::default();
        Self {
            selected_tool_index: Some(self.selected_tool_index.unwrap_or(0).clamp(0, 6)),
            time_ascii_sub_tab: Some(self.time_ascii_sub_tab.unwrap_or(0).clamp(0, 1)),
            protocol_uart_sub_tab: Some(self.protocol_uart_sub_tab.unwrap_or(0).clamp(0, 1)),
            hardware_net_sub_tab: Some(self.hardware_net_sub_tab.unwrap_or(0).clamp(0, 2)),
            encode_charset_index: Some(self.encode_charset_index.unwrap_or(1).clamp(0, 2)),
            encode_hex_format_index: Some(self.encode_hex_format_index.unwrap_or(0).clamp(0, 4)),
            checksum_input_is_hex: Some(self.checksum_input_is_hex.unwrap_or(true)),
            checksum_text_charset_index: Some(
                self.checksum_text_charset_index.unwrap_or(1).clamp(0, 2),
            ),
            custom_crc_expanded: Some(self.custom_crc_expanded.unwrap_or(false)),
            custom_crc_width: Some(normalize_crc_width(self.custom_crc_width.unwrap_or(16))),
            custom_crc_poly: Some(sanitize_hex_token(self.custom_crc_poly.as_deref(), "8005")),
            custom_crc_init: Some(sanitize_hex_token(self.custom_crc_init.as_deref(), "FFFF")),
            custom_crc_ref_in: Some(self.custom_crc_ref_in.unwrap_or(true)),
            custom_crc_ref_out: Some(self.custom_crc_ref_out.unwrap_or(true)),
            custom_crc_xor_out: Some(sanitize_hex_token(
                self.custom_crc_xor_out.as_deref(),
                "0000",
            )),
            bit_width_index: Some(self.bit_width_index.unwrap_or(2).clamp(0, 3)),
            bit_signed: Some(self.bit_signed.unwrap_or(false)),
            float_byte_width_index: Some(self.float_byte_width_index.unwrap_or(1).clamp(0, 2)),
            rtc_seven_byte_mode: Some(self.rtc_seven_byte_mode.unwrap_or(false)),
            ascii_filter_mode: Some(self.ascii_filter_mode.unwrap_or(0).clamp(0, 2)),
            modbus_transport_index: Some(self.modbus_transport_index.unwrap_or(0).clamp(0, 1)),
            uart_baud_rate: Some(normalize_positive(
                self.uart_baud_rate,
                def.uart_baud_rate.unwrap(),
                1.0,
                100_000_000.0,
            )),
            uart_data_bits: Some(self.uart_data_bits.unwrap_or(8).clamp(5, 8)),
            uart_parity_index: Some(self.uart_parity_index.unwrap_or(0).clamp(0, 4)),
            uart_stop_bits_index: Some(self.uart_stop_bits_index.unwrap_or(0).clamp(0, 2)),
            uart_frame_bytes: Some(self.uart_frame_bytes.unwrap_or(16).clamp(1, 1_048_576)),
            mcu_clock_mhz: Some(normalize_positive(
                self.mcu_clock_mhz,
                def.mcu_clock_mhz.unwrap(),
                0.001,
                10_000.0,
            )),
            mcu_oversampling: Some(if self.mcu_oversampling == Some(8) {
                8
            } else {
                16
            }),
            adc_resolution_bits: Some(self.adc_resolution_bits.unwrap_or(12).clamp(8, 24)),
            adc_vref: Some(normalize_positive(
                self.adc_vref,
                def.adc_vref.unwrap(),
                0.001,
                1_000.0,
            )),
            adc_r1_kohm: Some(normalize_positive(
                self.adc_r1_kohm,
                def.adc_r1_kohm.unwrap(),
                0.0001,
                1_000_000.0,
            )),
            adc_r2_kohm: Some(normalize_positive(
                self.adc_r2_kohm,
                def.adc_r2_kohm.unwrap(),
                0.0001,
                1_000_000.0,
            )),
            adc_divider_enabled: Some(self.adc_divider_enabled.unwrap_or(false)),
            ip_cidr_prefix: Some(self.ip_cidr_prefix.unwrap_or(24).clamp(0, 32)),
            extra: self.extra.clone(),
        }
    }

    pub fn from_json_str(json: &str) -> Result<Self, String> {
        let parsed: Option<Self> =
            serde_json::from_str(json).map_err(|e| format!("tools_settings.json 解析失败: {e}"))?;
        let dto = parsed.ok_or_else(|| "tools_settings.json 根对象为 null".to_string())?;
        Ok(dto.normalized())
    }

    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&self.normalized())
            .map_err(|e| format!("tools_settings.json 序列化失败: {e}"))
    }
}

fn normalize_crc_width(width: i32) -> i32 {
    match width {
        8 => 8,
        32 => 32,
        _ => 16,
    }
}

fn normalize_positive(value: Option<f64>, fallback: f64, min: f64, max: f64) -> f64 {
    match value {
        Some(v) if v.is_finite() && v >= min && v <= max => v,
        _ => fallback,
    }
}

fn sanitize_hex_token(raw: Option<&str>, fallback: &str) -> String {
    let Some(s) = raw else {
        return fallback.to_string();
    };
    let mut trimmed = s.trim();
    if trimmed.len() >= 2 && trimmed[..2].eq_ignore_ascii_case("0x") {
        trimmed = &trimmed[2..];
    }
    if trimmed.is_empty() || trimmed.len() > 8 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return fallback.to_string();
    }
    trimmed.to_ascii_uppercase()
}
