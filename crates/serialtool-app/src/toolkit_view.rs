//! View 5: Embedded Developer Toolkit (`ToolkitView`) — 1:1 visual & functional port of v1.8.5
//! `Views/ToolsViewPanel.xaml` & all 7 embedded engineering panels (`Views/Tools/*.xaml`)
//! matching `parity_audit/v185/06_toolkit.png`.
//!
//! Settings persistence discipline:
//! - Only preferences (`ToolsSettingsDto`) are persisted to `Config/tools_settings.json` (300ms debounce).
//! - User input drafts (text, HEX, Modbus frames, IP, MAC, etc.) are strictly kept in memory and NEVER saved!

mod endian;
mod hardware;
mod layout;
mod protocol;
mod rgb;
mod time;
mod transition;
#[cfg(test)]
mod tests;

use std::time::{Duration, Instant};

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Id, Layout, Margin, Order, Pos2,
    Rect, RichText, ScrollArea, Sense, Stroke, Ui, vec2,
};
use serialtool_core::config::ToolsSettingsDto;
use serialtool_core::toolkit::{
    AsciiFilterMode, AsciiTableData, BitRegisterModel, BitWidth, ChecksumCalculator,
    CustomCrcParams, EncodingConverter, FloatEndianConverter, HardwareNetworkConverter,
    HexOutputFormat, ModbusBuildRequest, ModbusFunctionCode, ModbusHelper, ModbusTransport,
    RtcBcdLayout, TextEncodingKind, TimestampRtcConverter, TimestampSnapshot, UartFrameSpec,
    UartParityMode, UartTimingCalculator,
};
use serialtool_ui::{
    ButtonKind, IconId, Palette52, animate_bool_cubic, animate_hover, animate_segment_pill,
    animations_enabled, borderless_icon_btn, eval_toast_anim, icon_text_button, idx, input,
    ios_switch_xs, lerp_color, paint_icon, pill_badge, rounded_checkbox, segmented_control,
    styled_combo,
    widgets::{CONTROL_HEIGHT, control_text, help_at, help_button},
};

const TOOL_NAV_ITEMS: &[(IconId, &str, &str)] = &[
    (IconId::ToolEncode, "编码互转", "在文本、HEX 和 Base64 之间转换，并生成 C 数组等格式。"),
    (IconId::ToolChecksum, "校验与 CRC", "计算 XOR、累加和、LRC 和 CRC，可自定义 CRC 参数。"),
    (IconId::ToolBits, "进制与位图", "转换二、八、十和十六进制数，查看寄存器并提取位段。"),
    (IconId::ToolFloat, "浮点与字节序", "对比不同字节序的整数和浮点数，查看 IEEE-754 位结构。"),
    (IconId::ToolTime, "时间与字符", "转换时间戳和 BCD 时钟数据，查找 ASCII 字符。"),
    (IconId::ToolProtocol, "串口与协议", "构造或解析 Modbus 报文，计算 UART 时序与波特率误差。"),
    (IconId::ToolHardware, "硬件与网络", "转换 RGB565、ADC 采样值、IPv4 地址和 MAC 地址。"),
];

/// Persistent & ephemeral UI state for View 5 (`ToolkitView`).
#[derive(Debug, Clone)]
pub struct ToolkitViewState {
    pub settings: ToolsSettingsDto,
    pub copy_toast: Option<(String, Instant)>,

    // Tool 1: Encoding (ephemeral drafts)
    pub enc_text_input: String,
    pub enc_hex_input: String,
    pub enc_base64_input: String,
    pub enc_escape_mode: bool,
    pub enc_bytes: Vec<u8>,
    pub enc_error: Option<String>,

    // Tool 2: Checksum & Rocksoft Custom CRC
    pub ck_input: String,
    pub ck_error: Option<String>,

    // Tool 3: Bit & Register
    pub reg_value: u64,
    pub reg_hex_buf: String,
    pub reg_dec_buf: String,
    pub reg_oct_buf: String,
    pub reg_bin_buf: String,
    pub reg_slice_hi: usize,
    pub reg_slice_lo: usize,
    pub reg_shift_cnt: usize,
    pub reg_error: Option<String>,

    // Tool 4: Float & Endian
    pub flt_hex_input: String,
    pub flt_num_input: String,
    pub flt_error: Option<String>,

    // Tool 5: Time & ASCII
    pub ts_unix_s_buf: String,
    pub ts_unix_ms_buf: String,
    pub ts_dt_buf: String,
    pub ts_bcd_buf: String,
    pub ts_use_utc_bcd: bool,
    pub ts_snapshot: TimestampSnapshot,
    pub ts_error: Option<String>,
    pub ascii_query: String,

    // Tool 6: Modbus & UART Timing
    pub mb_slave_id: u8,
    pub mb_fc_idx: usize,
    pub mb_start_addr: String,
    pub mb_quantity: String,
    pub mb_single_val: String,
    pub mb_single_coil_on: bool,
    pub mb_multi_vals: String,
    pub mb_tx_id: u16,
    pub mb_decode_input: String,

    // Tool 7: Hardware & Network
    rgb: rgb::Picker,
    pub adc_mode: usize,
    pub adc_raw_buf: String,
    pub adc_pin_v_buf: String,
    pub adc_vin_buf: String,
    pub ip_input: String,
    pub mac_input: String,
}

impl ToolkitViewState {
    #[must_use]
    pub fn from_settings(settings: ToolsSettingsDto) -> Self {
        let norm = settings.normalized();
        let snap = TimestampRtcConverter::from_now(false);
        let init_reg: u64 = 0x1A2B_3C4D;
        let width = bit_width_from_idx(norm.bit_width_index.unwrap_or(2));
        let signed = norm.bit_signed.unwrap_or(false);

        let mut s = Self {
            settings: norm,
            copy_toast: None,

            // Match `06_toolkit.png` clean empty placeholder state by default (user can click 「示例」!)
            enc_text_input: String::new(),
            enc_hex_input: String::new(),
            enc_base64_input: String::new(),
            enc_escape_mode: false,
            enc_bytes: Vec::new(),
            enc_error: None,

            ck_input: "01 03 00 00 00 02".into(),
            ck_error: None,

            reg_value: BitRegisterModel::mask(init_reg, width),
            reg_hex_buf: BitRegisterModel::format_hex(init_reg, width, false, true),
            reg_dec_buf: BitRegisterModel::format_dec(init_reg, width, signed),
            reg_oct_buf: BitRegisterModel::format_oct(init_reg, width),
            reg_bin_buf: BitRegisterModel::format_bin(init_reg, width, true),
            reg_slice_hi: 15,
            reg_slice_lo: 8,
            reg_shift_cnt: 1,
            reg_error: None,

            flt_hex_input: "41 C8 00 00".into(),
            flt_num_input: "25.0".into(),
            flt_error: None,

            ts_unix_s_buf: snap.unix_seconds.to_string(),
            ts_unix_ms_buf: snap.unix_milliseconds.to_string(),
            ts_dt_buf: snap.local_time_text.clone(),
            ts_bcd_buf: snap.bcd6_hex.clone().unwrap_or_default(),
            ts_use_utc_bcd: false,
            ts_snapshot: snap,
            ts_error: None,
            ascii_query: String::new(),

            mb_slave_id: 1,
            mb_fc_idx: 2,
            mb_start_addr: "0x0000".into(),
            mb_quantity: "2".into(),
            mb_single_val: "100".into(),
            mb_single_coil_on: true,
            mb_multi_vals: "0x0100, 0x0200".into(),
            mb_tx_id: 1,
            mb_decode_input: "01 03 00 00 00 02 C4 0B".into(),

            rgb: rgb::Picker::default(),
            adc_mode: 0,
            adc_raw_buf: "2048".into(),
            adc_pin_v_buf: "1.65".into(),
            adc_vin_buf: "3.30".into(),
            ip_input: "192.168.1.100".into(),
            mac_input: "AA:BB:CC:11:22:33".into(),
        };
        s.sync_reg_text_buffers();
        s
    }

