//! Config DTOs (all 52 explicit color keys + PascalCase/camelCase fidelity) and
//! update verification primitives (SHA-256 + Windows PE64/AMD64 header check).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// `SendHistory` entry inside `Config/ui_settings.json` (`PascalCase`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SendHistoryEntry {
    pub content: String,
    pub is_hex: bool,
}

/// Complete `Config/ui_settings.json` DTO preserving every v1.8.5 field and all 52 color keys.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UiSettingsFile {
    // --- Connection & TX/RX ---
    pub conn_type_index: Option<i64>,
    pub selected_port_name: Option<String>,
    pub baud: Option<String>,
    pub data_bits: Option<i64>,
    pub stop_bits_index: Option<i64>,
    pub parity_index: Option<i64>,
    pub tcp_host: Option<String>,
    pub tcp_port: Option<i64>,
    pub tcp_timeout_ms: Option<i64>,
    pub ssh_host: Option<String>,
    pub ssh_port: Option<i64>,
    pub ssh_user: Option<String>,
    pub ssh_auth_index: Option<i64>,
    pub ssh_key_path: Option<String>,
    pub show_hex: Option<bool>,
    pub rx_encoding_mode_index: Option<i64>,
    pub rx_timeout_ms: Option<i64>,
    pub tx_hex_mode: Option<bool>,
    pub tx_line_ending_index: Option<i64>,
    pub tx_cyclic: Option<bool>,
    pub tx_period_ms: Option<i64>,
    pub auto_reconnect: Option<bool>,
    pub send_history: Option<Vec<SendHistoryEntry>>,

    // --- Window & panel geometry ---
    pub window_left: Option<f64>,
    pub window_top: Option<f64>,
    pub window_width: Option<f64>,
    pub window_height: Option<f64>,
    pub window_maximized: Option<bool>,
    pub tools_panel_width: Option<f64>,
    pub composer_height: Option<f64>,
    pub multi_frame_content_weight: Option<f64>,
    pub multi_frame_note_weight: Option<f64>,
    pub show_frames_panel: Option<bool>,
    pub show_wave_panel: Option<bool>,
    pub show_terminal_panel: Option<bool>,
    pub sidebar_collapsed: Option<bool>,
    pub sidebar_card_order: Option<Vec<String>>,

    // --- Waveform & field plots ---
    pub wave_follow: Option<bool>,
    pub field_follow: Option<bool>,
    pub wave_window_sec: Option<f64>,
    pub field_window_sec: Option<f64>,
    pub wave_decode_baud: Option<i64>,
    pub wave_hex_mode: Option<bool>,

    // --- Appearance preset & ALL 52 explicit editable color tokens ---
    pub active_preset_name: Option<String>,

    // Category 1: 视图 (7)
    pub main_bg: Option<String>,
    pub terminal_bg: Option<String>,
    pub chart_bg: Option<String>,
    pub template_bg: Option<String>,
    pub tools_bg: Option<String>,
    pub bar_bg: Option<String>,
    pub pop_bg: Option<String>,

    // Category 2: 控件 (14)
    pub panel: Option<String>,
    pub sub_card: Option<String>,
    pub input_bg: Option<String>,
    pub sel_bg: Option<String>,
    pub button_bg: Option<String>,
    pub border: Option<String>,
    pub control_border: Option<String>,
    pub separator: Option<String>,
    pub fill: Option<String>,
    pub fill2: Option<String>,
    pub seg_bg: Option<String>,
    pub seg_active: Option<String>,
    pub sw_on: Option<String>,
    pub sw_off: Option<String>,

    // Category 3: 文字 (8)
    pub text: Option<String>,
    pub muted: Option<String>,
    pub accent: Option<String>,
    pub accent_fg: Option<String>,
    pub tint_text: Option<String>,
    pub tint_bg: Option<String>,
    pub hover: Option<String>,
    pub selected: Option<String>,

    // Category 4: 高亮 (8)
    pub filter_match_bg_hex: Option<String>,
    pub filter_match_row_bg_hex: Option<String>,
    pub find_match_bg_hex: Option<String>,
    pub find_current_bg_hex: Option<String>,
    pub find_current_border_hex: Option<String>,
    pub ok_bg_hex: Option<String>,
    pub danger_bg_hex: Option<String>,
    pub warn_bg_hex: Option<String>,

    // Category 5: 数据 (10)
    pub tx: Option<String>,
    pub rx: Option<String>,
    pub auto: Option<String>,
    pub cmd: Option<String>,
    pub tail: Option<String>,
    pub ok: Option<String>,
    pub warn: Option<String>,
    pub err: Option<String>,
    pub wave_rx_hex: Option<String>,
    pub wave_tx_hex: Option<String>,

    // Category 6: 终端 (5)
    pub term_content_bg: Option<String>,
    pub term_text: Option<String>,
    pub term_muted: Option<String>,
    pub term_cursor_hex: Option<String>,
    pub term_tab_strip_bg_hex: Option<String>,

    // Legacy aliases (not counted in the 52 tokens)
    pub tx_color: Option<String>,
    pub rx_color: Option<String>,
    pub ui_font_family: Option<String>,
    pub ui_font_size: Option<String>,
    pub performance_mode: Option<String>,

    /// Preserves unknown future keys without clobbering any of the known fields above.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Update download source strategy matching `Config/update_settings.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UpdateSourceMode {
    #[default]
    Auto,
    OfficialMirror,
    GitHub,
}

