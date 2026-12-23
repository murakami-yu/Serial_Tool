//! Intuitive v1.8.5-faithful `ChartView`:
//! - Tab 1: Stacked RX / TX UART 8N1 logic-analyzer oscilloscope with pixel-column Min-Max
//!   envelope decimation (60K+ points at 60+ FPS), zoomed START/D0..D7/STOP bit markers,
//!   decoded HEX/ASCII byte boxes, red FE (Framing Error) highlights, cursor-centered wheel zoom,
//!   drag pan, hover crosshair + click anchor (`Δt`, `1/Δt`), and clickable bottom RX/TX byte strips.
//! - Tab 2: Multi-channel protocol field real-time plot with template import, curve list table,
//!   hover/anchor Δy cursor, and `field_plots.json` persistence.
//! - High-DPI 2x offscreen `tiny-skia 0.11` + `png 0.17` PNG export & CSV export (`ChartExport`).

use std::fs::File;
use std::io::{self, BufWriter};
use std::path::Path;
use std::time::Instant;

use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Pos2, Rect, Response,
    RichText, ScrollArea, Sense, Shape, Stroke, Ui, Vec2, vec2,
};
use serialtool_core::config::{DEFAULT_PLOT_PALETTE, FieldPlotDto};
use serialtool_core::framing::{
    ChartExport, DecodedByte, FieldPlotConfig, FieldPlotEvaluator, FieldSeriesSnapshot,
    FrameTemplate, ParsedFrame, UartWaveDecoder, WaveEdge,
};
use tiny_skia::{Color, Paint, PathBuilder, Pixmap, Stroke as SkiaStroke, Transform};

use crate::palette::{ARGBColor, Palette52, idx};
use crate::performance::PerformanceProfile;
use crate::widgets::{
    BaudComboBoxState, VectorIcon, icon_button, inline_baud_combo, pill_badge, primary_button,
    segmented_control, subtle_button, tinted_button,
};

const WAVE_WINDOW_OPTIONS: &[(&str, f64)] = &[
    ("20 ms", 0.02),
    ("50 ms", 0.05),
    ("100 ms", 0.1),
    ("200 ms", 0.2),
    ("500 ms", 0.5),
    ("1 s", 1.0),
    ("5 s", 5.0),
];

const FIELD_WINDOW_OPTIONS: &[(&str, f64)] = &[
    ("10 s", 10.0),
    ("30 s", 30.0),
    ("60 s", 60.0),
    ("2 min", 120.0),
    ("5 min", 300.0),
    ("10 min", 600.0),
];

const MAX_RESULT_CHIPS: usize = 160;
const MAX_VISIBLE_ANNOTATED_BYTES: usize = 96;

/// Backwards-compatible Spike viewport state (still used by benchmarks & unit tests).
#[derive(Debug, Clone)]
pub struct WaveformViewState {
    pub t_min: f64,
    pub t_max: f64,
    pub auto_follow: bool,
}

impl Default for WaveformViewState {
    fn default() -> Self {
        Self {
            t_min: 0.0,
            t_max: 0.01,
            auto_follow: false,
        }
    }
}

impl WaveformViewState {
    pub fn fit_to_decoder(&mut self, dec: &UartWaveDecoder) {
        if let (Some(first), Some(last)) = (dec.points.first(), dec.points.last()) {
            self.t_min = first.time_sec;
            self.t_max = last.time_sec.max(first.time_sec + 1e-4);
        }
    }
}

/// Complete v1.8.5 ChartView state (Tab 1 UART Waveform + Tab 2 Multi-Channel Field Plot).
pub struct ChartViewState {
    pub active_tab: usize, // 0 = 时序图, 1 = 字段曲线
    pub show_help: bool,

    // --- Tab 1: UART 8N1 Logic-Analyzer Waveform ---
    pub wave_follow: bool,
    pub wave_window_sec: f64,
    pub wave_decode_baud: i32,
    pub wave_baud_combo: BaudComboBoxState,
    pub wave_hex_mode: bool,
    pub wave_t_min: f64,
    pub wave_t_max: f64,
    pub wave_anchor_sec: Option<f64>,
    pub wave_highlight_span: Option<(bool, f64, f64, Instant)>, // (is_rx, start, end, clicked_at)
    pub rx_edges: Vec<WaveEdge>,
    pub tx_edges: Vec<WaveEdge>,
    rx_prev_level: i32,
    tx_prev_level: i32,
    rx_next_sec: f64,
    tx_next_sec: f64,
    pub rx_decoded: Vec<DecodedByte>,
    pub tx_decoded: Vec<DecodedByte>,
    wave_start: Instant,
    wave_needs_decode: bool,

    // --- Tab 2: Multi-Channel Field Plot ---
    pub field_follow: bool,
    pub field_window_sec: f64,
    pub field_t_min: f64,
    pub field_t_max: f64,
    pub field_anchor_sec: Option<f64>,
    pub field_plots: Vec<FieldPlotDto>,
    pub field_series: Vec<Vec<(f64, f64)>>,
    pub field_plots_dirty: bool,
    pub last_status_msg: Option<String>,
}

impl Default for ChartViewState {
    fn default() -> Self {
        Self::new(115_200, true, true, 0.1, 60.0, true)
    }
}

impl ChartViewState {
    #[must_use]
    pub fn new(
        decode_baud: i32,
        wave_follow: bool,
        field_follow: bool,
        wave_window_sec: f64,
        field_window_sec: f64,
        wave_hex_mode: bool,
    ) -> Self {
        let baud = decode_baud.clamp(50, 12_000_000);
        let win_w = wave_window_sec.clamp(0.002, 60.0);
        let win_f = field_window_sec.clamp(1.0, 3600.0);
        Self {
            active_tab: 0,
            show_help: false,
            wave_follow,
            wave_window_sec: win_w,
            wave_decode_baud: baud,
            wave_baud_combo: BaudComboBoxState::new(baud as u32),
            wave_hex_mode,
            wave_t_min: 0.0,
            wave_t_max: win_w,
            wave_anchor_sec: None,
            wave_highlight_span: None,
            rx_edges: Vec::with_capacity(8192),
            tx_edges: Vec::with_capacity(4096),
            rx_prev_level: 1,
            tx_prev_level: 1,
            rx_next_sec: 0.0,
            tx_next_sec: 0.0,
            rx_decoded: Vec::new(),
            tx_decoded: Vec::new(),
            wave_start: Instant::now(),
            wave_needs_decode: false,
            field_follow,
            field_window_sec: win_f,
            field_t_min: 0.0,
            field_t_max: win_f,
            field_anchor_sec: None,
            field_plots: Vec::new(),
            field_series: Vec::new(),
            field_plots_dirty: false,
            last_status_msg: None,
        }
    }

    pub fn set_field_plots(&mut self, plots: Vec<FieldPlotDto>) {
        self.field_plots = plots;
        self.field_series
            .resize_with(self.field_plots.len(), Vec::new);
        self.field_series.truncate(self.field_plots.len());
    }

    /// Record live RX or TX bytes into the physical UART 8N1 edge stream.
    pub fn record_uart_bytes(&mut self, is_rx: bool, data: &[u8], actual_baud: i32, max_points: usize) {
        if data.is_empty() {
            return;
        }
        let baud = actual_baud.clamp(50, 12_000_000);
        let now_sec = self.wave_start.elapsed().as_secs_f64();
        let cap = max_points.max(4096);

        if is_rx {
            let start = now_sec.max(self.rx_next_sec);
            self.rx_next_sec = UartWaveDecoder::encode_bytes(
                data,
                start,
                baud,
                &mut self.rx_prev_level,
                &mut self.rx_edges,
                0.5,
            );
            if self.rx_edges.len() > cap {
                let drop_n = self.rx_edges.len() - cap;
                self.rx_edges.drain(0..drop_n);
            }
        } else {
            let start = now_sec.max(self.tx_next_sec);
            self.tx_next_sec = UartWaveDecoder::encode_bytes(
                data,
                start,
                baud,
                &mut self.tx_prev_level,
                &mut self.tx_edges,
                0.5,
            );
            if self.tx_edges.len() > cap {
                let drop_n = self.tx_edges.len() - cap;
                self.tx_edges.drain(0..drop_n);
            }
        }

        self.wave_needs_decode = true;
        if self.wave_follow {
            let latest = self.latest_wave_time();
            self.wave_t_max = latest + (self.wave_window_sec * 0.06);
            self.wave_t_min = (self.wave_t_max - self.wave_window_sec).max(0.0);
        }
    }

    /// Record a parsed protocol frame into any matching enabled field plot series.
    pub fn record_parsed_frame(&mut self, frame: &ParsedFrame) {
        if self.field_plots.is_empty() {
            return;
        }
        let t = self.wave_start.elapsed().as_secs_f64();
        let mut any = false;
        for (idx_plot, dto) in self.field_plots.iter().enumerate() {
            let cfg = FieldPlotConfig {
                name: dto.name.clone(),
                enabled: dto.enabled,
                template: dto.template.clone(),
                command_hex: dto.command_hex.clone(),
                offset: dto.offset,
                width: dto.width,
                big_endian: dto.big_endian,
                signed: dto.signed,
                is_float: dto.is_float,
                scale: dto.scale,
                unit: dto.unit.clone(),
            };
            if let Some(val) = FieldPlotEvaluator::evaluate(&cfg, frame)
                && idx_plot < self.field_series.len()
            {
                let s = &mut self.field_series[idx_plot];
                s.push((t, val));
                if s.len() > 20_000 {
                    let drop_n = s.len() - 20_000;
                    s.drain(0..drop_n);
                }
                any = true;
            }
        }
        if any && self.field_follow {
            self.field_t_max = t + self.field_window_sec * 0.04;
            self.field_t_min = (self.field_t_max - self.field_window_sec).max(0.0);
        }
    }