    fn sync_reg_text_buffers(&mut self) {
        self.reg_error = None;
        let w = bit_width_from_idx(self.settings.bit_width_index.unwrap_or(2));
        let signed = self.settings.bit_signed.unwrap_or(false);
        self.reg_value = BitRegisterModel::mask(self.reg_value, w);
        self.reg_hex_buf = BitRegisterModel::format_hex(self.reg_value, w, false, true);
        self.reg_dec_buf = BitRegisterModel::format_dec(self.reg_value, w, signed);
        self.reg_oct_buf = BitRegisterModel::format_oct(self.reg_value, w);
        self.reg_bin_buf = BitRegisterModel::format_bin(self.reg_value, w, true);
        let max_bit = w.bits() - 1;
        self.reg_slice_hi = self.reg_slice_hi.min(max_bit);
        self.reg_slice_lo = self.reg_slice_lo.min(self.reg_slice_hi);
    }

    fn sync_timestamp_buffers(&mut self, snap: TimestampSnapshot) {
        self.ts_unix_s_buf = snap.unix_seconds.to_string();
        self.ts_unix_ms_buf = snap.unix_milliseconds.to_string();
        self.ts_dt_buf = snap.local_time_text.clone();
        self.ts_bcd_buf = if self.settings.rtc_seven_byte_mode.unwrap_or(false) {
            snap.bcd7_hex.clone().unwrap_or_default()
        } else {
            snap.bcd6_hex.clone().unwrap_or_default()
        };
        self.ts_snapshot = snap;
        self.ts_error = None;
    }

    fn sync_encoding_from_text(&mut self, kind: TextEncodingKind) {
        if self.enc_escape_mode {
            match EncodingConverter::try_unescape_c_string(Some(&self.enc_text_input), kind) {
                Ok(bytes) => {
                    self.enc_hex_input =
                        EncodingConverter::format_bytes(&bytes, HexOutputFormat::SpacedHex);
                    self.enc_base64_input = EncodingConverter::bytes_to_base64(&bytes);
                    self.enc_bytes = bytes;
                    self.enc_error = None;
                }
                Err(err) => self.enc_error = Some(err),
            }
        } else {
            let bytes = EncodingConverter::text_to_bytes(Some(&self.enc_text_input), kind);
            self.enc_hex_input =
                EncodingConverter::format_bytes(&bytes, HexOutputFormat::SpacedHex);
            self.enc_base64_input = EncodingConverter::bytes_to_base64(&bytes);
            self.enc_bytes = bytes;
            self.enc_error = None;
        }
    }
}

/// Output emitted by `draw_toolkit_view`.
#[derive(Debug, Clone, Default)]
pub struct ToolkitViewOutput {
    pub settings_changed: bool,
}

