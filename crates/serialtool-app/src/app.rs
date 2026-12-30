//! Serial Tool v1.9.0 Desktop Application (`eframe::App::logic` + `ui`):
//! Faithful 1:1 v1.8.5 5-view shell integrating:
//! - View 1: `DebugView` (Serial/TCP/SSH + 5-card sidebar + `SessionLogger` + virtualized dual-highlight Rx + smart HEX Tx + Multi-Frame/Auto-Reply)
//! - View 2: `TerminalView` (ConPTY/SSH/Telnet/RTT + pinned main monitor + favorites + live logging + 4 real modals)
//! - View 3: `ChartView` (Stacked RX/TX UART 8N1 logic-analyzer oscilloscope + Multi-channel Field Plot + 2x PNG/CSV export)
//! - Views 4 & 5: Clean v1.8.5-styled M3 previews for `TemplateStudioView` & `ToolkitView`
//! - Full 6-preset × 52-token live `PaletteFlyout`, plus Support & Update flyouts
//! - Win11 DWM rounded corners/dark mode/border color, Snap Layouts `HTMAXBUTTON`, `WM_DEVICECHANGE` 300ms debounced refresh & AutoReconnect
//! - 300ms debounced `ConfigStorage` persistence & `CrashLogger` 5s UI heartbeat.

mod devices;
pub(crate) mod transition;

use std::collections::VecDeque;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::terminal_view::TerminalSessionTab;
use crate::ultra::{MAX_DEVICES, Sidebar, Ultra, UltraAction, WorkspaceLayout};
use bytes::Bytes;
use chrono::Local;
use crossbeam_channel::{Receiver, bounded};
use egui::{Color32, Context, Key, Margin, Ui, ViewportCommand};
use serde::{Deserialize, Serialize};
use serialtool_backends::{
    BackendError, BackgroundSession, SerialLineParams, SerialParity, SerialPortConfig,
    SerialStopBits, SessionCommand, SessionFrameNotice, SessionKey, SessionLogger,
    SessionLoggerConfig, SshConfig, TcpConfig,
};
use serialtool_core::config::{AutoReplyDto, FieldPlotDto, SendFrameDto};
use serialtool_core::config::{KNOWN_HOSTS_FILE_NAME, UiSettingsFile};
use serialtool_core::config::ui_settings::WaveCacheLifetime;
use serialtool_core::diagnostics::{DiagnosticEnvironmentInfo, PrivacyRedactionOptions};
use serialtool_core::framing::{AutoReplyRule, FrameTemplate, MultiFrameParser};
use serialtool_core::text_decode::TextEncodingMode;
use serialtool_core::{TxLineEnding, UartWaveDecoder, build_tx_payload};
use serialtool_platform::app_log::AppLogger;
use serialtool_platform::crash_logger::{UiHeartbeat, is_crash_test_enabled, record_clean_exit};
use serialtool_platform::diagnostic_client::DiagnosticServiceConfig;
use serialtool_platform::paths::{ConfigStorage, StorageRoots};
use serialtool_platform::process_metrics::current_process_memory;
use serialtool_platform::self_update::{
    MigrationGuard, UpdateStartupArgs, is_in_place_update_allowed, save_verified_fallback_update,
    spawn_single_file_update_helper,
};
use serialtool_platform::update_service::UpdateEndpoints;
use serialtool_platform::{
    enumerate_serial_ports, open_directory_in_explorer, pick_folder, pick_open_file, pick_save_file,
};
use serialtool_ui::{
    ActiveFlyout, AppView, ChartViewState, LoadedFontsReport, Palette52, PaletteFlyoutState,
    PerformanceProfile, TitleBarProps, WaveformViewState, animate_directional_switch,
    draw_chart_view, draw_palette_flyout, draw_title_bar, draw_waveform_canvas,
    export_waveform_png, format_mode, idx, load_system_fonts_with_custom,
    load_system_fonts_with_terminal_cjk, paint_clipped_child, parse_mode, set_animations_enabled,
    snap_scalar,
};

#[cfg(windows)]
use serialtool_platform::windows::{
    dwm,
    wndproc::{WindowHookState, WindowSubclassGuard},
};

use crate::connect_manager::{MainConnectManager, MainConnectRequest, MainTransport};
use crate::debug_view::{DebugViewState, RxLineKind, draw_debug_view};
use crate::flyout_guard::FlyoutController;
use crate::support_flyout::{SupportFlyoutState, draw_support_flyout};
use crate::template_view::{TemplateStudioState, draw_template_studio_view};
use crate::terminal_view::{TerminalWorkspaceState, draw_terminal_view};
use crate::toolkit_view::{ToolkitViewState, draw_toolkit_view};
use crate::update_flyout::{ActiveSessionSummary, UpdateFlyoutState, draw_update_flyout};