    /// Populate realistic sample UART + multi-channel sensor data (used by QA screenshots or demo button).
    pub fn seed_demo_data(&mut self) {
        self.clear_data();
        let baud = self.wave_decode_baud;
        // Simulate realistic Modbus/sensor TX request + RX response bursts
        let tx1 = [0xAA, 0x55, 0x01, 0x03, 0x00, 0x01, 0xD5, 0xCA];
        let rx1 = [0xAA, 0x55, 0x01, 0x03, 0x02, 0x00, 0xFA, 0x7A];
        let tx2 = b"AT+TEMP?\r\n";
        let rx2 = b"+TEMP:25.4C OK\r\n";

        self.tx_next_sec =
            UartWaveDecoder::encode_bytes(&tx1, 0.0005, baud, &mut self.tx_prev_level, &mut self.tx_edges, 0.5);
        self.rx_next_sec =
            UartWaveDecoder::encode_bytes(&rx1, 0.0014, baud, &mut self.rx_prev_level, &mut self.rx_edges, 0.5);
        self.tx_next_sec =
            UartWaveDecoder::encode_bytes(tx2, 0.0034, baud, &mut self.tx_prev_level, &mut self.tx_edges, 0.5);
        self.rx_next_sec =
            UartWaveDecoder::encode_bytes(rx2, 0.0049, baud, &mut self.rx_prev_level, &mut self.rx_edges, 0.5);

        self.redecode_wave();
        self.wave_follow = false;
        self.fit_wave_all();

        // Also seed 3-channel Field Plot demo when unset or still at default single channel
        if self.field_plots.len() <= 1 {
            self.field_plots = vec![
                FieldPlotDto {
                    enabled: true,
                    name: "温度".into(),
                    template: "AA55 传感器遥测帧".into(),
                    command_hex: "81".into(),
                    offset: 0,
                    width: 2,
                    big_endian: true,
                    signed: true,
                    scale: 0.01,
                    unit: "°C".into(),
                    color_hex: Some(DEFAULT_PLOT_PALETTE[0].into()),
                    is_float: false,
                    extra: Default::default(),
                },
                FieldPlotDto {
                    enabled: true,
                    name: "湿度".into(),
                    template: "AA55 传感器遥测帧".into(),
                    command_hex: "81".into(),
                    offset: 2,
                    width: 2,
                    big_endian: true,
                    signed: false,
                    scale: 0.01,
                    unit: "%RH".into(),
                    color_hex: Some(DEFAULT_PLOT_PALETTE[1].into()),
                    is_float: false,
                    extra: Default::default(),
                },
                FieldPlotDto {
                    enabled: true,
                    name: "电压".into(),
                    template: "AA55 传感器遥测帧".into(),
                    command_hex: "81".into(),
                    offset: 4,
                    width: 2,
                    big_endian: true,
                    signed: false,
                    scale: 0.001,
                    unit: "V".into(),
                    color_hex: Some(DEFAULT_PLOT_PALETTE[2].into()),
                    is_float: false,
                    extra: Default::default(),
                },
            ];
            self.field_series = vec![Vec::new(); 3];
        }
        for (i, series) in self.field_series.iter_mut().enumerate() {
            series.clear();
            for step in 0..120 {
                let t = step as f64 * 0.25;
                let v = match i % 3 {
                    0 => 24.5 + (t * 0.45).sin() * 2.2 + (t * 0.12).cos() * 0.6,
                    1 => 52.0 + (t * 0.28).cos() * 6.5,
                    _ => 3.30 + (t * 0.9).sin() * 0.08,
                };
                series.push((t, v));
            }
        }
        self.field_follow = false;
        self.fit_field_all();
    }

    pub fn redecode_wave(&mut self) {
        let baud = self.wave_decode_baud.clamp(50, 12_000_000);
        self.rx_decoded = UartWaveDecoder::decode(&self.rx_edges, baud);
        self.tx_decoded = UartWaveDecoder::decode(&self.tx_edges, baud);
        self.wave_needs_decode = false;
    }

    pub fn clear_data(&mut self) {
        self.rx_edges.clear();
        self.tx_edges.clear();
        self.rx_decoded.clear();
        self.tx_decoded.clear();
        self.rx_prev_level = 1;
        self.tx_prev_level = 1;
        self.rx_next_sec = 0.0;
        self.tx_next_sec = 0.0;
        self.wave_anchor_sec = None;
        self.wave_highlight_span = None;
        self.wave_start = Instant::now();
        self.wave_t_min = 0.0;
        self.wave_t_max = self.wave_window_sec;
        for s in &mut self.field_series {
            s.clear();
        }
        self.field_anchor_sec = None;
        self.field_t_min = 0.0;
        self.field_t_max = self.field_window_sec;
    }

    #[must_use]
    pub fn latest_wave_time(&self) -> f64 {
        let r = self.rx_edges.last().map_or(0.0, |e| e.time_sec);
        let t = self.tx_edges.last().map_or(0.0, |e| e.time_sec);
        r.max(t)
    }

    pub fn fit_wave_all(&mut self) {
        let first = match (self.rx_edges.first(), self.tx_edges.first()) {
            (Some(a), Some(b)) => a.time_sec.min(b.time_sec),
            (Some(a), None) => a.time_sec,
            (None, Some(b)) => b.time_sec,
            (None, None) => return,
        };
        let last = self.latest_wave_time();
        let span = (last - first).max(10.0 / f64::from(self.wave_decode_baud.max(50)));
        let pad = span * 0.05;
        self.wave_t_min = (first - pad).max(0.0);
        self.wave_t_max = last + pad;
        self.wave_follow = false;
    }

    pub fn fit_field_all(&mut self) {
        let mut min_t = f64::INFINITY;
        let mut max_t = f64::NEG_INFINITY;
        for (i, series) in self.field_series.iter().enumerate() {
            if self.field_plots.get(i).is_some_and(|p| p.enabled) {
                if let Some(first) = series.first() {
                    min_t = min_t.min(first.0);
                }
                if let Some(last) = series.last() {
                    max_t = max_t.max(last.0);
                }
            }
        }
        if min_t.is_finite() && max_t.is_finite() {
            let span = (max_t - min_t).max(1.0);
            self.field_t_min = (min_t - span * 0.03).max(0.0);
            self.field_t_max = max_t + span * 0.03;
            self.field_follow = false;
        }
    }

    /// Jump and center viewport on a specific decoded byte (~12 byte widths) and highlight it.
    pub fn focus_decoded_byte(&mut self, is_rx: bool, byte: &DecodedByte) {
        let byte_dur = byte.bit_sec * 10.0;
        let center = byte.start_sec + byte_dur * 0.5;
        let view_span = (byte_dur * 12.0).clamp(1e-4, 2.0);
        self.wave_t_min = (center - view_span * 0.5).max(0.0);
        self.wave_t_max = self.wave_t_min + view_span;
        self.wave_follow = false;
        self.wave_highlight_span = Some((
            is_rx,
            byte.start_sec,
            byte.start_sec + byte_dur,
            Instant::now(),
        ));
    }

    /// Import numeric payload subfields from enabled `FrameTemplate`s into `field_plots`.
    pub fn import_plots_from_templates(&mut self, templates: &[FrameTemplate]) -> usize {
        let mut added = 0usize;
        for tpl in templates {
            if !tpl.enabled {
                continue;
            }
            for field in &tpl.fields {
                if field.kind != "data" {
                    continue;
                }
                for sub in &field.sub_fields {
                    let dt = sub.data_type.to_ascii_lowercase();
                    let (width, signed, is_float) = match dt.as_str() {
                        "u8" => (1, false, false),
                        "i8" => (1, true, false),
                        "u16" => (2, false, false),
                        "i16" => (2, true, false),
                        "u32" => (4, false, false),
                        "i32" => (4, true, false),
                        "f32" => (4, false, true),
                        _ => continue,
                    };
                    let exists = self.field_plots.iter().any(|p| {
                        p.template == tpl.name && p.offset == sub.offset && p.name == sub.name
                    });
                    if !exists {
                        let color_hex = DEFAULT_PLOT_PALETTE
                            [self.field_plots.len() % DEFAULT_PLOT_PALETTE.len()]
                        .to_owned();
                        self.field_plots.push(FieldPlotDto {
                            enabled: true,
                            name: sub.name.clone(),
                            template: tpl.name.clone(),
                            command_hex: String::new(),
                            offset: sub.offset,
                            width,
                            big_endian: sub.big_endian,
                            signed,
                            scale: sub.scale,
                            unit: sub.unit.clone(),
                            color_hex: Some(color_hex),
                            is_float,
                            extra: Default::default(),
                        });
                        self.field_series.push(Vec::new());
                        added += 1;
                    }
                }
            }
        }
        if added > 0 {
            self.field_plots_dirty = true;
        }
        added
    }

    /// Export Tab 1 (decoded UART bytes) or Tab 2 (field series) to UTF-8 BOM CSV.
    pub fn build_csv_for_active_tab(&self) -> String {
        if self.active_tab == 0 {
            ChartExport::build_wave_csv(&self.rx_decoded, &self.tx_decoded, self.wave_decode_baud)
        } else {
            let snaps: Vec<FieldSeriesSnapshot> = self
                .field_plots
                .iter()
                .enumerate()
                .filter(|(_, p)| p.enabled)
                .map(|(i, p)| {
                    let s = self.field_series.get(i);
                    let xs = s.map(|v| v.iter().map(|(x, _)| *x).collect()).unwrap_or_default();
                    let ys = s.map(|v| v.iter().map(|(_, y)| *y).collect()).unwrap_or_default();
                    FieldSeriesSnapshot {
                        name: p.name.clone(),
                        unit: p.unit.clone(),
                        xs,
                        ys,
                    }
                })
                .collect();
            ChartExport::build_field_csv(&snaps)
        }
    }

    /// Export active chart (Tab 1 stacked RX/TX UART waveform or Tab 2 multi-channel field plot)
    /// as a crisp 2x offscreen PNG using `tiny-skia` + `png`.
    pub fn export_active_png(&self, palette: &Palette52, path: &Path) -> io::Result<f64> {
        if self.active_tab == 0 {
            export_dual_uart_png(
                &self.rx_edges,
                &self.tx_edges,
                &self.rx_decoded,
                &self.tx_decoded,
                self.wave_t_min,
                self.wave_t_max,
                palette,
                1920,
                720,
                path,
            )
        } else {
            export_field_plot_png(
                &self.field_plots,
                &self.field_series,
                self.field_t_min,
                self.field_t_max,
                palette,
                1920,
                720,
                path,
            )
        }
    }
}

/// Actions emitted by `draw_chart_view` to the parent app.
#[derive(Debug, Clone, Default)]
pub struct ChartViewOutput {
    pub enable_parse_requested: bool,
    pub export_csv_requested: bool,
    pub export_png_requested: bool,
    pub settings_changed: bool,
    pub field_plots_changed: bool,
}

/// Draw the full v1.8.5-faithful ChartViewPanel (Tab 1 时序图 + Tab 2 字段曲线).
pub fn draw_chart_view(
    ui: &mut Ui,
    palette: &Palette52,
    _perf: &PerformanceProfile,
    state: &mut ChartViewState,
    main_baud: u32,
    parse_enabled: bool,
    templates: &[FrameTemplate],
) -> ChartViewOutput {
    let mut out = ChartViewOutput::default();
    if state.wave_needs_decode {
        state.redecode_wave();
    }

    // Outer card matching ChartViewPanel.xaml (`Margin=12`, `CardBorder`)
    egui::Frame::new()
        .fill(palette.color32(idx::PANEL))
        .stroke(Stroke::new(1.0, palette.color32(idx::BORDER)))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(0))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());

            // 1. Card top bar (44px): left segmented [时序图 | 字段曲线], right [使用说明]
            egui::Frame::new()
                .fill(Color32::TRANSPARENT)
                .inner_margin(Margin::symmetric(12, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        segmented_control(
                            ui,
                            palette,
                            "chart_tab_seg",
                            &["时序图", "字段曲线"],
                            &mut state.active_tab,
                            30.0,
                            84.0,
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(
                                ui,
                                palette,
                                VectorIcon::Info,
                                "图表使用说明",
                                state.show_help,
                                false,
                            )
                            .clicked()
                            {
                                state.show_help = !state.show_help;
                            }
                            if state.rx_edges.is_empty()
                                && state.tx_edges.is_empty()
                                && state.active_tab == 0
                                && subtle_button(ui, palette, "加载示例波形", vec2(96.0, 26.0))
                                    .clicked()
                            {
                                state.seed_demo_data();
                            }
                            if let Some(ref msg) = state.last_status_msg {
                                ui.label(
                                    RichText::new(msg)
                                        .size(11.5)
                                        .color(palette.color32(idx::TINT_TEXT)),
                                );
                            }
                        });
                    });
                });
            ui.separator();

            if state.show_help {
                egui::Frame::new()
                    .fill(palette.color32(idx::SUB_CARD))
                    .inner_margin(Margin::symmetric(12, 7))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(
                                "操作提示：滚轮在鼠标位置缩放 · 左键拖动平移 · 单击波形设置红色测距锚点(显示 Δt / 频率 / Δy) · 右键或双击清除锚点/适应全部 · 点击底部 RX/TX 字节胶囊可快速居中定位并高亮该字节。",
                            )
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                        );
                    });
                ui.separator();
            }

            if state.active_tab == 0 {
                draw_wave_tab(ui, palette, state, main_baud, &mut out);
            } else {
                draw_field_tab(ui, palette, state, parse_enabled, templates, &mut out);
            }
        });

    out
}

