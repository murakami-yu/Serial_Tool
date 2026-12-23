//! Serial Tool v1.9.0 Spike application (`eframe::App::logic` + `ui`)
//! aligned with v1.8.5 iOS Light/Dark aesthetics and wired end-to-end to real COM ports,
//! reactive UI wakeups, ConPTY ANSI terminal + IME, 60K waveform + PNG export, and all 52 color tokens.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use crossbeam_channel::{Receiver, bounded};
use egui::{
    Align, Color32, Context, CornerRadius, Frame, Key, Layout, Margin, Panel, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, Ui, Vec2, ViewportCommand,
};
use serde::Serialize;
use serialtool_backends::{
    BackgroundSession, BusBackend, SerialBackend, SerialLineParams, SerialParity, SerialPortConfig,
    SerialStopBits, SessionCommand, SessionEvent, SessionFrameNotice, SessionKey,
    validate_serial_line_params,
};
use serialtool_core::{TxLineEnding, UartWaveDecoder, build_tx_payload, format_hex};
use serialtool_platform::EnumeratedPort;
use serialtool_platform::process_metrics::current_process_memory;
use serialtool_platform::self_update::{MigrationGuard, UpdateStartupArgs};
use serialtool_ui::{
    LoadedFontsReport, PALETTE_CATEGORIES, Palette52, WaveformViewState, builtin_presets,
    draw_waveform_canvas, export_waveform_png, load_system_fonts,
};

#[cfg(windows)]
use serialtool_platform::windows::{
    dwm,
    wndproc::{WindowHookState, WindowSubclassGuard},
};

use crate::terminal_widget::SpikeTerminalWidget;