pub struct AppLaunchOptions {
    pub roots: StorageRoots,
    pub startup_args: UpdateStartupArgs,
    pub migration_guard: Option<MigrationGuard>,
    pub qa_screenshots_dir: Option<PathBuf>,
    pub qa_m3_mode: bool,
    pub qa_anim_mode: bool,
    pub qa_connect_abort_mode: bool,
    pub app_log: Option<Arc<AppLogger>>,
    pub crash_dir: PathBuf,
    pub ui_heartbeat: UiHeartbeat,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiBenchReport {
    pub renderer: String,
    pub cold_start_first_frame_ms: f64,
    pub idle_working_set_mib: f64,
    pub idle_private_mib: f64,
    pub wave_60k_frames: usize,
    pub wave_60k_fps: f64,
    pub wave_60k_frame_p95_ms: f64,
    pub wave_60k_frame_p99_ms: f64,
    pub stream_1mibs_frames: usize,
    pub stream_1mibs_fps: f64,
    pub stream_1mibs_bytes_ingested: u64,
    pub png_export_ms: f64,
    pub fonts_mono: Option<String>,
    pub fonts_ui_cjk: Option<String>,
    pub fonts_term_cjk: Option<String>,
    pub font_load_ms: f64,
    pub dwm_rounded_ok: bool,
    pub dwm_dark_ok: bool,
    pub dwm_border_ok: bool,
    pub wndproc_installed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BenchPhase {
    None,
    Wave60k,
    Stream1Mib,
    Done,
}

/// Automated screenshot QA sequence (`--qa-screenshots <dir>` / `--qa-m3-screenshots <dir>`).
struct QaScreenshotRunner {
    out_dir: PathBuf,
    m3_mode: bool,
    anim_mode: bool,
    connect_abort_mode: bool,
    step: usize,
    frames_in_step: usize,
    step_started: Instant,
    waiting_screenshot: bool,
    seeded: bool,
    done_rx: Option<Receiver<()>>,
}

/// Live animation mid-transition (`t ≈ 0.35`) & settled visual QA sequence (`--qa-anim-screenshots <dir>`).
/// Tuple: `(file_name, conn_type_index, right_drawer_tab, wait_ms)`
const QA_ANIM_STEPS: &[(&str, usize, usize, u64)] = &[
    ("01_conn_serial_settled.png", 0, 0, 120),
    ("02_conn_serial_to_tcp_mid.png", 1, 0, 75),
    ("03_conn_tcp_settled.png", 1, 0, 320),
    ("04_drawer_multi_to_reply_mid.png", 1, 1, 70),
    ("05_drawer_reply_settled.png", 1, 1, 320),
];

const QA_STEPS: &[(&str, AppView, ActiveFlyout, usize, usize)] = &[
    ("01_debug_view.png", AppView::Debug, ActiveFlyout::None, 0, 0),
    ("02_terminal_view.png", AppView::Terminal, ActiveFlyout::None, 0, 0),
    ("03_chart_waveform.png", AppView::Chart, ActiveFlyout::None, 0, 0),
    ("04_chart_field_plot.png", AppView::Chart, ActiveFlyout::None, 1, 0),
    ("05_palette_presets.png", AppView::Debug, ActiveFlyout::Palette, 0, 0),
    ("06_palette_custom52.png", AppView::Debug, ActiveFlyout::Palette, 0, 1),
    ("07_resources.png", AppView::Debug, ActiveFlyout::Palette, 0, 2),
    ("08_ultra_sidebar.png", AppView::Debug, ActiveFlyout::None, 1, 0),
    ("09_ultra_default.png", AppView::Debug, ActiveFlyout::None, 2, 0),
    ("10_ultra_timeline.png", AppView::Debug, ActiveFlyout::None, 3, 0),
];

/// Wave 2 / M3 visual QA sequence: Template Studio, Toolkit panels, UpdateFlyout, SupportFlyout, and Modals.
/// Tuple: `(file_name, view, flyout, sub_idx, extra_flag)`
const QA_M3_STEPS: &[(&str, AppView, ActiveFlyout, usize, usize)] = &[
    ("01_template_studio.png", AppView::Template, ActiveFlyout::None, 0, 0),
    ("02_toolkit_encoding.png", AppView::Tools, ActiveFlyout::None, 0, 0),
    ("03_toolkit_checksum.png", AppView::Tools, ActiveFlyout::None, 1, 0),
    ("04_toolkit_bit_register.png", AppView::Tools, ActiveFlyout::None, 2, 0),
    ("05_toolkit_hardware_rgb565.png", AppView::Tools, ActiveFlyout::None, 6, 0),
    ("06_update_flyout.png", AppView::Debug, ActiveFlyout::Update, 0, 0),
    ("07_support_logs_flyout.png", AppView::Debug, ActiveFlyout::Support, 0, 0),
    ("08_support_feedback_flyout.png", AppView::Debug, ActiveFlyout::Support, 1, 0),
    ("09_ssh_modal.png", AppView::Terminal, ActiveFlyout::None, 10, 0),
    ("10_hostkey_modal.png", AppView::Terminal, ActiveFlyout::None, 11, 0),
];

/// A slot owns its I/O and all per-device presentation state. Layout order is unrelated to identity.
pub(crate) struct DeviceSession {
    pub slot: usize,
    pub alias: String,
    pub debug: DebugViewState,
    pub endpoint: String,
    pub serial_port: Option<String>,
    chart: ChartViewState,
    wave_visible: bool,
    wave_hidden_since: Option<Instant>,
    frame_parser: Option<MultiFrameParser>,

    // Live main connection & session logger
    connect_mgr: MainConnectManager,
    main_transport: MainTransport,
    bg_session: Option<BackgroundSession>,
    ui_notice_rx: Option<Receiver<SessionFrameNotice>>,
    session_gen: u64,
    session_logger: Option<SessionLogger>,
    last_serial_params: SerialLineParams,
    last_signal_poll: Instant,
    last_cyclic_tx: Instant,
    last_auto_reconnect_try: Instant,
    auto_reconnect_target_port: Option<String>,
}

struct ParkedDevice {
    session: Box<DeviceSession>,
    monitor: Box<TerminalSessionTab>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct SavedDevice {
    settings: UiSettingsFile,
    frames: Vec<SendFrameDto>,
    replies: Vec<AutoReplyDto>,
    plots: Vec<FieldPlotDto>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct SavedWorkspace {
    layout: WorkspaceLayout,
    // Only explicit user choices persist. Leaving Ultra also hides the live panel.
    sidebar: Option<Sidebar>,
    aliases: Vec<String>,
    // Slot 1 continues to use the original configuration files.
    extra: Vec<SavedDevice>,
}

const ULTRA_FILE: &str = "ultra.json";

impl DeviceSession {
    #[cfg(test)]
    pub(crate) fn test_slot(slot: usize) -> Box<Self> {
        Self::new(
            slot,
            &UiSettingsFile::default(),
            vec![],
            vec![],
            vec![],
            &std::env::temp_dir(),
            vec![],
            MainConnectManager::new(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn new(
        slot: usize,
        ui_settings_raw: &UiSettingsFile,
        send_frames: Vec<SendFrameDto>,
        auto_replies: Vec<AutoReplyDto>,
        field_plots: Vec<FieldPlotDto>,
        logs_dir: &Path,
        ports: Vec<serialtool_platform::EnumeratedPort>,
        connect_mgr: MainConnectManager,
    ) -> Box<Self> {
        // Initialize DebugViewState from ui_settings.json (honoring persisted custom SessionLogDir if set)
        let default_session_log_dir = logs_dir.join("sessions");
        let initial_session_log_dir = ui_settings_raw
            .session_log_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| default_session_log_dir.clone());
        let default_log_path = initial_session_log_dir.join(format!(
            "session_{}{}.log",
            Local::now().format("%Y%m%d_%H%M%S"),
            if slot == 0 {
                String::new()
            } else {
                format!("_D{}", slot + 1)
            }
        ));
        let mut debug = DebugViewState::new(default_log_path);
        debug.ports = ports;
        debug.conn_type_index = ui_settings_raw.conn_type_index.unwrap_or(0).clamp(0, 2) as usize;
        debug.selected_port_name = ui_settings_raw
            .selected_port_name
            .clone()
            .filter(|n| !n.is_empty())
            .or_else(|| {
                debug.ports.first().filter(|_| slot == 0).map(|p| p.port_name.clone())
            })
            .unwrap_or_default();
        let baud = ui_settings_raw
            .baud
            .as_deref()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(115_200);
        debug.baud_combo.sync_external(baud);
        debug.data_bits = ui_settings_raw.data_bits.unwrap_or(8).clamp(5, 8) as u8;
        debug.parity_idx = ui_settings_raw.parity_index.unwrap_or(0).clamp(0, 4) as usize;
        debug.stop_bits_idx = ui_settings_raw.stop_bits_index.unwrap_or(0).clamp(0, 2) as usize;
        debug.tcp_host = ui_settings_raw
            .tcp_host
            .clone()
            .unwrap_or_else(|| "192.168.1.100".into());
        debug.tcp_port = ui_settings_raw.tcp_port.unwrap_or(8899).to_string();
        debug.tcp_timeout_ms = ui_settings_raw.tcp_timeout_ms.unwrap_or(3000).to_string();
        debug.ssh_host = ui_settings_raw
            .ssh_host
            .clone()
            .unwrap_or_else(|| "192.168.1.100".into());
        debug.ssh_port = ui_settings_raw.ssh_port.unwrap_or(22).to_string();
        debug.ssh_user = ui_settings_raw
            .ssh_user
            .clone()
            .unwrap_or_else(|| "root".into());
        debug.ssh_auth_index = ui_settings_raw.ssh_auth_index.unwrap_or(0).clamp(0, 1) as usize;
        debug.ssh_key_path = ui_settings_raw.ssh_key_path.clone().unwrap_or_default();
        debug.auto_reconnect = ui_settings_raw.auto_reconnect.unwrap_or(false);
        debug.rx_timeout_ms = ui_settings_raw.rx_timeout_ms.unwrap_or(20).clamp(0, 5000) as u32;
        debug
            .rx_model
            .set_show_hex(ui_settings_raw.show_hex.unwrap_or(false));
        debug.rx_model.set_encoding_mode(match ui_settings_raw.rx_encoding_mode_index {
            Some(1) => TextEncodingMode::Utf8,
            Some(2) => TextEncodingMode::Gbk,
            _ => TextEncodingMode::Auto,
        });
        debug.tx_is_hex = ui_settings_raw.tx_hex_mode.unwrap_or(false);
        debug.tx_line_ending_idx =
            ui_settings_raw.tx_line_ending_index.unwrap_or(0).clamp(0, 3) as usize;
        debug.tx_cyclic = ui_settings_raw.tx_cyclic.unwrap_or(false);
        debug.tx_period_ms = ui_settings_raw.tx_period_ms.unwrap_or(1000).clamp(10, 3_600_000) as u32;
        debug.send_history = ui_settings_raw.send_history.clone().unwrap_or_default();
        debug.sidebar_collapsed = ui_settings_raw.sidebar_collapsed.unwrap_or(false);
        if let Some(ref order) = ui_settings_raw.sidebar_card_order
            && !order.is_empty()
        {
            debug.sidebar_card_order = order.clone();
        }
        debug.show_right_drawer = ui_settings_raw.show_frames_panel.unwrap_or(true);
        if let Some(tw) = ui_settings_raw.tools_panel_width
            && tw.is_finite()
            && tw >= 404.0
        {
            debug.right_drawer_width = (tw as f32).clamp(404.0, 560.0);
        }
        if let Some(ch) = ui_settings_raw.composer_height
            && ch.is_finite()
            && ch >= 136.0
        {
            debug.composer_height = (ch as f32).clamp(136.0, 380.0);
        }
        if let (Some(cw), Some(nw)) = (
            ui_settings_raw.multi_frame_content_weight,
            ui_settings_raw.multi_frame_note_weight,
        ) && cw.is_finite()
            && nw.is_finite()
            && cw >= 0.1
            && nw >= 0.1
        {
            debug.multi_frame_content_weight = cw as f32;
            debug.multi_frame_note_weight = nw as f32;
        }
        debug.send_frames = send_frames;
        debug.auto_reply_hits = vec![0; auto_replies.len()];
        debug.auto_replies = auto_replies;

        let last_serial_params = SerialLineParams {
            baud_rate: debug.baud_combo.baud_value,
            data_bits: debug.data_bits,
            parity: parity_from_idx(debug.parity_idx),
            stop_bits: stop_bits_from_idx(debug.stop_bits_idx),
        };

        // Initialize ChartViewState
        let mut chart = ChartViewState::new(
            ui_settings_raw.wave_decode_baud.unwrap_or(115_200) as i32,
            ui_settings_raw.wave_follow.unwrap_or(true),
            ui_settings_raw.field_follow.unwrap_or(true),
            ui_settings_raw.wave_window_sec.unwrap_or(0.1),
            ui_settings_raw.field_window_sec.unwrap_or(60.0),
            ui_settings_raw.wave_hex_mode.unwrap_or(true),
        );
        chart.set_field_plots(field_plots);

        Box::new(Self {
            slot,
            serial_port: None,
            alias: String::new(),
            endpoint: String::new(),
            debug,
            chart,
            wave_visible: false,
            wave_hidden_since: None,
            frame_parser: None,
            connect_mgr,
            main_transport: MainTransport::None,
            bg_session: None,
            ui_notice_rx: None,
            session_gen: 0,
            session_logger: None,
            last_serial_params,
            last_signal_poll: Instant::now(),
            last_cyclic_tx: Instant::now(),
            last_auto_reconnect_try: Instant::now(),
            auto_reconnect_target_port: None,
        })
    }

    fn sync_parser(&mut self, templates: &[FrameTemplate]) {
        self.frame_parser = if self.debug.parse_enabled {
            MultiFrameParser::new(templates.to_vec()).ok()
        } else {
            None
        };
    }

    fn store_settings(&self, s: &mut UiSettingsFile, session_log_dir_opt: Option<String>) {
        s.conn_type_index = Some(self.debug.conn_type_index as i64);
        s.selected_port_name = if self.debug.selected_port_name.is_empty() {
            None
        } else {
            Some(self.debug.selected_port_name.clone())
        };
        s.baud = Some(self.debug.baud_combo.baud_value.to_string());
        s.data_bits = Some(i64::from(self.debug.data_bits));
        s.parity_index = Some(self.debug.parity_idx as i64);
        s.stop_bits_index = Some(self.debug.stop_bits_idx as i64);
        s.tcp_host = Some(self.debug.tcp_host.clone());
        s.tcp_port = self.debug.tcp_port.trim().parse::<i64>().ok();
        s.tcp_timeout_ms = self.debug.tcp_timeout_ms.trim().parse::<i64>().ok();
        s.ssh_host = Some(self.debug.ssh_host.clone());
        s.ssh_port = self.debug.ssh_port.trim().parse::<i64>().ok();
        s.ssh_user = Some(self.debug.ssh_user.clone());
        s.ssh_auth_index = Some(self.debug.ssh_auth_index as i64);
        s.ssh_key_path = Some(self.debug.ssh_key_path.clone());
        s.show_hex = Some(self.debug.rx_model.show_hex);
        s.rx_encoding_mode_index = Some(match self.debug.rx_model.encoding_mode {
            TextEncodingMode::Auto => 0,
            TextEncodingMode::Utf8 => 1,
            TextEncodingMode::Gbk => 2,
        });
        s.rx_timeout_ms = Some(i64::from(self.debug.rx_timeout_ms));
        s.tx_hex_mode = Some(self.debug.tx_is_hex);
        s.tx_line_ending_index = Some(self.debug.tx_line_ending_idx as i64);
        s.tx_cyclic = Some(self.debug.tx_cyclic);
        s.tx_period_ms = Some(i64::from(self.debug.tx_period_ms));
        s.auto_reconnect = Some(self.debug.auto_reconnect);
        s.send_history = Some(self.debug.send_history.clone());
        s.sidebar_collapsed = Some(self.debug.sidebar_collapsed);
        s.sidebar_card_order = Some(self.debug.sidebar_card_order.clone());
        s.show_frames_panel = Some(self.debug.show_right_drawer);
        if self.debug.right_drawer_width.is_finite() && self.debug.right_drawer_width >= 320.0 {
            s.tools_panel_width =
                Some((f64::from(self.debug.right_drawer_width) * 10.0).round() / 10.0);
        }
        if self.debug.composer_height.is_finite() && self.debug.composer_height >= 100.0 {
            s.composer_height = Some((f64::from(self.debug.composer_height) * 10.0).round() / 10.0);
        }
        if self.debug.multi_frame_content_weight.is_finite()
            && self.debug.multi_frame_content_weight > 0.05
        {
            s.multi_frame_content_weight =
                Some((f64::from(self.debug.multi_frame_content_weight) * 1000.0).round() / 1000.0);
        }
        if self.debug.multi_frame_note_weight.is_finite()
            && self.debug.multi_frame_note_weight > 0.05
        {
            s.multi_frame_note_weight =
                Some((f64::from(self.debug.multi_frame_note_weight) * 1000.0).round() / 1000.0);
        }
        s.wave_follow = Some(self.chart.wave_follow);
        s.field_follow = Some(self.chart.field_follow);
        s.wave_window_sec = Some(self.chart.wave_window_sec);
        s.field_window_sec = Some(self.chart.field_window_sec);
        s.wave_decode_baud = Some(i64::from(self.chart.wave_decode_baud));
        s.wave_hex_mode = Some(self.chart.wave_hex_mode);
        s.session_log_dir = session_log_dir_opt;
    }
}

pub struct SerialToolApp {
    process_start: Instant,
    startup_args: UpdateStartupArgs,
    migration_guard: Option<MigrationGuard>,
    storage: ConfigStorage,
    ui_settings_raw: UiSettingsFile,
    app_log: Option<Arc<AppLogger>>,
    crash_dir: PathBuf,
    ui_heartbeat: UiHeartbeat,

    first_frame_recorded: bool,
    cold_start_ms: f64,
    idle_ws_mib: f64,
    idle_priv_mib: f64,

    // Platform hooks
    #[cfg(windows)]
    hwnd_raw: isize,
    #[cfg(windows)]
    hook_state: Arc<WindowHookState>,
    #[cfg(windows)]
    _subclass_guard: Option<WindowSubclassGuard>,
    last_device_change_seq: u64,
    dwm_rounded_ok: bool,
    dwm_dark_ok: bool,
    dwm_border_ok: bool,
    wndproc_installed: bool,

    // Shell state
    active_view: AppView,
    reader: crate::reader::Reader,
    flyout_ctrl: FlyoutController,
    is_maximized: bool,
    is_pinned: bool,
    terminal_cjk_loaded: bool,
    fonts_report: LoadedFontsReport,
    palette: Palette52,
    perf: PerformanceProfile,
    palette_flyout_state: PaletteFlyoutState,
    update_flyout: UpdateFlyoutState,
    support_flyout: SupportFlyoutState,

    // Domain states
    device: Box<DeviceSession>,
    parked: Vec<ParkedDevice>,
    pending_device_removal: Option<usize>,
    saved_workspace: SavedWorkspace,
    ultra: Ultra,
    mode_transition: Option<transition::ModeTransition>,
    terminal: TerminalWorkspaceState,

    templates: Vec<FrameTemplate>,
    template_studio: Option<Box<TemplateStudioState>>,
    toolkit: Option<Box<ToolkitViewState>>,
    // Debounced 300ms config save timers
    dirty_ui_since: Option<Instant>,
    dirty_frames_since: Option<Instant>,
    dirty_replies_since: Option<Instant>,
    dirty_plots_since: Option<Instant>,
    dirty_sessions_since: Option<Instant>,
    dirty_rtt_since: Option<Instant>,
    dirty_templates_since: Option<Instant>,
    dirty_tools_since: Option<Instant>,
    dirty_update_since: Option<Instant>,
    dirty_feedback_since: Option<Instant>,

    // Automated QA screenshot & Spike bench runners
    qa_runner: Option<QaScreenshotRunner>,
    bench_phase: BenchPhase,
    bench_phase_start: Instant,
    bench_wave_decoder: UartWaveDecoder,
    bench_wave_state: WaveformViewState,
    bench_wave_frame_ms: Vec<f64>,
    bench_stream_frames: usize,
    bench_stream_bytes: u64,
    bench_png_ms: f64,
    last_frame_instant: Instant,
    frame_times_ms: VecDeque<f64>,
}

fn startup_update_settings(storage: &ConfigStorage, label: &str) -> serialtool_core::config::UpdateSettingsData {
    let loaded = storage.load_update_settings();
    let mut settings = loaded.value;
    // A portable local trial can start with an empty configuration even after
    // being copied elsewhere. Preserve explicit preferences and release defaults.
    if loaded.used_default && label.split_once('+').is_some_and(|(_, meta)| meta.starts_with("local.")) {
        settings.auto_check_on_startup = false;
    }
    settings
}

#[test]
fn local_build_disables_first_run_update_check_without_overriding_preferences() {
    let tmp = tempfile::tempdir().unwrap();
    let storage = ConfigStorage::new(StorageRoots::resolve_with_fallback(tmp.path(), tmp.path()));
    let trial = "1.9.4+local.template.vps";
    assert!(!startup_update_settings(&storage, trial).auto_check_on_startup);
    for version in ["1.9.4", "1.9.5-preview.1", "1.9.4+other"] {
        assert!(startup_update_settings(&storage, version).auto_check_on_startup);
    }
    storage.save_update_settings(&Default::default()).unwrap();
    assert!(startup_update_settings(&storage, trial).auto_check_on_startup);
}

impl SerialToolApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        process_start: Instant,
        opts: AppLaunchOptions,
    ) -> Self {
        let storage = ConfigStorage::new(opts.roots.clone());
        let ui_settings_raw = storage.load_ui_settings().value;
        let templates = storage.load_frame_templates().value;
        let send_frames = storage.load_send_frames().value;
        let auto_replies = storage.load_auto_replies().value;
        let field_plots = storage.load_field_plots().value;
        let update_settings = startup_update_settings(&storage, env!("SERIALTOOL_RELEASE_LABEL"));
        let feedback_settings = storage.load_feedback_settings().value;

        let mut perf = PerformanceProfile::probe_current_host();
        perf.set_mode(parse_mode(ui_settings_raw.performance_mode.as_deref()));

        let palette = Palette52::from_ui_settings(&ui_settings_raw);
        let fonts_report = load_system_fonts_with_custom(&cc.egui_ctx, &palette.ui_font_family);
        palette.apply_to_ctx_with_perf(&cc.egui_ctx, Some(&perf));

        let mut dwm_rounded_ok = false;
        let mut dwm_dark_ok = false;
        let mut dwm_border_ok = false;
        let mut wndproc_installed = false;

        #[cfg(windows)]
        let hwnd_raw = extract_hwnd(cc);
        #[cfg(windows)]
        let hook_state = Arc::new(WindowHookState::new());
        #[cfg(windows)]
        {
            let ctx = cc.egui_ctx.clone();
            let _ = hook_state.files.repaint.set(Box::new(move || ctx.request_repaint()));
        }
        #[cfg(windows)]
        let subclass_guard = if hwnd_raw != 0 {
            opts.ui_heartbeat.set_window(hwnd_raw);
            serialtool_platform::windows::wndproc::set_window_class_icon(hwnd_raw);
            dwm_rounded_ok = dwm::enable_rounded_corners(hwnd_raw);
            let bg = palette.get(idx::MAIN_BG);
            let bd = palette.get(idx::BORDER);
            let (d_ok, b_ok) =
                dwm::apply_theme_attributes(hwnd_raw, [bg.r, bg.g, bg.b], [bd.r, bd.g, bd.b, bd.a]);
            dwm_dark_ok = d_ok;
            dwm_border_ok = b_ok;
            let guard = WindowSubclassGuard::install(hwnd_raw, Arc::clone(&hook_state));
            wndproc_installed = guard.is_some();
            guard
        } else {
            None
        };

        let ports = enumerate_serial_ports();
        let mut device = DeviceSession::new(
            0,
            &ui_settings_raw,
            send_frames,
            auto_replies,
            field_plots,
            &opts.roots.logs_dir,
            ports,
            MainConnectManager::new(),
        );

        let saved_workspace = SavedWorkspace::load(&storage);
        device.alias = saved_workspace.aliases.first().cloned().unwrap_or_default();
        let ultra = Ultra::from_layout(saved_workspace.layout.clone());

        // Initialize TerminalWorkspaceState
        let known_hosts_path = opts.roots.config_dir.join(KNOWN_HOSTS_FILE_NAME);
        let terminal = TerminalWorkspaceState::new(
            perf.terminal_scrollback(),
            known_hosts_path,
            opts.roots.logs_dir.clone(),
            Vec::new(),
            None,
        );

        let qa_runner = opts.qa_screenshots_dir.map(|out_dir| QaScreenshotRunner {
            out_dir,
            m3_mode: opts.qa_m3_mode,
            anim_mode: opts.qa_anim_mode,
            connect_abort_mode: opts.qa_connect_abort_mode,
            step: 0,
            frames_in_step: 0,
            step_started: Instant::now(),
            waiting_screenshot: false,
            seeded: false,
            done_rx: None,
        });

        let release_label = env!("SERIALTOOL_RELEASE_LABEL").to_owned();
        let update_endpoints = if opts.startup_args.test_mirror_url.is_some()
            || opts.startup_args.test_update_api.is_some()
        {
            UpdateEndpoints::loopback(
                opts.startup_args.test_mirror_url.clone(),
                opts.startup_args.test_update_api.clone(),
            )
        } else {
            UpdateEndpoints::default()
        };
        let update_flyout = UpdateFlyoutState::new(
            update_settings,
            update_endpoints,
            opts.roots.logs_dir.join("update_staging"),
            release_label.clone(),
            opts.startup_args.updated_from.as_deref(),
        );

        let built_in_ep = env!("SERIALTOOL_BUILTIN_LOG_ENDPOINT").trim();
        let feedback_ep = env!("SERIALTOOL_BUILTIN_FEEDBACK_ENDPOINT").trim();
        // An unlabelled local build may still supply a shared mock at runtime.
        // Never silently redirect an invalid explicit URL to a production server.
        let shared_runtime = built_in_ep.is_empty()
            && std::env::var("SERIALTOOL_FEEDBACK_ENDPOINT").is_ok_and(|s| !s.trim().is_empty());
        let built_in_key = env!("SERIALTOOL_FEEDBACK_APP_KEY").trim();
        let default_session_log_dir = opts.roots.logs_dir.join("sessions");
        let initial_session_log_dir = device
            .debug
            .log_path
            .parent()
            .unwrap_or(&default_session_log_dir)
            .to_path_buf();
        let mut session_log_dirs =
            vec![default_session_log_dir.clone(), opts.roots.logs_dir.clone()];
        if !initial_session_log_dir
            .to_string_lossy()
            .eq_ignore_ascii_case(&default_session_log_dir.to_string_lossy())
        {
            session_log_dirs.insert(0, initial_session_log_dir.clone());
        }
        let diag_cfg = DiagnosticServiceConfig {
            app_log_dir: opts.roots.logs_dir.join("app"),
            crash_log_dir: opts.crash_dir.clone(),
            session_log_dirs,
            built_in_feedback_url: (!shared_runtime).then(|| feedback_ep.to_owned()),
            built_in_endpoint_url: if built_in_ep.is_empty() {
                None
            } else {
                Some(built_in_ep.to_owned())
            },
            built_in_app_key: if built_in_key.is_empty() {
                None
            } else {
                Some(built_in_key.to_owned())
            },
            redaction_options: PrivacyRedactionOptions {
                machine_name: std::env::var("COMPUTERNAME").ok(),
                user_name: std::env::var("USERNAME").ok(),
                base_directory: Some(opts.roots.config_dir.display().to_string()),
            },
            max_upload_bytes: serialtool_core::diagnostics::SubmissionUploadLimits::DEFAULT_MAX_UPLOAD_BYTES,
        };
        let support_flyout = SupportFlyoutState::new(feedback_settings, diag_cfg, release_label);

        let bench_phase = if opts.startup_args.bench_ui_output.is_some() {
            BenchPhase::Wave60k
        } else {
            BenchPhase::None
        };
        let bench_wave_decoder = if bench_phase != BenchPhase::None {
            UartWaveDecoder::synthetic_60k(115_200)
        } else {
            // No benchmark buffers during normal launches.
            UartWaveDecoder::new(115_200, 0)
        };
        let mut bench_wave_state = WaveformViewState::default();
        if bench_phase != BenchPhase::None {
            bench_wave_state.fit_to_decoder(&bench_wave_decoder);
        }

        let mut palette_flyout_state = PaletteFlyoutState::default();
        palette_flyout_state.sync_from_palette(&palette);
        palette_flyout_state.resources = ui_settings_raw.resource_settings.unwrap_or_default();
        palette_flyout_state.shortcuts = serialtool_ui::shortcuts::Shortcuts::load(&ui_settings_raw.shortcuts);
        palette_flyout_state.ultra_effect =
            serialtool_ui::UltraEffect::from_key(ui_settings_raw.ultra_transition.as_deref());
        let init_dir_str = initial_session_log_dir.display().to_string();
        let init_is_default = initial_session_log_dir
            .to_string_lossy()
            .eq_ignore_ascii_case(&default_session_log_dir.to_string_lossy());
        palette_flyout_state.session_log_dir = init_dir_str.clone();
        palette_flyout_state.session_log_is_default = init_is_default;
        palette_flyout_state.session_log_active = false;
        let mut support_flyout = support_flyout;
        if qa_runner.is_none() && bench_phase == BenchPhase::None {
            support_flyout.restore_drafts(&opts.roots.config_dir);
        }
        support_flyout.session_log_dir = init_dir_str;
        support_flyout.session_log_is_default = init_is_default;
        support_flyout.session_log_active = false;

        Self {
            process_start,
            startup_args: opts.startup_args,
            migration_guard: opts.migration_guard,
            storage,
            ui_settings_raw,
            app_log: opts.app_log,
            crash_dir: opts.crash_dir,
            ui_heartbeat: opts.ui_heartbeat,
            first_frame_recorded: false,
            cold_start_ms: 0.0,
            idle_ws_mib: 0.0,
            idle_priv_mib: 0.0,
            #[cfg(windows)]
            hwnd_raw,
            #[cfg(windows)]
            hook_state,
            #[cfg(windows)]
            _subclass_guard: subclass_guard,
            last_device_change_seq: 0,
            dwm_rounded_ok,
            dwm_dark_ok,
            dwm_border_ok,
            wndproc_installed,
            active_view: AppView::Debug,
            reader: Default::default(),
            flyout_ctrl: FlyoutController::new(),
            is_maximized: false,
            is_pinned: false,
            terminal_cjk_loaded: false,
            fonts_report,
            palette,
            perf,
            palette_flyout_state,
            update_flyout,
            support_flyout,
            device,
            parked: Vec::new(),
            pending_device_removal: None,
            saved_workspace,
            ultra,
            mode_transition: Default::default(),
            terminal,
            templates,
            template_studio: None,
            toolkit: None,
            dirty_ui_since: None,
            dirty_frames_since: None,
            dirty_replies_since: None,
            dirty_plots_since: None,
            dirty_sessions_since: None,
            dirty_rtt_since: None,
            dirty_templates_since: None,
            dirty_tools_since: None,
            dirty_update_since: None,
            dirty_feedback_since: None,
            qa_runner,
            bench_phase,
            bench_phase_start: Instant::now(),
            bench_wave_decoder,
            bench_wave_state,
            bench_wave_frame_ms: Vec::with_capacity(256),
            bench_stream_frames: 0,
            bench_stream_bytes: 0,
            bench_png_ms: 0.0,
            last_frame_instant: Instant::now(),
            frame_times_ms: VecDeque::with_capacity(120),
        }
    }

    fn window_bg_index(&self) -> usize {
        if self.ultra.open {
            idx::MAIN_BG
        } else {
            self.active_view.bg_token_index()
        }
    }

    fn sync_dwm_colors(&mut self) {
        #[cfg(windows)]
        if self.hwnd_raw != 0 {
            let bg = self.palette.get(self.window_bg_index());
            let bd = self.palette.get(idx::BORDER);
            let (d_ok, b_ok) = dwm::apply_theme_attributes(
                self.hwnd_raw,
                [bg.r, bg.g, bg.b],
                [bd.r, bd.g, bd.b, bd.a],
            );
            self.dwm_dark_ok = d_ok;
            self.dwm_border_ok = b_ok;
        }
    }

    fn refresh_ports(&mut self) {
        self.device.debug.ports = enumerate_serial_ports();
        for other in &mut self.parked {
            other
                .session
                .debug
                .ports
                .clone_from(&self.device.debug.ports);
        }
        if self.device.slot == 0
            && self.device.debug.selected_port_name.is_empty()
            && let Some(first) = self.device.debug.ports.first()
        {
            self.device.debug.selected_port_name = first.port_name.clone();
        }
    }

    fn can_persist_config(&self) -> bool {
        if self.qa_runner.is_some() || self.bench_phase != BenchPhase::None {
            return false;
        }
        self.first_frame_recorded
    }

    fn mark_ui_dirty(&mut self) {
        self.dirty_ui_since.get_or_insert_with(Instant::now);
    }

    fn flush_dirty_configs(&mut self, force: bool) {
        if !self.can_persist_config() {
            return;
        }
        let debounce = Duration::from_millis(300);

        if [
            self.dirty_ui_since,
            self.dirty_frames_since,
            self.dirty_replies_since,
            self.dirty_plots_since,
        ]
        .into_iter()
        .flatten()
        .any(|t| force || t.elapsed() >= debounce)
        {
            self.save_devices();
            self.dirty_ui_since = None;
            self.dirty_frames_since = None;
            self.dirty_replies_since = None;
            self.dirty_plots_since = None;
        }
        if let Some(since) = self.dirty_sessions_since
            && (force || since.elapsed() >= debounce)
        {
            self.dirty_sessions_since = None;
            let _ = self
                .storage
                .save_terminal_sessions(&self.terminal.saved_sessions);
        }
        if let Some(since) = self.dirty_rtt_since
            && (force || since.elapsed() >= debounce)
        {
            self.dirty_rtt_since = None;
            let _ = self.storage.save_rtt_last(&self.terminal.rtt_last);
        }
        if let Some(since) = self.dirty_templates_since
            && (force || since.elapsed() >= debounce)
        {
            self.dirty_templates_since = None;
            let _ = self.storage.save_frame_templates(&self.templates);
        }
        if let Some(since) = self.dirty_tools_since
            && (force || since.elapsed() >= debounce)
        {
            self.dirty_tools_since = None;
            if let Some(toolkit) = &self.toolkit {
                let _ = self.storage.save_tools_settings(&toolkit.settings);
            }
        }
        if let Some(since) = self.dirty_update_since
            && (force || since.elapsed() >= debounce)
        {
            self.dirty_update_since = None;
            let _ = self
                .storage
                .save_update_settings(&self.update_flyout.settings);
        }
        if let Some(since) = self.dirty_feedback_since
            && (force || since.elapsed() >= debounce)
        {
            self.dirty_feedback_since = None;
            let _ = self
                .storage
                .save_feedback_settings(&self.support_flyout.settings);
        }
    }

    // ---------- Main Connection Lifecycle (Non-blocking & Cancellable: Serial / TCP / SSH) ----------

    fn tick_device(&mut self, ctx: &Context) -> bool {
        let mut need_repaint = self.poll_pending_connect(ctx);
        need_repaint |= self.drain_main_notices();
        // Periodic AutoReconnect retry if target port already returned
        if self.device.debug.auto_reconnect
            && !self.device.debug.is_connected
            && !self.device.debug.is_connecting
            && self.device.debug.conn_type_index == 0
            && self.device.last_auto_reconnect_try.elapsed() >= Duration::from_secs(2)
        {
            self.device.last_auto_reconnect_try = Instant::now();
            if let Some(ref target) = self.device.auto_reconnect_target_port.clone() {
                self.refresh_ports();
                if self
                    .device
                    .debug
                    .ports
                    .iter()
                    .any(|p| p.port_name.eq_ignore_ascii_case(target))
                {
                    self.device.debug.selected_port_name = target.clone();
                    self.connect_main(ctx);
                }
            }
        }

        // 4. Signal line polling (CTS/DSR) at PerformanceProfile interval
        if self.device.debug.is_connected
            && self.device.last_signal_poll.elapsed()
                >= Duration::from_millis(self.perf.stats_interval_ms())
        {
            self.device.last_signal_poll = Instant::now();
            if let MainTransport::Serial(ref sb) = self.device.main_transport {
                let (cts, dsr) = sb.signals();
                self.device.debug.cts_state = cts;
                self.device.debug.dsr_state = dsr;
            }
            if let Some(ref logger) = self.device.session_logger {
                self.device.debug.log_stats = logger.stats();
            }
        }

        // 5. Cyclic composer TX
        if self.device.debug.is_connected
            && self.device.debug.tx_cyclic
            && self.device.last_cyclic_tx.elapsed()
                >= Duration::from_millis(u64::from(self.device.debug.tx_period_ms.max(10)))
        {
            self.device.last_cyclic_tx = Instant::now();
            if let Ok(payload) = build_tx_payload(
                &self.device.debug.tx_input,
                self.device.debug.tx_is_hex,
                TxLineEnding::from_index(self.device.debug.tx_line_ending_idx as i64),
            ) && !payload.is_empty()
            {
                self.send_main_payload(Bytes::from(payload), None);
                need_repaint = true;
            }
        }

        if self.device.debug.is_connecting
            || self.device.debug.is_connected
            || (self.device.debug.auto_reconnect
                && self.device.auto_reconnect_target_port.is_some())
        {
            let interval = if self.device.debug.is_connected && self.device.debug.tx_cyclic {
                u64::from(self.device.debug.tx_period_ms.clamp(10, 100))
            } else {
                120
            };
            ctx.request_repaint_after(Duration::from_millis(interval));
        }
        need_repaint
    }

    fn report_connect_failure(&mut self, port: Option<String>, reason: String) {
        let debug = &mut self.device.debug;
        let Some(port) = port else {
            debug.hot_hint = Some((reason, true));
            return;
        };
        let message = if port.is_empty() || reason.contains(&port) {
            reason
        } else {
            format!("打开 {port} 失败：{reason}")
        };
        debug.hot_hint = Some((message.clone(), true));
        debug.serial_open_error = Some(message.clone());
        // Keep the error visible in collapsed panes and merged timelines. Automatic
        // retries of the same failure should not fill the receive buffer.
        if !debug.rx_model.records.back().is_some_and(|r| {
            r.kind == RxLineKind::ConnectionError && r.meta_text.as_ref() == Some(&message)
        }) {
            debug.rx_model.push_record(
                RxLineKind::ConnectionError,
                Bytes::new(),
                Some(message),
                None,
                self.perf.rx_max_lines(),
            );
        }
    }

    fn connect_main(&mut self, ctx: &Context) {
        // Fast validation may return before a worker exists to wake the UI.
        ctx.request_repaint();
        self.device.debug.serial_open_error = None;
        let req = match self.device.debug.conn_type_index {
            0 => {
                if self.device.debug.selected_port_name.trim().is_empty() {
                    self.report_connect_failure(Some(String::new()), "请先选择串口".into());
                    return;
                }
                let params = SerialLineParams {
                    baud_rate: self.device.debug.baud_combo.baud_value,
                    data_bits: self.device.debug.data_bits,
                    parity: parity_from_idx(self.device.debug.parity_idx),
                    stop_bits: stop_bits_from_idx(self.device.debug.stop_bits_idx),
                };
                MainConnectRequest::Serial {
                    cfg: SerialPortConfig {
                        port_name: self.device.debug.selected_port_name.clone(),
                        params,
                    },
                    rts: self.device.debug.rts_enabled,
                    dtr: self.device.debug.dtr_enabled,
                }
            }
            1 => {
                let port = self
                    .device
                    .debug
                    .tcp_port
                    .trim()
                    .parse::<u16>()
                    .unwrap_or(8899);
                let timeout_ms = self
                    .device
                    .debug
                    .tcp_timeout_ms
                    .trim()
                    .parse::<u64>()
                    .unwrap_or(3000)
                    .clamp(200, 30_000);
                MainConnectRequest::Tcp {
                    cfg: TcpConfig::with_timeout(
                        self.device.debug.tcp_host.trim(),
                        port,
                        timeout_ms,
                    ),
                }
            }
            _ => {
                let port = self
                    .device
                    .debug
                    .ssh_port
                    .trim()
                    .parse::<u16>()
                    .unwrap_or(22);
                MainConnectRequest::Ssh {
                    cfg: SshConfig {
                        host: self.device.debug.ssh_host.trim().to_owned(),
                        port,
                        username: self.device.debug.ssh_user.trim().to_owned(),
                        password: if self.device.debug.ssh_auth_index == 0 {
                            Some(self.device.debug.ssh_password.clone())
                        } else {
                            None
                        },
                        key_file_path: if self.device.debug.ssh_auth_index == 1 {
                            Some(PathBuf::from(self.device.debug.ssh_key_path.trim()))
                        } else {
                            None
                        },
                        key_passphrase: if self.device.debug.ssh_auth_index == 1
                            && !self.device.debug.ssh_key_passphrase.is_empty()
                        {
                            Some(self.device.debug.ssh_key_passphrase.clone())
                        } else {
                            None
                        },
                        cols: self.terminal.tabs[0].cols,
                        rows: self.terminal.tabs[0].rows,
                    },
                    known_hosts: self.terminal.known_hosts(),
                    host_key_hook: self.terminal.make_host_key_hook(ctx),
                }
            }
        };

        // Validate parameters and same-port draining guard BEFORE tearing down any existing session
        if let Err(err) = req.validate() {
            self.report_connect_failure(req.serial_port_name().map(str::to_owned), err);
            return;
        }
        if let Some(port) = req.serial_port_name()
            && let Some(other) = self.parked.iter().find(|p| {
                let d = &p.session;
                (d.debug.is_connected || d.debug.is_connecting)
                    && d.serial_port
                        .as_deref()
                        .is_some_and(|name| name.trim().eq_ignore_ascii_case(port.trim()))
            })
        {
            self.report_connect_failure(
                Some(port.to_owned()),
                format!("该串口已由设备 {} 使用", other.session.slot + 1),
            );
            // Only a live port switch has an active selection to restore.
            if self.device.debug.is_connected && let Some(old) = &self.device.serial_port {
                self.device.debug.selected_port_name.clone_from(old);
            }
            return;
        }
        if let Some(port) = req.serial_port_name()
            && self.device.connect_mgr.draining_ports().is_draining(port)
        {
            self.report_connect_failure(
                Some(port.to_owned()),
                "上一次连接仍在等待系统驱动释放，请稍后重试或切换其他串口".into(),
            );
            return;
        }

        self.disconnect_main(false);
        self.device.serial_port = req.serial_port_name().map(str::to_owned);
        if self.device.auto_reconnect_target_port != self.device.serial_port {
            self.device.auto_reconnect_target_port = None;
        }
        self.device.endpoint = req.target_label();
        self.device.session_gen += 1;
        let key = SessionKey {
            id: self.session_id(),
            generation: self.device.session_gen,
        };

        let wake_ctx = ctx.clone();
        match self.device.connect_mgr.start_connect(
            key,
            req,
            Arc::new(move || wake_ctx.request_repaint()),
        ) {
            Ok(target_label) => {
                self.device.debug.is_connected = false;
                self.device.debug.is_connecting = true;
                self.device.debug.connecting_target = target_label.clone();
                self.device.debug.connecting_since = Some(Instant::now());
                self.device.debug.hot_hint = Some((format!("正在连接 {target_label}..."), false));
                if let Some(ref log) = self.app_log {
                    log.info(&format!("MainConn Connecting: {target_label}"));
                }
            }
            Err(err) => {
                self.device.debug.is_connecting = false;
                self.device.debug.is_connected = false;
                self.device.debug.connecting_target.clear();
                self.device.debug.connecting_since = None;
                self.report_connect_failure(self.device.serial_port.clone(), err);
            }
        }
    }

    fn cancel_pending_connect(&mut self) {
        // Manually aborting ALWAYS disarms auto-reconnect so an accidentally selected
        // Bluetooth port is never silently re-dialed!
        self.device.auto_reconnect_target_port = None;
        self.terminal
            .dismiss_host_key_for_session(self.session_id());

        let cancelled_target = self.device.connect_mgr.cancel_active().or_else(|| {
            if self.device.debug.is_connecting {
                Some(self.device.debug.connecting_target.clone())
            } else {
                None
            }
        });
        let Some(target) = cancelled_target else {
            return;
        };

        self.device.debug.is_connecting = false;
        self.device.debug.is_connected = false;
        self.device.debug.connecting_target.clear();
        self.device.debug.connecting_since = None;
        let msg = if target.is_empty() {
            "已手动取消连接".to_owned()
        } else {
            format!("已手动取消连接（{target}）")
        };
        self.device.debug.hot_hint = Some((msg.clone(), false));
        self.device.debug.rx_model.push_record(
            RxLineKind::System,
            Bytes::new(),
            Some(msg.clone()),
            None,
            self.perf.rx_max_lines(),
        );
        if let Some(ref log) = self.app_log {
            log.info(&format!("MainConn Aborted: {target}"));
        }
    }

    fn poll_pending_connect(&mut self, ctx: &Context) -> bool {
        let Some(outcome) = self.device.connect_mgr.poll() else {
            return false;
        };

        self.device.debug.is_connecting = false;
        self.device.debug.connecting_since = None;
        self.device.debug.connecting_target.clear();

        match outcome.result {
            Ok(est) => {
                let (notice_tx, notice_rx) = bounded::<SessionFrameNotice>(2048);
                if let Some(bus) = est.transport.as_bus() {
                    let wake_ctx = ctx.clone();
                    let monitor = match &est.transport {
                        MainTransport::Ssh(ssh) => {
                            Some(self.terminal.tabs[0].attach_main_ssh(outcome.key, ssh))
                        }
                        _ => None,
                    };
                    let session = BackgroundSession::spawn_with_monitor(
                        outcome.key,
                        bus,
                        est.ev_rx,
                        notice_tx,
                        self.device.debug.rx_timeout_ms,
                        Some(Arc::new(move || wake_ctx.request_repaint())),
                        monitor,
                    );
                    self.device.bg_session = Some(session);
                    self.sync_auto_reply_rules_to_session();
                }
                if let Some(params) = est.serial_params {
                    self.device.last_serial_params = params;
                }
                self.device.auto_reconnect_target_port = est.serial_port_name;
                self.device.main_transport = est.transport;
                self.device.ui_notice_rx = Some(notice_rx);
                self.device.debug.is_connected = true;
                self.device.debug.connected_since = Some(Instant::now());
                let badge = self.device.debug.main_link_badge();
                let display_badge = if badge.is_empty() {
                    outcome.target_label
                } else {
                    badge
                };
                self.device.debug.hot_hint = Some((format!("已连接：{display_badge}"), false));
                self.terminal
                    .set_main_monitor_connected(true, &display_badge);
                self.device.debug.rx_model.push_record(
                    RxLineKind::System,
                    Bytes::new(),
                    Some(format!("已连接 {display_badge}")),
                    None,
                    self.perf.rx_max_lines(),
                );
                if let Some(ref log) = self.app_log {
                    log.info(&format!("MainConn Connected: {display_badge}"));
                }
            }
            Err(BackendError::Cancelled) => {
                self.device.debug.is_connected = false;
                // Explicit cancellation removes the pending receiver. Only an
                // interrupted worker can deliver cancellation to this poll.
                if let Some(port) = self.device.serial_port.clone() {
                    self.report_connect_failure(Some(port), "连接意外中止，请检查设备后重试".into());
                }
            }
            Err(err) => {
                self.device.debug.is_connected = false;
                let reason = match &err {
                    BackendError::Io(msg) if self.device.serial_port.is_some() => msg.clone(),
                    _ => err.to_string(),
                };
                self.report_connect_failure(self.device.serial_port.clone(), reason);
                if let Some(ref log) = self.app_log {
                    log.warn(&format!("MainConn Failed: {err}"), None);
                }
            }
        }
        true
    }

    fn disconnect_main(&mut self, clear_reconnect_target: bool) {
        self.close_connection(clear_reconnect_target, "连接已断开".into());
    }

    fn close_connection(&mut self, clear_reconnect_target: bool, message: String) {
        if clear_reconnect_target {
            self.device.auto_reconnect_target_port = None;
        }
        let _ = self.device.connect_mgr.cancel_active();
        self.terminal
            .dismiss_host_key_for_session(self.session_id());
        self.device.debug.is_connecting = false;
        self.device.debug.connecting_since = None;
        self.device.debug.connecting_target.clear();
        if let Some(bg) = self.device.bg_session.take() {
            bg.shutdown();
        }
        self.device.main_transport.close();
        self.device.main_transport = MainTransport::None;
        self.device.ui_notice_rx = None;
        if self.device.debug.is_connected {
            self.device.debug.is_connected = false;
            self.device.debug.connected_since = None;
            self.device.debug.rx_rate_bps = 0.0;
            self.terminal.set_main_monitor_connected(false, "");
            self.device.debug.rx_model.push_record(
                RxLineKind::System,
                Bytes::new(),
                Some(message),
                None,
                self.perf.rx_max_lines(),
            );
        }
    }

    fn apply_live_serial_reconfig(&mut self) {
        let MainTransport::Serial(ref sb) = self.device.main_transport else {
            return;
        };
        let next = SerialLineParams {
            baud_rate: self.device.debug.baud_combo.baud_value,
            data_bits: self.device.debug.data_bits,
            parity: parity_from_idx(self.device.debug.parity_idx),
            stop_bits: stop_bits_from_idx(self.device.debug.stop_bits_idx),
        };
        match sb.update_parameters(next) {
            Ok(()) => {
                self.device.last_serial_params = next;
                let badge = self.device.debug.main_link_badge();
                self.terminal.set_main_monitor_connected(true, &badge);
                self.device.endpoint.clone_from(&badge);
                self.device.debug.hot_hint = Some((format!("参数已实时生效：{badge}"), false));
            }
            Err(err) => {
                // Roll back UI controls cleanly to last accepted parameters
                let prev = self.device.last_serial_params;
                self.device.debug.baud_combo.sync_external(prev.baud_rate);
                self.device.debug.data_bits = prev.data_bits;
                self.device.debug.parity_idx = idx_from_parity(prev.parity);
                self.device.debug.stop_bits_idx = idx_from_stop_bits(prev.stop_bits);
                self.device.debug.hot_hint = Some((err.to_string(), true));
            }
        }
    }

    fn apply_live_port_switch(&mut self, ctx: &Context, new_port: &str) {
        // Route port switching through the non-blocking cancellable connect flow so selecting
        // an offline Bluetooth virtual COM port while connected never freezes the UI thread!
        self.device.debug.selected_port_name = new_port.to_owned();
        self.connect_main(ctx);
    }

    fn send_main_payload(&mut self, payload: Bytes, record_label: Option<&str>) {
        if payload.is_empty() {
            return;
        }
        let Some(ref bg) = self.device.bg_session else {
            self.device.debug.hot_hint = Some(("请先打开连接再发送数据".into(), true));
            return;
        };
        if !self.device.debug.is_connected
            || !bg.try_send_command(SessionCommand::SendManual {
                data: payload.clone(),
                label: record_label.unwrap_or("TX").to_owned(),
            })
        {
            self.device.debug.hot_hint = Some(("连接已断开或发送队列已满".into(), true));
            return;
        }
        self.device.debug.total_tx_bytes += payload.len() as u64;
        self.device.debug.rx_model.push_record(
            RxLineKind::Tx,
            payload.clone(),
            record_label.map(ToOwned::to_owned),
            None,
            self.perf.rx_max_lines(),
        );
        if self.device.wave_visible || !self.palette_flyout_state.resources.wave_foreground_only {
            self.device.chart.record_uart_bytes(
                false,
                &payload,
                self.device.debug.baud_combo.baud_value as i32,
            );
        }
        if let Some(ref logger) = self.device.session_logger {
            let line = format!(
                "[{}] TX: {}\r\n",
                Local::now().format("%H:%M:%S%.3f"),
                serialtool_core::hex::encode(&payload)
            );
            logger.enqueue(Bytes::from(line));
            self.device.debug.log_stats = logger.stats();
        }
    }

    fn sync_auto_reply_rules_to_session(&self) {
        let Some(ref bg) = self.device.bg_session else {
            return;
        };
        let rules: Vec<AutoReplyRule> = if self.device.debug.auto_reply_master_enabled {
            self.device
                .debug
                .auto_replies
                .iter()
                .filter(|r| r.enabled)
                .filter_map(|r| {
                    let match_bytes = serialtool_core::hex::try_parse(Some(&r.match_hex))?;
                    let reply_bytes = serialtool_core::hex::try_parse(Some(&r.reply_hex))?;
                    if match_bytes.is_empty() || reply_bytes.is_empty() {
                        return None;
                    }
                    Some(AutoReplyRule {
                        name: r.name.clone(),
                        enabled: r.enabled,
                        template: r.template.clone(),
                        command_hex: r.command_hex.clone(),
                        match_hex: r.match_hex.clone(),
                        reply_hex: r.reply_hex.clone(),
                        delay_ms: r.delay_ms.max(0) as u32,
                        once: r.once,
                        match_bytes,
                        reply_bytes,
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        bg.send_command(SessionCommand::SetAutoReplies(rules));
    }

    fn toggle_session_logger(&mut self) {
        if let Some(logger) = self.device.session_logger.take() {
            self.device.debug.log_stats = logger.close();
            self.device.debug.log_active = false;
            self.device.debug.hot_hint = Some((
                format!(
                    "会话日志已停止（共写入 {} 字节）",
                    self.device.debug.log_stats.written_bytes
                ),
                false,
            ));
        } else {
            match SessionLogger::open(
                &self.device.debug.log_path,
                true,
                SessionLoggerConfig::default(),
            ) {
                Ok(logger) => {
                    self.device.debug.log_stats = logger.stats();
                    self.device.session_logger = Some(logger);
                    self.device.debug.log_active = true;
                    self.device.debug.hot_hint = Some((
                        format!("开始记录会话日志：{}", self.device.debug.log_path.display()),
                        false,
                    ));
                }
                Err(err) => {
                    self.device.debug.log_active = false;
                    self.device.debug.hot_hint = Some((format!("打开会话日志失败：{err}"), true));
                }
            }
        }
    }

    fn drain_main_notices(&mut self) -> bool {
        let mut notices = Vec::new();
        let mut ended = false;
        let budget = Duration::from_micros(6000 / (1 + self.parked.len() as u64));
        if let Some(ref rx) = self.device.ui_notice_rx {
            let start = Instant::now();
            while notices.len() < 256 && start.elapsed() < budget {
                match rx.try_recv() {
                    Ok(n) => notices.push(n),
                    Err(crossbeam_channel::TryRecvError::Empty) => break,
                    Err(crossbeam_channel::TryRecvError::Disconnected) => {
                        ended = true;
                        break;
                    }
                }
            }
        }
        let got_any = !notices.is_empty();
        let max_lines = self.perf.rx_max_lines();
        let main_baud = self.device.debug.baud_combo.baud_value as i32;

        for n in notices {
            if n.key.id != self.session_id() || n.key.generation != self.device.session_gen {
                continue;
            }
            if n.is_tx {
                // Auto-reply sent from background session (manual TX is already recorded on submit)
                if n.label.starts_with("AUTO") {
                    self.device.debug.total_tx_bytes += n.bytes.len() as u64;
                    let rule_name = n.label.trim_start_matches("AUTO:").trim();
                    if let Some(pos) = self
                        .device
                        .debug
                        .auto_replies
                        .iter()
                        .position(|r| r.name == rule_name)
                    {
                        self.device
                            .debug
                            .auto_reply_hits
                            .resize(self.device.debug.auto_replies.len(), 0);
                        self.device.debug.auto_reply_hits[pos] += 1;
                    }
                    self.device.debug.rx_model.push_at(
                        n.captured,
                        RxLineKind::AutoReply,
                        n.bytes,
                        Some(format!("[自动应答 {rule_name}]")),
                        None,
                        max_lines,
                    );
                }
                continue;
            }

            let data = n.bytes;
            if data.is_empty() {
                continue;
            }
            self.device.debug.total_rx_bytes += data.len() as u64;
            // SSH goes directly to the terminal before Debug timeout framing.
            // Replaying the frame would duplicate echo and insert spurious CRLF.
            if !matches!(self.device.main_transport, MainTransport::Ssh(_)) {
                self.terminal.feed_main_monitor(&data);
                self.terminal.notify_main_frame_complete(&data);
            }
            if self.device.wave_visible || !self.palette_flyout_state.resources.wave_foreground_only {
                self.device.chart.record_uart_bytes(true, &data, main_baud);
            }

            if let Some(ref logger) = self.device.session_logger {
                let line = if self.device.debug.rx_model.show_hex {
                    format!(
                        "[{}] RX: {}\r\n",
                        (Local::now() - n.captured.elapsed()).format("%H:%M:%S%.3f"),
                        serialtool_core::hex::encode(&data)
                    )
                } else {
                    let txt = serialtool_core::text_decode::to_display_with(
                        &data,
                        self.device.debug.rx_model.encoding_mode,
                        true,
                    );
                    format!(
                        "[{}] RX: {}\r\n",
                        (Local::now() - n.captured.elapsed()).format("%H:%M:%S%.3f"),
                        txt
                    )
                };
                logger.enqueue(Bytes::from(line));
                self.device.debug.log_stats = logger.stats();
            }

            if !self.device.debug.rx_model.paused {
                if self.device.debug.parse_enabled
                    && let Some(parser) = &mut self.device.frame_parser
                {
                    let parsed = parser.feed(&data);
                    if parsed.is_empty() {
                        self.device.debug.rx_model.push_at(
                            n.captured,
                            RxLineKind::Rx,
                            data,
                            None,
                            None,
                            max_lines,
                        );
                    } else {
                        for f in parsed {
                            if f.ok {
                                self.device.debug.frame_ok_count += 1;
                                if self.device.chart.fields_visited
                                    || self.palette_flyout_state.resources.field_continuous
                                {
                                    self.device.chart.record_parsed_frame(&f);
                                }
                            } else {
                                self.device.debug.frame_err_count += 1;
                            }
                            self.device
                                .debug
                                .rx_model
                                .push_parsed_at(n.captured, &f, None, max_lines);
                        }
                    }
                } else {
                    self.device.debug.rx_model.push_at(
                        n.captured,
                        RxLineKind::Rx,
                        data,
                        None,
                        None,
                        max_lines,
                    );
                }
            }
        }
        // The session worker owns the only sender. A closed channel is reliable
        // even when its bounded display queue was full at disconnect time.
        if ended {
            let message = self
                .device
                .bg_session
                .as_ref()
                .and_then(|bg| bg.metrics().last_error)
                .map_or_else(|| "连接已断开".to_owned(), |e| format!("连接已断开：{e}"));
            self.close_connection(false, message.clone());
            self.device.debug.hot_hint = Some((message, true));
        }
        got_any || ended
    }

    fn seed_qa_demo_content(&mut self) {
        // Seed View 1 Debug with realistic TX / RX / Parsed frames so screenshots look authentic
        self.device.debug.rx_model.clear();
        self.device.debug.rx_model.push_record(
            RxLineKind::System,
            Bytes::new(),
            Some("已连接 COM4 · 115200 (USB-SERIAL CH340)".into()),
            None,
            2000,
        );
        self.device.debug.rx_model.push_record(
            RxLineKind::Tx,
            Bytes::from_static(b"AT+VER?\r\n"),
            None,
            None,
            2000,
        );
        self.device.debug.rx_model.push_record(
            RxLineKind::Rx,
            Bytes::from_static(b"+VER: STM32-ENV-NODE v2.4.1\r\nOK\r\n"),
            None,
            None,
            2000,
        );
        self.device.debug.rx_model.push_record(
            RxLineKind::Tx,
            Bytes::from_static(b"AT+READ_ENV=1\r\n"),
            None,
            None,
            2000,
        );
        let sample_frame = serialtool_core::framing::ParsedFrame {
            ts: std::time::SystemTime::now(),
            raw: vec![0xAA, 0x55, 0x01, 0x81, 0x04, 0x09, 0xE8, 0x14, 0x78, 0x3A],
            ok: true,
            error: String::new(),
            template_name: "AA55 传感器遥测帧".into(),
            command_offset: 3,
            payload_offset: 5,
            payload_length: 4,
        };
        self.device.debug.rx_model.push_parsed_frame(
            &sample_frame,
            Some("温度=25.36 °C · 湿度=52.40 %RH"),
            2000,
        );
        self.device.debug.rx_model.push_record(
            RxLineKind::AutoReply,
            Bytes::from_static(b"ACK_OK\r\n"),
            Some("[自动应答 ACK]".into()),
            None,
            2000,
        );
        self.device.debug.total_rx_bytes = 1284;
        self.device.debug.total_tx_bytes = 256;
        self.device.debug.frame_ok_count = 42;
        self.device.debug.frame_err_count = 0;
        self.device.debug.tx_input = "AA 55 01 81 00 02 7D".into();
        self.device.debug.tx_is_hex = true;
        if self.device.debug.send_frames.is_empty() {
            self.device.debug.send_frames = serialtool_core::config::default_send_frames();
        }
        if let Some(f0) = self.device.debug.send_frames.get_mut(0) {
            f0.content = "AA 55 01 81 00 02 7D".into();
            f0.note = "读取温湿度".into();
            f0.is_hex = true;
        }
        if let Some(f1) = self.device.debug.send_frames.get_mut(1) {
            f1.content = "AT+VER?".into();
            f1.note = "查询固件版本".into();
            f1.is_hex = false;
        }

        // Seed View 3 Chart with dual-channel UART waveform + 3-channel Field Plot
        self.device.chart.seed_demo_data();
        // Zoom onto the first TX request + RX response burst so BOTH blue RX & orange TX
        // waves with decoded HEX byte boxes and bit markers shine clearly in QA capture!
        self.device.chart.wave_t_min = 0.00045;
        self.device.chart.wave_t_max = 0.00225;
        self.device.chart.wave_follow = false;
        if let Some(first_rx) = self.device.chart.rx_decoded.first() {
            self.device.chart.wave_highlight_span = Some((
                true,
                first_rx.start_sec,
                first_rx.start_sec + first_rx.bit_sec * 10.0,
                Instant::now(),
            ));
        }
    }

    fn step_qa_screenshots(&mut self, ctx: &Context) {
        let Some(ref mut qa) = self.qa_runner else {
            return;
        };
        if !qa.seeded {
            qa.seeded = true;
            let _ = std::fs::create_dir_all(&qa.out_dir);
            self.seed_qa_demo_content();
        }

        let Some(ref mut qa) = self.qa_runner else {
            return;
        };
        if qa.waiting_screenshot
            && let Some(ref rx) = qa.done_rx
            && rx.try_recv().is_ok()
        {
            qa.waiting_screenshot = false;
            qa.done_rx = None;
            qa.step += 1;
            qa.frames_in_step = 0;
            qa.step_started = Instant::now();
        }

        if qa.connect_abort_mode {
            if qa.step >= 2 {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            qa.frames_in_step += 1;
            let step = qa.step;
            let frames_in_step = qa.frames_in_step;
            let waiting = qa.waiting_screenshot;
            let out_path = qa.out_dir.join(if step == 0 {
                "01_connecting_abort_ready.png"
            } else {
                "02_after_manual_abort.png"
            });
            if frames_in_step == 1 {
                self.active_view = AppView::Debug;
                self.flyout_ctrl.set_active_flyout(ActiveFlyout::None);
                self.device.debug.sidebar_collapsed = false;
                self.device.debug.conn_type_index = 0;
                if step == 0 {
                    self.device.debug.is_connected = false;
                    self.device.debug.is_connecting = true;
                    self.device.debug.connecting_target = "COM7 (蓝牙虚拟串口) · 115200".into();
                    self.device.debug.connecting_since =
                        Some(Instant::now() - Duration::from_millis(2400));
                    self.device.debug.hot_hint =
                        Some(("正在连接 COM7 (蓝牙虚拟串口) · 115200...".into(), false));
                } else {
                    self.cancel_pending_connect();
                }
            }
            if !waiting && frames_in_step >= 5 {
                if let Some(ref mut qa) = self.qa_runner {
                    qa.waiting_screenshot = true;
                    let (tx, rx) = bounded::<()>(1);
                    qa.done_rx = Some(rx);
                    let wake = ctx.clone();
                    ctx.request_screenshot(move |img| {
                        let _ = save_color_image_png(&img, &out_path);
                        let _ = tx.send(());
                        wake.request_repaint();
                    });
                }
            } else if !waiting {
                ctx.request_repaint();
            }
            return;
        }

        if qa.anim_mode {
            if qa.step >= QA_ANIM_STEPS.len() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            let (file_name, conn_idx, drawer_tab, wait_ms) = QA_ANIM_STEPS[qa.step];
            let step_elapsed = qa.step_started.elapsed();
            let waiting = qa.waiting_screenshot;
            let out_path = qa.out_dir.join(file_name);
            qa.frames_in_step += 1;
            let first_frame = qa.frames_in_step == 1;
            if first_frame {
                self.active_view = AppView::Debug;
                self.flyout_ctrl.set_active_flyout(ActiveFlyout::None);
                self.device.debug.show_right_drawer = true;
                self.device.debug.conn_type_index = conn_idx;
                self.device.debug.right_drawer_tab = drawer_tab;
            }
            if !waiting && step_elapsed >= Duration::from_millis(wait_ms) {
                if let Some(ref mut qa) = self.qa_runner {
                    qa.waiting_screenshot = true;
                    let (tx, rx) = bounded::<()>(1);
                    qa.done_rx = Some(rx);
                    let wake = ctx.clone();
                    ctx.request_screenshot(move |img| {
                        let _ = save_color_image_png(&img, &out_path);
                        let _ = tx.send(());
                        wake.request_repaint();
                    });
                }
            } else if !waiting {
                ctx.request_repaint();
            }
            return;
        }

        let steps = if qa.m3_mode { QA_M3_STEPS } else { QA_STEPS };
        if qa.step >= steps.len() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }

        let (file_name, view, flyout, sub_a, sub_b) = steps[qa.step];
        let is_m3 = qa.m3_mode;
        self.active_view = view;
        self.flyout_ctrl.set_active_flyout(flyout);
        if is_m3 {
            // Reset transient QA modals when switching steps
            self.terminal.ssh_dialog.open = false;
            self.terminal.pending_host_key = None;
            match (view, flyout) {
                (AppView::Template, _) => {
                    // Select template 0 (`Modbus-RTU 读响应 (03)`) matching `v185\05_template.png`!
                    let studio = self.template_studio.get_or_insert_default();
                    studio.selected_idx = 0;
                    studio.sync_test_input_from_template(&self.templates);
                }
                (AppView::Tools, _) => {
                    Self::toolkit_state(&mut self.toolkit, &self.storage)
                        .settings.selected_tool_index = Some(sub_a as i32);
                }
                (AppView::Terminal, _) => {
                    if sub_a == 10 {
                        self.terminal.ssh_dialog.open = true;
                        self.terminal.ssh_dialog.host = "192.168.1.50".into();
                        self.terminal.ssh_dialog.port = "22".into();
                        self.terminal.ssh_dialog.user = "root".into();
                    } else if sub_a == 11 {
                        let (tx, _rx) = tokio::sync::oneshot::channel();
                        self.terminal.pending_host_key = Some(
                            serialtool_backends::SshHostKeyChallenge {
                                key: SessionKey { id: 99, generation: 1 },
                                host: "192.168.1.50".into(),
                                port: 22,
                                algorithm: "ssh-ed25519".into(),
                                fingerprint_sha256:
                                    "SHA256:4x7QkP8wLmN2vR9tYzB1cD3eF5gH6jK8mN0pQ2rS4tU".into(),
                                changed: true,
                                responder: tx,
                            },
                        );
                    }
                }
                (_, ActiveFlyout::Support) => {
                    if qa.frames_in_step == 0 {
                        self.support_flyout.refresh_inventory();
                    }
                    self.support_flyout.active_tab = sub_a;
                }
                (_, ActiveFlyout::Update) => {
                    // Match `v185\09_update_flyout.png` clean up-to-date state!
                    self.update_flyout.candidate = None;
                    self.update_flyout.phase = crate::update_flyout::UpdatePhase::UpToDate;
                    self.update_flyout.headline =
                        format!("当前已是最新版本 (v{})", self.update_flyout.current_version_label);
                    self.update_flyout.sub_status =
                        "上次检查：刚刚 · 自动 · 正式版".into();
                }
                _ => {}
            }
        } else {
            if view == AppView::Debug && sub_a == 1 && qa.frames_in_step == 0 {
                self.open_ultra(ctx);
                self.add_device(ctx);
                // Exercise both formats and wrapping in the split-view screenshot.
                let peer = &mut self.parked[0].session.debug;
                peer.rx_model.set_show_hex(true);
                peer.rx_model.push_record(
                    RxLineKind::Rx,
                    Bytes::from_static(b"+VER: STM32-ENV-NODE v2.4.1 OK\r\n"),
                    None,
                    None,
                    200,
                );
                peer.tx_input = "AT+VER?".into();
            } else if view == AppView::Debug && sub_a == 2 && qa.frames_in_step == 0 {
                self.change_mode(ctx, false);
                self.change_mode(ctx, true);
            } else if view == AppView::Debug && sub_a == 3 && qa.frames_in_step == 0 {
                self.device.alias = "BLE-RX".into();
                self.parked[0].session.alias = "BLE-TX".into();
                self.parked[0].session.debug.rx_model.set_show_hex(false);
                self.ultra.toggle_timeline();
            }
            if view == AppView::Chart {
                self.device.chart.active_tab = sub_a;
            }
            if flyout == ActiveFlyout::Palette {
                self.palette_flyout_state.main_tab = sub_b;
            }
        }

        let Some(ref mut qa) = self.qa_runner else {
            return;
        };
        qa.frames_in_step += 1;
        let ready = if view == AppView::Terminal {
            qa.frames_in_step >= 12 && qa.step_started.elapsed() >= Duration::from_millis(1400)
        } else {
            qa.frames_in_step >= 6
        };
        if !qa.waiting_screenshot && ready {
            qa.waiting_screenshot = true;
            let out_path = qa.out_dir.join(file_name);
            let (tx, rx) = bounded::<()>(1);
            qa.done_rx = Some(rx);
            let wake = ctx.clone();
            ctx.request_screenshot(move |img| {
                let _ = save_color_image_png(&img, &out_path);
                let _ = tx.send(());
                wake.request_repaint();
            });
        }
        ctx.request_repaint();
    }

    fn step_bench_if_active(&mut self, ctx: &Context) {
        if self.bench_phase == BenchPhase::None {
            return;
        }
        let now = Instant::now();
        let dt_ms = now.duration_since(self.last_frame_instant).as_secs_f64() * 1000.0;
        self.last_frame_instant = now;
        match self.bench_phase {
            BenchPhase::Wave60k => {
                self.bench_wave_frame_ms.push(dt_ms);
                if self.bench_phase_start.elapsed() >= Duration::from_millis(1200) {
                    let png_out = std::env::temp_dir().join("serialtool_m2_bench_wave.png");
                    let t_max = self
                        .bench_wave_decoder
                        .points
                        .last()
                        .map_or(0.1, |p| p.time_sec);
                    self.bench_png_ms = export_waveform_png(
                        &self.bench_wave_decoder,
                        0.0,
                        t_max,
                        1920,
                        640,
                        &png_out,
                    )
                    .unwrap_or(-1.0);
                    let _ = std::fs::remove_file(&png_out);
                    self.bench_phase = BenchPhase::Stream1Mib;
                    self.bench_phase_start = Instant::now();
                }
                ctx.request_repaint();
            }
            BenchPhase::Stream1Mib => {
                self.bench_stream_frames += 1;
                self.bench_stream_bytes += 16_384;
                if self.bench_phase_start.elapsed() >= Duration::from_millis(1200) {
                    self.bench_phase = BenchPhase::Done;
                    self.write_bench_report();
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                } else {
                    ctx.request_repaint();
                }
            }
            BenchPhase::None | BenchPhase::Done => {}
        }
    }

    fn write_bench_report(&self) {
        let Some(ref out_path) = self.startup_args.bench_ui_output else {
            return;
        };
        let mut sorted = self.bench_wave_frame_ms.clone();
        sorted.sort_by(f64::total_cmp);
        let pct = |p: f64| -> f64 {
            if sorted.is_empty() {
                0.0
            } else {
                let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
                sorted[i.min(sorted.len() - 1)]
            }
        };
        let mean_ms = if sorted.is_empty() {
            16.6
        } else {
            sorted.iter().sum::<f64>() / sorted.len() as f64
        };
        let report = UiBenchReport {
            renderer: if cfg!(feature = "glow-renderer") {
                "glow".into()
            } else {
                "wgpu".into()
            },
            cold_start_first_frame_ms: self.cold_start_ms,
            idle_working_set_mib: self.idle_ws_mib,
            idle_private_mib: self.idle_priv_mib,
            wave_60k_frames: self.bench_wave_frame_ms.len(),
            wave_60k_fps: if mean_ms > 0.0 { 1000.0 / mean_ms } else { 0.0 },
            wave_60k_frame_p95_ms: pct(0.95),
            wave_60k_frame_p99_ms: pct(0.99),
            stream_1mibs_frames: self.bench_stream_frames,
            stream_1mibs_fps: self.bench_stream_frames as f64 / 1.2,
            stream_1mibs_bytes_ingested: self.bench_stream_bytes,
            png_export_ms: self.bench_png_ms,
            fonts_mono: self.fonts_report.mono_family.clone(),
            fonts_ui_cjk: self.fonts_report.ui_cjk_family.clone(),
            fonts_term_cjk: self.fonts_report.terminal_cjk_family.clone(),
            font_load_ms: self.fonts_report.load_ms,
            dwm_rounded_ok: self.dwm_rounded_ok,
            dwm_dark_ok: self.dwm_dark_ok,
            dwm_border_ok: self.dwm_border_ok,
            wndproc_installed: self.wndproc_installed,
        };
        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&report) {
            let _ = std::fs::write(out_path, json);
        }
    }

    fn build_environment_info(&self) -> DiagnosticEnvironmentInfo {
        let view_name = match self.active_view {
            AppView::Debug => "调试",
            AppView::Terminal => "终端",
            AppView::Chart => "图表",
            AppView::Template => "模板",
            AppView::Tools => "工具",
            AppView::Reader => "阅读",
        };
        let conn = if self.device.debug.is_connected {
            self.device.debug.main_link_badge()
        } else {
            "未连接".into()
        };
        DiagnosticEnvironmentInfo {
            app_version: env!("SERIALTOOL_RELEASE_LABEL").to_owned(),
            os_version: format!("Windows {}", std::env::consts::ARCH),
            dot_net_version: format!("Rust {} (egui 0.38)", env!("CARGO_PKG_VERSION")),
            os_architecture: std::env::consts::ARCH.to_owned(),
            process_architecture: std::env::consts::ARCH.to_owned(),
            performance_mode: format_mode(self.perf.mode()).to_owned(),
            is_low_power: self.perf.is_low_power(),
            low_power_reason: self.perf.readout_text(),
            active_view_name: view_name.to_owned(),
            connection_summary: conn,
        }
    }

    fn build_active_session_summary(&self) -> ActiveSessionSummary {
        let active_terminal_count = self
            .terminal
            .tabs
            .iter()
            .skip(1)
            .filter(|t| t.is_connected)
            .count();
        let active_terminal_log_count = self
            .terminal
            .tabs
            .iter()
            .filter(|t| t.live_logger.is_some())
            .count();
        let active_cyclic_timers = self
            .sessions()
            .map(|d| {
                usize::from(d.debug.tx_cyclic)
                    + d.debug.send_frames.iter().filter(|f| f.is_cyclic).count()
            })
            .sum();
        let links: Vec<_> = self
            .sessions()
            .filter(|d| d.debug.is_connected || d.debug.is_connecting)
            .map(|d| d.debug.main_link_badge())
            .collect();
        ActiveSessionSummary {
            main_connected: !links.is_empty(),
            main_link_label: links.join(" / "),
            main_logging: self.sessions().any(|d| d.debug.log_active),
            active_cyclic_timers,
            active_terminal_count,
            active_terminal_log_count,
        }
    }

    fn execute_restart_update(&mut self, ctx: &Context) {
        let Some(outcome) = self.update_flyout.staged_outcome.clone() else {
            return;
        };
        let Ok(exe_path) = std::env::current_exe() else {
            self.update_flyout.error_message = Some("无法解析当前可执行文件路径".into());
            return;
        };

        // Read-only install directory fallback (Section 6.3 Scenario D):
        // Do NOT attempt in-place replacement or disrupt live sessions; save verified binary to fallback Updates dir.
        if self.storage.roots().fell_back_to_local_appdata || !is_in_place_update_allowed(&exe_path)
        {
            let fallback_updates = self
                .storage
                .roots()
                .config_dir
                .parent()
                .map_or_else(|| self.storage.roots().logs_dir.clone(), |p| p.join("Updates"));
            let tag = self
                .update_flyout
                .candidate
                .as_ref()
                .map_or("latest", |c| c.tag_name.as_str());
            match save_verified_fallback_update(
                &outcome.staged_path,
                &outcome.actual_sha256,
                &fallback_updates,
                tag,
            ) {
                Ok(saved_path) => {
                    self.update_flyout.error_message = None;
                    self.update_flyout.headline = "安装目录只读 · 已保存新版至安全目录".into();
                    self.update_flyout.sub_status = format!(
                        "未修改只读目录，已验证并保存至：{}",
                        saved_path.display()
                    );
                    let _ = open_directory_in_explorer(&fallback_updates);
                }
                Err(err) => {
                    self.update_flyout.error_message =
                        Some(format!("保存回退更新包失败：{err}"));
                }
            }
            return;
        }

        if self.reader.guard_close(ctx, true) {
            self.flyout_ctrl.close_all();
            return;
        }
        // Flush configs & logs, stop cyclic timers, and cleanly release all ports/sessions BEFORE spawning helper
        self.device.debug.tx_cyclic = false;
        for f in &mut self.device.debug.send_frames {
            f.is_cyclic = false;
        }
        self.support_flyout.pump();
        self.support_flyout.sync_drafts();
        self.flush_dirty_configs(true);
        self.shutdown_devices();
        self.terminal.dispose_all_for_exit();

        match spawn_single_file_update_helper(
            &exe_path,
            &outcome.staged_path,
            &outcome.actual_sha256,
            &self.storage.roots().config_dir,
            env!("SERIALTOOL_RELEASE_LABEL"),
        ) {
            Ok(()) => {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            Err(err) => {
                self.update_flyout.error_message =
                    Some(format!("启动单文件更新助手失败：{err}"));
            }
        }
    }

    fn open_external_url(url: &str) {
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("cmd")
                .args(["/C", "start", "", url])
                .spawn();
        }
        #[cfg(not(windows))]
        {
            let _ = url;
        }
    }
}

impl eframe::App for SerialToolApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Match active view's exact opaque background so translucent surfaces (BarBg, separators,
        // popups) NEVER composite against eframe's near-black default rgb(12,12,12) backbuffer!
        self.palette
            .color32(self.window_bg_index())
            .to_normalized_gamma_f32()
    }

    fn raw_input_hook(&mut self, _ctx: &Context, raw: &mut egui::RawInput) {
        let state = &mut self.palette_flyout_state;
        if self.flyout_ctrl.active_flyout() == ActiveFlyout::Palette && state.main_tab == 3 {
            let recording = state.shortcuts.recording();
            state.shortcuts.capture(&mut raw.events);
            // The shortcuts list has no text fields. Don't leak any keystrokes to the
            // terminal, send field or file behind it, including repeats after capture.
            raw.events.retain(|e| {
                !matches!(e, egui::Event::Key { key, pressed: true, .. } if *key != Key::Escape)
                    && !matches!(e, egui::Event::Text(_) | egui::Event::Ime(_)
                        | egui::Event::Cut | egui::Event::Copy | egui::Event::Paste(_))
            });
            if recording && let Some(v) = raw.viewports.get_mut(&raw.viewport_id) {
                v.events.retain(|e| !matches!(e, egui::ViewportEvent::Close));
            }
        } else {
            state.shortcuts.cancel();
        }
    }

    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        // 1. UI heartbeat for CrashLogger 5s hang watchdog
        self.ui_heartbeat.beat();
        if ctx.input(|i| i.viewport().close_requested()) && self.reader.guard_close(ctx, false) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.flyout_ctrl.close_all();
        }

        // 1b. Controlled crash & UI hang test triggers (`--enable-crash-test`)
        if is_crash_test_enabled() {
            let ctrl_alt_f12 = ctx.input(|i| {
                i.modifiers.ctrl && i.modifiers.alt && !i.modifiers.shift && i.key_pressed(Key::F12)
            });
            let ctrl_alt_shift_f12 = ctx.input(|i| {
                i.modifiers.ctrl && i.modifiers.alt && i.modifiers.shift && i.key_pressed(Key::F12)
            });
            if ctrl_alt_f12 {
                panic!("CONTROLLED_CRASH_TEST: Ctrl+Alt+F12 triggered under --enable-crash-test");
            }
            if ctrl_alt_shift_f12 {
                // Stall the message loop long enough for a text-only hang report.
                std::thread::sleep(Duration::from_secs(18));
            }
        }

        // 1c. Escape dismisses active flyout / nested menu, or aborts in-flight Debug connection
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            let file_action = self.active_view == AppView::Reader
                || (self.active_view == AppView::Debug
                    && (self.reader.file_busy() || self.reader.message.is_some()));
            let reader_menu = self.active_view == AppView::Reader && self.reader.dropdown_open();
            if self.reader.modal() || (file_action && !reader_menu && !self.ultra.open
                && self.flyout_ctrl.active_flyout() == ActiveFlyout::None
                && !egui::Popup::is_any_open(ctx) && self.terminal.pending_host_key.is_none()) {
                self.reader.escape(ctx);
                ctx.input_mut(|i| { i.consume_key(egui::Modifiers::NONE, Key::Escape); });
            } else if self.flyout_ctrl.on_escape() {
                self.palette_flyout_state.custom_font_size_open =
                    self.flyout_ctrl.is_nested_font_menu_open();
            } else if self.ultra.open {
                if self.pending_device_removal.is_none()
                    && !egui::Popup::is_any_open(ctx)
                {
                    self.escape_ultra_editor(ctx);
                }
            } else if self.active_view == AppView::Debug
                && !egui::Popup::is_any_open(ctx)
                && self.terminal.pending_host_key.is_none()
                && !self.device.debug.quick_color_pop.open
                && !self.device.debug.filter_help_open
                && !self.device.debug.tx_history_open
                && !self.device.debug.baud_combo.is_open
            {
                if !self.device.debug.rx_model.find_open && self.device.debug.is_connecting {
                    self.cancel_pending_connect();
                }
            }
        }

        // 2. Drain update and support workers.
        let (upd_any, upd_dirty) = self.update_flyout.pump(ctx);
        let mut need_repaint = upd_any;
        if upd_dirty {
            self.dirty_update_since.get_or_insert_with(Instant::now);
        }
        if self.support_flyout.pump() {
            need_repaint = true;
        }

        // Optional startup auto-check (disabled during QA screenshot / bench runs)
        if self.first_frame_recorded
            && !self.update_flyout.startup_check_triggered
            && self.qa_runner.is_none()
            && self.bench_phase == BenchPhase::None
            && !self.startup_args.auto_exit_after_first_frame
        {
            self.update_flyout.startup_check_triggered = true;
            if self.update_flyout.settings.auto_check_on_startup
                || self.update_flyout.endpoints.is_loopback_test
            {
                self.update_flyout.trigger_check(ctx, false);
            }
        }

        // 3. Win32 WndProc: maximize click & 300ms debounced WM_DEVICECHANGE + AutoReconnect
        #[cfg(windows)]
        {
            // Windows can also maximize or restore via snapping or the system menu.
            if let Some(maximized) = ctx.input(|i| i.viewport().maximized) {
                self.is_maximized = maximized;
            }
            if self.hook_state.take_maximize_requested() {
                self.is_maximized = !self.is_maximized;
                ctx.send_viewport_cmd(ViewportCommand::Maximized(self.is_maximized));
            }
            if let Some(seq) = self
                .hook_state
                .poll_debounced_device_change(self.last_device_change_seq)
            {
                self.last_device_change_seq = seq;
                self.refresh_ports();
                need_repaint = true;
            }
        }

        // Service terminal tabs and every device, including hidden panes.
        need_repaint |= self.service_devices(ctx);

        // 6. Application shortcuts (the focus-specific commands run in each view).
        use serialtool_ui::shortcuts::Command;
        self.install_shortcuts(ctx);
        if !self.ultra.open {
            for (k, v) in [
                (Command::Debug, AppView::Debug),
                (Command::Terminal, AppView::Terminal),
                (Command::Chart, AppView::Chart),
                (Command::Template, AppView::Template),
                (Command::Tools, AppView::Tools),
                (Command::Reader, AppView::Reader),
            ] {
                if k.take(ctx) && self.active_view != v {
                    self.set_active_view(ctx, v);
                }
            }
        }

        // 7. Debounced 300ms config saves
        self.flush_dirty_configs(false);

        // 8. QA screenshot runner & Spike bench step
        self.step_qa_screenshots(ctx);
        self.step_bench_if_active(ctx);

        if need_repaint {
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        self.install_shortcuts(&ctx);
        self.reader.owner = self.hwnd_for_dialog();
        self.reader.poll(&ctx);
        match self.reader.take_action() {
            Some(crate::reader::Action::Read) => {
                if self.ultra.open { self.change_mode(&ctx, false); }
                self.set_active_view(&ctx, AppView::Reader);
            }
            Some(crate::reader::Action::Debug) => self.set_active_view(&ctx, AppView::Debug),
            Some(crate::reader::Action::Exit) => ctx.send_viewport_cmd(ViewportCommand::Close),
            Some(crate::reader::Action::Update) => self.execute_restart_update(&ctx),
            None => {}
        }

        // First-frame confirmation & metrics
        if !self.first_frame_recorded {
            self.first_frame_recorded = true;
            self.cold_start_ms = self.process_start.elapsed().as_secs_f64() * 1000.0;
            let mem = current_process_memory();
            self.idle_ws_mib = mem.working_set_mib();
            self.idle_priv_mib = mem.private_mib();
            if let Some(ref mut guard) = self.migration_guard {
                let _ = guard.confirm_first_frame();
            }
            if self.startup_args.auto_exit_after_first_frame {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }

        // Frame time tracking
        let now = Instant::now();
        let dt_ms = now.duration_since(self.last_frame_instant).as_secs_f64() * 1000.0;
        if self.bench_phase == BenchPhase::None {
            self.last_frame_instant = now;
        }
        if self.frame_times_ms.len() >= 120 {
            self.frame_times_ms.pop_front();
        }
        self.frame_times_ms.push_back(dt_ms);

        // Sync global animation gate from PerformanceProfile (0ms snap in LowPower or static QA capture)
        let static_qa = self.qa_runner.as_ref().is_some_and(|q| !q.anim_mode);
        set_animations_enabled(&ctx, self.perf.animations_enabled() && !static_qa);

        let animate_modes = self.perf.animations_enabled() && !static_qa;
        if !animate_modes || self.mode_transition.as_mut().is_some_and(|a| !a.advance(&ctx)) {
            self.mode_transition = None;
        }

        // 1. Custom Frameless Title Bar
        let link_badge = self.device.debug.main_link_badge();
        let active_flyout = self.flyout_ctrl.active_flyout();
        let tb_props = TitleBarProps {
            ultra_mode: self.ultra.open,
            ultra_slide: self.mode_transition.as_ref().map_or(
                if self.ultra.open { 1. } else { 0. },
                transition::ModeTransition::control_slide,
            ),
            device_number: (!self.parked.is_empty()).then_some(self.device.slot + 1),
            version_str: env!("SERIALTOOL_RELEASE_LABEL"),
            active_view: self.active_view,
            active_flyout,
            is_maximized: self.is_maximized,
            is_pinned: self.is_pinned,
            is_connected: self.device.debug.is_connected,
            is_connecting: self.device.debug.is_connecting,
            is_logging: self.device.debug.log_active,
            main_link_badge: &link_badge,
            show_right_drawer: self.device.debug.show_right_drawer,
            has_bg_activity: self.device.debug.has_background_activity(),
            has_unread_crash: self.support_flyout.has_unread_crash(),
            has_update_available: self.update_flyout.has_update_badge(),
        };
        let tb_out = draw_title_bar(ui, &self.palette, &tb_props);

        #[cfg(windows)]
        if let Some([l, t, r, b]) = tb_out.max_button_client_rect_px {
            self.hook_state.set_max_button_client_rect(l, t, r, b);
        }
        if let Some(next_v) = tb_out.next_view {
            self.set_active_view(&ctx, next_v);
        }
        if tb_out.jump_to_debug {
            self.set_active_view(&ctx, AppView::Debug);
        }
        if tb_out.toggle_right_drawer {
            self.device.debug.show_right_drawer = !self.device.debug.show_right_drawer;
            self.mark_ui_dirty();
        }
        if let Some(f) = tb_out.toggle_flyout {
            let next_f = self.flyout_ctrl.toggle_top_flyout(f);
            if next_f == ActiveFlyout::Support {
                self.sync_session_log_dir_to_flyouts();
                self.support_flyout.refresh_inventory();
            }
        }
        if tb_out.minimize {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        if tb_out.toggle_pin {
            self.is_pinned = !self.is_pinned;
            let level = if self.is_pinned {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            };
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
            ctx.request_repaint();
        }
        if tb_out.toggle_maximize {
            self.is_maximized = !self.is_maximized;
            ctx.send_viewport_cmd(ViewportCommand::Maximized(self.is_maximized));
        }
        if tb_out.close && !self.reader.guard_close(&ctx, false) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }

        // A separate layer also shields Ultra's pane-wide container clicks.
        // Keep the title bar and the flyouts' foreground menus interactive.
        if self.flyout_ctrl.active_flyout() != ActiveFlyout::None {
            let workspace = ui.available_rect_before_wrap();
            let backdrop = egui::Area::new(egui::Id::NULL.with("title_flyout_backdrop"))
                .order(egui::Order::Middle)
                .fixed_pos(workspace.min)
                .constrain_to(workspace)
                .default_size(workspace.size())
                .sense(egui::Sense::CLICK | egui::Sense::DRAG)
                .show(&ctx, |ui| ui.set_min_size(workspace.size()))
                .response;
            let mut title = ctx.content_rect();
            title.set_bottom(workspace.top());
            let title_click = tb_out.toggle_flyout.is_none()
                && ctx.input(|i| i.pointer.any_click())
                && ui.rect_contains_pointer(title);
            if backdrop.clicked() || backdrop.secondary_clicked() || title_click {
                self.flyout_ctrl.on_click_outside();
                ctx.request_repaint();
            }
        }

        // During the short transition only the title bar remains interactive.
        // A new command must always operate on the live view. Device I/O keeps
        // running in logic() even on frames that reuse both workspaces.
        if tb_out.toggle_ultra
            || tb_out.toggle_flyout.is_some()
            || tb_out.toggle_right_drawer
        {
            self.mode_transition = None;
        }
        let cached = self.mode_transition.as_ref().is_some_and(|a| a.can_replay(ui));
        let mut body = None;
        if !cached {
            body = (animate_modes && (tb_out.toggle_ultra || self.mode_transition.is_some()))
                .then(|| transition::Body::begin(ui));
            if self.ultra.open {
                self.show_ultra(ui, body.as_mut());
            } else {
                self.show_main_views(ui);
            }
        }
        if tb_out.toggle_ultra {
            let enter = !self.ultra.open;
            self.mode_transition = body.and_then(|body| {
                transition::ModeTransition::capture(
                    ui, body, enter, self.palette_flyout_state.ultra_effect,
                )
            });
            self.change_mode(&ctx, enter);
        } else if let Some(anim) = &mut self.mode_transition
            && !anim.paint(ui, body, &self.palette)
        {
            self.mode_transition = None;
        }

        // 3. Active Flyout (strictly mutually exclusive via FlyoutController)
        match self.flyout_ctrl.active_flyout() {
            ActiveFlyout::Palette => {
                let prior_resources = self.palette_flyout_state.resources;
                self.palette_flyout_state.usage = self.resource_usage();
                self.sync_session_log_dir_to_flyouts();
                let prior_effect = self.palette_flyout_state.ultra_effect;
                let pal_out = draw_palette_flyout(
                    &ctx,
                    &mut self.palette,
                    &mut self.perf,
                    &mut self.palette_flyout_state,
                );
                if self.palette_flyout_state.shortcuts.changed()
                    || self.palette_flyout_state.ultra_effect != prior_effect
                    || self.palette_flyout_state.resources != prior_resources
                {
                    self.mark_ui_dirty();
                    ctx.request_repaint();
                    ctx.request_repaint_after(Duration::from_millis(300));
                }
                if pal_out.font_family_changed {
                    self.fonts_report = if self.terminal_cjk_loaded {
                        load_system_fonts_with_terminal_cjk(&ctx, &self.palette.ui_font_family)
                    } else {
                        load_system_fonts_with_custom(&ctx, &self.palette.ui_font_family)
                    };
                }
                if pal_out.perf_changed {
                    let limit = self.perf.terminal_scrollback();
                    self.terminal.sync_scrollback_limit(limit);
                    for other in &mut self.parked {
                        other.monitor.sync_scrollback_limit(limit);
                    }
                }
                if pal_out.palette_changed || pal_out.perf_changed {
                    self.palette.apply_to_ctx_with_perf(&ctx, Some(&self.perf));
                    self.sync_dwm_colors();
                    self.mark_ui_dirty();
                }
                if pal_out.open_logs_dir {
                    let _ = open_directory_in_explorer(&self.storage.roots().logs_dir);
                }
                if pal_out.open_session_log_dir {
                    let _ = open_directory_in_explorer(&self.resolved_session_log_dir());
                }
                if pal_out.change_session_log_dir {
                    let cur_dir = self.resolved_session_log_dir();
                    if let Some(chosen_dir) = pick_folder(
                        self.hwnd_for_dialog(),
                        "选择会话日志存放目录",
                        Some(&cur_dir),
                    ) {
                        self.apply_session_log_dir(chosen_dir);
                    }
                }
                if pal_out.close_requested {
                    self.flyout_ctrl.close_all();
                }
            }
            ActiveFlyout::Update => {
                let activity = self.build_active_session_summary();
                let upd_out =
                    draw_update_flyout(&ctx, &self.palette, &mut self.update_flyout, &activity);
                if upd_out.settings_changed {
                    self.dirty_update_since.get_or_insert_with(Instant::now);
                }
                if upd_out.trigger_check {
                    self.update_flyout.trigger_check(&ctx, true);
                }
                if upd_out.trigger_download {
                    self.update_flyout.trigger_download(&ctx);
                }
                if upd_out.confirm_restart_update {
                    self.execute_restart_update(&ctx);
                }
                if let Some(url) = upd_out.open_release_url {
                    Self::open_external_url(&url);
                }
                if upd_out.close_requested {
                    self.flyout_ctrl.close_all();
                }
            }
            ActiveFlyout::Support => {
                self.sync_session_log_dir_to_flyouts();
                let env_info = self.build_environment_info();
                let sup_out =
                    draw_support_flyout(&ctx, &self.palette, &mut self.support_flyout, &env_info);
                if sup_out.settings_changed {
                    self.dirty_feedback_since.get_or_insert_with(Instant::now);
                }
                if sup_out.open_logs_dir {
                    let _ = open_directory_in_explorer(&self.storage.roots().logs_dir);
                }
                if sup_out.open_session_log_dir {
                    let _ = open_directory_in_explorer(&self.resolved_session_log_dir());
                }
                if sup_out.test_health_requested {
                    self.support_flyout.trigger_health_check(&ctx);
                }
                if sup_out.export_zip_requested {
                    let def_name = format!(
                        "SerialTool_Diag_{}.zip",
                        Local::now().format("%Y%m%d_%H%M%S")
                    );
                    if let Some(path) = pick_save_file(
                        self.hwnd_for_dialog(),
                        "导出诊断包",
                        &def_name,
                        "zip",
                        &[("ZIP 诊断包 (*.zip)", "*.zip")],
                        None,
                    ) {
                        self.support_flyout.export_offline_zip(&env_info, &path);
                    }
                }
                if sup_out.submit_logs_requested {
                    self.support_flyout.trigger_submit_logs(&ctx, env_info);
                } else if sup_out.submit_feedback_requested {
                    self.support_flyout.trigger_submit_feedback(&ctx, env_info);
                }
                if sup_out.close_requested {
                    self.flyout_ctrl.close_all();
                }
            }
            ActiveFlyout::None => {}
        }
        if self.ultra.open || self.active_view != AppView::Terminal {
            crate::terminal_view::draw_host_key_confirm_modal(
                &ctx,
                &self.palette,
                &mut self.terminal,
            );
        }
        #[cfg(windows)]
        {
            let area = self.reader_target(&ctx);
            if let Some(drop) = self.hook_state.files.publish(area) {
                self.reader.open(&ctx, Some(drop.file));
            }
        }
        if self.active_view == AppView::Debug && !self.ultra.open && !self.reader.modal()
            && self.flyout_ctrl.active_flyout() == ActiveFlyout::None
        {
            self.reader.show_status(&ctx, &self.palette);
        }
        self.reader.confirm(ui, &self.palette);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.support_flyout.pump();
        self.support_flyout.sync_drafts();
        self.flush_dirty_configs(true);
        self.shutdown_devices();
        // CRITICAL: ConPTY Loader Lock exit guard — wait bounded on main thread before LdrShutdownProcess!
        self.terminal.dispose_all_for_exit();
        self.ui_heartbeat.stop();
        record_clean_exit(&self.crash_dir);
        if let Some(ref log) = self.app_log {
            log.info("Serial Tool exited cleanly");
            log.flush(Duration::from_millis(500));
        }
    }
}

impl SerialToolApp {
    #[cfg(windows)]
    fn reader_target(
        &self,
        ctx: &Context,
    ) -> Option<serialtool_platform::windows::wndproc::DropArea> {
        let debug = &self.device.debug;
        let in_reader = self.active_view == AppView::Reader;
        if self.ultra.open
            || self.reader.modal()
            || (!in_reader && self.active_view != AppView::Debug)
            || self.mode_transition.is_some()
            || self.flyout_ctrl.active_flyout() != ActiveFlyout::None
            || egui::Popup::is_any_open(ctx)
            || self.pending_device_removal.is_some()
            || self.terminal.pending_host_key.is_some()
            || (!in_reader && (debug.view_transitioning
            || debug.quick_color_pop.open
            || debug.filter_help_open
            || debug.tx_history_open
            || debug.baud_combo.is_open
            || !debug.drop_body.is_positive()))
            || (in_reader && (self.reader.dropdown_open() || !self.reader.area.is_positive()))
        {
            return None;
        }
        let scale = ctx.pixels_per_point();
        let pixels = |r: egui::Rect| {
            [r.left(), r.top(), r.right(), r.bottom()].map(|c| (c * scale).round() as i32)
        };
        if in_reader {
            return Some(serialtool_platform::windows::wndproc::DropArea {
                device: u64::MAX,
                pixels: pixels(self.reader.area),
                exclude: pixels(self.reader.find_rect),
            });
        }
        let mut body = debug.drop_body;
        // Floating scroll bars overlay their viewport.
        body.max.x -= ctx.global_style().spacing.scroll.bar_width;
        Some(serialtool_platform::windows::wndproc::DropArea {
            device: self.session_id(),
            pixels: pixels(body),
            exclude: pixels(debug.drop_exclusion),
        })
    }

    fn hwnd_for_dialog(&self) -> isize {
        #[cfg(windows)]
        {
            self.hwnd_raw
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    fn default_session_log_dir(&self) -> PathBuf {
        self.storage.roots().logs_dir.join("sessions")
    }

    fn resolved_session_log_dir(&self) -> PathBuf {
        self.device
            .debug
            .log_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.default_session_log_dir())
    }

    fn is_default_session_log_dir(&self, dir: &Path) -> bool {
        let def = self.default_session_log_dir();
        dir.to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .eq_ignore_ascii_case(def.to_string_lossy().trim_end_matches(['\\', '/']))
    }

    fn sync_session_log_dir_to_flyouts(&mut self) {
        let dir = self.resolved_session_log_dir();
        let is_def = self.is_default_session_log_dir(&dir);
        let dir_str = dir.display().to_string();

        self.palette_flyout_state.session_log_dir = dir_str.clone();
        self.palette_flyout_state.session_log_is_default = is_def;
        self.palette_flyout_state.session_log_active = self.device.debug.log_active;

        self.support_flyout.session_log_dir = dir_str;
        self.support_flyout.session_log_is_default = is_def;
        self.support_flyout.session_log_active = self.device.debug.log_active;

        if !self.support_flyout.service_cfg.session_log_dirs.iter().any(|p| {
            p.to_string_lossy()
                .trim_end_matches(['\\', '/'])
                .eq_ignore_ascii_case(dir.to_string_lossy().trim_end_matches(['\\', '/']))
        }) {
            self.support_flyout.service_cfg.session_log_dirs.insert(0, dir);
        }
    }

    fn apply_session_log_dir(&mut self, new_dir: PathBuf) {
        let file_name = self
            .device
            .debug
            .log_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("session_{}.log", Local::now().format("%Y%m%d_%H%M%S")));
        self.device.debug.log_path = new_dir.join(file_name);
        if self.device.debug.log_active {
            self.toggle_session_logger();
            self.toggle_session_logger();
        }
        self.mark_ui_dirty();
        self.sync_session_log_dir_to_flyouts();
        self.device.debug.hot_hint =
            Some((format!("会话日志目录已更新：{}", new_dir.display()), false));
    }

    fn toolkit_state<'a>(
        toolkit: &'a mut Option<Box<ToolkitViewState>>,
        storage: &ConfigStorage,
    ) -> &'a mut ToolkitViewState {
        toolkit.get_or_insert_with(|| {
            Box::new(ToolkitViewState::from_settings(storage.load_tools_settings().value))
        })
    }

    fn show_main_views(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // Lazy-load dedicated SimSun terminal CJK font on first TerminalView visit
        // (keeps startup idle working set ~18 MiB leaner while preserving v1.8.5 Cascadia+SimSun!)
        if self.active_view == AppView::Terminal && !self.terminal_cjk_loaded {
            self.terminal_cjk_loaded = true;
            self.terminal.saved_sessions = self.storage.load_terminal_sessions().value;
            self.terminal.selected_saved_idx = (!self.terminal.saved_sessions.is_empty()).then_some(0);
            self.terminal.rtt_last = self.storage.load_rtt_last().value.unwrap_or_default();
            self.terminal.rtt_dialog.apply_last_used(&self.terminal.rtt_last);
            self.fonts_report =
                load_system_fonts_with_terminal_cjk(&ctx, &self.palette.ui_font_family);
        }

        // 2. Central 5-View Host (each view gets its exact dedicated background token + v1.8.5 directional slide/fade!)
        let view_bg = self.palette.color32(self.active_view.bg_token_index());
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(view_bg).inner_margin(Margin::same(0)))
            .show(ui, |ui| {
                if self.bench_phase == BenchPhase::Wave60k {
                    draw_waveform_canvas(
                        ui,
                        &self.bench_wave_decoder,
                        &mut self.bench_wave_state,
                        self.palette.color32(idx::WAVE_RX),
                        self.palette.color32(idx::PANEL),
                        self.palette.color32(idx::SEPARATOR),
                        ui.available_height(),
                    );
                    return;
                }

                let host_rect = ui.available_rect_before_wrap();
                // Exact v1.8.5 MainWindow.xaml.cs:1254-1311 travel & 250ms/200ms CubicOut timing
                let travel = (host_rect.width() * 0.22).clamp(120.0, 260.0);
                let (view_dx, view_op, view_animating) = animate_directional_switch(
                    &ctx,
                    egui::Id::NULL.with("main_five_view_transition"),
                    self.active_view as usize,
                    travel,
                    0.25,
                    0.20,
                );

                let render_active_view = |app: &mut Self, ui: &mut Ui| match app.active_view {
                    AppView::Debug => {
                        app.device.debug.view_transitioning = view_animating;
                        let device_name = app.device.display_name();
                        let dbg_out = draw_debug_view(
                            ui,
                            &mut app.palette,
                            &app.perf,
                            &mut app.device.debug,
                            &device_name,
                            &app.templates,
                        );
                        app.handle_debug_output(&ctx, dbg_out);
                    }
                    AppView::Terminal => {
                        let term_out = draw_terminal_view(
                            ui,
                            &app.palette,
                            &app.perf,
                            &mut app.terminal,
                        );
                        app.handle_terminal_output(term_out);
                    }
                    AppView::Chart => {
                        egui::Frame::new()
                            .fill(Color32::TRANSPARENT)
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                let chart_out = draw_chart_view(
                                    ui,
                                    &app.palette,
                                    &app.perf,
                                    &mut app.device.chart,
                                    app.device.debug.baud_combo.baud_value,
                                    app.device.debug.parse_enabled,
                                    &app.templates,
                                );
                                app.handle_chart_output(chart_out);
                            });
                    }
                    AppView::Template => {
                        let tpl_out = draw_template_studio_view(
                            ui,
                            &app.palette,
                            &mut app.templates,
                            app.template_studio.get_or_insert_default(),
                        );
                        if tpl_out.templates_changed {
                            app.rebuild_parsers();
                            app.dirty_templates_since.get_or_insert_with(Instant::now);
                        }
                        if tpl_out.save_and_return {
                            app.dirty_templates_since.get_or_insert_with(Instant::now);
                            app.flush_dirty_configs(true);
                            app.set_active_view(&ctx, AppView::Debug);
                        } else if tpl_out.return_to_debug {
                            app.set_active_view(&ctx, AppView::Debug);
                        }
                    }
                    AppView::Reader => {
                        let enabled = app.flyout_ctrl.active_flyout() == ActiveFlyout::None
                            && app.terminal.pending_host_key.is_none()
                            && app.pending_device_removal.is_none()
                            && app.mode_transition.is_none()
                            && !app.reader.modal();
                        app.reader.draw(ui, &app.palette, enabled);
                        if view_animating { app.reader.area = egui::Rect::NOTHING; }
                    }
                    AppView::Tools => {
                        let tools = Self::toolkit_state(&mut app.toolkit, &app.storage);
                        let tk_out = draw_toolkit_view(ui, &app.palette, tools);
                        if tk_out.settings_changed {
                            app.dirty_tools_since.get_or_insert_with(Instant::now);
                        }
                    }
                };

                // ALWAYS render inside a stable `("main_view_slot", view_idx)` scope so `egui::Id`
                // paths for panels, scroll areas, and widgets NEVER flip when `view_animating`
                // transitions `true <-> false`!
                let (fixed_r, _) = ui.allocate_exact_size(
                    host_rect.size().max(egui::vec2(1.0, 1.0)),
                    egui::Sense::empty(),
                );
                let shifted_rect = if view_animating && view_dx.abs() > 0.05 {
                    fixed_r.translate(egui::vec2(view_dx, 0.0))
                } else {
                    fixed_r
                };
                let opacity = if view_animating { view_op } else { 1.0 };
                let _ = paint_clipped_child(
                    ui,
                    (
                        "main_view_slot",
                        self.active_view as usize,
                        self.device.slot,
                    ),
                    fixed_r,
                    shifted_rect,
                    opacity,
                    false,
                    |ui| render_active_view(self, ui),
                );
            });
    }