fn draw_wave_tab(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ChartViewState,
    main_baud: u32,
    out: &mut ChartViewOutput,
) {
    // Toolbar row
    egui::Frame::new()
        .fill(Color32::TRANSPARENT)
        .inner_margin(Margin::symmetric(12, 7))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                // Follow toggle chip
                let follow_btn = egui::Button::new(
                    RichText::new(if state.wave_follow {
                        "● 跟随最新"
                    } else {
                        "○ 跟随最新"
                    })
                    .size(12.0)
                    .color(if state.wave_follow {
                        palette.color32(idx::TINT_TEXT)
                    } else {
                        palette.color32(idx::TEXT)
                    }),
                )
                .fill(if state.wave_follow {
                    palette.color32(idx::TINT_BG)
                } else {
                    palette.color32(idx::FILL)
                })
                .stroke(if state.wave_follow {
                    Stroke::new(1.0, palette.color32(idx::ACCENT))
                } else {
                    Stroke::NONE
                })
                .corner_radius(CornerRadius::same(13))
                .min_size(vec2(86.0, 26.0));
                if ui.add(follow_btn).clicked() {
                    state.wave_follow = !state.wave_follow;
                    out.settings_changed = true;
                }

                // Window duration selector
                let cur_win_label = WAVE_WINDOW_OPTIONS
                    .iter()
                    .find(|(_, s)| (*s - state.wave_window_sec).abs() < 1e-4)
                    .map_or("100 ms", |(l, _)| *l);
                egui::ComboBox::from_id_salt("wave_win_combo")
                    .selected_text(cur_win_label)
                    .width(74.0)
                    .show_ui(ui, |ui| {
                        for &(label, sec) in WAVE_WINDOW_OPTIONS {
                            if ui
                                .selectable_label((state.wave_window_sec - sec).abs() < 1e-4, label)
                                .clicked()
                            {
                                state.wave_window_sec = sec;
                                let center = (state.wave_t_min + state.wave_t_max) * 0.5;
                                if state.wave_follow {
                                    let latest = state.latest_wave_time();
                                    state.wave_t_max = latest + sec * 0.06;
                                    state.wave_t_min = (state.wave_t_max - sec).max(0.0);
                                } else {
                                    state.wave_t_min = (center - sec * 0.5).max(0.0);
                                    state.wave_t_max = state.wave_t_min + sec;
                                }
                                out.settings_changed = true;
                            }
                        }
                    });

                // Zoom capsule
                if subtle_button(ui, palette, "－", vec2(26.0, 26.0))
                    .on_hover_text("缩小时间轴")
                    .clicked()
                {
                    let c = (state.wave_t_min + state.wave_t_max) * 0.5;
                    let ns = ((state.wave_t_max - state.wave_t_min) * 1.5).clamp(1e-5, 60.0);
                    state.wave_t_min = (c - ns * 0.5).max(0.0);
                    state.wave_t_max = state.wave_t_min + ns;
                    state.wave_follow = false;
                }
                if subtle_button(ui, palette, "＋", vec2(26.0, 26.0))
                    .on_hover_text("放大时间轴")
                    .clicked()
                {
                    let c = (state.wave_t_min + state.wave_t_max) * 0.5;
                    let ns = ((state.wave_t_max - state.wave_t_min) * 0.65).clamp(1e-5, 60.0);
                    state.wave_t_min = (c - ns * 0.5).max(0.0);
                    state.wave_t_max = state.wave_t_min + ns;
                    state.wave_follow = false;
                }
                if subtle_button(ui, palette, "适应全部", vec2(66.0, 26.0)).clicked() {
                    state.fit_wave_all();
                }
                if subtle_button(ui, palette, "清数据", vec2(54.0, 26.0)).clicked() {
                    state.clear_data();
                }
                if subtle_button(ui, palette, "CSV", vec2(42.0, 26.0)).clicked() {
                    out.export_csv_requested = true;
                }
                if subtle_button(ui, palette, "PNG", vec2(42.0, 26.0)).clicked() {
                    out.export_png_requested = true;
                }

                ui.separator();

                // Decode baud rate combo + redecode + sync
                ui.label(
                    RichText::new("解码波特率")
                        .size(12.0)
                        .color(palette.color32(idx::MUTED)),
                );
                if let Some(new_baud) = inline_baud_combo(
                    ui,
                    palette,
                    "chart_decode_baud",
                    &mut state.wave_baud_combo,
                    98.0,
                ) {
                    state.wave_decode_baud = new_baud as i32;
                    state.redecode_wave();
                    out.settings_changed = true;
                }
                if tinted_button(ui, palette, "重新解析", vec2(66.0, 26.0)).clicked() {
                    state.redecode_wave();
                }
                if state.wave_decode_baud != main_baud as i32
                    && subtle_button(
                        ui,
                        palette,
                        &format!("同步 {main_baud}"),
                        vec2(84.0, 26.0),
                    )
                    .clicked()
                {
                    state.wave_decode_baud = main_baud as i32;
                    state.wave_baud_combo.sync_external(main_baud);
                    state.redecode_wave();
                    out.settings_changed = true;
                }

                ui.separator();

                // Channel legends (RX / TX / FE)
                draw_legend_chip(ui, palette.color32(idx::WAVE_RX), "RX", palette.color32(idx::MUTED));
                draw_legend_chip(ui, palette.color32(idx::WAVE_TX), "TX", palette.color32(idx::MUTED));
                let fe_count = state.rx_decoded.iter().filter(|b| b.framing_error).count()
                    + state.tx_decoded.iter().filter(|b| b.framing_error).count();
                if fe_count > 0 {
                    draw_legend_chip(
                        ui,
                        palette.color32(idx::ERR),
                        "FE 帧错",
                        palette.color32(idx::ERR),
                    );
                }
            });
        });
    ui.separator();

    // Main oscilloscope canvas
    let bottom_strip_h = 116.0;
    let canvas_h = (ui.available_height() - bottom_strip_h).max(200.0);
    draw_dual_uart_oscilloscope(ui, palette, state, canvas_h);

    // Bottom compact "解析结果" strip (.wres)
    ui.separator();
    egui::Frame::new()
        .fill(palette.color32(idx::SUB_CARD))
        .corner_radius(CornerRadius {
            nw: 0,
            ne: 0,
            sw: 13,
            se: 13,
        })
        .inner_margin(Margin::symmetric(12, 6))
        .show(ui, |ui| {
            let fe_count = state.rx_decoded.iter().filter(|b| b.framing_error).count()
                + state.tx_decoded.iter().filter(|b| b.framing_error).count();
            // Strip header row
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("解析结果")
                        .size(12.5)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );
                pill_badge(
                    ui,
                    &format!("{} bps · 8N1", state.wave_decode_baud),
                    palette.color32(idx::FILL),
                    palette.color32(idx::MUTED),
                );
                ui.label(
                    RichText::new(format!(
                        "RX {} B · TX {} B",
                        state.rx_decoded.len(),
                        state.tx_decoded.len()
                    ))
                    .size(11.5)
                    .color(palette.color32(idx::MUTED)),
                );
                if fe_count == 0 {
                    pill_badge(
                        ui,
                        "0 帧错误",
                        palette.color32(idx::OK_BG),
                        palette.ok_text_color(),
                    );
                } else {
                    pill_badge(
                        ui,
                        &format!("{fe_count} 帧错误"),
                        palette.color32(idx::DANGER_BG),
                        palette.color32(idx::ERR),
                    );
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut fmt_idx = if state.wave_hex_mode { 0 } else { 1 };
                    if segmented_control(
                        ui,
                        palette,
                        "wres_fmt_seg",
                        &["HEX", "文本"],
                        &mut fmt_idx,
                        24.0,
                        46.0,
                    ) {
                        state.wave_hex_mode = fmt_idx == 0;
                        out.settings_changed = true;
                    }
                    ui.label(
                        RichText::new("点击字节定位波形")
                            .size(11.0)
                            .color(palette.color32(idx::MUTED)),
                    );
                });
            });

            ui.add_space(4.0);

            // Clickable RX byte strip
            let mut clicked_byte: Option<(bool, DecodedByte)> = None;
            draw_byte_chip_row(
                ui,
                palette,
                "RX",
                palette.color32(idx::TINT_BG),
                palette.color32(idx::WAVE_RX),
                &state.rx_decoded,
                state.wave_hex_mode,
                "wres_rx_scroll",
                &mut clicked_byte,
                true,
            );
            ui.add_space(3.0);
            // Clickable TX byte strip
            draw_byte_chip_row(
                ui,
                palette,
                "TX",
                palette.color32(idx::WARN_BG),
                palette.color32(idx::WAVE_TX),
                &state.tx_decoded,
                state.wave_hex_mode,
                "wres_tx_scroll",
                &mut clicked_byte,
                false,
            );
            if let Some((is_rx, b)) = clicked_byte {
                state.focus_decoded_byte(is_rx, &b);
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn draw_byte_chip_row(
    ui: &mut Ui,
    palette: &Palette52,
    tag: &str,
    tag_bg: Color32,
    tag_fg: Color32,
    bytes: &[DecodedByte],
    hex_mode: bool,
    scroll_id: &str,
    clicked_out: &mut Option<(bool, DecodedByte)>,
    is_rx: bool,
) {
    ui.horizontal(|ui| {
        egui::Frame::new()
            .fill(tag_bg)
            .corner_radius(CornerRadius::same(5))
            .inner_margin(Margin::symmetric(6, 2))
            .show(ui, |ui| {
                ui.label(RichText::new(tag).size(10.5).strong().color(tag_fg));
            });

        if bytes.is_empty() {
            ui.label(
                RichText::new("（暂无采样字节）")
                    .size(11.5)
                    .color(palette.color32(idx::MUTED)),
            );
            return;
        }

        ScrollArea::horizontal()
            .id_salt(scroll_id)
            .max_height(26.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let start = bytes.len().saturating_sub(MAX_RESULT_CHIPS);
                    if start > 0 {
                        ui.label(
                            RichText::new(format!("…前 {start} 字节已省略"))
                                .size(11.0)
                                .color(palette.color32(idx::MUTED)),
                        );
                    }
                    for b in &bytes[start..] {
                        let txt =
                            UartWaveDecoder::format_byte(b.value, hex_mode, b.framing_error, false);
                        let (fill, fg, stroke) = if b.framing_error {
                            (
                                palette.color32(idx::DANGER_BG),
                                palette.color32(idx::ERR),
                                Stroke::new(1.0, palette.color32(idx::ERR)),
                            )
                        } else {
                            (
                                palette.color32(idx::PANEL),
                                palette.color32(idx::TEXT),
                                Stroke::new(1.0, palette.color32(idx::SEPARATOR)),
                            )
                        };
                        let btn = egui::Button::new(RichText::new(txt).monospace().size(11.5).color(fg))
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(CornerRadius::same(5))
                            .min_size(vec2(26.0, 21.0));
                        if ui
                            .add(btn)
                            .on_hover_text(format!(
                                "{tag} 0x{:02X} ({}) @ {}",
                                b.value,
                                b.value,
                                format_time_sec(b.start_sec)
                            ))
                            .clicked()
                        {
                            *clicked_out = Some((is_rx, b.clone()));
                        }
                    }
                });
            });
    });
}