const COMMON_BAUDS: &[&str] = &[
    "9600", "19200", "38400", "57600", "74880", "115200", "230400", "460800", "921600", "1500000",
    "2000000", "3000000",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpikeTab {
    Serial,
    Terminal,
    Waveform,
    Palette52,
}

#[derive(Debug, Clone)]
struct RxLogEntry {
    seq: u64,
    time_str: String,
    is_tx: bool,
    label: String,
    bytes: Bytes,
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

pub struct SerialToolSpikeApp {
    process_start: Instant,
    startup_args: UpdateStartupArgs,
    migration_guard: Option<MigrationGuard>,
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

    // UI state
    active_tab: SpikeTab,
    fonts_report: LoadedFontsReport,
    palette: Palette52,
    palette_category_idx: usize,

    // Tab 1: Serial + Background Session
    ports: Vec<EnumeratedPort>,
    selected_port_idx: usize,
    baud_text: String,
    data_bits: u8,
    parity_idx: usize,
    stop_bits_idx: usize,
    rts_enabled: bool,
    dtr_enabled: bool,
    cts_state: bool,
    dsr_state: bool,
    last_signal_poll: Instant,
    rx_show_hex: bool,
    rx_show_timestamp: bool,
    rx_auto_scroll: bool,
    rx_timeout_ms: u32,
    feed_live_wave: bool,
    tx_input: String,
    tx_is_hex: bool,
    tx_line_ending_idx: usize,
    serial_status: String,
    serial_status_is_err: bool,
    serial_backend: Option<Arc<SerialBackend>>,
    bg_session: Option<BackgroundSession>,
    ui_notice_rx: Option<Receiver<SessionFrameNotice>>,
    rx_entries: VecDeque<RxLogEntry>,
    total_rx_bytes: u64,
    total_tx_bytes: u64,
    session_gen: u64,

    // Tab 2: ConPTY + IME Terminal
    terminal: SpikeTerminalWidget,

    // Tab 3: 60K Waveform + Live UART Wave + PNG export
    wave_use_live: bool,
    wave_decoder_60k: UartWaveDecoder,
    wave_decoder_live: UartWaveDecoder,
    wave_state: WaveformViewState,
    wave_last_png_ms: Option<f64>,
    wave_last_png_path: Option<PathBuf>,
    stress_1mibs_active: bool,
    stress_last_tick: Instant,

    // Frame timing & automated benchmark state
    frame_times_ms: VecDeque<f64>,
    last_frame_instant: Instant,
    bench_phase: BenchPhase,
    bench_phase_start: Instant,
    bench_wave_frame_ms: Vec<f64>,
    bench_stream_frames: usize,
    bench_stream_bytes: u64,
    bench_png_ms: f64,
}

impl SerialToolSpikeApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        process_start: Instant,
        startup_args: UpdateStartupArgs,
        migration_guard: Option<MigrationGuard>,
    ) -> Self {
        let fonts_report = load_system_fonts(&cc.egui_ctx);
        let palette = Palette52::default();
        palette.apply_to_ctx(&cc.egui_ctx);

        let mut dwm_rounded_ok = false;
        let mut dwm_dark_ok = false;
        let mut dwm_border_ok = false;
        let mut wndproc_installed = false;

        #[cfg(windows)]
        let hwnd_raw = extract_hwnd(cc);
        #[cfg(windows)]
        let hook_state = Arc::new(WindowHookState::new());
        #[cfg(windows)]
        let subclass_guard = if hwnd_raw != 0 {
            dwm_rounded_ok = dwm::enable_rounded_corners(hwnd_raw);
            let bg = palette.get(0);
            let bd = palette.get(12);
            let (d, b) = dwm::apply_theme_attributes(
                hwnd_raw,
                [bg.r, bg.g, bg.b],
                [bd.r, bd.g, bd.b, bd.a],
            );
            dwm_dark_ok = d;
            dwm_border_ok = b;
            let guard = WindowSubclassGuard::install(hwnd_raw, Arc::clone(&hook_state));
            wndproc_installed = guard.is_some();
            guard
        } else {
            None
        };

        let ports = serialtool_platform::enumerate_serial_ports();
        let wave_decoder_60k = UartWaveDecoder::synthetic_60k(115_200);
        let wave_decoder_live = UartWaveDecoder::new(115_200, 60_000);
        let mut wave_state = WaveformViewState::default();
        wave_state.fit_to_decoder(&wave_decoder_60k);

        let bench_phase = if startup_args.bench_ui_output.is_some() {
            BenchPhase::Wave60k
        } else {
            BenchPhase::None
        };
        // Default landing tab is Serial Debugging (Tab 1) so users immediately see COM ports & RX/TX!
        let active_tab = if bench_phase != BenchPhase::None {
            SpikeTab::Waveform
        } else {
            SpikeTab::Serial
        };

        let serial_status = if let Some(first) = ports.first() {
            format!("就绪 · 已检出 {}", first.display_name)
        } else {
            "就绪 · 未检出可用串口".into()
        };

        Self {
            process_start,
            startup_args,
            migration_guard,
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
            active_tab,
            fonts_report,
            palette,
            palette_category_idx: 0,
            ports,
            selected_port_idx: 0,
            baud_text: "115200".into(),
            data_bits: 8,
            parity_idx: 0,
            stop_bits_idx: 0,
            rts_enabled: false,
            dtr_enabled: false,
            cts_state: false,
            dsr_state: false,
            last_signal_poll: Instant::now(),
            rx_show_hex: false,
            rx_show_timestamp: true,
            rx_auto_scroll: true,
            rx_timeout_ms: 20,
            feed_live_wave: true,
            tx_input: "AT".into(),
            tx_is_hex: false,
            tx_line_ending_idx: 3, // CRLF
            serial_status,
            serial_status_is_err: false,
            serial_backend: None,
            bg_session: None,
            ui_notice_rx: None,
            rx_entries: VecDeque::with_capacity(2000),
            total_rx_bytes: 0,
            total_tx_bytes: 0,
            session_gen: 0,
            terminal: SpikeTerminalWidget::new(),
            wave_use_live: false,
            wave_decoder_60k,
            wave_decoder_live,
            wave_state,
            wave_last_png_ms: None,
            wave_last_png_path: None,
            stress_1mibs_active: false,
            stress_last_tick: Instant::now(),
            frame_times_ms: VecDeque::with_capacity(120),
            last_frame_instant: Instant::now(),
            bench_phase,
            bench_phase_start: Instant::now(),
            bench_wave_frame_ms: Vec::with_capacity(512),
            bench_stream_frames: 0,
            bench_stream_bytes: 0,
            bench_png_ms: 0.0,
        }
    }

    fn renderer_name() -> &'static str {
        #[cfg(all(feature = "wgpu-renderer", not(feature = "glow-renderer")))]
        {
            "wgpu"
        }
        #[cfg(all(feature = "glow-renderer", not(feature = "wgpu-renderer")))]
        {
            "glow"
        }
        #[cfg(all(feature = "glow-renderer", feature = "wgpu-renderer"))]
        {
            "glow+wgpu"
        }
        #[cfg(not(any(feature = "glow-renderer", feature = "wgpu-renderer")))]
        {
            "none"
        }
    }

    fn sync_dwm_colors(&mut self) {
        #[cfg(windows)]
        if self.hwnd_raw != 0 {
            let bg = self.palette.get(0);
            let bd = self.palette.get(12);
            let (d, b) = dwm::apply_theme_attributes(
                self.hwnd_raw,
                [bg.r, bg.g, bg.b],
                [bd.r, bd.g, bd.b, bd.a],
            );
            self.dwm_dark_ok = d;
            self.dwm_border_ok = b;
        }
    }

    fn current_line_params(&self) -> Result<SerialLineParams, String> {
        let baud = self
            .baud_text
            .trim()
            .parse::<u32>()
            .map_err(|_| "波特率必须为正整数（50..=12,000,000）".to_string())?;
        let params = SerialLineParams {
            baud_rate: baud,
            data_bits: self.data_bits,
            parity: SerialParity::from_index(self.parity_idx as i64),
            stop_bits: SerialStopBits::from_index(self.stop_bits_idx as i64),
        };
        validate_serial_line_params(params).map_err(|e| e.to_string())?;
        Ok(params)
    }

    fn apply_live_serial_params(&mut self) {
        let Some(ref backend) = self.serial_backend else {
            return;
        };
        match self.current_line_params() {
            Ok(params) => match backend.update_parameters(params) {
                Ok(()) => {
                    self.serial_status = format!(
                        "已在线更新参数: {} {}-{}-{}",
                        params.baud_rate,
                        params.data_bits,
                        params.parity.label(),
                        params.stop_bits.label()
                    );
                    self.serial_status_is_err = false;
                }
                Err(err) => {
                    // Sync UI controls back to the rolled-back active config!
                    if let Some(cfg) = backend.current_config() {
                        self.baud_text = cfg.params.baud_rate.to_string();
                        self.data_bits = cfg.params.data_bits;
                        self.parity_idx = cfg.params.parity.to_index() as usize;
                        self.stop_bits_idx = cfg.params.stop_bits.to_index() as usize;
                    }
                    self.serial_status = err.to_string();
                    self.serial_status_is_err = true;
                }
            },
            Err(msg) => {
                if let Some(cfg) = backend.current_config() {
                    self.baud_text = cfg.params.baud_rate.to_string();
                    self.data_bits = cfg.params.data_bits;
                    self.parity_idx = cfg.params.parity.to_index() as usize;
                    self.stop_bits_idx = cfg.params.stop_bits.to_index() as usize;
                }
                self.serial_status = msg;
                self.serial_status_is_err = true;
            }
        }
    }

    fn connect_selected_serial(&mut self, ctx: &Context) {
        let Some(port) = self.ports.get(self.selected_port_idx).cloned() else {
            self.serial_status = "未发现可用 COM 口，请插好串口后点击刷新".into();
            self.serial_status_is_err = true;
            return;
        };
        let params = match self.current_line_params() {
            Ok(p) => p,
            Err(msg) => {
                self.serial_status = msg;
                self.serial_status_is_err = true;
                return;
            }
        };

        let cfg = SerialPortConfig {
            port_name: port.port_name.clone(),
            params,
        };
        self.session_gen += 1;
        let key = SessionKey {
            id: 1,
            generation: self.session_gen,
        };

        let (ev_tx, ev_rx) = bounded::<SessionEvent>(4096);
        let (ui_tx, ui_rx) = bounded::<SessionFrameNotice>(2048);
        let backend = Arc::new(SerialBackend::new(ev_tx));

        match backend.open(key, cfg) {
            Ok(()) => {
                let _ = backend.set_rts(self.rts_enabled);
                let _ = backend.set_dtr(self.dtr_enabled);
                let wake_ctx = ctx.clone();
                let wakeup: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                    wake_ctx.request_repaint();
                });
                let sess = BackgroundSession::spawn_with_wakeup(
                    key,
                    Arc::clone(&backend) as Arc<dyn BusBackend>,
                    ev_rx,
                    ui_tx,
                    self.rx_timeout_ms,
                    Some(wakeup),
                );
                self.wave_decoder_live = UartWaveDecoder::new(params.baud_rate, 60_000);
                self.serial_backend = Some(backend);
                self.bg_session = Some(sess);
                self.ui_notice_rx = Some(ui_rx);
                self.serial_status = format!(
                    "已连接 {} · {} {}-{}-{}",
                    port.port_name,
                    params.baud_rate,
                    params.data_bits,
                    params.parity.label(),
                    params.stop_bits.label()
                );
                self.serial_status_is_err = false;
                ctx.request_repaint();
            }
            Err(err) => {
                self.serial_status = format!("连接失败: {err}");
                self.serial_status_is_err = true;
            }
        }
    }

    fn disconnect_serial(&mut self) {
        if let Some(s) = self.bg_session.take() {
            let _ = s.shutdown();
        }
        if let Some(b) = self.serial_backend.take() {
            b.close();
        }
        self.ui_notice_rx = None;
        self.cts_state = false;
        self.dsr_state = false;
        self.serial_status = "已断开".into();
        self.serial_status_is_err = false;
    }

    fn send_serial_payload(&mut self, bytes: &[u8], label: &str) {
        if let Some(ref sess) = self.bg_session {
            if sess.send_command(SessionCommand::SendManual {
                data: Bytes::copy_from_slice(bytes),
                label: label.to_string(),
            }) {
                self.total_tx_bytes += bytes.len() as u64;
            }
        } else {
            self.serial_status = "请先点击左侧「连接串口」再发送数据".into();
            self.serial_status_is_err = true;
        }
    }

    fn draw_title_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let bar_h = 40.0;
        let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));

        ui.set_height(bar_h);
        ui.horizontal_centered(|ui| {
            // 1. Left brand pill
            Frame::new()
                .fill(self.palette.color32(23)) // Accent
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(6, 2))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("ST")
                            .strong()
                            .color(self.palette.color32(24)),
                    );
                });
            ui.label(RichText::new("Serial Tool").strong().size(14.0));
            ui.label(
                RichText::new(format!(
                    "v{} Spike · {}",
                    env!("CARGO_PKG_VERSION"),
                    Self::renderer_name()
                ))
                .color(self.palette.color32(22))
                .size(12.0),
            );

            ui.add_space(12.0);

            // 2. Center segmented tab bar (v1.8.5 pill trough style)
            Frame::new()
                .fill(self.palette.color32(17)) // SegBg
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        for (tab, label) in [
                            (SpikeTab::Serial, "1. 串口调试"),
                            (SpikeTab::Terminal, "2. 终端 / IME"),
                            (SpikeTab::Waveform, "3. 60K 波形 / PNG"),
                            (SpikeTab::Palette52, "4. 52 项调色"),
                        ] {
                            let active = self.active_tab == tab;
                            let fill = if active {
                                self.palette.color32(18) // SegActive
                            } else {
                                Color32::TRANSPARENT
                            };
                            let text_col = if active {
                                self.palette.color32(21) // Text
                            } else {
                                self.palette.color32(22) // Muted
                            };
                            let btn = egui::Button::new(RichText::new(label).color(text_col))
                                .fill(fill)
                                .stroke(if active {
                                    Stroke::new(1.0, self.palette.color32(12))
                                } else {
                                    Stroke::NONE
                                })
                                .corner_radius(CornerRadius::same(6));
                            if ui.add(btn).clicked() {
                                self.active_tab = tab;
                            }
                        }
                    });
                });

            // 3. Dedicated drag spacer between tabs and right window controls (NEVER overlaps buttons!)
            let right_controls_w = 132.0;
            let drag_w = (ui.available_width() - right_controls_w).max(16.0);
            let (drag_rect, drag_resp) =
                ui.allocate_exact_size(Vec2::new(drag_w, bar_h - 4.0), Sense::click_and_drag());
            if drag_resp.drag_started() {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            if drag_resp.double_clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_max));
            }
            let _ = drag_rect;

            // 4. Right vector-drawn window buttons (zero tofu glyphs, Snap Layouts HTMAXBUTTON)
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;

                let close_resp = draw_window_ctrl_btn(
                    ui,
                    WinBtnKind::Close,
                    self.palette.color32(21),
                    self.palette.color32(44),
                    Color32::WHITE,
                );
                if close_resp.clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }

                let max_resp = draw_window_ctrl_btn(
                    ui,
                    if is_max {
                        WinBtnKind::Restore
                    } else {
                        WinBtnKind::Maximize
                    },
                    self.palette.color32(21),
                    self.palette.color32(27),
                    self.palette.color32(21),
                );
                if max_resp.clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_max));
                }
                #[cfg(windows)]
                {
                    let ppp = ctx.pixels_per_point();
                    let r = max_resp.rect;
                    self.hook_state.set_max_button_client_rect(
                        (r.left() * ppp).round() as i32,
                        (r.top() * ppp).round() as i32,
                        (r.right() * ppp).round() as i32,
                        (r.bottom() * ppp).round() as i32,
                    );
                }

                let min_resp = draw_window_ctrl_btn(
                    ui,
                    WinBtnKind::Minimize,
                    self.palette.color32(21),
                    self.palette.color32(27),
                    self.palette.color32(21),
                );
                if min_resp.clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                }
            });
        });
    }

    fn draw_serial_tab(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let connected = self.serial_backend.is_some();

        // Left sidebar (v1.8.5 card stack: Connection, Signals, RX settings)
        Panel::left("serial_sidebar")
            .resizable(false)
            .exact_size(304.0)
            .frame(
                Frame::new()
                    .fill(self.palette.color32(0)) // MainBg
                    .inner_margin(Margin {
                        left: 0,
                        right: 10,
                        top: 0,
                        bottom: 0,
                    }),
            )
            .show(ui, |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    // Card 1: Connection config
                    self.palette.card_frame().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("串口连接").strong().size(14.0));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("刷新").clicked() {
                                    self.ports = serialtool_platform::enumerate_serial_ports();
                                    if self.selected_port_idx >= self.ports.len() {
                                        self.selected_port_idx = 0;
                                    }
                                }
                            });
                        });
                        ui.add_space(4.0);

                        let selected_port_text = self
                            .ports
                            .get(self.selected_port_idx)
                            .map_or("（未检出串口）", |p| p.display_name.as_str());
                        egui::ComboBox::from_id_salt("port_combo")
                            .width(ui.available_width())
                            .selected_text(selected_port_text)
                            .show_ui(ui, |ui| {
                                for (idx, p) in self.ports.iter().enumerate() {
                                    ui.selectable_value(
                                        &mut self.selected_port_idx,
                                        idx,
                                        &p.display_name,
                                    );
                                }
                            });

                        ui.add_space(6.0);

                        let mut params_changed = false;
                        egui::Grid::new("serial_params_grid")
                            .num_columns(2)
                            .spacing([8.0, 6.0])
                            .show(ui, |ui| {
                                ui.label(RichText::new("波特率").color(self.palette.color32(22)));
                                ui.horizontal(|ui| {
                                    let baud_edit = ui.add(
                                        egui::TextEdit::singleline(&mut self.baud_text)
                                            .desired_width(92.0),
                                    );
                                    if baud_edit.lost_focus()
                                        && ui.input(|i| i.key_pressed(Key::Enter))
                                    {
                                        params_changed = true;
                                    }
                                    egui::ComboBox::from_id_salt("baud_preset_combo")
                                        .width(74.0)
                                        .selected_text("常用")
                                        .show_ui(ui, |ui| {
                                            for &b in COMMON_BAUDS {
                                                if ui
                                                    .selectable_label(self.baud_text == b, b)
                                                    .clicked()
                                                {
                                                    self.baud_text = b.to_string();
                                                    params_changed = true;
                                                }
                                            }
                                        });
                                });
                                ui.end_row();

                                ui.label(RichText::new("数据位").color(self.palette.color32(22)));
                                egui::ComboBox::from_id_salt("databits_combo")
                                    .width(174.0)
                                    .selected_text(format!("{} 位", self.data_bits))
                                    .show_ui(ui, |ui| {
                                        for db in 5..=8u8 {
                                            if ui
                                                .selectable_value(
                                                    &mut self.data_bits,
                                                    db,
                                                    format!("{db} 位"),
                                                )
                                                .changed()
                                            {
                                                params_changed = true;
                                            }
                                        }
                                    });
                                ui.end_row();

                                ui.label(RichText::new("校验位").color(self.palette.color32(22)));
                                egui::ComboBox::from_id_salt("parity_combo")
                                    .width(174.0)
                                    .selected_text(
                                        SerialParity::from_index(self.parity_idx as i64).label(),
                                    )
                                    .show_ui(ui, |ui| {
                                        for idx in 0..=4usize {
                                            if ui
                                                .selectable_value(
                                                    &mut self.parity_idx,
                                                    idx,
                                                    SerialParity::from_index(idx as i64).label(),
                                                )
                                                .changed()
                                            {
                                                params_changed = true;
                                            }
                                        }
                                    });
                                ui.end_row();

                                ui.label(RichText::new("停止位").color(self.palette.color32(22)));
                                egui::ComboBox::from_id_salt("stopbits_combo")
                                    .width(174.0)
                                    .selected_text(
                                        SerialStopBits::from_index(self.stop_bits_idx as i64)
                                            .label(),
                                    )
                                    .show_ui(ui, |ui| {
                                        for idx in 0..=2usize {
                                            if ui
                                                .selectable_value(
                                                    &mut self.stop_bits_idx,
                                                    idx,
                                                    SerialStopBits::from_index(idx as i64).label(),
                                                )
                                                .changed()
                                            {
                                                params_changed = true;
                                            }
                                        }
                                    });
                                ui.end_row();
                            });

                        if params_changed && connected {
                            self.apply_live_serial_params();
                        }

                        ui.add_space(8.0);
                        let (btn_label, btn_fill) = if connected {
                            ("断开连接", self.palette.color32(44)) // Err red
                        } else {
                            ("连接串口", self.palette.color32(23)) // Accent blue
                        };
                        let main_btn = egui::Button::new(
                            RichText::new(btn_label)
                                .strong()
                                .color(self.palette.color32(24)),
                        )
                        .fill(btn_fill)
                        .corner_radius(CornerRadius::same(8));
                        if ui
                            .add_sized([ui.available_width(), 34.0], main_btn)
                            .clicked()
                        {
                            if connected {
                                self.disconnect_serial();
                            } else {
                                self.connect_selected_serial(&ctx);
                            }
                        }

                        ui.add_space(6.0);
                        let status_bg = if self.serial_status_is_err {
                            self.palette.color32(35) // DangerBgHex
                        } else if connected {
                            self.palette.color32(34) // OkBgHex
                        } else {
                            self.palette.color32(8) // SubCard
                        };
                        let status_fg = if self.serial_status_is_err {
                            self.palette.color32(44)
                        } else if connected {
                            self.palette.color32(42)
                        } else {
                            self.palette.color32(22)
                        };
                        Frame::new()
                            .fill(status_bg)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(&self.serial_status).color(status_fg));
                            });
                    });

                    ui.add_space(8.0);

                    // Card 2: Pin Signals (RTS / DTR / CTS / DSR)
                    self.palette.card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("信号引脚").strong().size(14.0));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.checkbox(&mut self.rts_enabled, "RTS").changed()
                                && let Some(ref b) = self.serial_backend
                                && let Err(e) = b.set_rts(self.rts_enabled)
                            {
                                self.serial_status = e.to_string();
                                self.serial_status_is_err = true;
                            }
                            if ui.checkbox(&mut self.dtr_enabled, "DTR").changed()
                                && let Some(ref b) = self.serial_backend
                                && let Err(e) = b.set_dtr(self.dtr_enabled)
                            {
                                self.serial_status = e.to_string();
                                self.serial_status_is_err = true;
                            }
                            ui.separator();
                            let ok_col = self.palette.color32(42);
                            let off_col = self.palette.color32(22);
                            ui.label(
                                RichText::new("● CTS")
                                    .color(if self.cts_state { ok_col } else { off_col }),
                            );
                            ui.label(
                                RichText::new("● DSR")
                                    .color(if self.dsr_state { ok_col } else { off_col }),
                            );
                        });
                    });

                    ui.add_space(8.0);

                    // Card 3: RX Display & Timeout Framing
                    self.palette.card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("接收与分帧").strong().size(14.0));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut self.rx_show_hex, false, "文本显示");
                            ui.selectable_value(&mut self.rx_show_hex, true, "HEX 显示");
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.rx_show_timestamp, "时间戳");
                            ui.checkbox(&mut self.rx_auto_scroll, "自动滚底");
                        });
                        ui.checkbox(&mut self.feed_live_wave, "同步至「波形视图」实时绘制");
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("分帧超时").color(self.palette.color32(22)));
                            let dv = ui.add(
                                egui::DragValue::new(&mut self.rx_timeout_ms)
                                    .range(0..=5000)
                                    .suffix(" ms"),
                            );
                            if dv.changed()
                                && let Some(ref sess) = self.bg_session
                            {
                                sess.send_command(SessionCommand::SetRxTimeoutMs(
                                    self.rx_timeout_ms,
                                ));
                            }
                        });
                    });
                });
            });

        // Right main RX + TX stack
        egui::CentralPanel::default()
            .frame(Frame::new().fill(self.palette.color32(0)))
            .show(ui, |ui| {
                let total_h = ui.available_height();
                let composer_h = 136.0;
                let rx_card_h = (total_h - composer_h - 10.0).max(160.0);

                // RX Card
                self.palette.card_frame().show(ui, |ui| {
                    ui.set_min_height(rx_card_h - 24.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("实时收发数据区").strong().size(14.0));
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!("RX {} B", self.total_rx_bytes))
                                .color(self.palette.color32(38))
                                .monospace(),
                        );
                        ui.label(
                            RichText::new(format!("TX {} B", self.total_tx_bytes))
                                .color(self.palette.color32(37))
                                .monospace(),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("清空").clicked() {
                                self.rx_entries.clear();
                                self.total_rx_bytes = 0;
                                self.total_tx_bytes = 0;
                            }
                            if ui.button("复制全部").clicked() {
                                let mut all = String::new();
                                for e in &self.rx_entries {
                                    let body = if self.rx_show_hex {
                                        format_hex(&e.bytes)
                                    } else {
                                        String::from_utf8_lossy(&e.bytes).into_owned()
                                    };
                                    all.push_str(&format!("[{}] {} {}\n", e.time_str, e.label, body));
                                }
                                ui.ctx().copy_text(all);
                            }
                        });
                    });
                    ui.separator();

                    let scroll_h = (rx_card_h - 68.0).max(110.0);
                    let rx_col = self.palette.color32(38); // Rx
                    let tx_col = self.palette.color32(37); // Tx
                    let muted_col = self.palette.color32(22);

                    ScrollArea::vertical()
                        .id_salt("rx_scroll_area")
                        .max_height(scroll_h)
                        .auto_shrink([false, false])
                        .stick_to_bottom(self.rx_auto_scroll)
                        .show(ui, |ui| {
                            if self.rx_entries.is_empty() {
                                ui.add_space(16.0);
                                ui.label(
                                    RichText::new(
                                        "暂无收发数据。点击左侧「连接串口」，再点下方「发送」或「发 AT」即可实测串口收发。",
                                    )
                                    .color(muted_col),
                                );
                            }
                            for entry in &self.rx_entries {
                                let color = if entry.is_tx { tx_col } else { rx_col };
                                let content = if self.rx_show_hex {
                                    format_hex(&entry.bytes)
                                } else {
                                    String::from_utf8_lossy(&entry.bytes)
                                        .replace('\r', "\\r")
                                        .replace('\n', "\\n")
                                };
                                ui.horizontal_wrapped(|ui| {
                                    if self.rx_show_timestamp {
                                        ui.label(
                                            RichText::new(format!("[{}]", entry.time_str))
                                                .monospace()
                                                .color(muted_col),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(format!(
                                            "#{} {} [{}B]",
                                            entry.seq,
                                            entry.label,
                                            entry.bytes.len()
                                        ))
                                        .monospace()
                                        .strong()
                                        .color(color),
                                    );
                                    ui.label(RichText::new(content).monospace().color(color));
                                });
                            }
                        });
                });

                ui.add_space(8.0);

                // TX Composer Card
                self.palette.card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("发送区").strong().size(14.0));
                        ui.separator();
                        ui.selectable_value(&mut self.tx_is_hex, false, "文本发送");
                        ui.selectable_value(&mut self.tx_is_hex, true, "HEX 发送");
                        ui.separator();
                        ui.label(RichText::new("行尾:").color(self.palette.color32(22)));
                        egui::ComboBox::from_id_salt("line_ending_combo")
                            .width(104.0)
                            .selected_text(
                                TxLineEnding::from_index(self.tx_line_ending_idx as i64).label(),
                            )
                            .show_ui(ui, |ui| {
                                for idx in 0..=3usize {
                                    ui.selectable_value(
                                        &mut self.tx_line_ending_idx,
                                        idx,
                                        TxLineEnding::from_index(idx as i64).label(),
                                    );
                                }
                            });
                        ui.separator();
                        if ui.small_button("快捷发 AT+CRLF").clicked() {
                            let bytes =
                                build_tx_payload("AT", false, TxLineEnding::CrLf).unwrap();
                            self.send_serial_payload(&bytes, "TX");
                        }
                        if ui.small_button("快捷发 HEX 41 54").clicked() {
                            let bytes =
                                build_tx_payload("41 54", true, TxLineEnding::None).unwrap();
                            self.send_serial_payload(&bytes, "TX");
                        }
                    });

                    ui.add_space(6.0);

                    let preview = build_tx_payload(
                        &self.tx_input,
                        self.tx_is_hex,
                        TxLineEnding::from_index(self.tx_line_ending_idx as i64),
                    );

                    ui.horizontal(|ui| {
                        let input_w = (ui.available_width() - 104.0).max(160.0);
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.tx_input)
                                .font(egui::TextStyle::Monospace)
                                .desired_width(input_w)
                                .hint_text(if self.tx_is_hex {
                                    "输入 HEX 字节，例如 41 54 0D 0A"
                                } else {
                                    "输入待发送文本，按回车发送"
                                }),
                        );
                        let enter_send =
                            resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

                        let send_btn = egui::Button::new(
                            RichText::new("发送")
                                .strong()
                                .color(self.palette.color32(24)),
                        )
                        .fill(self.palette.color32(23))
                        .min_size(Vec2::new(88.0, 30.0));
                        let clicked = ui.add_enabled(preview.is_ok(), send_btn).clicked();

                        if (clicked || enter_send)
                            && let Ok(ref wire) = preview
                            && !wire.is_empty()
                        {
                            self.send_serial_payload(wire, "TX");
                            if enter_send {
                                resp.request_focus();
                            }
                        }
                    });

                    ui.add_space(4.0);
                    match &preview {
                        Ok(bytes) => {
                            ui.label(
                                RichText::new(format!(
                                    "实际出线 ({} B): {}",
                                    bytes.len(),
                                    format_hex(bytes)
                                ))
                                .monospace()
                                .color(self.palette.color32(22)),
                            );
                        }
                        Err(err) => {
                            ui.label(RichText::new(err.to_string()).color(self.palette.color32(44)));
                        }
                    }
                });
            });
    }

    fn draw_waveform_tab(&mut self, ui: &mut Ui) {
        let active_dec = if self.wave_use_live {
            &self.wave_decoder_live
        } else {
            &self.wave_decoder_60k
        };

        self.palette.card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(!self.wave_use_live, "60,000 点压测波形")
                    .clicked()
                {
                    self.wave_use_live = false;
                    self.wave_state.fit_to_decoder(&self.wave_decoder_60k);
                }
                if ui
                    .selectable_label(
                        self.wave_use_live,
                        format!("实时串口波形 ({} 点)", self.wave_decoder_live.points.len()),
                    )
                    .clicked()
                {
                    self.wave_use_live = true;
                    self.wave_state.fit_to_decoder(&self.wave_decoder_live);
                }
                ui.separator();
                ui.label(format!(
                    "点数: {} · 字节标注: {}",
                    active_dec.points.len(),
                    active_dec.annotations.len()
                ));
                if ui.button("重置视图").clicked() {
                    if self.wave_use_live {
                        self.wave_state.fit_to_decoder(&self.wave_decoder_live);
                    } else {
                        self.wave_state.fit_to_decoder(&self.wave_decoder_60k);
                    }
                }
                if ui.button("导出 2× PNG (tiny-skia)").clicked() {
                    let out = std::env::temp_dir().join("serialtool_spike_wave60k.png");
                    let dec_ref = if self.wave_use_live {
                        &self.wave_decoder_live
                    } else {
                        &self.wave_decoder_60k
                    };
                    if let Ok(ms) = export_waveform_png(
                        dec_ref,
                        self.wave_state.t_min,
                        self.wave_state.t_max,
                        1920,
                        640,
                        &out,
                    ) {
                        self.wave_last_png_ms = Some(ms);
                        self.wave_last_png_path = Some(out);
                    }
                }
                ui.checkbox(&mut self.stress_1mibs_active, "模拟 1 MiB/s 终端压测流");
                if let Some(ms) = self.wave_last_png_ms {
                    ui.label(
                        RichText::new(format!("PNG 已导出 ({ms:.1} ms)"))
                            .color(self.palette.color32(42)),
                    );
                }
            });
        });

        ui.add_space(8.0);

        self.palette.card_frame().show(ui, |ui| {
            let dec_ref = if self.wave_use_live {
                &self.wave_decoder_live
            } else {
                &self.wave_decoder_60k
            };
            draw_waveform_canvas(
                ui,
                dec_ref,
                &mut self.wave_state,
                self.palette.color32(45), // WaveRxHex
                self.palette.color32(8),  // SubCard
                self.palette.color32(14), // Separator
                (ui.available_height() - 16.0).max(220.0),
            );
        });
    }

    fn draw_palette_tab(&mut self, ui: &mut Ui) {
        self.palette.card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("6 套内置预设:").strong());
                for preset in builtin_presets() {
                    let selected = self.palette.active_preset == preset.name;
                    let btn = egui::Button::new(preset.name)
                        .fill(if selected {
                            self.palette.color32(26) // TintBg
                        } else {
                            self.palette.color32(11) // ButtonBg
                        })
                        .stroke(Stroke::new(
                            if selected { 1.5 } else { 1.0 },
                            if selected {
                                self.palette.color32(23)
                            } else {
                                self.palette.color32(13)
                            },
                        ));
                    if ui.add(btn).clicked() {
                        self.palette.apply_preset(preset.name);
                        self.palette.apply_to_ctx(ui.ctx());
                        self.sync_dwm_colors();
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("恢复当前预设全部默认色").clicked() {
                        let name = self.palette.active_preset.clone();
                        self.palette.apply_preset(&name);
                        self.palette.apply_to_ctx(ui.ctx());
                        self.sync_dwm_colors();
                    }
                });
            });

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("6 大分类 (合计 52 项独立可调):").color(self.palette.color32(22)));
                for (idx, cat) in PALETTE_CATEGORIES.iter().enumerate() {
                    let count = serialtool_ui::palette::TOKEN_SPECS
                        .iter()
                        .filter(|t| t.category == *cat)
                        .count();
                    if ui
                        .selectable_label(
                            self.palette_category_idx == idx,
                            format!("{} ({count})", cat.label()),
                        )
                        .clicked()
                    {
                        self.palette_category_idx = idx;
                    }
                }
            });
        });

        ui.add_space(8.0);

        let active_cat = PALETTE_CATEGORIES[self.palette_category_idx];
        let mut changed = false;

        self.palette.card_frame().show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("palette_52_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        let items: Vec<_> = serialtool_ui::palette::TOKEN_SPECS
                            .iter()
                            .filter(|t| t.category == active_cat)
                            .collect();
                        for (i, spec) in items.iter().enumerate() {
                            self.palette.subcard_frame().show(ui, |ui| {
                                ui.set_min_width(360.0);
                                ui.horizontal(|ui| {
                                    let c = self.palette.colors[spec.index];
                                    let mut srgba = [c.r, c.g, c.b, c.a];
                                    if ui
                                        .color_edit_button_srgba_unmultiplied(&mut srgba)
                                        .changed()
                                    {
                                        self.palette.colors[spec.index] =
                                            serialtool_ui::ARGBColor::argb(
                                                srgba[3], srgba[0], srgba[1], srgba[2],
                                            );
                                        changed = true;
                                    }
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(spec.label).strong());
                                        ui.label(
                                            RichText::new(format!(
                                                "{} · {}",
                                                spec.json_key,
                                                self.palette.colors[spec.index].to_hex()
                                            ))
                                            .monospace()
                                            .size(11.5)
                                            .color(self.palette.color32(22)),
                                        );
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.small_button("恢复").clicked() {
                                            self.palette.reset_token(spec.index);
                                            changed = true;
                                        }
                                    });
                                });
                            });
                            if i % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    });
            });
        });

        if changed {
            self.palette.apply_to_ctx(ui.ctx());
            self.sync_dwm_colors();
        }
    }

    fn advance_automated_bench(&mut self, ctx: &Context) {
        match self.bench_phase {
            BenchPhase::None | BenchPhase::Done => {}
            BenchPhase::Wave60k => {
                let elapsed = self.bench_phase_start.elapsed().as_secs_f64();
                if let Some(&ms) = self.frame_times_ms.back() {
                    self.bench_wave_frame_ms.push(ms);
                }
                let span = (self.wave_state.t_max - self.wave_state.t_min).max(1e-4);
                let shift = (elapsed * 0.002).sin() * span * 0.01;
                self.wave_state.t_min += shift;
                self.wave_state.t_max += shift;
                ctx.request_repaint();

                if elapsed >= 2.5 && self.bench_wave_frame_ms.len() >= 60 {
                    let png_out = std::env::temp_dir().join("st_spike_bench_60k.png");
                    self.bench_png_ms = export_waveform_png(
                        &self.wave_decoder_60k,
                        self.wave_state.t_min,
                        self.wave_state.t_max,
                        1920,
                        640,
                        &png_out,
                    )
                    .unwrap_or(-1.0);
                    let _ = std::fs::remove_file(&png_out);

                    self.active_tab = SpikeTab::Terminal;
                    self.bench_phase = BenchPhase::Stream1Mib;
                    self.bench_phase_start = Instant::now();
                }
            }
            BenchPhase::Stream1Mib => {
                let elapsed = self.bench_phase_start.elapsed().as_secs_f64();
                let target_bytes = (elapsed * 1_048_576.0) as u64;
                if target_bytes > self.bench_stream_bytes {
                    let delta = (target_bytes - self.bench_stream_bytes).min(65_536) as usize;
                    let line = "[1MiB/s STREAM] 0123456789 ABCDEFGH 中文混排校验\r\n".as_bytes();
                    let mut buf = Vec::with_capacity(delta);
                    while buf.len() < delta {
                        let rem = (delta - buf.len()).min(line.len());
                        buf.extend_from_slice(&line[..rem]);
                    }
                    self.terminal.enqueue_display_bytes(Bytes::from(buf));
                    self.bench_stream_bytes += delta as u64;
                }
                self.bench_stream_frames += 1;
                ctx.request_repaint();

                if elapsed >= 3.0 {
                    self.write_bench_report();
                    self.bench_phase = BenchPhase::Done;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
    }

    fn write_bench_report(&self) {
        let Some(ref out_path) = self.startup_args.bench_ui_output else {
            return;
        };
        let mut sorted = self.bench_wave_frame_ms.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let p95 = percentile(&sorted, 0.95);
        let p99 = percentile(&sorted, 0.99);
        let wave_total_sec: f64 = self.bench_wave_frame_ms.iter().sum::<f64>() / 1000.0;
        let wave_fps = if wave_total_sec > 0.0 {
            self.bench_wave_frame_ms.len() as f64 / wave_total_sec
        } else {
            0.0
        };
        let stream_sec = self.bench_phase_start.elapsed().as_secs_f64().max(0.001);
        let report = UiBenchReport {
            renderer: Self::renderer_name().to_string(),
            cold_start_first_frame_ms: self.cold_start_ms,
            idle_working_set_mib: self.idle_ws_mib,
            idle_private_mib: self.idle_priv_mib,
            wave_60k_frames: self.bench_wave_frame_ms.len(),
            wave_60k_fps: wave_fps,
            wave_60k_frame_p95_ms: p95,
            wave_60k_frame_p99_ms: p99,
            stream_1mibs_frames: self.bench_stream_frames,
            stream_1mibs_fps: self.bench_stream_frames as f64 / stream_sec,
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
        if let Ok(json) = serde_json::to_vec_pretty(&report) {
            let _ = std::fs::write(out_path, json);
        }
    }
}

impl eframe::App for SerialToolSpikeApp {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        let dt_ms = (now - self.last_frame_instant).as_secs_f64() * 1000.0;
        self.last_frame_instant = now;
        if self.first_frame_recorded {
            if self.frame_times_ms.len() >= 120 {
                self.frame_times_ms.pop_front();
            }
            self.frame_times_ms.push_back(dt_ms);
        }

        // Alt+1..4 view switching shortcuts
        ctx.input(|i| {
            if i.modifiers.alt {
                if i.key_pressed(Key::Num1) {
                    self.active_tab = SpikeTab::Serial;
                } else if i.key_pressed(Key::Num2) {
                    self.active_tab = SpikeTab::Terminal;
                } else if i.key_pressed(Key::Num3) {
                    self.active_tab = SpikeTab::Waveform;
                } else if i.key_pressed(Key::Num4) {
                    self.active_tab = SpikeTab::Palette52;
                }
            }
        });

        // Poll debounced WM_DEVICECHANGE & Snap Layouts maximize trigger
        #[cfg(windows)]
        {
            if let Some(seq) = self
                .hook_state
                .poll_debounced_device_change(self.last_device_change_seq)
            {
                self.last_device_change_seq = seq;
                self.ports = serialtool_platform::enumerate_serial_ports();
                if self.selected_port_idx >= self.ports.len() {
                    self.selected_port_idx = 0;
                }
            }
            if self.hook_state.take_maximize_requested() {
                let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_max));
            }
        }

        // Poll CTS/DSR pins every 250ms while connected
        if let Some(ref b) = self.serial_backend
            && self.last_signal_poll.elapsed() >= Duration::from_millis(250)
        {
            self.last_signal_poll = Instant::now();
            let (cts, dsr) = b.signals();
            self.cts_state = cts;
            self.dsr_state = dsr;
        }

        // Drain bounded background serial UI notices
        let mut received_any = false;
        if let Some(ref rx) = self.ui_notice_rx {
            let mut budget = 128usize;
            while budget > 0 {
                let Ok(n) = rx.try_recv() else { break };
                budget -= 1;
                received_any = true;
                if !n.is_tx {
                    self.total_rx_bytes += n.bytes.len() as u64;
                    if self.feed_live_wave {
                        let t = self.process_start.elapsed().as_secs_f64();
                        self.wave_decoder_live.append_bytes(t, &n.bytes);
                        if self.wave_use_live {
                            self.wave_state.fit_to_decoder(&self.wave_decoder_live);
                        }
                    }
                }
                if self.rx_entries.len() >= 2000 {
                    self.rx_entries.pop_front();
                }
                self.rx_entries.push_back(RxLogEntry {
                    seq: n.seq,
                    time_str: format_wall_hms_ms(),
                    is_tx: n.is_tx,
                    label: n.label,
                    bytes: n.bytes,
                });
            }
        }
        if received_any {
            ctx.request_repaint();
        }

        // Periodic lightweight heartbeat repaint while serial/terminal is active so pins & shell always stay fresh
        if self.serial_backend.is_some() || self.terminal.is_shell_running() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        // Optional interactive 1 MiB/s stress generator
        if self.stress_1mibs_active {
            let dt = self.stress_last_tick.elapsed().as_secs_f64();
            self.stress_last_tick = Instant::now();
            let n = (dt * 1_048_576.0).clamp(0.0, 65_536.0) as usize;
            if n > 0 {
                self.terminal
                    .enqueue_display_bytes(Bytes::from(vec![b'A'; n]));
            }
            ctx.request_repaint();
        }

        if self.terminal.pump_frame() {
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // Top Bar (40px, BarBg + bottom separator)
        Panel::top("spike_title_bar")
            .frame(
                Frame::new()
                    .fill(self.palette.color32(5)) // BarBg
                    .stroke(Stroke::new(1.0, self.palette.color32(14))) // Separator
                    .inner_margin(Margin::symmetric(12, 4)),
            )
            .show(ui, |ui| {
                self.draw_title_bar(ui);
            });

        // Bottom Status Bar (legible 11.5pt, BarBg + top separator)
        Panel::bottom("spike_status_bar")
            .frame(
                Frame::new()
                    .fill(self.palette.color32(5)) // BarBg
                    .stroke(Stroke::new(1.0, self.palette.color32(14)))
                    .inner_margin(Margin::symmetric(12, 5)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let mem = current_process_memory();
                    let muted = self.palette.color32(22);
                    ui.label(
                        RichText::new(format!(
                            "DPI {:.0}% · WS {:.1} MiB · 帧 {:.1} ms",
                            ctx.pixels_per_point() * 100.0,
                            mem.working_set_mib(),
                            self.frame_times_ms.back().copied().unwrap_or(0.0)
                        ))
                        .size(11.5)
                        .color(muted),
                    );
                    ui.separator();
                    ui.label(
                        RichText::new(format!(
                            "字体: {} + {}",
                            self.fonts_report
                                .mono_family
                                .as_deref()
                                .unwrap_or("Default"),
                            self.fonts_report
                                .ui_cjk_family
                                .as_deref()
                                .unwrap_or("Default"),
                        ))
                        .size(11.5)
                        .color(muted),
                    );
                    ui.separator();
                    ui.label(
                        RichText::new(format!(
                            "Win11 DWM={} · Subclass={}",
                            if self.dwm_rounded_ok && self.dwm_dark_ok {
                                "OK"
                            } else {
                                "Fallback"
                            },
                            if self.wndproc_installed { "OK" } else { "Off" },
                        ))
                        .size(11.5)
                        .color(muted),
                    );
                    #[cfg(windows)]
                    ui.label(
                        RichText::new(format!(
                            "· 热插拔={} · Snap={}",
                            self.hook_state.device_change_count(),
                            self.hook_state.snap_hittest_count()
                        ))
                        .size(11.5)
                        .color(muted),
                    );
                });
            });

        // Central view workspace
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(self.palette.color32(0)) // MainBg
                    .inner_margin(Margin::same(10)),
            )
            .show(ui, |ui| match self.active_tab {
                SpikeTab::Serial => self.draw_serial_tab(ui),
                SpikeTab::Terminal => self.terminal.ui(ui, &self.palette),
                SpikeTab::Waveform => self.draw_waveform_tab(ui),
                SpikeTab::Palette52 => self.draw_palette_tab(ui),
            });

        // First-frame confirmation gate (Section 3.3)
        if !self.first_frame_recorded {
            self.first_frame_recorded = true;
            self.cold_start_ms = self.process_start.elapsed().as_secs_f64() * 1000.0;
            let mem = current_process_memory();
            self.idle_ws_mib = mem.working_set_mib();
            self.idle_priv_mib = mem.private_mib();

            if let Some(ref mut guard) = self.migration_guard {
                let _ = guard.confirm_first_frame();
            } else if let Some(ref cf) = self.startup_args.confirm_file {
                let _ = std::fs::write(
                    cf,
                    format!(
                        "confirmed pid={} cold_start_ms={:.2} ws_mib={:.2}\n",
                        std::process::id(),
                        self.cold_start_ms,
                        self.idle_ws_mib
                    ),
                );
            }

            if self.startup_args.auto_exit_after_first_frame {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }

        self.advance_automated_bench(&ctx);
    }

    #[cfg(feature = "glow-renderer")]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.disconnect_serial();
        self.terminal.dispose_for_exit();
    }

    #[cfg(not(feature = "glow-renderer"))]
    fn on_exit(&mut self) {
        self.disconnect_serial();
        self.terminal.dispose_for_exit();
    }
}