    fn install_shortcuts(&self, ctx: &Context) {
        let enabled = self.flyout_ctrl.active_flyout() == ActiveFlyout::None
            && !self.reader.modal()
            && self.terminal.pending_host_key.is_none()
            && self.pending_device_removal.is_none()
            && !(self.active_view == AppView::Terminal && self.terminal.input_blocked());
        self.palette_flyout_state.shortcuts.install(ctx, enabled);
    }

    fn set_active_view(&mut self, ctx: &Context, next: AppView) {
        if self.active_view == next {
            return;
        }
        self.mode_transition = None;
        if self.active_view == AppView::Terminal {
            self.terminal.cancel_preedit();
        }
        if self.active_view == AppView::Debug {
            self.device.debug.was_reading = next == AppView::Reader;
            if !self.ultra.open {
                self.pending_device_removal = None;
            }
            // Match WPF v1.8.5 SwitchActiveView: close transient Debug popovers and snap any
            // in-flight sidebar/drawer width animations before leaving Debug so returning never
            // sees stale mid-flight sizes.
            self.device.debug.baud_combo.close();
            self.device.debug.quick_color_pop.open = false;
            self.device.debug.filter_help_open = false;
            self.device.debug.tx_history_open = false;
            snap_scalar(
                ctx,
                egui::Id::NULL.with("debug_right_drawer_t"),
                if self.device.debug.show_right_drawer {
                    1.0
                } else {
                    0.0
                },
            );
            snap_scalar(
                ctx,
                egui::Id::NULL.with("debug_sidebar_width"),
                if self.device.debug.sidebar_collapsed {
                    54.0
                } else {
                    276.0
                },
            );
        }
        if next == AppView::Reader || self.active_view == AppView::Reader {
            ctx.memory_mut(|m| m.stop_text_input());
            self.reader.on_switch(next == AppView::Reader);
        }
        self.active_view = next;
        self.sync_dwm_colors();
    }