fn draw_legend_chip(ui: &mut Ui, line_color: Color32, label: &str, text_color: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (r, _) = ui.allocate_exact_size(vec2(14.0, 12.0), Sense::hover());
        ui.painter().rect_filled(
            Rect::from_center_size(r.center(), vec2(14.0, 3.5)),
            CornerRadius::same(2),
            line_color,
        );
        ui.label(RichText::new(label).size(11.5).color(text_color));
    });
}

/// Draw the stacked RX + TX UART 8N1 oscilloscope canvas with bit markers, byte boxes,
/// FE red bands, hover crosshair readout card, and click anchor Δt/1/Δt measurement.
fn draw_dual_uart_oscilloscope(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ChartViewState,
    height: f32,
) {
    let desired = vec2(ui.available_width().max(260.0), height.max(180.0));
    let (outer_rect, response) = ui.allocate_exact_size(desired, Sense::click_and_drag());

    let axis_left = 48.0;
    let axis_bottom = 24.0;
    let pad_top = 12.0;
    let pad_right = 24.0;
    let plot_rect = Rect::from_min_max(
        Pos2::new(outer_rect.left() + axis_left, outer_rect.top() + pad_top),
        Pos2::new(outer_rect.right() - pad_right, outer_rect.bottom() - axis_bottom),
    );

    // Drag to pan
    if response.dragged_by(egui::PointerButton::Primary) {
        let span = (state.wave_t_max - state.wave_t_min).max(1e-7);
        let dt = -(f64::from(response.drag_delta().x) / f64::from(plot_rect.width().max(1.0))) * span;
        state.wave_t_min = (state.wave_t_min + dt).max(0.0);
        state.wave_t_max = state.wave_t_min + span;
        state.wave_follow = false;
    }

    // Double-click fits all; single click sets measurement anchor; right-click clears anchor
    if response.double_clicked() {
        state.fit_wave_all();
    } else if response.clicked_by(egui::PointerButton::Primary)
        && let Some(pos) = response.interact_pointer_pos()
        && plot_rect.contains(pos)
    {
        let frac = f64::from((pos.x - plot_rect.left()) / plot_rect.width().max(1.0));
        let t = state.wave_t_min + frac * (state.wave_t_max - state.wave_t_min);
        state.wave_anchor_sec = Some(t);
    } else if response.clicked_by(egui::PointerButton::Secondary) {
        state.wave_anchor_sec = None;
    }

    // Wheel zoom centered at cursor
    if response.hovered() {
        let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_y.abs() > 0.1 {
            let factor = if scroll_y > 0.0 { 0.80 } else { 1.25 };
            let span = (state.wave_t_max - state.wave_t_min).max(1e-7);
            let new_span = (span * factor).clamp(1e-5, 60.0);
            let anchor_frac = response
                .hover_pos()
                .map_or(0.5, |p| {
                    f64::from(((p.x - plot_rect.left()) / plot_rect.width().max(1.0)).clamp(0.0, 1.0))
                });
            let center = state.wave_t_min + span * anchor_frac;
            state.wave_t_min = (center - new_span * anchor_frac).max(0.0);
            state.wave_t_max = state.wave_t_min + new_span;
            state.wave_follow = false;
        }
    }

    let painter = ui.painter_at(outer_rect);
    let bg_col = palette.color32(idx::PANEL);
    let grid_col = palette.color32(idx::SEPARATOR);
    let muted_col = palette.color32(idx::MUTED);
    let text_col = palette.color32(idx::TEXT);
    let rx_col = palette.color32(idx::WAVE_RX);
    let tx_col = palette.color32(idx::WAVE_TX);
    let err_col = palette.color32(idx::ERR);
    let err_bg = palette.color32(idx::DANGER_BG);

    painter.rect_filled(outer_rect, 0.0, bg_col);

    // Stacked lane geometry (upper = RX, lower = TX)
    let lane_gap = 20.0;
    let half_h = ((plot_rect.height() - lane_gap) * 0.5).max(40.0);
    let rx_top = plot_rect.top() + 18.0;
    let rx_bot = (plot_rect.top() + half_h - 6.0).max(rx_top + 24.0);
    let tx_top = plot_rect.top() + half_h + lane_gap + 14.0;
    let tx_bot = (plot_rect.bottom() - 8.0).max(tx_top + 24.0);

    // Lane separator & logic level rails
    let mid_y = plot_rect.top() + half_h + lane_gap * 0.5;
    painter.line_segment(
        [Pos2::new(plot_rect.left(), mid_y), Pos2::new(plot_rect.right(), mid_y)],
        Stroke::new(1.0, grid_col),
    );
    for (y_hi, y_lo, label, col) in [
        (rx_top, rx_bot, "RX", rx_col),
        (tx_top, tx_bot, "TX", tx_col),
    ] {
        let rail_stroke = Stroke::new(0.7, grid_col);
        painter.line_segment(
            [Pos2::new(plot_rect.left(), y_hi), Pos2::new(plot_rect.right(), y_hi)],
            rail_stroke,
        );
        painter.line_segment(
            [Pos2::new(plot_rect.left(), y_lo), Pos2::new(plot_rect.right(), y_lo)],
            rail_stroke,
        );
        painter.text(
            Pos2::new(plot_rect.left() - 6.0, y_hi),
            Align2::RIGHT_CENTER,
            format!("{label} 1"),
            FontId::new(10.5, FontFamily::Monospace),
            col,
        );
        painter.text(
            Pos2::new(plot_rect.left() - 6.0, y_lo),
            Align2::RIGHT_CENTER,
            format!("{label} 0"),
            FontId::new(10.5, FontFamily::Monospace),
            muted_col,
        );
    }

    // Time gridlines & readable X ticks
    let t0 = state.wave_t_min;
    let span = (state.wave_t_max - state.wave_t_min).max(1e-9);
    let tick_count = ((plot_rect.width() / 110.0).floor() as usize).clamp(4, 10);
    for i in 0..=tick_count {
        let frac = i as f32 / tick_count as f32;
        let x = plot_rect.left() + frac * plot_rect.width();
        painter.line_segment(
            [Pos2::new(x, plot_rect.top()), Pos2::new(x, plot_rect.bottom())],
            Stroke::new(0.8, grid_col),
        );
        let t_val = t0 + f64::from(frac) * span;
        let tick_align = if i == 0 {
            Align2::LEFT_CENTER
        } else if i == tick_count {
            Align2::RIGHT_CENTER
        } else {
            Align2::CENTER_CENTER
        };
        painter.text(
            Pos2::new(x, plot_rect.bottom() + 11.0),
            tick_align,
            format_time_sec(t_val),
            FontId::new(10.5, FontFamily::Monospace),
            muted_col,
        );
    }

    // Plot border
    painter.rect_stroke(
        plot_rect,
        0.0,
        Stroke::new(1.0, grid_col),
        egui::StrokeKind::Inside,
    );

    if state.rx_edges.is_empty() && state.tx_edges.is_empty() {
        painter.text(
            plot_rect.center(),
            Align2::CENTER_CENTER,
            "连接串口 / 收发数据后自动捕获 UART 8N1 逐位物理波形（或点击右上角「加载示例波形」预览）",
            FontId::new(12.5, FontFamily::Proportional),
            muted_col,
        );
        return;
    }

    let plot_painter = ui.painter_at(plot_rect);

    // Highlight clicked byte chip band (fades smoothly over 1.8s)
    if let Some((is_rx, s_t, e_t, clicked_at)) = state.wave_highlight_span {
        let elapsed = clicked_at.elapsed().as_secs_f32();
        if elapsed < 2.2 {
            let x0 = time_to_x(s_t, t0, span, plot_rect);
            let x1 = time_to_x(e_t, t0, span, plot_rect);
            let (yt, yb) = if is_rx { (rx_top - 14.0, rx_bot + 4.0) } else { (tx_top - 14.0, tx_bot + 4.0) };
            let alpha = ((1.0 - elapsed / 2.2) * 90.0).clamp(18.0, 90.0) as u8;
            let ac = palette.get(idx::ACCENT);
            plot_painter.rect_filled(
                Rect::from_min_max(Pos2::new(x0, yt), Pos2::new(x1, yb)),
                CornerRadius::same(4),
                Color32::from_rgba_unmultiplied(ac.r, ac.g, ac.b, alpha),
            );
            ui.ctx().request_repaint();
        }
    }

    // Draw decoded byte boxes, bit markers, and FE red highlight bands BEFORE waveform lines
    draw_decoded_overlays(
        &plot_painter,
        plot_rect,
        &state.rx_decoded,
        t0,
        span,
        rx_top,
        rx_bot,
        state.wave_hex_mode,
        rx_col,
        text_col,
        muted_col,
        err_col,
        err_bg,
        palette.color32(idx::SUB_CARD),
    );
    draw_decoded_overlays(
        &plot_painter,
        plot_rect,
        &state.tx_decoded,
        t0,
        span,
        tx_top,
        tx_bot,
        state.wave_hex_mode,
        tx_col,
        text_col,
        muted_col,
        err_col,
        err_bg,
        palette.color32(idx::SUB_CARD),
    );

    // Draw RX & TX square waves with O(N) pixel-column envelope decimation
    draw_edge_lane(&plot_painter, plot_rect, &state.rx_edges, t0, span, rx_top, rx_bot, rx_col);
    draw_edge_lane(&plot_painter, plot_rect, &state.tx_edges, t0, span, tx_top, tx_bot, tx_col);

    // Measurement anchor line (click)
    if let Some(anchor_t) = state.wave_anchor_sec {
        let ax = time_to_x(anchor_t, t0, span, plot_rect);
        if ax >= plot_rect.left() && ax <= plot_rect.right() {
            plot_painter.line_segment(
                [Pos2::new(ax, plot_rect.top()), Pos2::new(ax, plot_rect.bottom())],
                Stroke::new(1.4, palette.color32(idx::ACCENT)),
            );
        }
    }

    // Hover crosshair + floating translucent readout card
    if let Some(hp) = response.hover_pos()
        && plot_rect.contains(hp)
    {
        plot_painter.line_segment(
            [Pos2::new(hp.x, plot_rect.top()), Pos2::new(hp.x, plot_rect.bottom())],
            Stroke::new(1.0, muted_col),
        );
        plot_painter.line_segment(
            [Pos2::new(plot_rect.left(), hp.y), Pos2::new(plot_rect.right(), hp.y)],
            Stroke::new(0.7, Color32::from_rgba_unmultiplied(muted_col.r(), muted_col.g(), muted_col.b(), 120)),
        );

        let cur_t = t0 + f64::from((hp.x - plot_rect.left()) / plot_rect.width().max(1.0)) * span;
        let rx_lvl = UartWaveDecoder::level_at(&state.rx_edges, cur_t);
        let tx_lvl = UartWaveDecoder::level_at(&state.tx_edges, cur_t);
        let rx_hit = find_byte_at(&state.rx_decoded, cur_t);
        let tx_hit = find_byte_at(&state.tx_decoded, cur_t);

        let mut lines = vec![format!("t = {}", format_time_sec(cur_t))];
        if let Some(b) = rx_hit {
            let fmt = UartWaveDecoder::format_byte(b.value, state.wave_hex_mode, b.framing_error, true);
            lines.push(format!("RX: {rx_lvl} · {fmt}{}", if b.framing_error { " [FE]" } else { "" }));
        } else {
            lines.push(format!("RX: {rx_lvl} (空闲)"));
        }
        if let Some(b) = tx_hit {
            let fmt = UartWaveDecoder::format_byte(b.value, state.wave_hex_mode, b.framing_error, true);
            lines.push(format!("TX: {tx_lvl} · {fmt}{}", if b.framing_error { " [FE]" } else { "" }));
        } else {
            lines.push(format!("TX: {tx_lvl} (空闲)"));
        }
        if let Some(anchor_t) = state.wave_anchor_sec {
            let dt = (cur_t - anchor_t).abs();
            if dt > 1e-9 {
                let freq = 1.0 / dt;
                let bits = dt * f64::from(state.wave_decode_baud);
                lines.push(format!(
                    "Δt = {} · {} · {:.1} bit",
                    format_time_sec(dt),
                    format_freq_hz(freq),
                    bits
                ));
            }
        } else {
            lines.push("单击设测距锚点 · 右键清除".to_owned());
        }

        paint_floating_readout_card(&plot_painter, plot_rect, hp, &lines, palette);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_decoded_overlays(
    painter: &egui::Painter,
    plot_rect: Rect,
    decoded: &[DecodedByte],
    t0: f64,
    span: f64,
    y_top: f32,
    y_bot: f32,
    hex_mode: bool,
    lane_col: Color32,
    text_col: Color32,
    muted_col: Color32,
    err_col: Color32,
    err_bg: Color32,
    box_bg: Color32,
) {
    if decoded.is_empty() {
        return;
    }
    let start_i = decoded
        .partition_point(|b| b.start_sec + b.bit_sec * 10.0 < t0);
    let end_i = decoded
        .partition_point(|b| b.start_sec <= t0 + span)
        .min(decoded.len());
    let visible = &decoded[start_i..end_i];
    if visible.is_empty() {
        return;
    }

    let px_per_sec = f64::from(plot_rect.width()) / span;
    let first_byte_px = visible[0].bit_sec * 10.0 * px_per_sec;
    let show_byte_boxes = visible.len() <= MAX_VISIBLE_ANNOTATED_BYTES && first_byte_px >= 22.0;
    let show_bit_markers = visible.len() <= 24 && (visible[0].bit_sec * px_per_sec) >= 12.0;

    for b in visible {
        let x0 = time_to_x(b.start_sec, t0, span, plot_rect);
        let x1 = time_to_x(b.start_sec + b.bit_sec * 10.0, t0, span, plot_rect);
        if x1 < plot_rect.left() || x0 > plot_rect.right() {
            continue;
        }

        // Always highlight FE bytes in red even when zoomed out
        if b.framing_error {
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x0, y_top - 4.0), Pos2::new(x1.max(x0 + 3.0), y_bot + 4.0)),
                CornerRadius::same(2),
                err_bg,
            );
        }

        if show_byte_boxes {
            let header_r = Rect::from_min_max(
                Pos2::new(x0 + 1.0, y_top - 16.0),
                Pos2::new((x1 - 1.0).max(x0 + 14.0), y_top - 2.0),
            );
            let (bg, border, fg) = if b.framing_error {
                (err_bg, err_col, err_col)
            } else {
                (box_bg, lane_col, text_col)
            };
            painter.rect_filled(header_r, CornerRadius::same(3), bg);
            painter.rect_stroke(
                header_r,
                CornerRadius::same(3),
                Stroke::new(0.8, border),
                egui::StrokeKind::Inside,
            );
            let txt = UartWaveDecoder::format_byte(b.value, hex_mode, b.framing_error, false);
            painter.text(
                header_r.center(),
                Align2::CENTER_CENTER,
                txt,
                FontId::new(10.0, FontFamily::Monospace),
                fg,
            );
        }

        // Zoomed-in START / D0..D7 / STOP bit markers
        if show_bit_markers {
            const BIT_LABELS: [&str; 10] = ["S", "0", "1", "2", "3", "4", "5", "6", "7", "P"];
            for (k, &lbl) in BIT_LABELS.iter().enumerate() {
                let bx = time_to_x(b.start_sec + (k as f64 + 0.5) * b.bit_sec, t0, span, plot_rect);
                let div_x = time_to_x(b.start_sec + k as f64 * b.bit_sec, t0, span, plot_rect);
                if k > 0 {
                    painter.line_segment(
                        [Pos2::new(div_x, y_top), Pos2::new(div_x, y_bot)],
                        Stroke::new(
                            0.6,
                            Color32::from_rgba_unmultiplied(muted_col.r(), muted_col.g(), muted_col.b(), 70),
                        ),
                    );
                }
                let bit_col = if k == 9 && b.framing_error {
                    err_col
                } else if k == 0 || k == 9 {
                    lane_col
                } else {
                    muted_col
                };
                painter.text(
                    Pos2::new(bx, (y_top + y_bot) * 0.5),
                    Align2::CENTER_CENTER,
                    format!("{lbl}:{}", b.bits[k]),
                    FontId::new(9.0, FontFamily::Monospace),
                    bit_col,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_edge_lane(
    painter: &egui::Painter,
    plot_rect: Rect,
    edges: &[WaveEdge],
    t0: f64,
    span: f64,
    y_high: f32,
    y_low: f32,
    wave_color: Color32,
) {
    let stroke = Stroke::new(1.75, wave_color);
    let y_for = |lvl: i32| if lvl != 0 { y_high } else { y_low };

    if edges.is_empty() {
        // Idle high line
        painter.line_segment(
            [Pos2::new(plot_rect.left(), y_high), Pos2::new(plot_rect.right(), y_high)],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(wave_color.r(), wave_color.g(), wave_color.b(), 100)),
        );
        return;
    }

    let start_idx = edges.partition_point(|e| e.time_sec < t0);
    let end_idx = edges.partition_point(|e| e.time_sec <= t0 + span);
    let visible = &edges[start_idx..end_idx];
    let init_level = if start_idx == 0 {
        1
    } else {
        edges[start_idx - 1].level
    };

    let width_px = plot_rect.width().max(1.0);
    let max_direct = (width_px as usize).saturating_mul(2);

    if visible.len() <= max_direct {
        let mut pts = Vec::with_capacity(visible.len() * 2 + 2);
        let mut cur_y = y_for(init_level);
        pts.push(Pos2::new(plot_rect.left(), cur_y));
        for e in visible {
            let x = time_to_x(e.time_sec, t0, span, plot_rect);
            let next_y = y_for(e.level);
            pts.push(Pos2::new(x, cur_y));
            pts.push(Pos2::new(x, next_y));
            cur_y = next_y;
        }
        pts.push(Pos2::new(plot_rect.right(), cur_y));
        painter.add(Shape::line(pts, stroke));
    } else {
        // Pixel-column envelope decimation for 60K+ points at >= 60 FPS
        let cols = (width_px.ceil() as usize).max(1);
        let mut col_min = vec![f32::INFINITY; cols];
        let mut col_max = vec![f32::NEG_INFINITY; cols];
        let mut cur_y = y_for(init_level);
        col_min[0] = cur_y;
        col_max[0] = cur_y;

        for e in visible {
            let frac = ((e.time_sec - t0) / span) as f32;
            let c = ((frac * cols as f32).floor() as isize).clamp(0, cols as isize - 1) as usize;
            let next_y = y_for(e.level);
            col_min[c] = col_min[c].min(cur_y).min(next_y);
            col_max[c] = col_max[c].max(cur_y).max(next_y);
            cur_y = next_y;
        }

        let mut poly = Vec::with_capacity(cols * 2);
        let mut last_y = y_for(init_level);
        for c in 0..cols {
            let x = plot_rect.left() + c as f32 + 0.5;
            if col_min[c].is_finite() {
                poly.push(Pos2::new(x, col_min[c]));
                if (col_max[c] - col_min[c]).abs() > 0.5 {
                    poly.push(Pos2::new(x, col_max[c]));
                }
                last_y = col_max[c];
            } else {
                poly.push(Pos2::new(x, last_y));
            }
        }
        painter.add(Shape::line(poly, stroke));
    }
}

fn draw_field_tab(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ChartViewState,
    parse_enabled: bool,
    templates: &[FrameTemplate],
    out: &mut ChartViewOutput,
) {
    // Amber warning banner when frame parser is disabled
    if !parse_enabled {
        egui::Frame::new()
            .fill(palette.color32(idx::WARN_BG))
            .stroke(Stroke::new(0.8, palette.color32(idx::WARN)))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin::symmetric(10, 6))
            .outer_margin(Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("[提示] 字段曲线依赖「帧解析」校验后的完整帧")
                            .size(12.0)
                            .color(palette.color32(idx::TEXT)),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if primary_button(ui, palette, "开启帧解析", vec2(78.0, 24.0)).clicked() {
                            out.enable_parse_requested = true;
                        }
                    });
                });
            });
    }

    // Field toolbar
    egui::Frame::new()
        .fill(Color32::TRANSPARENT)
        .inner_margin(Margin::symmetric(12, 7))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let follow_btn = egui::Button::new(
                    RichText::new(if state.field_follow {
                        "● 跟随最新"
                    } else {
                        "○ 跟随最新"
                    })
                    .size(12.0)
                    .color(if state.field_follow {
                        palette.color32(idx::TINT_TEXT)
                    } else {
                        palette.color32(idx::TEXT)
                    }),
                )
                .fill(if state.field_follow {
                    palette.color32(idx::TINT_BG)
                } else {
                    palette.color32(idx::FILL)
                })
                .stroke(if state.field_follow {
                    Stroke::new(1.0, palette.color32(idx::ACCENT))
                } else {
                    Stroke::NONE
                })
                .corner_radius(CornerRadius::same(13))
                .min_size(vec2(86.0, 26.0));
                if ui.add(follow_btn).clicked() {
                    state.field_follow = !state.field_follow;
                    out.settings_changed = true;
                }

                let cur_win = FIELD_WINDOW_OPTIONS
                    .iter()
                    .find(|(_, s)| (*s - state.field_window_sec).abs() < 0.5)
                    .map_or("60 s", |(l, _)| *l);
                egui::ComboBox::from_id_salt("field_win_combo")
                    .selected_text(cur_win)
                    .width(74.0)
                    .show_ui(ui, |ui| {
                        for &(label, sec) in FIELD_WINDOW_OPTIONS {
                            if ui
                                .selectable_label((state.field_window_sec - sec).abs() < 0.5, label)
                                .clicked()
                            {
                                state.field_window_sec = sec;
                                state.field_t_min = (state.field_t_max - sec).max(0.0);
                                out.settings_changed = true;
                            }
                        }
                    });

                if subtle_button(ui, palette, "－", vec2(26.0, 26.0)).clicked() {
                    let c = (state.field_t_min + state.field_t_max) * 0.5;
                    let ns = ((state.field_t_max - state.field_t_min) * 1.5).clamp(0.5, 3600.0);
                    state.field_t_min = (c - ns * 0.5).max(0.0);
                    state.field_t_max = state.field_t_min + ns;
                    state.field_follow = false;
                }
                if subtle_button(ui, palette, "＋", vec2(26.0, 26.0)).clicked() {
                    let c = (state.field_t_min + state.field_t_max) * 0.5;
                    let ns = ((state.field_t_max - state.field_t_min) * 0.65).clamp(0.5, 3600.0);
                    state.field_t_min = (c - ns * 0.5).max(0.0);
                    state.field_t_max = state.field_t_min + ns;
                    state.field_follow = false;
                }
                if subtle_button(ui, palette, "适应全部", vec2(66.0, 26.0)).clicked() {
                    state.fit_field_all();
                }
                if subtle_button(ui, palette, "清数据", vec2(54.0, 26.0)).clicked() {
                    for s in &mut state.field_series {
                        s.clear();
                    }
                    state.field_anchor_sec = None;
                }
                if subtle_button(ui, palette, "CSV", vec2(42.0, 26.0)).clicked() {
                    out.export_csv_requested = true;
                }
                if subtle_button(ui, palette, "PNG", vec2(42.0, 26.0)).clicked() {
                    out.export_png_requested = true;
                }
                ui.separator();
                if tinted_button(ui, palette, "从模板导入", vec2(84.0, 26.0)).clicked() {
                    let n = state.import_plots_from_templates(templates);
                    state.last_status_msg = Some(if n > 0 {
                        format!("已从协议模板导入 {n} 条字段曲线")
                    } else {
                        "无新增可导入字段".into()
                    });
                    if n > 0 {
                        out.field_plots_changed = true;
                    }
                }
                if subtle_button(ui, palette, "+ 添加曲线", vec2(80.0, 26.0)).clicked() {
                    let color_hex = DEFAULT_PLOT_PALETTE
                        [state.field_plots.len() % DEFAULT_PLOT_PALETTE.len()]
                    .to_owned();
                    let n = state.field_plots.len() + 1;
                    state.field_plots.push(FieldPlotDto {
                        enabled: true,
                        name: format!("通道 {n}"),
                        template: String::new(),
                        command_hex: String::new(),
                        offset: 0,
                        width: 2,
                        big_endian: true,
                        signed: false,
                        scale: 1.0,
                        unit: String::new(),
                        color_hex: Some(color_hex),
                        is_float: false,
                        extra: Default::default(),
                    });
                    state.field_series.push(Vec::new());
                    state.field_plots_dirty = true;
                    out.field_plots_changed = true;
                }
            });
        });
    ui.separator();

    // Multi-series plot canvas
    let table_h = 148.0;
    let canvas_h = (ui.available_height() - table_h).max(180.0);
    draw_field_plot_canvas(ui, palette, state, canvas_h);

    // Bottom curve config list (142px)
    ui.separator();
    egui::Frame::new()
        .fill(palette.color32(idx::SUB_CARD))
        .corner_radius(CornerRadius {
            nw: 0,
            ne: 0,
            sw: 13,
            se: 13,
        })
        .inner_margin(Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("field_plot_list_scroll")
                .max_height(132.0)
                .show(ui, |ui| {
                    if state.field_plots.is_empty() {
                        ui.label(
                            RichText::new("暂无字段曲线。点击「从模板导入」或「+ 添加曲线」配置待绘图的协议字段。")
                                .size(12.0)
                                .color(palette.color32(idx::MUTED)),
                        );
                        return;
                    }
                    let mut remove_idx: Option<usize> = None;
                    for i in 0..state.field_plots.len() {
                        let p = &mut state.field_plots[i];
                        let latest_val = state
                            .field_series
                            .get(i)
                            .and_then(|s| s.last())
                            .map(|(_, v)| *v);
                        ui.horizontal(|ui| {
                            if ui.checkbox(&mut p.enabled, "").changed() {
                                state.field_plots_dirty = true;
                                out.field_plots_changed = true;
                            }
                            let cur_col = p
                                .color_hex
                                .as_deref()
                                .and_then(ARGBColor::parse_hex)
                                .unwrap_or(ARGBColor::rgb(0, 122, 255));
                            let (sw_r, sw_resp) =
                                ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                            ui.painter().circle_filled(sw_r.center(), 7.0, cur_col.to_color32());
                            ui.painter().circle_stroke(
                                sw_r.center(),
                                7.0,
                                Stroke::new(1.0, palette.color32(idx::CONTROL_BORDER)),
                            );
                            if sw_resp.on_hover_text("点击切换曲线颜色").clicked() {
                                let cur_hex = p.color_hex.as_deref().unwrap_or("");
                                let next_idx = DEFAULT_PLOT_PALETTE
                                    .iter()
                                    .position(|h| h.eq_ignore_ascii_case(cur_hex))
                                    .map_or(0, |k| (k + 1) % DEFAULT_PLOT_PALETTE.len());
                                p.color_hex = Some(DEFAULT_PLOT_PALETTE[next_idx].to_owned());
                                state.field_plots_dirty = true;
                                out.field_plots_changed = true;
                            }

                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut p.name)
                                        .desired_width(88.0)
                                        .hint_text("名称"),
                                )
                                .changed()
                            {
                                state.field_plots_dirty = true;
                                out.field_plots_changed = true;
                            }
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut p.template)
                                        .desired_width(110.0)
                                        .hint_text("任意模板"),
                                )
                                .changed()
                            {
                                state.field_plots_dirty = true;
                                out.field_plots_changed = true;
                            }
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut p.command_hex)
                                        .desired_width(48.0)
                                        .hint_text("CMD"),
                                )
                                .changed()
                            {
                                state.field_plots_dirty = true;
                                out.field_plots_changed = true;
                            }
                            ui.label(RichText::new("偏").size(11.0).color(palette.color32(idx::MUTED)));
                            if ui
                                .add(egui::DragValue::new(&mut p.offset).range(0..=512))
                                .changed()
                            {
                                state.field_plots_dirty = true;
                                out.field_plots_changed = true;
                            }
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut p.unit)
                                        .desired_width(44.0)
                                        .hint_text("单位"),
                                )
                                .changed()
                            {
                                state.field_plots_dirty = true;
                                out.field_plots_changed = true;
                            }
                            let val_txt = latest_val.map_or_else(
                                || "—".to_owned(),
                                |v| format!("{v:.3} {}", p.unit),
                            );
                            ui.label(
                                RichText::new(val_txt)
                                    .monospace()
                                    .size(11.5)
                                    .color(cur_col.to_color32()),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_button(
                                    ui,
                                    palette,
                                    VectorIcon::Trash,
                                    "删除曲线",
                                    false,
                                    true,
                                )
                                .clicked()
                                {
                                    remove_idx = Some(i);
                                }
                            });
                        });
                    }
                    if let Some(ri) = remove_idx {
                        state.field_plots.remove(ri);
                        if ri < state.field_series.len() {
                            state.field_series.remove(ri);
                        }
                        state.field_plots_dirty = true;
                        out.field_plots_changed = true;
                    }
                });
        });
}

