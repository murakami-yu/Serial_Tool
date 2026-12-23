//! Serial Tool v1.9.0 Spike application (`eframe::App::logic` + `ui`).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use bytes::Bytes;
use crossbeam_channel::{Receiver, bounded};
use egui::{Align, Color32, Context, Layout, Panel, RichText, ScrollArea, Ui, ViewportCommand};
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpikeTab {
    Serial,
    Terminal,
    Waveform,
    Palette52,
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
    selected_token_idx: usize,

    // Tab 1: Serial + Background Session
    ports: Vec<EnumeratedPort>,
    selected_port_idx: usize,
    baud_text: String,
    data_bits: u8,
    parity_idx: usize,
    stop_bits_idx: usize,
    tx_input: String,
    tx_is_hex: bool,
    tx_line_ending_idx: usize,
    serial_status: String,
    serial_backend: Option<Arc<SerialBackend>>,
    bg_session: Option<BackgroundSession>,
    ui_notice_rx: Option<Receiver<SessionFrameNotice>>,
    rx_lines: VecDeque<String>,
    session_gen: u64,

    // Tab 2: ConPTY + IME Terminal
    terminal: SpikeTerminalWidget,

    // Tab 3: 60K Waveform + PNG export
    wave_decoder: UartWaveDecoder,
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
        let wave_decoder = UartWaveDecoder::synthetic_60k(115_200);
        let mut wave_state = WaveformViewState::default();
        wave_state.fit_to_decoder(&wave_decoder);

        let bench_phase = if startup_args.bench_ui_output.is_some() {
            BenchPhase::Wave60k
        } else {
            BenchPhase::None
        };
        let active_tab = if bench_phase != BenchPhase::None {
            SpikeTab::Waveform
        } else {
            SpikeTab::Terminal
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
            selected_token_idx: 0,
            ports,
            selected_port_idx: 0,
            baud_text: "115200".into(),
            data_bits: 8,
            parity_idx: 0,
            stop_bits_idx: 0,
            tx_input: "AT".into(),
            tx_is_hex: false,
            tx_line_ending_idx: 3, // CRLF
            serial_status: "未连接".into(),
            serial_backend: None,
            bg_session: None,
            ui_notice_rx: None,
            rx_lines: VecDeque::with_capacity(2000),
            session_gen: 0,
            terminal: SpikeTerminalWidget::new(),
            wave_decoder,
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

    fn connect_selected_serial(&mut self) {
        let Some(port) = self.ports.get(self.selected_port_idx).cloned() else {
            self.serial_status = "未发现可用 COM 口".into();
            return;
        };
        let Ok(baud) = self.baud_text.trim().parse::<u32>() else {
            self.serial_status = "波特率输入非法".into();
            return;
        };
        let params = SerialLineParams {
            baud_rate: baud,
            data_bits: self.data_bits,
            parity: SerialParity::from_index(self.parity_idx as i64),
            stop_bits: SerialStopBits::from_index(self.stop_bits_idx as i64),
        };
        if let Err(err) = validate_serial_line_params(params) {
            self.serial_status = err.to_string();
            return;
        }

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
                let sess = BackgroundSession::spawn(
                    key,
                    Arc::clone(&backend) as Arc<dyn BusBackend>,
                    ev_rx,
                    ui_tx,
                    20,
                );
                self.serial_backend = Some(backend);
                self.bg_session = Some(sess);
                self.ui_notice_rx = Some(ui_rx);
                self.serial_status = format!("已连接 {} @ {} bps", port.port_name, baud);
            }
            Err(err) => {
                self.serial_status = format!("连接失败: {err}");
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
        self.serial_status = "已断开".into();
    }

    fn draw_title_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "Serial Tool v{} Spike [{}]",
                    env!("CARGO_PKG_VERSION"),
                    Self::renderer_name()
                ))
                .strong(),
            );
            ui.separator();

            for (tab, label) in [
                (SpikeTab::Serial, "1. 串口/后台"),
                (SpikeTab::Terminal, "2. 终端/IME"),
                (SpikeTab::Waveform, "3. 60K波形/PNG"),
                (SpikeTab::Palette52, "4. 52项调色"),
            ] {
                if ui.selectable_label(self.active_tab == tab, label).clicked() {
                    self.active_tab = tab;
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("✕").clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }

                let is_max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
                let max_btn = ui.button(if is_max { "❐" } else { "□" });
                if max_btn.clicked() {
                    ui.ctx()
                        .send_viewport_cmd(ViewportCommand::Maximized(!is_max));
                }
                #[cfg(windows)]
                {
                    let ppp = ui.ctx().pixels_per_point();
                    let r = max_btn.rect;
                    self.hook_state.set_max_button_client_rect(
                        (r.left() * ppp).round() as i32,
                        (r.top() * ppp).round() as i32,
                        (r.right() * ppp).round() as i32,
                        (r.bottom() * ppp).round() as i32,
                    );
                }

                if ui.button("—").clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
                }

                let mem = current_process_memory();
                ui.small(format!(
                    "DPI {:.0}% | WS {:.1} MiB | 帧 {:.1} ms",
                    ui.ctx().pixels_per_point() * 100.0,
                    mem.working_set_mib(),
                    self.frame_times_ms.back().copied().unwrap_or(0.0),
                ));
            });
        });

        // Allow dragging frameless window from titlebar background
        if ui.interact(ui.max_rect(), ui.scope_id().with("drag_title"), egui::Sense::drag()).drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
    }

    fn draw_serial_tab(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.button("刷新串口 (SetupAPI)").clicked() {
                self.ports = serialtool_platform::enumerate_serial_ports();
            }
            egui::ComboBox::from_label("端口")
                .selected_text(
                    self.ports
                        .get(self.selected_port_idx)
                        .map_or("（无串口）", |p| p.display_name.as_str()),
                )
                .show_ui(ui, |ui| {
                    for (idx, p) in self.ports.iter().enumerate() {
                        ui.selectable_value(&mut self.selected_port_idx, idx, &p.display_name);
                    }
                });
            ui.label("波特率:");
            ui.add(egui::TextEdit::singleline(&mut self.baud_text).desired_width(88.0));

            egui::ComboBox::from_label("数据位")
                .selected_text(self.data_bits.to_string())
                .show_ui(ui, |ui| {
                    for db in 5..=8u8 {
                        ui.selectable_value(&mut self.data_bits, db, db.to_string());
                    }
                });
            egui::ComboBox::from_label("校验")
                .selected_text(SerialParity::from_index(self.parity_idx as i64).label())
                .show_ui(ui, |ui| {
                    for idx in 0..=4usize {
                        ui.selectable_value(
                            &mut self.parity_idx,
                            idx,
                            SerialParity::from_index(idx as i64).label(),
                        );
                    }
                });
            egui::ComboBox::from_label("停止位")
                .selected_text(SerialStopBits::from_index(self.stop_bits_idx as i64).label())
                .show_ui(ui, |ui| {
                    for idx in 0..=2usize {
                        ui.selectable_value(
                            &mut self.stop_bits_idx,
                            idx,
                            SerialStopBits::from_index(idx as i64).label(),
                        );
                    }
                });

            if self.serial_backend.is_some() {
                if ui.button("断开").clicked() {
                    self.disconnect_serial();
                }
            } else if ui.button("连接").clicked() {
                self.connect_selected_serial();
            }
        });

        ui.label(format!("状态: {}", self.serial_status));
        ui.separator();

        // TX composer verifying v1.8.5 line ending indices (0=None, 1=LF, 2=CR, 3=CRLF)
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.tx_is_hex, "HEX");
            egui::ComboBox::from_label("行尾")
                .selected_text(TxLineEnding::from_index(self.tx_line_ending_idx as i64).label())
                .show_ui(ui, |ui| {
                    for idx in 0..=3usize {
                        ui.selectable_value(
                            &mut self.tx_line_ending_idx,
                            idx,
                            TxLineEnding::from_index(idx as i64).label(),
                        );
                    }
                });
            ui.text_edit_singleline(&mut self.tx_input);
            let preview = build_tx_payload(
                &self.tx_input,
                self.tx_is_hex,
                TxLineEnding::from_index(self.tx_line_ending_idx as i64),
            );
            match &preview {
                Ok(bytes) => {
                    ui.monospace(format!("出线 HEX: {}", format_hex(bytes)));
                    if ui.button("发送").clicked()
                        && let Some(ref sess) = self.bg_session
                    {
                        sess.send_command(SessionCommand::SendManual {
                            data: Bytes::copy_from_slice(bytes),
                            label: "TX".into(),
                        });
                    }
                }
                Err(e) => {
                    ui.colored_label(Color32::RED, e.to_string());
                }
            }
        });

        ui.separator();
        ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
            for line in &self.rx_lines {
                ui.monospace(line);
            }
        });
    }

    fn draw_waveform_tab(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(format!(
                "波形点数: {} | 字节标注: {}",
                self.wave_decoder.points.len(),
                self.wave_decoder.annotations.len()
            ));
            if ui.button("重置 60K 视图").clicked() {
                self.wave_state.fit_to_decoder(&self.wave_decoder);
            }
            if ui.button("导出 2x PNG (tiny-skia)").clicked() {
                let out = std::env::temp_dir().join("serialtool_spike_wave60k.png");
                if let Ok(ms) = export_waveform_png(
                    &self.wave_decoder,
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
                ui.label(format!("PNG 导出: {ms:.2} ms"));
            }
        });

        draw_waveform_canvas(
            ui,
            &self.wave_decoder,
            &mut self.wave_state,
            self.palette.color32(45), // WaveRxHex
            self.palette.color32(7),  // Panel
            self.palette.color32(14), // Separator
            (ui.available_height() - 32.0).max(200.0),
        );
    }

    fn draw_palette_tab(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("6 套预设:");
            for preset in builtin_presets() {
                let selected = self.palette.active_preset == preset.name;
                if ui.selectable_label(selected, preset.name).clicked() {
                    self.palette.apply_preset(preset.name);
                    self.palette.apply_to_ctx(ui.ctx());
                    self.sync_dwm_colors();
                }
            }
        });
        ui.separator();

        ui.horizontal(|ui| {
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

        let active_cat = PALETTE_CATEGORIES[self.palette_category_idx];
        let mut changed = false;
        ScrollArea::vertical().show(ui, |ui| {
            for spec in serialtool_ui::palette::TOKEN_SPECS
                .iter()
                .filter(|t| t.category == active_cat)
            {
                let c = self.palette.colors[spec.index];
                let mut srgba = [c.r, c.g, c.b, c.a];
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(
                            self.selected_token_idx == spec.index,
                            format!("{} ({})", spec.label, spec.json_key),
                        )
                        .clicked()
                    {
                        self.selected_token_idx = spec.index;
                    }
                    if ui
                        .color_edit_button_srgba_unmultiplied(&mut srgba)
                        .changed()
                    {
                        self.palette.colors[spec.index] =
                            serialtool_ui::ARGBColor::argb(srgba[3], srgba[0], srgba[1], srgba[2]);
                        changed = true;
                    }
                    ui.monospace(self.palette.colors[spec.index].to_hex());
                    if ui.small_button("恢复").clicked() {
                        self.palette.reset_token(spec.index);
                        changed = true;
                    }
                });
            }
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
                // Simulate continuous drag/zoom across the 60,000-point waveform for 2 seconds (~120+ frames)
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
                    // Measure tiny-skia PNG export once
                    let png_out = std::env::temp_dir().join("st_spike_bench_60k.png");
                    self.bench_png_ms = export_waveform_png(
                        &self.wave_decoder,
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
                // Feed 1 MiB/s synthetic chunks into terminal display pipeline for 3 seconds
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
        // Record frame interval
        let now = Instant::now();
        let dt_ms = (now - self.last_frame_instant).as_secs_f64() * 1000.0;
        self.last_frame_instant = now;
        if self.first_frame_recorded {
            if self.frame_times_ms.len() >= 120 {
                self.frame_times_ms.pop_front();
            }
            self.frame_times_ms.push_back(dt_ms);
        }

        // Poll debounced WM_DEVICECHANGE & Snap Layouts maximize trigger
        #[cfg(windows)]
        {
            if let Some(seq) = self
                .hook_state
                .poll_debounced_device_change(self.last_device_change_seq)
            {
                self.last_device_change_seq = seq;
                self.ports = serialtool_platform::enumerate_serial_ports();
            }
            if self.hook_state.take_maximize_requested() {
                let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_max));
            }
        }

        // Drain bounded background serial UI notices
        if let Some(ref rx) = self.ui_notice_rx {
            let mut budget = 64usize;
            while budget > 0 {
                let Ok(n) = rx.try_recv() else { break };
                budget -= 1;
                if self.rx_lines.len() >= 2000 {
                    self.rx_lines.pop_front();
                }
                self.rx_lines.push_back(format!(
                    "#{} {} [{}B] {}",
                    n.seq,
                    n.label,
                    n.bytes.len(),
                    format_hex(&n.bytes)
                ));
            }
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

        Panel::top("spike_title_bar").show(ui, |ui| {
            self.draw_title_bar(ui);
        });

        Panel::bottom("spike_status_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.small(format!(
                    "字体: Mono={:?} | UI-CJK={:?} | Term-CJK={:?} ({:.1}ms)",
                    self.fonts_report.mono_family,
                    self.fonts_report.ui_cjk_family,
                    self.fonts_report.terminal_cjk_family,
                    self.fonts_report.load_ms
                ));
                ui.separator();
                ui.small(format!(
                    "DWM(圆角={},深浅={},边框={}) | Subclass={}",
                    self.dwm_rounded_ok,
                    self.dwm_dark_ok,
                    self.dwm_border_ok,
                    self.wndproc_installed
                ));
                #[cfg(windows)]
                ui.small(format!(
                    "| WM_DEVICECHANGE={} | SnapHitTest={}",
                    self.hook_state.device_change_count(),
                    self.hook_state.snap_hittest_count()
                ));
            });
        });

        egui::CentralPanel::default().show(ui, |ui| match self.active_tab {
            SpikeTab::Serial => self.draw_serial_tab(ui),
            SpikeTab::Terminal => self.terminal.ui(ui, &self.palette),
            SpikeTab::Waveform => self.draw_waveform_tab(ui),
            SpikeTab::Palette52 => self.draw_palette_tab(ui),
        });

        // First-frame confirmation gate (Section 3.3: confirm ONLY after first frame succeeds!)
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