    fn rebuild_parsers(&mut self) {
        self.for_each_device(|app| app.device.sync_parser(&app.templates));
    }

    fn handle_debug_output(&mut self, ctx: &Context, out: crate::debug_view::DebugViewOutput) {
        if out.open_document {
            self.reader.open(ctx, None);
        }
        if out.refresh_ports {
            self.refresh_ports();
        }
        if out.cancel_connect {
            self.cancel_pending_connect();
        }
        if out.toggle_connect {
            if self.device.debug.is_connected {
                self.disconnect_main(true);
            } else if self.device.debug.is_connecting {
                self.cancel_pending_connect();
            } else {
                self.connect_main(ctx);
            }
        }
        if out.live_reconfig_serial {
            self.apply_live_serial_reconfig();
        }
        if let Some(new_port) = out.live_switch_port {
            self.apply_live_port_switch(ctx, &new_port);
        }
        if out.live_hot_switch_endpoint && self.device.debug.is_connected {
            self.connect_main(ctx);
        }
        if out.rts_dtr_changed
            && let MainTransport::Serial(ref sb) = self.device.main_transport
        {
            let _ = sb.set_rts(self.device.debug.rts_enabled);
            let _ = sb.set_dtr(self.device.debug.dtr_enabled);
        }
        if out.rx_timeout_changed
            && let Some(ref bg) = self.device.bg_session
        {
            bg.send_command(SessionCommand::SetRxTimeoutMs(
                self.device.debug.rx_timeout_ms,
            ));
        }
        if out.parse_toggled {
            self.device.sync_parser(&self.templates);
        }
        if let Some(ti) = out.template_enabled_toggled
            && let Some(t) = self.templates.get_mut(ti)
        {
            t.enabled = !t.enabled;
            self.rebuild_parsers();
            self.dirty_templates_since.get_or_insert_with(Instant::now);
        }
        if out.close_right_drawer {
            self.device.debug.show_right_drawer = false;
            self.mark_ui_dirty();
        }
        if out.palette_changed {
            self.palette.apply_to_ctx_with_perf(ctx, Some(&self.perf));
            self.sync_dwm_colors();
            self.mark_ui_dirty();
        }
        if out.jump_to_templates {
            if self.ultra.open {
                self.change_mode(ctx, false);
            }
            self.set_active_view(ctx, AppView::Template);
        }
        if out.toggle_session_log {
            self.toggle_session_logger();
        }
        if out.browse_log_path {
            let def_name = self
                .device
                .debug
                .log_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("session.log");
            if let Some(chosen) = pick_save_file(
                self.hwnd_for_dialog(),
                "选择会话日志保存位置",
                def_name,
                "log",
                &[
                    ("日志文件 (*.log;*.txt)", "*.log;*.txt"),
                    ("所有文件 (*.*)", "*.*"),
                ],
                self.device.debug.log_path.parent(),
            ) {
                self.device.debug.log_path = chosen;
                if self.device.debug.log_active {
                    self.toggle_session_logger();
                    self.toggle_session_logger();
                }
                self.mark_ui_dirty();
                self.sync_session_log_dir_to_flyouts();
            }
        }
        if out.open_log_dir {
            let _ = open_directory_in_explorer(&self.resolved_session_log_dir());
        }
        if out.browse_ssh_key
            && let Some(chosen) = pick_open_file(
                self.hwnd_for_dialog(),
                "选择 SSH 私钥文件 (OpenSSH / PEM)",
                &[("所有文件 (*.*)", "*.*"), ("PEM 私钥 (*.pem;*.key)", "*.pem;*.key")],
                None,
            )
        {
            self.device.debug.ssh_key_path = chosen.display().to_string();
            self.mark_ui_dirty();
        }
        if out.send_composer_now && self.device.debug.is_connected {
            self.send_composer();
        }
        if let Some(idx_f) = out.send_multi_frame_idx
            && let Some(frame) = self.device.debug.send_frames.get(idx_f).cloned()
        {
            match build_tx_payload(&frame.content, frame.is_hex, TxLineEnding::None) {
                Ok(bytes) if !bytes.is_empty() => {
                    let note = if frame.note.is_empty() {
                        None
                    } else {
                        Some(frame.note.as_str())
                    };
                    self.send_main_payload(Bytes::from(bytes), note);
                }
                Ok(_) => {}
                Err(err) => {
                    self.device.debug.hot_hint = Some((err.to_string(), true));
                }
            }
        }
        if out.send_frames_changed {
            self.dirty_frames_since.get_or_insert_with(Instant::now);
        }
        if out.auto_replies_changed {
            self.sync_auto_reply_rules_to_session();
            self.dirty_replies_since.get_or_insert_with(Instant::now);
        }
        if out.settings_changed {
            self.mark_ui_dirty();
        }
        // Finish all edits on the current session before the menu can switch it.
        if let Some(anchor) = out.device_menu {
            self.device_menu(&anchor);
        }
    }