fn draw_field_plot_canvas(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ChartViewState,
    height: f32,
) {
    let desired = vec2(ui.available_width().max(260.0), height.max(160.0));
    let (outer_rect, response) = ui.allocate_exact_size(desired, Sense::click_and_drag());
    let plot_rect = Rect::from_min_max(
        Pos2::new(outer_rect.left() + 56.0, outer_rect.top() + 12.0),
        Pos2::new(outer_rect.right() - 16.0, outer_rect.bottom() - 24.0),
    );

    // Drag pan / wheel zoom / anchor click
    if response.dragged_by(egui::PointerButton::Primary) {
        let span = (state.field_t_max - state.field_t_min).max(0.1);
        let dt = -(f64::from(response.drag_delta().x) / f64::from(plot_rect.width().max(1.0))) * span;
        state.field_t_min = (state.field_t_min + dt).max(0.0);
        state.field_t_max = state.field_t_min + span;
        state.field_follow = false;
    }
    if response.double_clicked() {
        state.fit_field_all();
    } else if response.clicked_by(egui::PointerButton::Primary)
        && let Some(pos) = response.interact_pointer_pos()
        && plot_rect.contains(pos)
    {
        let frac = f64::from((pos.x - plot_rect.left()) / plot_rect.width().max(1.0));
        state.field_anchor_sec =
            Some(state.field_t_min + frac * (state.field_t_max - state.field_t_min));
    } else if response.clicked_by(egui::PointerButton::Secondary) {
        state.field_anchor_sec = None;
    }
    if response.hovered() {
        let sy = ui.input(|i| i.smooth_scroll_delta.y);
        if sy.abs() > 0.1 {
            let factor = if sy > 0.0 { 0.80 } else { 1.25 };
            let span = (state.field_t_max - state.field_t_min).max(0.1);
            let ns = (span * factor).clamp(0.2, 3600.0);
            let af = response
                .hover_pos()
                .map_or(0.5, |p| {
                    f64::from(((p.x - plot_rect.left()) / plot_rect.width().max(1.0)).clamp(0.0, 1.0))
                });
            let c = state.field_t_min + span * af;
            state.field_t_min = (c - ns * af).max(0.0);
            state.field_t_max = state.field_t_min + ns;
            state.field_follow = false;
        }
    }

    let painter = ui.painter_at(outer_rect);
    let grid_col = palette.color32(idx::SEPARATOR);
    let muted_col = palette.color32(idx::MUTED);
    painter.rect_filled(outer_rect, 0.0, palette.color32(idx::PANEL));

    // Compute visible Y range across enabled series
    let t0 = state.field_t_min;
    let span = (state.field_t_max - state.field_t_min).max(1e-3);
    let mut y_min = f64::INFINITY;
    let mut y_max = f64::NEG_INFINITY;
    for (i, series) in state.field_series.iter().enumerate() {
        if !state.field_plots.get(i).is_some_and(|p| p.enabled) {
            continue;
        }
        for &(x, y) in series {
            if x >= t0 && x <= t0 + span && y.is_finite() {
                y_min = y_min.min(y);
                y_max = y_max.max(y);
            }
        }
    }
    if !y_min.is_finite() || !y_max.is_finite() {
        y_min = 0.0;
        y_max = 100.0;
    } else if (y_max - y_min).abs() < 1e-6 {
        y_min -= 1.0;
        y_max += 1.0;
    } else {
        let pad = (y_max - y_min) * 0.1;
        y_min -= pad;
        y_max += pad;
    }

    // Y gridlines & labels
    for i in 0..=4 {
        let frac = i as f32 / 4.0;
        let y = plot_rect.bottom() - frac * plot_rect.height();
        let val = y_min + f64::from(frac) * (y_max - y_min);
        painter.line_segment(
            [Pos2::new(plot_rect.left(), y), Pos2::new(plot_rect.right(), y)],
            Stroke::new(0.8, grid_col),
        );
        painter.text(
            Pos2::new(plot_rect.left() - 6.0, y),
            Align2::RIGHT_CENTER,
            format!("{val:.1}"),
            FontId::new(10.5, FontFamily::Monospace),
            muted_col,
        );
    }
    // X gridlines & labels
    let ticks = ((plot_rect.width() / 110.0).floor() as usize).clamp(4, 10);
    for i in 0..=ticks {
        let frac = i as f32 / ticks as f32;
        let x = plot_rect.left() + frac * plot_rect.width();
        let tv = t0 + f64::from(frac) * span;
        painter.line_segment(
            [Pos2::new(x, plot_rect.top()), Pos2::new(x, plot_rect.bottom())],
            Stroke::new(0.8, grid_col),
        );
        let tick_align = if i == 0 {
            Align2::LEFT_CENTER
        } else if i == ticks {
            Align2::RIGHT_CENTER
        } else {
            Align2::CENTER_CENTER
        };
        painter.text(
            Pos2::new(x, plot_rect.bottom() + 11.0),
            tick_align,
            format!("{tv:.1}s"),
            FontId::new(10.5, FontFamily::Monospace),
            muted_col,
        );
    }
    painter.rect_stroke(plot_rect, 0.0, Stroke::new(1.0, grid_col), egui::StrokeKind::Inside);

    let plot_painter = ui.painter_at(plot_rect);
    let mut any_points = false;
    for (i, series) in state.field_series.iter().enumerate() {
        let Some(p) = state.field_plots.get(i) else {
            continue;
        };
        if !p.enabled || series.is_empty() {
            continue;
        }
        any_points = true;
        let col = p
            .color_hex
            .as_deref()
            .and_then(ARGBColor::parse_hex)
            .unwrap_or(ARGBColor::rgb(0, 122, 255))
            .to_color32();
        let start = series.partition_point(|(x, _)| *x < t0).saturating_sub(1);
        let end = (series.partition_point(|(x, _)| *x <= t0 + span) + 1).min(series.len());
        let mut pts = Vec::with_capacity(end - start);
        for &(x, y) in &series[start..end] {
            let px = time_to_x(x, t0, span, plot_rect);
            let py = plot_rect.bottom()
                - (((y - y_min) / (y_max - y_min)) as f32) * plot_rect.height();
            pts.push(Pos2::new(px, py));
        }
        if pts.len() >= 2 {
            plot_painter.add(Shape::line(pts, Stroke::new(1.8, col)));
        } else if let Some(&pt) = pts.first() {
            plot_painter.circle_filled(pt, 3.0, col);
        }
    }

    if !any_points {
        plot_painter.text(
            plot_rect.center(),
            Align2::CENTER_CENTER,
            "暂无协议字段采样点（开启帧解析并接收匹配帧后自动绘制多通道曲线）",
            FontId::new(12.5, FontFamily::Proportional),
            muted_col,
        );
        return;
    }

    // Anchor line
    if let Some(at) = state.field_anchor_sec {
        let ax = time_to_x(at, t0, span, plot_rect);
        if ax >= plot_rect.left() && ax <= plot_rect.right() {
            plot_painter.line_segment(
                [Pos2::new(ax, plot_rect.top()), Pos2::new(ax, plot_rect.bottom())],
                Stroke::new(1.4, palette.color32(idx::ACCENT)),
            );
        }
    }

    // Hover crosshair + snapped dots + Δy readout card
    if let Some(hp) = response.hover_pos()
        && plot_rect.contains(hp)
    {
        plot_painter.line_segment(
            [Pos2::new(hp.x, plot_rect.top()), Pos2::new(hp.x, plot_rect.bottom())],
            Stroke::new(1.0, muted_col),
        );
        let cur_t = t0 + f64::from((hp.x - plot_rect.left()) / plot_rect.width().max(1.0)) * span;
        let mut lines = vec![format!("t = {cur_t:.2} s")];
        if let Some(at) = state.field_anchor_sec {
            lines.push(format!("Δt = {:.2} s", (cur_t - at).abs()));
        }
        for (i, series) in state.field_series.iter().enumerate() {
            let Some(p) = state.field_plots.get(i) else {
                continue;
            };
            if !p.enabled || series.is_empty() {
                continue;
            }
            if let Some((sx, sy)) = nearest_sample(series, cur_t) {
                let col = p
                    .color_hex
                    .as_deref()
                    .and_then(ARGBColor::parse_hex)
                    .unwrap_or(ARGBColor::rgb(0, 122, 255))
                    .to_color32();
                let px = time_to_x(sx, t0, span, plot_rect);
                let py = plot_rect.bottom()
                    - (((sy - y_min) / (y_max - y_min)) as f32) * plot_rect.height();
                plot_painter.circle_filled(Pos2::new(px, py), 4.0, col);
                plot_painter.circle_stroke(Pos2::new(px, py), 4.0, Stroke::new(1.2, Color32::WHITE));
                let delta_str = state
                    .field_anchor_sec
                    .and_then(|at| nearest_sample(series, at))
                    .map(|(_, ay)| format!(" (Δ {:+.2})", sy - ay))
                    .unwrap_or_default();
                lines.push(format!("{}: {:.3} {}{}", p.name, sy, p.unit, delta_str));
            }
        }
        paint_floating_readout_card(&plot_painter, plot_rect, hp, &lines, palette);
    }
}