/// Draw View 5 (`ToolkitView`) matching `06_toolkit.png` 1:1.
pub fn draw_toolkit_view(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
) -> ToolkitViewOutput {
    let mut out = ToolkitViewOutput::default();
    let bg = palette.color32(idx::TOOLS_BG);
    let mut selected_tool = state.settings.selected_tool_index.unwrap_or(0).clamp(0, 6) as usize;

    // Evaluate v1.8.5 Copy Toast curve (150ms fade/160ms slide-up -> 1.6s static hold -> 220ms fade/slide-down)
    let toast_sample = if let Some((_, ts)) = state.copy_toast {
        let sample = eval_toast_anim(ts.elapsed().as_secs_f32(), animations_enabled(ui.ctx()));
        if !sample.visible {
            state.copy_toast = None;
            None
        } else {
            if sample.animating {
                ui.ctx().request_repaint();
            } else if let Some(wait_s) = sample.next_wake_sec {
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f32(wait_s));
            }
            Some(sample)
        }
    } else {
        None
    };

    // Left fixed-width 244px navigation card (`06_toolkit.png`)
    egui::Panel::left("toolkit_nav_rail")
        .resizable(false)
        .show_separator_line(false)
        .exact_size(244.0)
        .frame(egui::Frame::new().fill(bg).inner_margin(Margin {
            left: 10,
            right: 4,
            top: 10,
            bottom: 10,
        }))
        .show(ui, |ui| {
            egui::Frame::new()
                .fill(palette.color32(idx::PANEL))
                .stroke(Stroke::new(1.0, palette.color32(idx::BORDER)))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    // Header: blue `IcoTools` + `工具箱` | right `离线` pill
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                        paint_icon(
                            ui,
                            ir.center(),
                            15.5,
                            IconId::Tools,
                            palette.color32(idx::TINT_TEXT),
                        );
                        ui.label(
                            RichText::new("工具箱")
                                .size(13.5)
                                .strong()
                                .color(palette.color32(idx::TEXT)),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            pill_badge(
                                ui,
                                "离线",
                                palette.color32(idx::FILL),
                                palette.color32(idx::MUTED),
                            );
                        });
                    });
                    ui.add_space(10.0);

                    ScrollArea::vertical()
                        .id_salt("toolkit_nav_cards")
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            // Resolve clicks before painting so the indicator and the page start together.
                            let mut slots = Vec::with_capacity(TOOL_NAV_ITEMS.len());
                            for i in 0..TOOL_NAV_ITEMS.len() {
                                let (id, rect) = ui.allocate_space(vec2(ui.available_width(), 44.));
                                let help = rect.with_min_x(rect.right() - 32.);
                                let resp = ui.interact(rect.with_max_x(help.left()), id, Sense::click())
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                let hint = ui.interact(help, id.with("help"), Sense::click());
                                if resp.clicked() && selected_tool != i {
                                    selected_tool = i;
                                    state.settings.selected_tool_index = Some(i as i32);
                                    out.settings_changed = true;
                                }
                                slots.push((rect, resp.hovered(), hint));
                                ui.add_space(4.);
                            }
                            let first_y = slots[0].0.top();
                            let target = slots[selected_tool].0;
                            let (y, _) = animate_segment_pill(
                                ui.ctx(),
                                ui.make_persistent_id("selection"),
                                selected_tool,
                                target.top() - first_y,
                                target.height(),
                            );
                            let active_rect =
                                target.translate(vec2(0., first_y + y - target.top()));
                            ui.painter().rect(
                                active_rect,
                                CornerRadius::same(11),
                                palette.color32(idx::TINT_BG),
                                Stroke::new(1.5, palette.color32(idx::ACCENT)),
                                egui::StrokeKind::Inside,
                            );
                            for (i, &(ico, title, detail)) in TOOL_NAV_ITEMS.iter().enumerate() {
                                let (rect, hovered, hint) = slots[i].clone();
                                let active = i == selected_tool;
                                let sel_t = animate_bool_cubic(
                                    ui.ctx(),
                                    ui.make_persistent_id(("tk_nav_sel", i)),
                                    active,
                                    0.16,
                                    0.14,
                                );
                                let hov_t = animate_hover(
                                    ui.ctx(),
                                    ui.make_persistent_id(("tk_nav_hov", i)),
                                    !active && hovered,
                                );
                                if hov_t > 0.01 {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(11),
                                        lerp_color(
                                            Color32::TRANSPARENT,
                                            palette.color32(idx::HOVER),
                                            hov_t,
                                        ),
                                    );
                                }
                                // 32x32 rounded icon box
                                let ico_box = Rect::from_min_size(
                                    Pos2::new(rect.left() + 9.0, rect.center().y - 16.0),
                                    vec2(32.0, 32.0),
                                );
                                let ico_bg = lerp_color(
                                    palette.color32(idx::FILL),
                                    palette.color32(idx::PANEL),
                                    sel_t,
                                );
                                let ico_fg = lerp_color(
                                    palette.color32(idx::MUTED),
                                    palette.color32(idx::ACCENT),
                                    sel_t,
                                );
                                ui.painter()
                                    .rect_filled(ico_box, CornerRadius::same(9), ico_bg);
                                paint_icon(ui, ico_box.center(), 16.0, ico, ico_fg);


                                let text_x = ico_box.right() + 10.0;
                                let title_col = lerp_color(
                                    palette.color32(idx::TEXT),
                                    palette.color32(idx::TINT_TEXT),
                                    sel_t,
                                );
                                let label = rect.with_min_x(text_x).with_max_x(hint.rect.left());
                                control_text(ui, label, Align::LEFT, title, FontId::proportional(12.8), title_col);
                                help_at(ui, palette, rect, hint, title, detail);
                            }
                        });
                });
        });

    // Right active tool workspace with smooth directional switch transition
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(bg).inner_margin(Margin {
            left: 4,
            right: 10,
            top: 10,
            bottom: 10,
        }))
        .show(ui, |ui| {
            transition::slide(
                ui,
                "toolkit_pages",
                selected_tool,
                egui::Vec2::Y,
                |ui, tool| match tool {
                    4 => draw_tool_time_ascii(ui, palette, state, &mut out),
                    5 => draw_tool_modbus_uart(ui, palette, state, &mut out),
                    6 => draw_tool_hardware_net(ui, palette, state, &mut out),
                    _ => transition::scroll(ui, |ui| match tool {
                        0 => draw_tool_encoding(ui, palette, state, &mut out),
                        1 => draw_tool_checksum(ui, palette, state, &mut out),
                        2 => draw_tool_bit_register(ui, palette, state, &mut out),
                        _ => endian::draw(ui, palette, state, &mut out),
                    }),
                },
            );
        });

    // Floating bottom-right ephemeral copy Toast matching `ToolsViewPanel.xaml` (slide-up + fade-in, hold, slide-down + fade-out)
    if let (Some((toast, _)), Some(sample)) = (state.copy_toast.as_ref(), toast_sample) {
        egui::Area::new(Id::NULL.with("toolkit_copy_toast"))
            .order(Order::Foreground)
            .fade_in(false)
            .anchor(Align2::RIGHT_BOTTOM, vec2(-22.0, -22.0 + sample.y_offset))
            .show(ui.ctx(), |ui| {
                ui.multiply_opacity(sample.opacity);
                egui::Frame::new()
                    .fill(palette.color32(idx::POP_BG))
                    .stroke(Stroke::new(1.0, palette.color32(idx::BORDER)))
                    .corner_radius(CornerRadius::same(18))
                    .inner_margin(Margin::symmetric(14, 7))
                    .shadow(ui.style().visuals.popup_shadow)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let (ir, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            paint_icon(
                                ui,
                                ir.center(),
                                13.5,
                                IconId::CheckCircle,
                                palette.color32(idx::OK),
                            );
                            ui.label(
                                RichText::new(toast)
                                    .size(12.0)
                                    .strong()
                                    .color(palette.color32(idx::TEXT)),
                            );
                        });
                    });
            });
    }

    out
}

fn copy_text_with_toast(ui: &Ui, state: &mut ToolkitViewState, label: &str, text: &str) {
    ui.ctx().copy_text(text.to_owned());
    state.copy_toast = Some((format!("已复制 {label}"), Instant::now()));
}