#[derive(Clone, Copy)]
enum WinBtnKind {
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// Draw crisp vector-stroked native window control buttons (eliminates missing Unicode tofu boxes).
fn draw_window_ctrl_btn(
    ui: &mut Ui,
    kind: WinBtnKind,
    normal_fg: Color32,
    hover_bg: Color32,
    hover_fg: Color32,
) -> egui::Response {
    let size = Vec2::new(36.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();

    if hovered {
        painter.rect_filled(rect, CornerRadius::same(6), hover_bg);
    }
    let fg = if hovered { hover_fg } else { normal_fg };
    let stroke = Stroke::new(1.3, fg);
    let c = rect.center();

    match kind {
        WinBtnKind::Minimize => {
            painter.line_segment([Pos2::new(c.x - 5.0, c.y), Pos2::new(c.x + 5.0, c.y)], stroke);
        }
        WinBtnKind::Maximize => {
            let box_rect = Rect::from_center_size(c, Vec2::splat(9.5));
            painter.rect_stroke(box_rect, 1.0, stroke, egui::StrokeKind::Middle);
        }
        WinBtnKind::Restore => {
            let back = Rect::from_center_size(Pos2::new(c.x + 1.5, c.y - 1.5), Vec2::splat(7.5));
            let front = Rect::from_center_size(Pos2::new(c.x - 1.5, c.y + 1.5), Vec2::splat(7.5));
            painter.rect_stroke(back, 1.0, stroke, egui::StrokeKind::Middle);
            painter.rect_stroke(front, 1.0, stroke, egui::StrokeKind::Middle);
        }
        WinBtnKind::Close => {
            let r = 4.6;
            painter.line_segment(
                [Pos2::new(c.x - r, c.y - r), Pos2::new(c.x + r, c.y + r)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x + r, c.y - r), Pos2::new(c.x - r, c.y + r)],
                stroke,
            );
        }
    }
    resp
}

fn format_wall_hms_ms() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = dur.as_secs() % 86_400;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    let ms = dur.subsec_millis();
    format!("{h:02}:{m:02}:{s:02}.{ms:03}")
}

#[cfg(windows)]
fn extract_hwnd(cc: &eframe::CreationContext<'_>) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    cc.window_handle()
        .ok()
        .and_then(|h| match h.as_raw() {
            RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
            _ => None,
        })
        .unwrap_or(0)
}

fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * q).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}