fn paint_floating_readout_card(
    painter: &egui::Painter,
    plot_rect: Rect,
    cursor: Pos2,
    lines: &[String],
    palette: &Palette52,
) {
    let font_id = FontId::new(11.0, FontFamily::Monospace);
    let line_h = 15.0;
    let max_chars = lines.iter().map(|s| s.chars().count()).max().unwrap_or(12);
    let card_w = (max_chars as f32 * 7.2 + 20.0).clamp(150.0, 290.0);
    let card_h = lines.len() as f32 * line_h + 12.0;

    let mut x = cursor.x + 12.0;
    if x + card_w > plot_rect.right() - 4.0 {
        x = (cursor.x - card_w - 12.0).max(plot_rect.left() + 4.0);
    }
    let y = (cursor.y - card_h * 0.5).clamp(plot_rect.top() + 4.0, (plot_rect.bottom() - card_h - 4.0).max(plot_rect.top() + 4.0));
    let card_r = Rect::from_min_size(Pos2::new(x, y), vec2(card_w, card_h));

    let pop = palette.get(idx::POP_BG);
    painter.rect_filled(
        card_r,
        CornerRadius::same(8),
        Color32::from_rgba_unmultiplied(pop.r, pop.g, pop.b, 240),
    );
    painter.rect_stroke(
        card_r,
        CornerRadius::same(8),
        Stroke::new(1.0, palette.color32(idx::CONTROL_BORDER)),
        egui::StrokeKind::Inside,
    );
    for (i, line) in lines.iter().enumerate() {
        let fg = if i == 0 {
            palette.color32(idx::TINT_TEXT)
        } else {
            palette.color32(idx::TEXT)
        };
        painter.text(
            Pos2::new(card_r.left() + 9.0, card_r.top() + 6.0 + i as f32 * line_h),
            Align2::LEFT_TOP,
            line,
            font_id.clone(),
            fg,
        );
    }
}