// =========================================================================
// Tool 1: 编码互转 — 1:1 match with `06_toolkit.png` & `EncodingToolPanel.xaml`
// =========================================================================
fn draw_tool_encoding(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut charset_idx = state
        .settings
        .encode_charset_index
        .unwrap_or(1)
        .clamp(0, 2) as usize;
    let kind = match charset_idx {
        0 => TextEncodingKind::Ascii,
        2 => TextEncodingKind::Gbk,
        _ => TextEncodingKind::Utf8,
    };

    // Card 1: `文本 ↔ HEX 双向互转` + side-by-side editors + 5-row `多格式快捷输出`
    palette
        .card_frame()
        .inner_margin(Margin {
            left: 14,
            right: 14,
            top: 12,
            bottom: 14,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Top bar: `IcoToolEncode` `文本` [↔ vector] `HEX 双向互转` `[N 字节]` | right `ASCII|UTF-8|GBK` `示例` `清空`
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                paint_icon(
                    ui,
                    ir.center(),
                    15.0,
                    IconId::ToolEncode,
                    palette.color32(idx::TINT_TEXT),
                );
                ui.label(
                    RichText::new("文本")
                        .size(13.0)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );
                // Crisp vector bidirectional arrow `↔` (zero font tofu!)
                let (ar, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                let ap = ui.painter();
                let ac = Stroke::new(1.4, palette.color32(idx::TEXT));
                let cy = ar.center().y;
                ap.line_segment([Pos2::new(ar.left() + 1.5, cy), Pos2::new(ar.right() - 1.5, cy)], ac);
                ap.line_segment([Pos2::new(ar.left() + 4.5, cy - 3.0), Pos2::new(ar.left() + 1.5, cy)], ac);
                ap.line_segment([Pos2::new(ar.left() + 4.5, cy + 3.0), Pos2::new(ar.left() + 1.5, cy)], ac);
                ap.line_segment([Pos2::new(ar.right() - 4.5, cy - 3.0), Pos2::new(ar.right() - 1.5, cy)], ac);
                ap.line_segment([Pos2::new(ar.right() - 4.5, cy + 3.0), Pos2::new(ar.right() - 1.5, cy)], ac);
                ui.label(
                    RichText::new("HEX 双向互转")
                        .size(13.0)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );
                pill_badge(
                    ui,
                    &format!("{} 字节", state.enc_bytes.len()),
                    palette.color32(idx::FILL),
                    palette.color32(idx::MUTED),
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        Some(IconId::Eraser),
                        "清空",
                        vec2(64.0, CONTROL_HEIGHT),
                    )
                    .clicked()
                    {
                        state.enc_text_input.clear();
                        state.enc_hex_input.clear();
                        state.enc_base64_input.clear();
                        state.enc_bytes.clear();
                        state.enc_error = None;
                    }
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        None,
                        "示例",
                        vec2(52.0, CONTROL_HEIGHT),
                    )
                    .clicked()
                    {
                        state.enc_text_input = "AT+VER?\r\n".into();
                        state.sync_encoding_from_text(kind);
                    }
                    if segmented_control(
                        ui,
                        palette,
                        "tk_enc_charset",
                        &["ASCII", "UTF-8", "GBK"],
                        &mut charset_idx,
                        CONTROL_HEIGHT,
                        48.0,
                    ) {
                        state.settings.encode_charset_index = Some(charset_idx as i32);
                        let new_kind = match charset_idx {
                            0 => TextEncodingKind::Ascii,
                            2 => TextEncodingKind::Gbk,
                            _ => TextEncodingKind::Utf8,
                        };
                        state.sync_encoding_from_text(new_kind);
                        out.settings_changed = true;
                    }
                });
            });

            if let Some(ref err) = state.enc_error {
                ui.add_space(8.0);
                egui::Frame::new()
                    .fill(palette.color32(idx::DANGER_BG))
                    .stroke(Stroke::new(0.8, palette.color32(idx::ERR)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (ir, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            paint_icon(ui, ir.center(), 13.5, IconId::Warn, palette.color32(idx::ERR));
                            ui.label(RichText::new(err).size(12.0).color(palette.color32(idx::ERR)));
                        });
                    });
            }

            ui.add_space(10.0);

            // Side-by-side 50/50 editors matching `06_toolkit.png`!
            let half_w = ((ui.available_width() - 10.0) * 0.5).max(180.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;

                // Left: 文本内容
                ui.allocate_ui_with_layout(
                    vec2(half_w, 152.0),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("文本内容")
                                    .size(11.5)
                                    .color(palette.color32(idx::MUTED)),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if borderless_icon_btn(
                                    ui,
                                    palette,
                                    IconId::Copy,
                                    24.0,
                                    12.5,
                                    "复制文本内容",
                                    false,
                                    false,
                                )
                                .clicked()
                                {
                                    let s = state.enc_text_input.clone();
                                    copy_text_with_toast(ui, state, "文本", &s);
                                }
                                ui.label(
                                    RichText::new("解析转义")
                                        .size(11.5)
                                        .color(palette.color32(idx::TEXT)),
                                );
                                if ios_switch_xs(ui, palette, &mut state.enc_escape_mode).changed()
                                {
                                    state.sync_encoding_from_text(kind);
                                }
                            });
                        });
                        ui.add_space(4.0);
                        if ui
                            .add_sized(
                                vec2(half_w, 118.0),
                                input::mono_multiline(&mut state.enc_text_input)
                                    .margin(Margin::symmetric(10, 8))
                                    .hint_text("文本"),
                            )
                            .changed()
                        {
                            state.sync_encoding_from_text(kind);
                        }
                    },
                );

                // Right: HEX 字节流
                ui.allocate_ui_with_layout(
                    vec2(half_w, 152.0),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("HEX 字节流")
                                    .size(11.5)
                                    .color(palette.color32(idx::MUTED)),
                            );
                            help_button(ui, palette, "HEX 字节流", "支持空格、逗号、0x 前缀和 C 数组，例如 AA 55 或 0xAA, 0x55。编辑后会同步更新文本和 Base64。");
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if borderless_icon_btn(
                                    ui,
                                    palette,
                                    IconId::Copy,
                                    24.0,
                                    12.5,
                                    "复制当前 HEX 内容",
                                    false,
                                    false,
                                )
                                .clicked()
                                {
                                    let s = state.enc_hex_input.clone();
                                    copy_text_with_toast(ui, state, "HEX", &s);
                                }
                            });
                        });
                        ui.add_space(4.0);
                        if ui
                            .add_sized(
                                vec2(half_w, 118.0),
                                input::mono_multiline(&mut state.enc_hex_input)
                                    .margin(Margin::symmetric(10, 8))
                                    .hint_text("HEX 字节"),
                            )
                            .changed()
                        {
                            if state.enc_hex_input.trim().is_empty() {
                                state.enc_bytes.clear();
                                state.enc_text_input.clear();
                                state.enc_base64_input.clear();
                                state.enc_error = None;
                            } else {
                                match EncodingConverter::try_parse_hex(Some(&state.enc_hex_input)) {
                                    Ok(bytes) => {
                                        state.enc_text_input =
                                            EncodingConverter::bytes_to_text(&bytes, kind, false);
                                        state.enc_base64_input =
                                            EncodingConverter::bytes_to_base64(&bytes);
                                        state.enc_bytes = bytes;
                                        state.enc_error = None;
                                    }
                                    Err(err) => state.enc_error = Some(err),
                                }
                            }
                        }
                    },
                );
            });

            // 多格式快捷输出 5-row SubCardBorder (`06_toolkit.png`)
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("多格式输出")
                        .size(11.5)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );

            });
            ui.add_space(5.0);

            let formats = [
                ("空格 HEX", HexOutputFormat::SpacedHex),
                ("紧凑 HEX", HexOutputFormat::CompactHex),
                ("0x 列表", HexOutputFormat::Prefix0x),
                ("C 数组 (uint8_t)", HexOutputFormat::CArray),
                ("C 转义串", HexOutputFormat::CEscape),
            ];
            palette
                .subcard_frame()
                .inner_margin(Margin::same(0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (fi, &(label, fmt)) in formats.iter().enumerate() {
                        let val = if state.enc_bytes.is_empty() {
                            String::new()
                        } else {
                            EncodingConverter::format_bytes(&state.enc_bytes, fmt)
                        };
                        if fi > 0 {
                            ui.painter().hline(
                                ui.available_rect_before_wrap().x_range(),
                                ui.cursor().top(),
                                Stroke::new(0.75, palette.color32(idx::SEPARATOR)),
                            );
                        }
                        egui::Frame::new()
                            .inner_margin(Margin::symmetric(12, 7))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.allocate_ui_with_layout(
                                        vec2(114.0, 22.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(label)
                                                    .size(11.5)
                                                    .color(palette.color32(idx::MUTED)),
                                            );
                                        },
                                    );
                                    let val_w = (ui.available_width() - 34.0).max(80.0);
                                    ui.allocate_ui_with_layout(
                                        vec2(val_w, 22.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.set_min_width(val_w);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&val)
                                                        .monospace()
                                                        .size(12.0)
                                                        .color(palette.color32(idx::TEXT)),
                                                )
                                                .truncate(),
                                            );
                                        },
                                    );
                                    if borderless_icon_btn(
                                        ui,
                                        palette,
                                        IconId::Copy,
                                        24.0,
                                        13.0,
                                        &format!("复制 {label}"),
                                        false,
                                        false,
                                    )
                                    .clicked()
                                        && !val.is_empty()
                                    {
                                        copy_text_with_toast(ui, state, label, &val);
                                    }
                                });
                            });
                    }
                });
        });

    ui.add_space(10.0);

    // Card 2: `Base64 编解码` (`06_toolkit.png`)
    palette
        .card_frame()
        .inner_margin(Margin {
            left: 14,
            right: 14,
            top: 12,
            bottom: 14,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
                paint_icon(
                    ui,
                    ir.center(),
                    14.5,
                    IconId::Layers,
                    palette.color32(idx::MUTED),
                );
                ui.label(
                    RichText::new("Base64 编解码")
                        .size(13.0)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );
                help_button(ui, palette, "Base64", "输入 Base64 可将内容解码为文本和 HEX。修改文本或 HEX 也会更新这里的内容。");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        None,
                        "清空",
                        vec2(48.0, CONTROL_HEIGHT),
                    )
                    .clicked()
                    {
                        state.enc_base64_input.clear();
                        state.enc_text_input.clear();
                        state.enc_hex_input.clear();
                        state.enc_bytes.clear();
                        state.enc_error = None;
                    }
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Tinted,
                        Some(IconId::Copy),
                        "复制 Base64",
                        vec2(102.0, CONTROL_HEIGHT),
                    )
                    .clicked()
                        && !state.enc_base64_input.is_empty()
                    {
                        let s = state.enc_base64_input.clone();
                        copy_text_with_toast(ui, state, "Base64", &s);
                    }
                });
            });
            ui.add_space(8.0);
            if ui
                .add_sized(
                    vec2(ui.available_width(), 68.0),
                    input::mono_multiline(&mut state.enc_base64_input)
                        .margin(Margin::symmetric(10, 8))
                        .hint_text("Base64"),
                )
                .changed()
            {
                if state.enc_base64_input.trim().is_empty() {
                    state.enc_bytes.clear();
                    state.enc_text_input.clear();
                    state.enc_hex_input.clear();
                    state.enc_error = None;
                } else {
                    match EncodingConverter::try_base64_to_bytes(Some(&state.enc_base64_input)) {
                        Ok(bytes) => {
                            state.enc_text_input =
                                EncodingConverter::bytes_to_text(&bytes, kind, false);
                            state.enc_hex_input = EncodingConverter::format_bytes(
                                &bytes,
                                HexOutputFormat::SpacedHex,
                            );
                            state.enc_bytes = bytes;
                            state.enc_error = None;
                        }
                        Err(err) => state.enc_error = Some(err),
                    }
                }
            }
        });
}