    fn send_composer(&mut self) {
        match build_tx_payload(
            &self.device.debug.tx_input,
            self.device.debug.tx_is_hex,
            TxLineEnding::from_index(self.device.debug.tx_line_ending_idx as i64),
        ) {
            Ok(bytes) if !bytes.is_empty() => {
                let txt = self.device.debug.tx_input.clone();
                let is_hex = self.device.debug.tx_is_hex;
                self.device.debug.push_send_history(&txt, is_hex);
                self.send_main_payload(Bytes::from(bytes), None);
                self.mark_ui_dirty();
            }
            Ok(_) => {}
            Err(err) => {
                self.device.debug.hot_hint = Some((err.to_string(), true));
            }
        }
    }

    fn handle_terminal_output(&mut self, out: crate::terminal_view::TerminalViewOutput) {
        if out.saved_sessions_changed {
            self.dirty_sessions_since.get_or_insert_with(Instant::now);
        }
        if out.rtt_last_changed {
            self.dirty_rtt_since.get_or_insert_with(Instant::now);
        }
        if out.browse_ssh_key
            && let Some(chosen) = pick_open_file(
                self.hwnd_for_dialog(),
                "选择 SSH 私钥文件 (OpenSSH / PEM)",
                &[("所有文件 (*.*)", "*.*"), ("PEM 私钥 (*.pem;*.key)", "*.pem;*.key")],
                None,
            )
        {
            self.terminal.ssh_dialog.key_path = chosen.display().to_string();
        }
        if let Some(tab_idx) = out.export_scrollback_tab_idx
            && let Some(tab) = self.terminal.tabs.get(tab_idx)
        {
            let def_name = format!("terminal_{}.txt", Local::now().format("%Y%m%d_%H%M%S"));
            if let Some(path) = pick_save_file(
                self.hwnd_for_dialog(),
                "导出终端滚回内容",
                &def_name,
                "txt",
                &[("文本文件 (*.txt;*.log)", "*.txt;*.log"), ("所有文件 (*.*)", "*.*")],
                Some(&self.storage.roots().logs_dir),
            ) {
                let txt = tab.dump_scrollback_text();
                let _ = std::fs::write(&path, txt);
                self.terminal.status_toast = Some(format!("已导出至 {}", path.display()));
            }
        }
        if let Some(tab_idx) = out.start_live_log_tab_idx {
            let hwnd = self.hwnd_for_dialog();
            let dir = self.storage.roots().logs_dir.join("terminal");
            if let Some(tab) = self.terminal.tabs.get_mut(tab_idx) {
                let def_name = format!(
                    "term_{}_{}.log",
                    tab.kind.badge_text().to_lowercase(),
                    Local::now().format("%Y%m%d_%H%M%S")
                );
                let path = pick_save_file(
                    hwnd,
                    "选择终端实时日志文件",
                    &def_name,
                    "log",
                    &[("日志文件 (*.log;*.txt)", "*.log;*.txt"), ("所有文件 (*.*)", "*.*")],
                    Some(&dir),
                )
                .unwrap_or_else(|| dir.join(def_name));
                match tab.start_live_log(path.clone()) {
                    Ok(()) => {
                        self.terminal.status_toast = Some(format!("开始记录：{}", path.display()));
                    }
                    Err(err) => {
                        self.terminal.status_toast = Some(format!("开启实时日志失败：{err}"));
                    }
                }
            }
        }
    }