fn time_to_x(t: f64, t0: f64, span: f64, plot_rect: Rect) -> f32 {
    plot_rect.left() + (((t - t0) / span) as f32) * plot_rect.width()
}

fn find_byte_at(decoded: &[DecodedByte], t: f64) -> Option<&DecodedByte> {
    let idx_hi = decoded.partition_point(|b| b.start_sec <= t);
    if idx_hi == 0 {
        return None;
    }
    let cand = &decoded[idx_hi - 1];
    if t <= cand.start_sec + cand.bit_sec * 10.0 {
        Some(cand)
    } else {
        None
    }
}

fn nearest_sample(series: &[(f64, f64)], t: f64) -> Option<(f64, f64)> {
    if series.is_empty() {
        return None;
    }
    let i = series.partition_point(|(x, _)| *x < t);
    if i == 0 {
        return Some(series[0]);
    }
    if i >= series.len() {
        return series.last().copied();
    }
    let a = series[i - 1];
    let b = series[i];
    if (t - a.0).abs() <= (b.0 - t).abs() {
        Some(a)
    } else {
        Some(b)
    }
}

#[must_use]
pub fn format_time_sec(sec: f64) -> String {
    let abs = sec.abs();
    if abs < 1e-3 {
        format!("{:.1} µs", sec * 1e6)
    } else if abs < 1.0 {
        format!("{:.2} ms", sec * 1e3)
    } else {
        format!("{sec:.3} s")
    }
}

#[must_use]
pub fn format_freq_hz(hz: f64) -> String {
    if hz >= 1e6 {
        format!("{:.2} MHz", hz / 1e6)
    } else if hz >= 1e3 {
        format!("{:.2} kHz", hz / 1e3)
    } else {
        format!("{hz:.1} Hz")
    }
}

/// Legacy single-channel Spike waveform canvas (kept for existing Spike bench/tests).
pub fn draw_waveform_canvas(
    ui: &mut Ui,
    dec: &UartWaveDecoder,
    state: &mut WaveformViewState,
    wave_color: Color32,
    bg_color: Color32,
    grid_color: Color32,
    height: f32,
) -> Response {
    let desired = Vec2::new(ui.available_width().max(200.0), height.max(120.0));
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, bg_color);
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, grid_color),
        egui::StrokeKind::Inside,
    );
    if dec.points.len() < 2 {
        return response;
    }
    let pad_y = 18.0;
    let y_high = rect.top() + pad_y;
    let y_low = rect.bottom() - pad_y;
    let t0 = state.t_min;
    let span = (state.t_max - state.t_min).max(1e-9);
    let width_px = rect.width().max(1.0);
    let start_idx = dec.points.partition_point(|p| p.time_sec < t0).saturating_sub(1);
    let end_idx = (dec.points.partition_point(|p| p.time_sec <= state.t_max) + 1).min(dec.points.len());
    let visible = &dec.points[start_idx..end_idx];
    let stroke = Stroke::new(1.5, wave_color);
    let cols = (width_px.ceil() as usize).max(1);
    if visible.len() <= cols * 2 {
        let pts: Vec<Pos2> = visible
            .iter()
            .map(|p| {
                let x = rect.left() + (((p.time_sec - t0) / span) as f32) * width_px;
                let y = if p.level > 0.5 { y_high } else { y_low };
                Pos2::new(x, y)
            })
            .collect();
        painter.add(Shape::line(pts, stroke));
    } else {
        let mut col_min = vec![f32::INFINITY; cols];
        let mut col_max = vec![f32::NEG_INFINITY; cols];
        for p in visible {
            let frac = ((p.time_sec - t0) / span) as f32;
            let col = ((frac * cols as f32).floor() as isize).clamp(0, cols as isize - 1) as usize;
            let y = if p.level > 0.5 { y_high } else { y_low };
            col_min[col] = col_min[col].min(y);
            col_max[col] = col_max[col].max(y);
        }
        let mut poly = Vec::with_capacity(cols * 2);
        for c in 0..cols {
            if col_min[c].is_finite() {
                let x = rect.left() + c as f32 + 0.5;
                poly.push(Pos2::new(x, col_min[c]));
                if (col_max[c] - col_min[c]).abs() > 0.5 {
                    poly.push(Pos2::new(x, col_max[c]));
                }
            }
        }
        painter.add(Shape::line(poly, stroke));
    }
    response
}