// =========================================================================
// Tool 2: 校验与 CRC (16 Standard Checksums + Collapsible Rocksoft Custom CRC)
// =========================================================================
fn draw_tool_checksum(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let is_hex = state.settings.checksum_input_is_hex.unwrap_or(true);
    let mut mode_idx = if is_hex { 0 } else { 1 };
    let mut cs_idx = state
        .settings
        .checksum_text_charset_index
        .unwrap_or(1)
        .clamp(0, 2) as usize;

    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            paint_icon(
                ui,
                ir.center(),
                15.0,
                IconId::ToolChecksum,
                palette.color32(idx::TINT_TEXT),
            );
            ui.label(RichText::new("校验与 CRC").size(13.0).strong());
            help_button(ui, palette, "校验与 CRC", "HEX 输入支持 0x 前缀、逗号和 C 数组。编辑内容后自动重新计算校验值。");
            ui.separator();
            if segmented_control(
                ui,
                palette,
                "tk_ck_mode",
                &["HEX 字节", "文本"],
                &mut mode_idx,
                CONTROL_HEIGHT,
                68.0,
            ) {
                state.settings.checksum_input_is_hex = Some(mode_idx == 0);
                out.settings_changed = true;
            }
            if mode_idx == 1 && ui.available_size_before_wrap().x < 188. {
                ui.end_row();
            }
            if mode_idx == 1
                && segmented_control(
                    ui,
                    palette,
                    "tk_ck_cs",
                    &["ASCII", "UTF-8", "GBK"],
                    &mut cs_idx,
                    CONTROL_HEIGHT,
                    54.0,
                )
            {
                state.settings.checksum_text_charset_index = Some(cs_idx as i32);
                out.settings_changed = true;
            }
        });
        ui.add_space(7.0);
        ui.add(
            input::mono_multiline(&mut state.ck_input)
                .desired_width(ui.available_width())
                .desired_rows(3)
                .margin(Margin::symmetric(10, 7))
                .hint_text(if mode_idx == 0 { "HEX 字节" } else { "文本" }),
        );
    });

    let bytes_res = if mode_idx == 0 {
        EncodingConverter::try_parse_hex(Some(&state.ck_input))
    } else {
        let enc = match cs_idx {
            0 => TextEncodingKind::Ascii,
            2 => TextEncodingKind::Gbk,
            _ => TextEncodingKind::Utf8,
        };
        Ok(EncodingConverter::text_to_bytes(Some(&state.ck_input), enc))
    };

    ui.add_space(10.0);
    match bytes_res {
        Ok(bytes) => {
            state.ck_error = None;
            let rows = ChecksumCalculator::compute_all_presets(&bytes);
            palette.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("校验结果").size(12.5).strong());
                    pill_badge(
                        ui,
                        &format!("输入 {} 字节", bytes.len()),
                        palette.color32(idx::TINT_BG),
                        palette.color32(idx::TINT_TEXT),
                    );
                });
                ui.add_space(8.0);
                const TABLE_MIN: f32 = 500.;
                let split = layout::can_pair(ui, TABLE_MIN);
                let draw = |ui: &mut Ui, col: usize| {
                    ui.spacing_mut().item_spacing.y = 2.;
                    let table = layout::Table {
                        weights: [35., 21., 22., 22.],
                        action: 76.,
                    };
                    table.header(
                        ui,
                        palette,
                        ["算法", "HEX", "大端 BE", "小端 LE"],
                        "快捷复制",
                    );
                    let n = if split {
                        rows.len().div_ceil(2)
                    } else {
                        rows.len()
                    };
                    for (i, r) in rows.iter().skip(n * col).take(n).enumerate() {
                        table.row(
                            ui,
                            palette,
                            Some(i),
                            [
                                layout::caption(&r.name),
                                layout::mono(&r.value_hex).color(palette.color32(idx::TINT_TEXT)),
                                layout::mono(&r.big_endian_hex),
                                layout::mono(&r.little_endian_hex),
                            ],
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 4.;
                                if layout::copy_button(ui, palette, &format!("{} 校验值", r.name))
                                {
                                    copy_text_with_toast(ui, state, &r.name, r.default_wire_hex());
                                }
                                if icon_text_button(
                                    ui,
                                    palette,
                                    ButtonKind::Subtle,
                                    None,
                                    "整帧",
                                    vec2(46., 24.),
                                )
                                .clicked()
                                {
                                    copy_text_with_toast(
                                        ui,
                                        state,
                                        &format!("{} 整帧", r.name),
                                        r.default_full_frame(),
                                    );
                                }
                            },
                        );
                    }
                };
                layout::pair(ui, TABLE_MIN, draw);
            });

            // Collapsible Rocksoft custom CRC panel
            ui.add_space(10.0);
            let mut expanded = state.settings.custom_crc_expanded.unwrap_or(false);
            palette.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        Some(if expanded {
                            IconId::ChevronDown
                        } else {
                            IconId::ChevronRight
                        }),
                        "自定义 CRC",
                        vec2(116.0, CONTROL_HEIGHT),
                    )
                    .clicked()
                    {
                        expanded = !expanded;
                        state.settings.custom_crc_expanded = Some(expanded);
                        out.settings_changed = true;
                    }
                });
                if expanded {
                    ui.add_space(8.0);
                    let mut w_idx = match state.settings.custom_crc_width.unwrap_or(16) {
                        8 => 0,
                        32 => 2,
                        _ => 1,
                    };
                    let mut poly = state
                        .settings
                        .custom_crc_poly
                        .clone()
                        .unwrap_or_else(|| "8005".into());
                    let mut init = state
                        .settings
                        .custom_crc_init
                        .clone()
                        .unwrap_or_else(|| "FFFF".into());
                    let mut xor_out = state
                        .settings
                        .custom_crc_xor_out
                        .clone()
                        .unwrap_or_else(|| "0000".into());
                    let mut ref_in = state.settings.custom_crc_ref_in.unwrap_or(true);
                    let mut ref_out = state.settings.custom_crc_ref_out.unwrap_or(true);

                    ui.horizontal_wrapped(|ui| {
                        ui.label("位宽:");
                        if segmented_control(
                            ui,
                            palette,
                            "tk_crc_w",
                            &["8-bit", "16-bit", "32-bit"],
                            &mut w_idx,
                            CONTROL_HEIGHT,
                            56.0,
                        ) {
                            state.settings.custom_crc_width = Some(match w_idx {
                                0 => 8,
                                2 => 32,
                                _ => 16,
                            });
                            out.settings_changed = true;
                        }
                        ui.label("Poly:");
                        if ui
                            .add_sized(
                                vec2(74.0, CONTROL_HEIGHT),
                                input::centered_value(ui, &mut poly),
                            )
                            .changed()
                        {
                            state.settings.custom_crc_poly = Some(poly.clone());
                            out.settings_changed = true;
                        }
                        ui.label("Init:");
                        if ui
                            .add_sized(
                                vec2(74.0, CONTROL_HEIGHT),
                                input::centered_value(ui, &mut init),
                            )
                            .changed()
                        {
                            state.settings.custom_crc_init = Some(init.clone());
                            out.settings_changed = true;
                        }
                        ui.label("XorOut:");
                        if ui
                            .add_sized(
                                vec2(74.0, CONTROL_HEIGHT),
                                input::centered_value(ui, &mut xor_out),
                            )
                            .changed()
                        {
                            state.settings.custom_crc_xor_out = Some(xor_out.clone());
                            out.settings_changed = true;
                        }
                        if rounded_checkbox(ui, palette, &mut ref_in).changed() {
                            state.settings.custom_crc_ref_in = Some(ref_in);
                            out.settings_changed = true;
                        }
                        ui.label("RefIn");
                        if rounded_checkbox(ui, palette, &mut ref_out).changed() {
                            state.settings.custom_crc_ref_out = Some(ref_out);
                            out.settings_changed = true;
                        }
                        ui.label("RefOut");
                    });
                    ui.add_space(7.0);
                    let width_u8 = state.settings.custom_crc_width.unwrap_or(16) as u8;
                    let p_val = u32::from_str_radix(poly.trim().trim_start_matches("0x"), 16);
                    let i_val = u32::from_str_radix(init.trim().trim_start_matches("0x"), 16);
                    let x_val = u32::from_str_radix(xor_out.trim().trim_start_matches("0x"), 16);
                    match (p_val, i_val, x_val) {
                        (Ok(polynomial), Ok(init_v), Ok(xor_v)) => {
                            let params = CustomCrcParams {
                                width: width_u8,
                                polynomial,
                                init: init_v,
                                ref_in,
                                ref_out,
                                xor_out: xor_v,
                            };
                            match ChecksumCalculator::try_compute_custom_crc_row(
                                &bytes,
                                params,
                                "Custom CRC",
                                true,
                            ) {
                                Ok(row) => {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "结果: {}  |  BE: {}  |  LE: {}",
                                                row.value_hex,
                                                row.big_endian_hex,
                                                row.little_endian_hex
                                            ))
                                            .monospace()
                                            .strong()
                                            .color(palette.ok_text_color()),
                                        );
                                        if borderless_icon_btn(
                                            ui,
                                            palette,
                                            IconId::Copy,
                                            24.0,
                                            12.5,
                                            "复制自定义 CRC",
                                            false,
                                            false,
                                        )
                                        .clicked()
                                        {
                                            copy_text_with_toast(
                                                ui,
                                                state,
                                                "Custom CRC",
                                                &row.value_hex,
                                            );
                                        }
                                    });
                                }
                                Err(err) => {
                                    ui.label(RichText::new(err).color(palette.color32(idx::ERR)));
                                }
                            }
                        }
                        _ => {
                            ui.label(
                                RichText::new("Poly / Init / XorOut 请输入合法十六进制数")
                                    .color(palette.color32(idx::ERR)),
                            );
                        }
                    }
                }
            });
        }
        Err(err) => {
            state.ck_error = Some(err.clone());
            palette.card_frame().show(ui, |ui| {
                ui.label(RichText::new(err).color(palette.color32(idx::ERR)));
            });
        }
    }
}