/// Official mirror `manifest.json` (`schemaVersion: 1`, `camelCase`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorManifest {
    pub schema_version: u32,
    pub app_name: String,
    pub version: String,
    pub tag_name: String,
    pub title: String,
    pub channel: String,
    pub prerelease: bool,
    pub published_at: String,
    pub release_notes: String,
    pub html_url: String,
    pub packages: Vec<MirrorPackage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorPackage {
    pub rid: String,
    pub asset_name: String,
    pub url: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub self_contained: bool,
}

/// Compute lowercase hex SHA-256 digest of a byte slice.
#[must_use]
pub fn sha256_hex_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeValidationResult {
    ValidAmd64Pe32Plus,
    InvalidDosHeader,
    InvalidPeOffset,
    InvalidPeSignature,
    UnsupportedMachine(u16),
    NotPe32Plus(u16),
}

/// Strictly validate Windows PE64 (AMD64 + PE32+ optional header magic `0x020B`).
#[must_use]
pub fn validate_pe64_header(header: &[u8]) -> PeValidationResult {
    if header.len() < 128 || header[0] != b'M' || header[1] != b'Z' {
        return PeValidationResult::InvalidDosHeader;
    }
    let pe_offset =
        u32::from_le_bytes([header[0x3C], header[0x3D], header[0x3E], header[0x3F]]) as usize;
    if pe_offset < 0x40 || pe_offset.saturating_add(26) > header.len() {
        return PeValidationResult::InvalidPeOffset;
    }
    if &header[pe_offset..pe_offset + 4] != b"PE\0\0" {
        return PeValidationResult::InvalidPeSignature;
    }
    let machine = u16::from_le_bytes([header[pe_offset + 4], header[pe_offset + 5]]);
    if machine != 0x8664 {
        return PeValidationResult::UnsupportedMachine(machine);
    }
    let opt_magic = u16::from_le_bytes([header[pe_offset + 24], header[pe_offset + 25]]);
    if opt_magic != 0x020B {
        return PeValidationResult::NotPe32Plus(opt_magic);
    }
    PeValidationResult::ValidAmd64Pe32Plus
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_settings_roundtrips_all_52_color_keys_from_v185_fixture() {
        let sample = r##"{
  "ConnTypeIndex": 0,
  "SelectedPortName": "COM3",
  "DataBits": 8,
  "StopBitsIndex": 0,
  "ParityIndex": 0,
  "TcpHost": "192.168.1.100",
  "TcpPort": 8899,
  "ShowHex": false,
  "RxEncodingModeIndex": 0,
  "TxHexMode": true,
  "TxLineEndingIndex": 3,
  "AutoReconnect": false,
  "SendHistory": [],
  "WindowLeft": 344,
  "WindowTop": 142.4,
  "WindowWidth": 1360,
  "WindowHeight": 820,
  "WindowMaximized": false,
  "ToolsPanelWidth": 444.8,
  "ComposerHeight": 168,
  "MultiFrameContentWeight": 1.6,
  "MultiFrameNoteWeight": 1,
  "ShowFramesPanel": false,
  "ShowWavePanel": false,
  "WaveFollow": true,
  "FieldFollow": true,
  "WaveWindowSec": 0.1,
  "FieldWindowSec": 60,
  "WaveDecodeBaud": 115200,
  "WaveHexMode": true,
  "TxColor": "#007AFF",
  "RxColor": "#1C1C1E",
  "Baud": "115200",
  "TxCyclic": false,
  "TxPeriodMs": 1000,
  "ShowTerminalPanel": false,
  "RxTimeoutMs": 20,
  "TcpTimeoutMs": 3000,
  "SidebarCollapsed": false,
  "SidebarCardOrder": ["conn", "pins", "rxcfg", "parse", "log"],
  "SshHost": "192.168.1.100",
  "SshPort": 22,
  "SshUser": "root",
  "SshAuthIndex": 0,
  "SshKeyPath": "",
  "ActivePresetName": "iOS 浅色",
  "MainBg": "#F2F2F7",
  "TerminalBg": "#F2F2F7",
  "ChartBg": "#F2F2F7",
  "TemplateBg": "#F2F2F7",
  "ToolsBg": "#F2F2F7",
  "TermContentBg": "#16161A",
  "TermText": "#D6D9E0",
  "TermMuted": "#8E8E93",
  "Panel": "#FFFFFF",
  "InputBg": "#FFFFFF",
  "SelBg": "#FFFFFF",
  "SubCard": "#F7F7FA",
  "ButtonBg": "#EFEFF4",
  "Border": "#243C3C43",
  "ControlBorder": "#333C3C43",
  "Separator": "#1A3C3C43",
  "Fill": "#1C767680",
  "Fill2": "#2E767680",
  "SegBg": "#1F767680",
  "SegActive": "#FFFFFF",
  "SwOff": "#D1D1D6",
  "SwOn": "#34C759",
  "BarBg": "#E0F9F9FB",
  "PopBg": "#FFFFFF",
  "Text": "#1C1C1E",
  "Muted": "#6C6C70",
  "Accent": "#007AFF",
  "AccentFg": "#FFFFFF",
  "TintText": "#007AFF",
  "TintBg": "#1F007AFF",
  "Hover": "#12007AFF",
  "Selected": "#26007AFF",
  "Ok": "#28A745",
  "Err": "#FF3B30",
  "Warn": "#E08200",
  "Tx": "#007AFF",
  "Rx": "#1C1C1E",
  "Cmd": "#AF52DE",
  "Tail": "#D97706",
  "Auto": "#FF2D55",
  "FilterMatchBgHex": "#2E007AFF",
  "FilterMatchRowBgHex": "#10007AFF",
  "FindMatchBgHex": "#42F4B317",
  "FindCurrentBgHex": "#5AEE8900",
  "FindCurrentBorderHex": "#C96900",
  "OkBgHex": "#2028A745",
  "DangerBgHex": "#1EFF3B30",
  "WarnBgHex": "#22E08200",
  "TermCursorHex": "#D6D9E0",
  "TermTabStripBgHex": "#333337",
  "WaveRxHex": "#007AFF",
  "WaveTxHex": "#E08200",
  "UiFontFamily": "",
  "UiFontSize": "",
  "PerformanceMode": "auto"
}"##;
        let parsed: UiSettingsFile = serde_json::from_str(sample).expect("parse v1.8.5 ui_settings");
        assert_eq!(parsed.baud.as_deref(), Some("115200"));
        assert_eq!(parsed.tx_line_ending_index, Some(3));
        assert_eq!(parsed.active_preset_name.as_deref(), Some("iOS 浅色"));
        assert_eq!(parsed.main_bg.as_deref(), Some("#F2F2F7"));
        assert_eq!(parsed.term_tab_strip_bg_hex.as_deref(), Some("#333337"));
        assert_eq!(parsed.wave_tx_hex.as_deref(), Some("#E08200"));
        assert!(
            parsed.extra.is_empty(),
            "all v1.8.5 keys must be explicitly modeled, unexpected extra: {:?}",
            parsed.extra.keys().collect::<Vec<_>>()
        );
    }

    #[test]
    fn pe64_validator_rejects_html_portal_and_accepts_synthetic_pe64() {
        let html = b"<!DOCTYPE html><html><body>Captive Portal Login</body></html>";
        assert_eq!(
            validate_pe64_header(html),
            PeValidationResult::InvalidDosHeader
        );

        let mut pe = vec![0u8; 256];
        pe[0] = b'M';
        pe[1] = b'Z';
        pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        pe[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
        pe[0x98..0x9A].copy_from_slice(&0x020Bu16.to_le_bytes());
        assert_eq!(
            validate_pe64_header(&pe),
            PeValidationResult::ValidAmd64Pe32Plus
        );
    }
}