/// Offscreen 2x PNG export for stacked RX/TX UART waveform via `tiny-skia 0.11` + `png 0.17`.
#[allow(clippy::too_many_arguments)]
pub fn export_dual_uart_png(
    rx_edges: &[WaveEdge],
    tx_edges: &[WaveEdge],
    rx_decoded: &[DecodedByte],
    tx_decoded: &[DecodedByte],
    t_min: f64,
    t_max: f64,
    palette: &Palette52,
    width: u32,
    height: u32,
    output_path: &Path,
) -> io::Result<f64> {
    let start = Instant::now();
    let w = width.max(640);
    let h = height.max(320);
    let mut pixmap = Pixmap::new(w, h)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid pixmap size"))?;
    let bg = palette.get(idx::PANEL);
    pixmap.fill(Color::from_rgba8(bg.r, bg.g, bg.b, 255));

    let grid = palette.get(idx::SEPARATOR);
    let mut grid_paint = Paint::default();
    grid_paint.set_color_rgba8(grid.r, grid.g, grid.b, 255);
    let mut gb = PathBuilder::new();
    for i in 1..10 {
        let x = (w as f32) * (i as f32 / 10.0);
        gb.move_to(x, 0.0);
        gb.line_to(x, h as f32);
    }
    gb.move_to(0.0, h as f32 * 0.5);
    gb.line_to(w as f32, h as f32 * 0.5);
    if let Some(gp) = gb.finish() {
        pixmap.stroke_path(&gp, &grid_paint, &SkiaStroke { width: 1.2, ..Default::default() }, Transform::identity(), None);
    }

    let span = (t_max - t_min).max(1e-9);
    let rx_hi = h as f32 * 0.12;
    let rx_lo = h as f32 * 0.42;
    let tx_hi = h as f32 * 0.58;
    let tx_lo = h as f32 * 0.88;

    let fe_col = palette.get(idx::ERR);
    let mut fe_paint = Paint::default();
    fe_paint.set_color_rgba8(fe_col.r, fe_col.g, fe_col.b, 64);
    for (decoded, y0, y1) in [(rx_decoded, rx_hi - 8.0, rx_lo + 8.0), (tx_decoded, tx_hi - 8.0, tx_lo + 8.0)] {
        for b in decoded.iter().filter(|b| b.framing_error) {
            let x0 = (((b.start_sec - t_min) / span) as f32 * w as f32).clamp(0.0, w as f32);
            let x1 = ((((b.start_sec + b.bit_sec * 10.0) - t_min) / span) as f32 * w as f32).clamp(0.0, w as f32);
            if x1 > x0
                && let Some(r) = tiny_skia::Rect::from_ltrb(x0, y0, x1, y1)
            {
                pixmap.fill_rect(r, &fe_paint, Transform::identity(), None);
            }
        }
    }

    let draw_lane_skia = |pixmap: &mut Pixmap, edges: &[WaveEdge], y_hi: f32, y_lo: f32, col: ARGBColor| {
        if edges.is_empty() {
            return;
        }
        let s_idx = edges.partition_point(|e| e.time_sec < t_min);
        let e_idx = edges.partition_point(|e| e.time_sec <= t_max);
        let init_lvl = if s_idx == 0 { 1 } else { edges[s_idx - 1].level };
        let y_for = |lvl: i32| if lvl != 0 { y_hi } else { y_lo };
        let mut pb = PathBuilder::new();
        let mut cur_y = y_for(init_lvl);
        pb.move_to(0.0, cur_y);
        for e in &edges[s_idx..e_idx] {
            let x = (((e.time_sec - t_min) / span) as f32) * w as f32;
            let ny = y_for(e.level);
            pb.line_to(x, cur_y);
            pb.line_to(x, ny);
            cur_y = ny;
        }
        pb.line_to(w as f32, cur_y);
        if let Some(path) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color_rgba8(col.r, col.g, col.b, 255);
            paint.anti_alias = true;
            pixmap.stroke_path(
                &path,
                &paint,
                &SkiaStroke { width: 2.5, ..Default::default() },
                Transform::identity(),
                None,
            );
        }
    };

    draw_lane_skia(&mut pixmap, rx_edges, rx_hi, rx_lo, palette.get(idx::WAVE_RX));
    draw_lane_skia(&mut pixmap, tx_edges, tx_hi, tx_lo, palette.get(idx::WAVE_TX));

    write_pixmap_png(&pixmap, output_path)?;
    Ok(start.elapsed().as_secs_f64() * 1000.0)
}

#[allow(clippy::too_many_arguments)]
pub fn export_field_plot_png(
    plots: &[FieldPlotDto],
    series: &[Vec<(f64, f64)>],
    t_min: f64,
    t_max: f64,
    palette: &Palette52,
    width: u32,
    height: u32,
    output_path: &Path,
) -> io::Result<f64> {
    let start = Instant::now();
    let w = width.max(640);
    let h = height.max(320);
    let mut pixmap = Pixmap::new(w, h)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid pixmap size"))?;
    let bg = palette.get(idx::PANEL);
    pixmap.fill(Color::from_rgba8(bg.r, bg.g, bg.b, 255));

    let span = (t_max - t_min).max(1e-3);
    let mut y_min = f64::INFINITY;
    let mut y_max = f64::NEG_INFINITY;
    for (i, s) in series.iter().enumerate() {
        if !plots.get(i).is_some_and(|p| p.enabled) {
            continue;
        }
        for &(x, y) in s {
            if x >= t_min && x <= t_max && y.is_finite() {
                y_min = y_min.min(y);
                y_max = y_max.max(y);
            }
        }
    }
    if !y_min.is_finite() || !y_max.is_finite() {
        y_min = 0.0;
        y_max = 100.0;
    } else if (y_max - y_min).abs() < 1e-6 {
        y_min -= 1.0;
        y_max += 1.0;
    }

    let pad = 36.0;
    for (i, s) in series.iter().enumerate() {
        let Some(p) = plots.get(i) else {
            continue;
        };
        if !p.enabled || s.len() < 2 {
            continue;
        }
        let col = p
            .color_hex
            .as_deref()
            .and_then(ARGBColor::parse_hex)
            .unwrap_or(ARGBColor::rgb(0, 122, 255));
        let mut pb = PathBuilder::new();
        let mut first = true;
        for &(x, y) in s {
            if x < t_min || x > t_max {
                continue;
            }
            let px = pad + (((x - t_min) / span) as f32) * (w as f32 - pad * 2.0);
            let py = (h as f32 - pad)
                - (((y - y_min) / (y_max - y_min)) as f32) * (h as f32 - pad * 2.0);
            if first {
                pb.move_to(px, py);
                first = false;
            } else {
                pb.line_to(px, py);
            }
        }
        if let Some(path) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color_rgba8(col.r, col.g, col.b, 255);
            paint.anti_alias = true;
            pixmap.stroke_path(
                &path,
                &paint,
                &SkiaStroke { width: 2.5, ..Default::default() },
                Transform::identity(),
                None,
            );
        }
    }

    write_pixmap_png(&pixmap, output_path)?;
    Ok(start.elapsed().as_secs_f64() * 1000.0)
}

/// Legacy Spike 60K PNG export (kept for backwards compatibility with Spike benches/tests).
pub fn export_waveform_png(
    dec: &UartWaveDecoder,
    t_min: f64,
    t_max: f64,
    width: u32,
    height: u32,
    output_path: &Path,
) -> io::Result<f64> {
    let start = Instant::now();
    let w = width.max(320);
    let h = height.max(180);
    let mut pixmap = Pixmap::new(w, h)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid pixmap size"))?;
    pixmap.fill(Color::from_rgba8(242, 242, 247, 255));

    if dec.points.len() >= 2 {
        let span = (t_max - t_min).max(1e-9);
        let pad_y = (h as f32) * 0.15;
        let y_high = pad_y;
        let y_low = (h as f32) - pad_y;
        let start_idx = dec.points.partition_point(|p| p.time_sec < t_min).saturating_sub(1);
        let end_idx = (dec.points.partition_point(|p| p.time_sec <= t_max) + 1).min(dec.points.len());
        let visible = &dec.points[start_idx..end_idx];

        let mut pb = PathBuilder::new();
        let cols = w as usize;
        let mut col_min = vec![f32::INFINITY; cols];
        let mut col_max = vec![f32::NEG_INFINITY; cols];
        for p in visible {
            let frac = ((p.time_sec - t_min) / span) as f32;
            let c = ((frac * cols as f32).floor() as isize).clamp(0, cols as isize - 1) as usize;
            let y = if p.level > 0.5 { y_high } else { y_low };
            col_min[c] = col_min[c].min(y);
            col_max[c] = col_max[c].max(y);
        }
        let mut first_pt = true;
        for c in 0..cols {
            if col_min[c].is_finite() {
                let x = c as f32 + 0.5;
                if first_pt {
                    pb.move_to(x, col_min[c]);
                    first_pt = false;
                } else {
                    pb.line_to(x, col_min[c]);
                }
                if (col_max[c] - col_min[c]).abs() > 0.5 {
                    pb.line_to(x, col_max[c]);
                }
            }
        }
        if let Some(path) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color_rgba8(0, 122, 255, 255);
            paint.anti_alias = true;
            pixmap.stroke_path(
                &path,
                &paint,
                &SkiaStroke { width: 2.0, ..Default::default() },
                Transform::identity(),
                None,
            );
        }
    }

    write_pixmap_png(&pixmap, output_path)?;
    Ok(start.elapsed().as_secs_f64() * 1000.0)
}

fn write_pixmap_png(pixmap: &Pixmap, output_path: &Path) -> io::Result<()> {
    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(output_path)?;
    let w_buf = BufWriter::new(file);
    let mut encoder = png::Encoder::new(w_buf, pixmap.width(), pixmap.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| io::Error::other(e.to_string()))?;
    writer
        .write_image_data(pixmap.data())
        .map_err(|e| io::Error::other(e.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_60k_waveform_png_succeeds() {
        let dec = UartWaveDecoder::synthetic_60k(115_200);
        let dir = std::env::temp_dir();
        let out = dir.join(format!("st_wave_test_{}.png", std::process::id()));
        let t_max = dec.points.last().map_or(0.1, |p| p.time_sec);
        let ms = export_waveform_png(&dec, 0.0, t_max, 1920, 640, &out).unwrap();
        assert!(out.is_file());
        assert!(std::fs::metadata(&out).unwrap().len() > 1024);
        assert!(ms >= 0.0);
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn dual_uart_and_field_png_exports_succeed() {
        let mut st = ChartViewState::default();
        st.seed_demo_data();
        assert!(!st.rx_decoded.is_empty());
        assert!(!st.tx_decoded.is_empty());
        let pal = Palette52::default();
        let dir = std::env::temp_dir();
        let p1 = dir.join(format!("st_dual_uart_{}.png", std::process::id()));
        let p2 = dir.join(format!("st_field_plot_{}.png", std::process::id()));
        st.active_tab = 0;
        st.export_active_png(&pal, &p1).unwrap();
        st.active_tab = 1;
        st.export_active_png(&pal, &p2).unwrap();
        assert!(std::fs::metadata(&p1).unwrap().len() > 1024);
        assert!(std::fs::metadata(&p2).unwrap().len() > 1024);
        let _ = std::fs::remove_file(&p1);
        let _ = std::fs::remove_file(&p2);
    }
}