// =========================================================================
// Tool 3: 进制与位图 (8/16/32/64-bit, Synced Radices, Interactive Bit Grid)
// =========================================================================
/// Uniform columns for the editable representations of a register. Leave the
/// current draft alone when the other three representations are updated.
fn register_row(ui: &mut Ui, palette: &Palette52, label: &str, text: &mut String) -> (bool, bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.;
        let (caption, _) = ui.allocate_exact_size(vec2(40., CONTROL_HEIGHT), Sense::hover());
        control_text(
            ui,
            caption,
            Align::Center,
            label,
            FontId::monospace(12.5),
            palette.color32(idx::MUTED),
        );
        let width = ui.available_width() - 8. - CONTROL_HEIGHT;
        let field = ui.add_sized(vec2(width, CONTROL_HEIGHT), input::centered_value(ui, text));
        let changed = field.changed();
        if text.len() > 32 {
            field.on_hover_text(egui::RichText::new(text.as_str()).monospace());
        }
        let copy = borderless_icon_btn(
            ui,
            palette,
            IconId::Copy,
            CONTROL_HEIGHT,
            14.,
            &format!("复制 {label}"),
            false,
            false,
        )
        .clicked();
        (changed, copy)
    })
    .inner
}

fn register_actions(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    width: BitWidth,
) {
    ui.spacing_mut().item_spacing.x = 6.;
    let mut button = |name, w| {
        icon_text_button(
            ui,
            palette,
            ButtonKind::Subtle,
            None,
            name,
            vec2(w, CONTROL_HEIGHT),
        )
        .clicked()
    };
    let clear = button("清零", 52.);
    let all = button("全 1", 52.);
    let reverse = button("按位取反", 74.);
    let swap = button("字节序翻转", 84.);
    state.reg_value = if clear {
        BitRegisterModel::clear_all()
    } else if all {
        BitRegisterModel::set_all(width)
    } else if reverse {
        BitRegisterModel::bitwise_not(state.reg_value, width)
    } else if swap {
        BitRegisterModel::endian_swap(state.reg_value, width)
    } else {
        return;
    };
    state.sync_reg_text_buffers();
}