    fn handle_chart_output(&mut self, out: serialtool_ui::ChartViewOutput) {
        if out.enable_parse_requested {
            self.device.debug.parse_enabled = true;
            self.device.sync_parser(&self.templates);
        }
        if out.settings_changed {
            self.mark_ui_dirty();
        }
        if out.field_plots_changed {
            self.dirty_plots_since.get_or_insert_with(Instant::now);
        }
        if out.export_csv_requested {
            let def_name = format!(
                "serialtool_{}_{}.csv",
                if self.device.chart.active_tab == 0 {
                    "wave"
                } else {
                    "field"
                },
                Local::now().format("%Y%m%d_%H%M%S")
            );
            if let Some(path) = pick_save_file(
                self.hwnd_for_dialog(),
                "导出图表数据为 CSV",
                &def_name,
                "csv",
                &[("CSV 表格 (*.csv)", "*.csv")],
                Some(&self.storage.roots().logs_dir),
            ) {
                let csv = self.device.chart.build_csv_for_active_tab();
                match std::fs::write(&path, csv) {
                    Ok(()) => {
                        self.device.chart.last_status_msg =
                            Some(format!("已导出 CSV：{}", path.display()));
                    }
                    Err(err) => {
                        self.device.chart.last_status_msg = Some(format!("导出 CSV 失败：{err}"));
                    }
                }
            }
        }
        if out.export_png_requested {
            let def_name = format!(
                "serialtool_{}_{}.png",
                if self.device.chart.active_tab == 0 {
                    "wave"
                } else {
                    "field"
                },
                Local::now().format("%Y%m%d_%H%M%S")
            );
            if let Some(path) = pick_save_file(
                self.hwnd_for_dialog(),
                "导出高清 PNG 图表",
                &def_name,
                "png",
                &[("PNG 图片 (*.png)", "*.png")],
                Some(&self.storage.roots().logs_dir),
            ) {
                match self.device.chart.export_active_png(&self.palette, &path) {
                    Ok(ms) => {
                        self.device.chart.last_status_msg =
                            Some(format!("已导出 2x PNG（{ms:.1} ms）：{}", path.display()));
                    }
                    Err(err) => {
                        self.device.chart.last_status_msg = Some(format!("导出 PNG 失败：{err}"));
                    }
                }
            }
        }
    }
}

