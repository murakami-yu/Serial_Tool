//! `Config/ui_settings.json` (`PascalCase`) — full v1.8.5 schema including all 52 explicit color tokens,
//! legacy `TxColor`/`RxColor`/`ToolsBg` migration, range normalization, and unknown-field preservation.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::serde_helpers::{clean_argb_hex, is_valid_argb_hex, null_to_default};

pub const UI_SETTINGS_FILE_NAME: &str = "ui_settings.json";
pub const MIN_CUSTOM_BAUD: i64 = 300;
pub const MAX_CUSTOM_BAUD: i64 = 12_000_000;
pub const MAX_SEND_HISTORY: usize = 20;
pub const DEFAULT_SIDEBAR_CARDS: &[&str] = &["conn", "pins", "rxcfg", "parse", "log"];

/// `SendHistory` entry inside `Config/ui_settings.json` (`PascalCase`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SendHistoryEntry {
    #[serde(deserialize_with = "null_to_default")]
    pub content: String,
    #[serde(deserialize_with = "null_to_default")]
    pub is_hex: bool,
}

/// Background processing is opt-in. Each device owns its own bounded histories.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct ResourceSettings {
    pub terminal_continuous: bool,
    pub wave_foreground_only: bool,
    pub field_continuous: bool,
    pub wave_cache: WaveCacheLifetime,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaveCacheLifetime {
    Immediate,
    Keep,
    #[default]
    #[serde(other)]
    AfterMinute,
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

    // Legacy aliases & UI typography / performance (not counted in the 52 tokens)
    pub tx_color: Option<String>,
    pub rx_color: Option<String>,
    pub ui_font_family: Option<String>,
    pub ui_font_size: Option<String>,
    pub performance_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ultra_transition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_settings: Option<ResourceSettings>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", deserialize_with = "null_to_default")]
    pub shortcuts: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_log_dir: Option<String>,

    /// Preserves unknown future keys without clobbering any of the known fields above.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl UiSettingsFile {
    /// Returns the exact v1.8.5 default `UiSettingsFile` (iOS 浅色 preset + default connection/window params).
    #[must_use]
    pub fn default_v185() -> Self {
        Self {
            conn_type_index: Some(0),
            selected_port_name: None,
            baud: Some("115200".to_string()),
            data_bits: Some(8),
            stop_bits_index: Some(0),
            parity_index: Some(0),
            tcp_host: Some("192.168.1.100".to_string()),
            tcp_port: Some(8899),
            tcp_timeout_ms: Some(3000),
            ssh_host: Some("192.168.1.100".to_string()),
            ssh_port: Some(22),
            ssh_user: Some("root".to_string()),
            ssh_auth_index: Some(0),
            ssh_key_path: Some(String::new()),
            show_hex: Some(false),
            rx_encoding_mode_index: Some(0),
            rx_timeout_ms: Some(20),
            tx_hex_mode: Some(false),
            tx_line_ending_index: Some(0),
            tx_cyclic: Some(false),
            tx_period_ms: Some(1000),
            auto_reconnect: Some(false),
            send_history: Some(Vec::new()),
            window_left: None,
            window_top: None,
            window_width: Some(1360.0),
            window_height: Some(820.0),
            window_maximized: Some(false),
            tools_panel_width: Some(440.0),
            composer_height: Some(168.0),
            multi_frame_content_weight: Some(1.6),
            multi_frame_note_weight: Some(1.0),
            show_frames_panel: Some(true),
            show_wave_panel: Some(false),
            show_terminal_panel: Some(false),
            sidebar_collapsed: Some(false),
            sidebar_card_order: Some(
                DEFAULT_SIDEBAR_CARDS.iter().map(|s| (*s).to_string()).collect(),
            ),
            wave_follow: Some(true),
            field_follow: Some(true),
            wave_window_sec: Some(0.1),
            field_window_sec: Some(60.0),
            wave_decode_baud: Some(115200),
            wave_hex_mode: Some(true),
            active_preset_name: Some("iOS 浅色".to_string()),
            // 52 color tokens — iOS 浅色
            main_bg: Some("#F2F2F7".to_string()),
            terminal_bg: Some("#F2F2F7".to_string()),
            chart_bg: Some("#F2F2F7".to_string()),
            template_bg: Some("#F2F2F7".to_string()),
            tools_bg: Some("#F2F2F7".to_string()),
            bar_bg: Some("#E0F9F9FB".to_string()),
            pop_bg: Some("#FFFFFF".to_string()),
            panel: Some("#FFFFFF".to_string()),
            sub_card: Some("#F7F7FA".to_string()),
            input_bg: Some("#FFFFFF".to_string()),
            sel_bg: Some("#FFFFFF".to_string()),
            button_bg: Some("#EFEFF4".to_string()),
            border: Some("#243C3C43".to_string()),
            control_border: Some("#333C3C43".to_string()),
            separator: Some("#1A3C3C43".to_string()),
            fill: Some("#1C767680".to_string()),
            fill2: Some("#2E767680".to_string()),
            seg_bg: Some("#1F767680".to_string()),
            seg_active: Some("#FFFFFF".to_string()),
            sw_on: Some("#34C759".to_string()),
            sw_off: Some("#D1D1D6".to_string()),
            text: Some("#1C1C1E".to_string()),
            muted: Some("#6C6C70".to_string()),
            accent: Some("#007AFF".to_string()),
            accent_fg: Some("#FFFFFF".to_string()),
            tint_text: Some("#007AFF".to_string()),
            tint_bg: Some("#1F007AFF".to_string()),
            hover: Some("#12007AFF".to_string()),
            selected: Some("#26007AFF".to_string()),
            filter_match_bg_hex: Some("#2E007AFF".to_string()),
            filter_match_row_bg_hex: Some("#10007AFF".to_string()),
            find_match_bg_hex: Some("#42F4B317".to_string()),
            find_current_bg_hex: Some("#5AEE8900".to_string()),
            find_current_border_hex: Some("#C96900".to_string()),
            ok_bg_hex: Some("#2028A745".to_string()),
            danger_bg_hex: Some("#1EFF3B30".to_string()),
            warn_bg_hex: Some("#22E08200".to_string()),
            tx: Some("#007AFF".to_string()),
            rx: Some("#1C1C1E".to_string()),
            auto: Some("#FF2D55".to_string()),
            cmd: Some("#AF52DE".to_string()),
            tail: Some("#D97706".to_string()),
            ok: Some("#28A745".to_string()),
            warn: Some("#E08200".to_string()),
            err: Some("#FF3B30".to_string()),
            wave_rx_hex: Some("#007AFF".to_string()),
            wave_tx_hex: Some("#E08200".to_string()),
            term_content_bg: Some("#16161A".to_string()),
            term_text: Some("#D6D9E0".to_string()),
            term_muted: Some("#8E8E93".to_string()),
            term_cursor_hex: Some("#D6D9E0".to_string()),
            term_tab_strip_bg_hex: Some("#333337".to_string()),
            tx_color: Some("#007AFF".to_string()),
            rx_color: Some("#1C1C1E".to_string()),
            ui_font_family: Some(String::new()),
            ui_font_size: Some(String::new()),
            performance_mode: Some("auto".to_string()),
            ultra_transition: None,
            resource_settings: None,
            shortcuts: BTreeMap::new(),
            session_log_dir: None,
            extra: BTreeMap::new(),
        }
    }

    /// Normalize loaded values with exact v1.8.5 range checks, legacy aliases (`TxColor`/`RxColor`/`ToolsBg`),
    /// and sidebar card deduplication while preserving all unknown keys in `extra`.
    #[must_use]
    pub fn normalized(&self) -> Self {
        let def = Self::default_v185();
        let mut out = self.clone();

        out.conn_type_index = match out.conn_type_index {
            Some(v @ 0..=2) => Some(v),
            _ => def.conn_type_index,
        };
        out.selected_port_name = out
            .selected_port_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        out.baud = out
            .baud
            .as_deref()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .filter(|&b| (MIN_CUSTOM_BAUD..=MAX_CUSTOM_BAUD).contains(&b))
            .map(|b| b.to_string())
            .or(def.baud);
        out.data_bits = match out.data_bits {
            Some(v @ 5..=8) => Some(v),
            _ => def.data_bits,
        };
        out.stop_bits_index = match out.stop_bits_index {
            Some(v @ 0..=2) => Some(v),
            _ => def.stop_bits_index,
        };
        out.parity_index = match out.parity_index {
            Some(v @ 0..=4) => Some(v),
            _ => def.parity_index,
        };
        out.tcp_host = out
            .tcp_host
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or(def.tcp_host);
        out.tcp_port = match out.tcp_port {
            Some(v @ 1..=65535) => Some(v),
            _ => def.tcp_port,
        };
        out.tcp_timeout_ms = match out.tcp_timeout_ms {
            Some(v @ 200..=30_000) => Some(v),
            _ => def.tcp_timeout_ms,
        };
        out.ssh_host = out
            .ssh_host
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or(def.ssh_host);
        out.ssh_port = match out.ssh_port {
            Some(v @ 1..=65535) => Some(v),
            _ => def.ssh_port,
        };
        out.ssh_user = out
            .ssh_user
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or(def.ssh_user);
        out.ssh_auth_index = match out.ssh_auth_index {
            Some(v @ 0..=1) => Some(v),
            _ => def.ssh_auth_index,
        };
        out.ssh_key_path = Some(out.ssh_key_path.unwrap_or_default());
        out.show_hex = out.show_hex.or(def.show_hex);
        out.rx_encoding_mode_index = match out.rx_encoding_mode_index {
            Some(v @ 0..=2) => Some(v),
            _ => def.rx_encoding_mode_index,
        };
        out.rx_timeout_ms = match out.rx_timeout_ms {
            Some(v @ 0..=5000) => Some(v),
            _ => def.rx_timeout_ms,
        };
        out.tx_hex_mode = out.tx_hex_mode.or(def.tx_hex_mode);
        out.tx_line_ending_index = match out.tx_line_ending_index {
            Some(v @ 0..=3) => Some(v),
            _ => def.tx_line_ending_index,
        };
        out.tx_cyclic = out.tx_cyclic.or(def.tx_cyclic);
        out.tx_period_ms = match out.tx_period_ms {
            Some(v) if v > 0 => Some(v),
            _ => def.tx_period_ms,
        };
        out.auto_reconnect = out.auto_reconnect.or(def.auto_reconnect);
        out.send_history = Some(
            out.send_history
                .unwrap_or_default()
                .into_iter()
                .filter(|e| !e.content.is_empty())
                .take(MAX_SEND_HISTORY)
                .collect(),
        );

        out.show_frames_panel = out.show_frames_panel.or(def.show_frames_panel);
        out.show_wave_panel = out.show_wave_panel.or(def.show_wave_panel);
        out.show_terminal_panel = out.show_terminal_panel.or(def.show_terminal_panel);
        out.sidebar_collapsed = out.sidebar_collapsed.or(def.sidebar_collapsed);
        out.sidebar_card_order = Some(normalize_sidebar_order(out.sidebar_card_order.as_deref()));

        out.wave_follow = out.wave_follow.or(def.wave_follow);
        out.field_follow = out.field_follow.or(def.field_follow);
        out.wave_window_sec = out
            .wave_window_sec
            .filter(|v| v.is_finite() && (0.005..=60.0).contains(v))
            .or(def.wave_window_sec);
        out.field_window_sec = out
            .field_window_sec
            .filter(|v| v.is_finite() && (1.0..=3600.0).contains(v))
            .or(def.field_window_sec);
        out.wave_decode_baud = match out.wave_decode_baud {
            Some(v) if (MIN_CUSTOM_BAUD..=MAX_CUSTOM_BAUD).contains(&v) => Some(v),
            _ => def.wave_decode_baud,
        };
        out.wave_hex_mode = out.wave_hex_mode.or(def.wave_hex_mode);

        // Legacy color migrations:
        // 1) Tx <- TxColor, Rx <- RxColor when new key is missing or invalid
        let tx_effective = clean_argb_hex(out.tx.as_deref())
            .or_else(|| clean_argb_hex(out.tx_color.as_deref()))
            .or_else(|| def.tx.clone());
        let rx_effective = clean_argb_hex(out.rx.as_deref())
            .or_else(|| clean_argb_hex(out.rx_color.as_deref()))
            .or_else(|| def.rx.clone());
        out.tx = tx_effective.clone();
        out.rx = rx_effective.clone();
        out.tx_color = tx_effective;
        out.rx_color = rx_effective;

        // 2) ToolsBg <- TemplateBg when ToolsBg is missing/invalid in legacy ui_settings.json
        let clean_template_bg = clean_argb_hex(out.template_bg.as_deref());
        let clean_tools_bg = clean_argb_hex(out.tools_bg.as_deref());
        out.tools_bg = clean_tools_bg
            .or_else(|| clean_template_bg.clone())
            .or_else(|| def.tools_bg.clone());

        // Validate all remaining color fields, falling back to None if malformed (so preset defaults apply)
        macro_rules! sanitize_color {
            ($field:ident) => {
                out.$field = clean_argb_hex(out.$field.as_deref()).or_else(|| def.$field.clone());
            };
        }
        sanitize_color!(main_bg);
        sanitize_color!(terminal_bg);
        sanitize_color!(chart_bg);
        sanitize_color!(template_bg);
        sanitize_color!(bar_bg);
        sanitize_color!(pop_bg);
        sanitize_color!(panel);
        sanitize_color!(sub_card);
        sanitize_color!(input_bg);
        sanitize_color!(sel_bg);
        sanitize_color!(button_bg);
        sanitize_color!(border);
        sanitize_color!(control_border);
        sanitize_color!(separator);
        sanitize_color!(fill);
        sanitize_color!(fill2);
        sanitize_color!(seg_bg);
        sanitize_color!(seg_active);
        sanitize_color!(sw_on);
        sanitize_color!(sw_off);
        sanitize_color!(text);
        sanitize_color!(muted);
        sanitize_color!(accent);
        sanitize_color!(accent_fg);
        sanitize_color!(tint_text);
        sanitize_color!(tint_bg);
        sanitize_color!(hover);
        sanitize_color!(selected);
        sanitize_color!(filter_match_bg_hex);
        sanitize_color!(filter_match_row_bg_hex);
        sanitize_color!(find_match_bg_hex);
        sanitize_color!(find_current_bg_hex);
        sanitize_color!(find_current_border_hex);
        sanitize_color!(ok_bg_hex);
        sanitize_color!(danger_bg_hex);
        sanitize_color!(warn_bg_hex);
        sanitize_color!(auto);
        sanitize_color!(cmd);
        sanitize_color!(tail);
        sanitize_color!(ok);
        sanitize_color!(warn);
        sanitize_color!(err);
        sanitize_color!(wave_rx_hex);
        sanitize_color!(wave_tx_hex);
        sanitize_color!(term_content_bg);
        sanitize_color!(term_text);
        sanitize_color!(term_muted);
        sanitize_color!(term_cursor_hex);
        sanitize_color!(term_tab_strip_bg_hex);

        out.active_preset_name = out
            .active_preset_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or(def.active_preset_name);
        out.ui_font_family = Some(out.ui_font_family.unwrap_or_default().trim().to_string());
        out.ui_font_size = Some(out.ui_font_size.unwrap_or_default().trim().to_string());
        out.performance_mode = Some(normalize_performance_mode(out.performance_mode.as_deref()));

        out
    }

    /// Returns all 52 explicit color tokens as `(json_key, Option<&str>)` pairs.
    #[must_use]
    pub fn color_tokens_52(&self) -> Vec<(&'static str, Option<&str>)> {
        vec![
            // Category 1: 视图 (7)
            ("MainBg", self.main_bg.as_deref()),
            ("TerminalBg", self.terminal_bg.as_deref()),
            ("ChartBg", self.chart_bg.as_deref()),
            ("TemplateBg", self.template_bg.as_deref()),
            ("ToolsBg", self.tools_bg.as_deref()),
            ("BarBg", self.bar_bg.as_deref()),
            ("PopBg", self.pop_bg.as_deref()),
            // Category 2: 控件 (14)
            ("Panel", self.panel.as_deref()),
            ("SubCard", self.sub_card.as_deref()),
            ("InputBg", self.input_bg.as_deref()),
            ("SelBg", self.sel_bg.as_deref()),
            ("ButtonBg", self.button_bg.as_deref()),
            ("Border", self.border.as_deref()),
            ("ControlBorder", self.control_border.as_deref()),
            ("Separator", self.separator.as_deref()),
            ("Fill", self.fill.as_deref()),
            ("Fill2", self.fill2.as_deref()),
            ("SegBg", self.seg_bg.as_deref()),
            ("SegActive", self.seg_active.as_deref()),
            ("SwOn", self.sw_on.as_deref()),
            ("SwOff", self.sw_off.as_deref()),
            // Category 3: 文字 (8)
            ("Text", self.text.as_deref()),
            ("Muted", self.muted.as_deref()),
            ("Accent", self.accent.as_deref()),
            ("AccentFg", self.accent_fg.as_deref()),
            ("TintText", self.tint_text.as_deref()),
            ("TintBg", self.tint_bg.as_deref()),
            ("Hover", self.hover.as_deref()),
            ("Selected", self.selected.as_deref()),
            // Category 4: 高亮 (8)
            ("FilterMatchBgHex", self.filter_match_bg_hex.as_deref()),
            ("FilterMatchRowBgHex", self.filter_match_row_bg_hex.as_deref()),
            ("FindMatchBgHex", self.find_match_bg_hex.as_deref()),
            ("FindCurrentBgHex", self.find_current_bg_hex.as_deref()),
            ("FindCurrentBorderHex", self.find_current_border_hex.as_deref()),
            ("OkBgHex", self.ok_bg_hex.as_deref()),
            ("DangerBgHex", self.danger_bg_hex.as_deref()),
            ("WarnBgHex", self.warn_bg_hex.as_deref()),
            // Category 5: 数据 (10)
            ("Tx", self.tx.as_deref()),
            ("Rx", self.rx.as_deref()),
            ("Auto", self.auto.as_deref()),
            ("Cmd", self.cmd.as_deref()),
            ("Tail", self.tail.as_deref()),
            ("Ok", self.ok.as_deref()),
            ("Warn", self.warn.as_deref()),
            ("Err", self.err.as_deref()),
            ("WaveRxHex", self.wave_rx_hex.as_deref()),
            ("WaveTxHex", self.wave_tx_hex.as_deref()),
            // Category 6: 终端 (5)
            ("TermContentBg", self.term_content_bg.as_deref()),
            ("TermText", self.term_text.as_deref()),
            ("TermMuted", self.term_muted.as_deref()),
            ("TermCursorHex", self.term_cursor_hex.as_deref()),
            ("TermTabStripBgHex", self.term_tab_strip_bg_hex.as_deref()),
        ]
    }

    /// Load & normalize `ui_settings.json` from a JSON string.
    pub fn from_json_str(json: &str) -> Result<Self, String> {
        let parsed: Option<Self> =
            serde_json::from_str(json).map_err(|e| format!("ui_settings.json 解析失败: {e}"))?;
        let settings = parsed.ok_or_else(|| "ui_settings.json 根对象为 null".to_string())?;
        Ok(settings.normalized())
    }

    /// Serialize `UiSettingsFile` as pretty `PascalCase` JSON compatible with v1.8.5.
    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("ui_settings.json 序列化失败: {e}"))
    }
}

fn normalize_sidebar_order(order: Option<&[String]>) -> Vec<String> {
    let mut out = Vec::with_capacity(DEFAULT_SIDEBAR_CARDS.len());
    if let Some(items) = order {
        for item in items {
            let key = item.trim();
            if DEFAULT_SIDEBAR_CARDS.contains(&key) && !out.iter().any(|s: &String| s == key) {
                out.push(key.to_string());
            }
        }
    }
    for &default_key in DEFAULT_SIDEBAR_CARDS {
        if !out.iter().any(|s| s == default_key) {
            out.push(default_key.to_string());
        }
    }
    out
}

fn normalize_performance_mode(raw: Option<&str>) -> String {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("high" | "performance") => "high".to_string(),
        Some("eco" | "low" | "powersave" | "power_save") => "eco".to_string(),
        _ => "auto".to_string(),
    }
}

/// Helper exposed for tests & UI to check if a color string is valid `#RRGGBB`/`#AARRGGBB`.
#[must_use]
pub fn is_valid_color_hex(raw: Option<&str>) -> bool {
    is_valid_argb_hex(raw)
}