fn draw_tool_bit_register(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut w_idx = state.settings.bit_width_index.unwrap_or(2).clamp(0, 3) as usize;
    let mut signed = state.settings.bit_signed.unwrap_or(false);
    let mut width = bit_width_from_idx(w_idx as i32);

    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let stacked = ui.available_width() < 824.;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            paint_icon(
                ui,
                ir.center(),
                15.0,
                IconId::ToolBits,
                palette.color32(idx::TINT_TEXT),
            );
            ui.label(RichText::new("进制转换与寄存器位图").size(13.0).strong());
            if ui.available_width() < 510. {
                ui.end_row();
            } else {
                ui.separator();
            }
            if segmented_control(
                ui,
                palette,
                "tk_bit_width",
                &["8 位", "16 位", "32 位", "64 位"],
                &mut w_idx,
                CONTROL_HEIGHT,
                54.0,
            ) {
                width = bit_width_from_idx(w_idx as i32);
                state.settings.bit_width_index = Some(w_idx as i32);
                state.sync_reg_text_buffers();
                out.settings_changed = true;
            }
            ui.label(RichText::new("有符号").size(12.0));
            if ios_switch_xs(ui, palette, &mut signed).changed() {
                state.settings.bit_signed = Some(signed);
                state.sync_reg_text_buffers();
                out.settings_changed = true;
            }
            if !stacked {
                ui.add_space((ui.available_size_before_wrap().x - 281.).max(0.));
                register_actions(ui, palette, state, width);
            }
        });
        if stacked {
            ui.horizontal(|ui| register_actions(ui, palette, state, width));
        }
        ui.add_space(3.);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.;
            let (changed, copy) = register_row(ui, palette, "HEX", &mut state.reg_hex_buf);
            if changed {
                match BitRegisterModel::try_parse_hex(Some(&state.reg_hex_buf), width) {
                    Ok(v) => {
                        state.reg_value = v;
                        state.reg_dec_buf = BitRegisterModel::format_dec(v, width, signed);
                        state.reg_oct_buf = BitRegisterModel::format_oct(v, width);
                        state.reg_bin_buf = BitRegisterModel::format_bin(v, width, true);
                        state.reg_error = None;
                    }
                    Err(e) => state.reg_error = Some(e),
                }
            }
            if copy {
                let s = format!("0x{}", state.reg_hex_buf);
                copy_text_with_toast(ui, state, "HEX", &s);
            }

            let (changed, copy) = register_row(ui, palette, "DEC", &mut state.reg_dec_buf);
            if changed {
                match BitRegisterModel::try_parse_dec(Some(&state.reg_dec_buf), width, signed) {
                    Ok(v) => {
                        state.reg_value = v;
                        state.reg_hex_buf = BitRegisterModel::format_hex(v, width, false, true);
                        state.reg_oct_buf = BitRegisterModel::format_oct(v, width);
                        state.reg_bin_buf = BitRegisterModel::format_bin(v, width, true);
                        state.reg_error = None;
                    }
                    Err(e) => state.reg_error = Some(e),
                }
            }
            if copy {
                let s = state.reg_dec_buf.clone();
                copy_text_with_toast(ui, state, "DEC", &s);
            }

            let (changed, copy) = register_row(ui, palette, "OCT", &mut state.reg_oct_buf);
            if changed {
                match BitRegisterModel::try_parse_oct(Some(&state.reg_oct_buf), width) {
                    Ok(v) => {
                        state.reg_value = v;
                        state.reg_hex_buf = BitRegisterModel::format_hex(v, width, false, true);
                        state.reg_dec_buf = BitRegisterModel::format_dec(v, width, signed);
                        state.reg_bin_buf = BitRegisterModel::format_bin(v, width, true);
                        state.reg_error = None;
                    }
                    Err(e) => state.reg_error = Some(e),
                }
            }
            if copy {
                let s = state.reg_oct_buf.clone();
                copy_text_with_toast(ui, state, "OCT", &s);
            }

            let (changed, copy) = register_row(ui, palette, "BIN", &mut state.reg_bin_buf);
            if changed {
                match BitRegisterModel::try_parse_bin(Some(&state.reg_bin_buf), width) {
                    Ok(v) => {
                        state.reg_value = v;
                        state.reg_hex_buf = BitRegisterModel::format_hex(v, width, false, true);
                        state.reg_dec_buf = BitRegisterModel::format_dec(v, width, signed);
                        state.reg_oct_buf = BitRegisterModel::format_oct(v, width);
                        state.reg_error = None;
                    }
                    Err(e) => state.reg_error = Some(e),
                }
            }
            if copy {
                let s = state.reg_bin_buf.clone();
                copy_text_with_toast(ui, state, "BIN", &s);
            }
        });

        if let Some(ref err) = state.reg_error {
            ui.add_space(4.0);
            ui.label(
                RichText::new(err)
                    .size(11.5)
                    .color(palette.color32(idx::ERR)),
            );
        }
    });

    ui.add_space(10.0);

    // Interactive byte-grouped bit toggle grid
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("寄存器位图").size(12.5).strong());
            help_button(ui, palette, "寄存器位图", "按字节分组显示。点击任意位可在 0 和 1 之间切换。");
        });
        ui.add_space(7.0);

        let total_bits = width.bits();
        let per_row = if ui.available_width() < 504. { 8 } else { 16 };
        let rows = total_bits.div_ceil(per_row);
        let cols = per_row.min(total_bits);
        let extra_gaps = if cols == 16 { 18. } else { 4. };
        let spacing = extra_gaps + (cols - 1) as f32 * 3.5;
        let cell_w = ((ui.available_width() - spacing) / cols as f32).min(64.);
        let offset = (ui.available_width() - cell_w * cols as f32 - spacing) * 0.5;
        let mut toggled_bit: Option<usize> = None;

        for r in 0..rows {
            let row_hi = total_bits - 1 - r * per_row;
            let row_lo = row_hi.saturating_sub(per_row - 1);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.5;
                ui.add_space(offset.max(0.));
                for bit in (row_lo..=row_hi).rev() {
                    let is_set = BitRegisterModel::get_bit(state.reg_value, bit, width);
                    let in_slice = bit >= state.reg_slice_lo && bit <= state.reg_slice_hi;
                    let fill = if is_set {
                        palette.color32(idx::ACCENT)
                    } else if in_slice {
                        palette.color32(idx::TINT_BG)
                    } else {
                        palette.color32(idx::FILL)
                    };
                    let fg = if is_set {
                        palette.color32(idx::ACCENT_FG)
                    } else {
                        palette.color32(idx::TEXT)
                    };
                    let stroke = if in_slice {
                        Stroke::new(1.3, palette.color32(idx::ACCENT))
                    } else {
                        Stroke::new(0.7, palette.color32(idx::CONTROL_BORDER))
                    };
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.;
                        let (number, _) = ui.allocate_exact_size(vec2(cell_w, 15.), Sense::hover());
                        control_text(
                            ui,
                            number,
                            Align::Center,
                            &format!("{bit:02}"),
                            FontId::monospace(10.5),
                            palette.color32(idx::MUTED),
                        );
                        let btn = egui::Button::new(
                            RichText::new(if is_set { "1" } else { "0" })
                                .monospace()
                                .strong()
                                .size(12.0)
                                .color(fg),
                        )
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(6))
                        .min_size(vec2(cell_w, CONTROL_HEIGHT));
                        if ui.add_sized(vec2(cell_w, CONTROL_HEIGHT), btn).clicked() {
                            toggled_bit = Some(bit);
                        }
                    });
                    if bit > row_lo && bit % 8 == 0 {
                        ui.add_space(10.0);
                    } else if bit > row_lo && bit % 4 == 0 {
                        ui.add_space(4.0);
                    }
                }
            });
            ui.add_space(6.0);
        }

        if let Some(bit) = toggled_bit {
            state.reg_value = BitRegisterModel::flip_bit(state.reg_value, bit, width);
            state.sync_reg_text_buffers();
        }
    });

    ui.add_space(10.0);

    // Bit-field [hi:lo] extractor & shift operations
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let max_bit = width.bits() - 1;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("位段提取 [hi:lo]").size(12.5).strong());
            ui.label("高位:");
            ui.add(egui::DragValue::new(&mut state.reg_slice_hi).range(0..=max_bit));
            ui.label("低位:");
            ui.add(egui::DragValue::new(&mut state.reg_slice_lo).range(0..=max_bit));
            ui.separator();
            ui.label("移位:");
            ui.add(egui::DragValue::new(&mut state.reg_shift_cnt).range(1..=max_bit.max(1)));
            if icon_text_button(ui, palette, ButtonKind::Subtle, None, "<< 左移", vec2(60.0, CONTROL_HEIGHT))
                .clicked()
            {
                state.reg_value =
                    BitRegisterModel::shift_left(state.reg_value, width, state.reg_shift_cnt);
                state.sync_reg_text_buffers();
            }
            if icon_text_button(ui, palette, ButtonKind::Subtle, None, ">> 右移", vec2(60.0, CONTROL_HEIGHT))
                .clicked()
            {
                state.reg_value = BitRegisterModel::shift_right_logical(
                    state.reg_value,
                    width,
                    state.reg_shift_cnt,
                );
                state.sync_reg_text_buffers();
            }
        });
        ui.add_space(7.0);
        match BitRegisterModel::try_extract_bit_field(
            state.reg_value,
            width,
            state.reg_slice_hi,
            state.reg_slice_lo,
        ) {
            Ok(bf) => {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "值: {} ({})  |  BIN: {}  |  掩码: {}",
                            bf.hex_value, bf.value, bf.bin_value, bf.mask_hex
                        ))
                        .monospace()
                        .size(12.0)
                        .color(palette.color32(idx::TINT_TEXT)),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("C 表达式: {}", bf.c_expression))
                            .monospace()
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                    if borderless_icon_btn(
                        ui,
                        palette,
                        IconId::Copy,
                        24.0,
                        12.5,
                        "复制位段 C 表达式",
                        false,
                        false,
                    )
                    .clicked()
                    {
                        copy_text_with_toast(ui, state, "位段 C 表达式", &bf.c_expression);
                    }
                });
            }
            Err(err) => {
                ui.label(RichText::new(err).color(palette.color32(idx::ERR)));
            }
        }
    });
}