fn parity_from_idx(i: usize) -> SerialParity {
    match i {
        1 => SerialParity::Even,
        2 => SerialParity::Odd,
        3 => SerialParity::Mark,
        4 => SerialParity::Space,
        _ => SerialParity::None,
    }
}

fn idx_from_parity(p: SerialParity) -> usize {
    match p {
        SerialParity::None => 0,
        SerialParity::Even => 1,
        SerialParity::Odd => 2,
        SerialParity::Mark => 3,
        SerialParity::Space => 4,
    }
}

fn stop_bits_from_idx(i: usize) -> SerialStopBits {
    match i {
        1 => SerialStopBits::OnePointFive,
        2 => SerialStopBits::Two,
        _ => SerialStopBits::One,
    }
}

fn idx_from_stop_bits(s: SerialStopBits) -> usize {
    match s {
        SerialStopBits::One => 0,
        SerialStopBits::OnePointFive => 1,
        SerialStopBits::Two => 2,
    }
}

fn save_color_image_png(image: &egui::ColorImage, path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(path)?;
    let w = BufWriter::new(file);
    let [iw, ih] = image.resolution();
    let mut enc = png::Encoder::new(w, iw as u32, ih as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc
        .write_header()
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    let pixels = image.pixels();
    let mut rgba = Vec::with_capacity(pixels.len() * 4);
    for c in pixels {
        let [r, g, b, a] = c.to_srgba_unmultiplied();
        rgba.extend_from_slice(&[r, g, b, a]);
    }
    writer
        .write_image_data(&rgba)
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(())
}

#[cfg(windows)]
fn extract_hwnd(cc: &eframe::CreationContext<'_>) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(wh) = cc.window_handle()
        && let RawWindowHandle::Win32(h) = wh.as_raw()
    {
        return h.hwnd.get();
    }
    0
}