// =========================================================================
// Tool 5: 时间与字符 (Sub-tab 1 Unix/BCD RTC + Sub-tab 2 128-entry ASCII Table)
// =========================================================================
fn draw_tool_time_ascii(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut sub_tab = state.settings.time_ascii_sub_tab.unwrap_or(0).clamp(0, 1) as usize;
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            paint_icon(
                ui,
                ir.center(),
                15.0,
                IconId::ToolTime,
                palette.color32(idx::TINT_TEXT),
            );
            ui.label(RichText::new("时间与字符工具").size(13.0).strong());
            layout::before_tabs(ui, 272.);
            if segmented_control(
                ui,
                palette,
                "tk_time_subtab",
                &["时间戳 / BCD RTC", "ASCII 速查表 (128)"],
                &mut sub_tab,
                CONTROL_HEIGHT,
                122.0,
            ) {
                state.settings.time_ascii_sub_tab = Some(sub_tab as i32);
                out.settings_changed = true;
            }
        });
    });
    ui.add_space(10.0);

    transition::tabs(ui, "time_body", sub_tab, |ui, page| match page {
        0 => time::timestamp(ui, palette, state, out),
        _ => time::ascii(ui, palette, state, out),
    });
}

// =========================================================================
// Tool 6: 串口与协议 (Sub-tab 1 Modbus RTU/TCP + Sub-tab 2 UART Timing / MCU BRR)
// =========================================================================
fn draw_tool_modbus_uart(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut sub_tab = state
        .settings
        .protocol_uart_sub_tab
        .unwrap_or(0)
        .clamp(0, 1) as usize;
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            paint_icon(
                ui,
                ir.center(),
                15.0,
                IconId::ToolProtocol,
                palette.color32(idx::TINT_TEXT),
            );
            ui.label(RichText::new("串口与协议助手").size(13.0).strong());
            layout::before_tabs(ui, 308.);
            if segmented_control(
                ui,
                palette,
                "tk_proto_subtab",
                &["Modbus RTU / TCP", "UART 时序与波特率误差"],
                &mut sub_tab,
                CONTROL_HEIGHT,
                136.0,
            ) {
                state.settings.protocol_uart_sub_tab = Some(sub_tab as i32);
                out.settings_changed = true;
            }
        });
    });
    ui.add_space(10.0);

    transition::tabs(ui, "protocol_body", sub_tab, |ui, page| match page {
        0 => protocol::modbus(ui, palette, state, out),
        _ => protocol::uart(ui, palette, state, out),
    });
}

// =========================================================================
// Tool 7: 硬件与网络 (RGB565 + Color Swatch | ADC Divider | IPv4 CIDR & MAC)
// =========================================================================
fn draw_tool_hardware_net(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut sub_tab = state.settings.hardware_net_sub_tab.unwrap_or(0).clamp(0, 2) as usize;
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            paint_icon(
                ui,
                ir.center(),
                15.0,
                IconId::ToolHardware,
                palette.color32(idx::TINT_TEXT),
            );
            ui.label(RichText::new("硬件与网络换算").size(13.0).strong());
            layout::before_tabs(ui, 362.);
            if segmented_control(
                ui,
                palette,
                "tk_hw_subtab",
                &["RGB565 取色", "ADC 分压反推", "IPv4 CIDR & MAC"],
                &mut sub_tab,
                CONTROL_HEIGHT,
                104.0,
            ) {
                state.settings.hardware_net_sub_tab = Some(sub_tab as i32);
                out.settings_changed = true;
            }
        });
    });
    ui.add_space(10.0);

    transition::tabs(ui, "hardware_body", sub_tab, |ui, page| match page {
        0 => rgb::draw(ui, palette, state),
        1 => hardware::adc(ui, palette, state, out),
        _ => hardware::network(ui, palette, state, out),
    });
}

fn bit_width_from_idx(idx_val: i32) -> BitWidth {
    match idx_val {
        0 => BitWidth::Bits8,
        1 => BitWidth::Bits16,
        3 => BitWidth::Bits64,
        _ => BitWidth::Bits32,
    }
}
