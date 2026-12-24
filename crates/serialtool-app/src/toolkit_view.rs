//! View 5: Embedded Developer Toolkit (`ToolkitView`) — 1:1 visual & functional port of v1.8.5
//! `Views/ToolsViewPanel.xaml` & all 7 embedded engineering panels (`Views/Tools/*.xaml`)
//! matching `parity_audit/v185/06_toolkit.png`.
//!
//! Settings persistence discipline:
//! - Only preferences (`ToolsSettingsDto`) are persisted to `Config/tools_settings.json` (300ms debounce).
//! - User input drafts (text, HEX, Modbus frames, IP, MAC, etc.) are strictly kept in memory and NEVER saved!

use std::time::{Duration, Instant};

use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Order, Pos2,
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
    ButtonKind, IconId, Palette52, animate_bool_cubic, animate_dual_cross_slide, animate_hover,
    animations_enabled, borderless_icon_btn, eval_toast_anim, icon_text_button, idx, ios_switch_xs,
    lerp_color, paint_icon, pill_badge, rounded_checkbox, scale_alpha, segmented_control,
    styled_combo,
};

const TOOL_NAV_ITEMS: &[(IconId, &str, &str)] = &[
    (IconId::ToolEncode, "编码互转", "ASCII / UTF-8 / GBK · HEX · B…"),
    (IconId::ToolChecksum, "校验与 CRC", "XOR / Sum / LRC / CRC + 自…"),
    (IconId::ToolBits, "进制与位图", "BIN / OCT / DEC / HEX · 位段"),
    (IconId::ToolFloat, "浮点与字节序", "IEEE-754 · ABCD / CDAB 四序"),
    (IconId::ToolTime, "时间与字符", "时间戳 / BCD RTC · ASCII 表"),
    (IconId::ToolProtocol, "串口与协议", "Modbus 帧助手 · UART 时序"),
    (IconId::ToolHardware, "硬件与网络", "RGB565 · ADC 分压 · IP / MAC"),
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
    pub rgb_input: String,
    pub rgb_error: Option<String>,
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

            rgb_input: "#007AFF".into(),
            rgb_error: None,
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
    let selected_tool = state
        .settings
        .selected_tool_index
        .unwrap_or(0)
        .clamp(0, 6) as usize;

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
                ui.ctx().request_repaint_after(Duration::from_secs_f32(wait_s));
            }
            Some(sample)
        }
    } else {
        None
    };

    // Left fixed-width 244px navigation card (`06_toolkit.png`)
    egui::Panel::left("toolkit_nav_rail")
        .exact_size(244.0)
        .frame(
            egui::Frame::new().fill(bg).inner_margin(Margin {
                left: 10,
                right: 4,
                top: 10,
                bottom: 10,
            }),
        )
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

                    // 7 rounded nav cards with 32x32 vector-icon boxes (`06_toolkit.png`)
                    for (i, &(ico, title, sub)) in TOOL_NAV_ITEMS.iter().enumerate() {
                        let active = i == selected_tool;
                        let card_w = ui.available_width();
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(card_w, 54.0), Sense::click());
                        let sel_t = animate_bool_cubic(
                            ui.ctx(),
                            Id::NULL.with(("tk_nav_sel", i)),
                            active,
                            0.16,
                            0.14,
                        );
                        let hov_t = animate_hover(
                            ui.ctx(),
                            Id::NULL.with(("tk_nav_hov", i)),
                            !active && resp.hovered(),
                        );
                        let fill = lerp_color(
                            lerp_color(Color32::TRANSPARENT, palette.color32(idx::HOVER), hov_t),
                            palette.color32(idx::TINT_BG),
                            sel_t,
                        );
                        if fill != Color32::TRANSPARENT {
                            ui.painter()
                                .rect_filled(rect, CornerRadius::same(11), fill);
                        }
                        if sel_t > 0.01 {
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(11),
                                Stroke::new(1.5, scale_alpha(palette.color32(idx::ACCENT), sel_t)),
                                egui::StrokeKind::Inside,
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

                        // Title + clipped muted 1-line subtitle (never touches right border!)
                        let text_x = ico_box.right() + 10.0;
                        let title_col = lerp_color(
                            palette.color32(idx::TEXT),
                            palette.color32(idx::TINT_TEXT),
                            sel_t,
                        );
                        let clip_r = Rect::from_min_max(
                            Pos2::new(text_x, rect.top()),
                            Pos2::new((rect.right() - 8.0).max(text_x + 10.0), rect.bottom()),
                        );
                        let p = ui.painter_at(clip_r);
                        p.text(
                            Pos2::new(text_x, rect.center().y - 8.5),
                            Align2::LEFT_CENTER,
                            title,
                            FontId::new(12.8, FontFamily::Proportional),
                            title_col,
                        );
                        p.text(
                            Pos2::new(text_x, rect.center().y + 9.5),
                            Align2::LEFT_CENTER,
                            sub,
                            FontId::new(10.5, FontFamily::Proportional),
                            palette.color32(idx::MUTED),
                        );

                        if resp.clicked() && selected_tool != i {
                            state.settings.selected_tool_index = Some(i as i32);
                            out.settings_changed = true;
                        }
                        ui.add_space(4.0);
                    }
                });
        });

    // Right active tool workspace with smooth directional switch transition
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new().fill(bg).inner_margin(Margin {
                left: 4,
                right: 10,
                top: 10,
                bottom: 10,
            }),
        )
        .show(ui, |ui| {
            let avail_r = ui.available_rect_before_wrap();
            let travel = (avail_r.width() * 0.14).clamp(48.0, 120.0);
            let slide = animate_dual_cross_slide(
                ui.ctx(),
                Id::NULL.with("toolkit_active_pane_transition"),
                selected_tool,
                travel,
                0.55,
                0.18,
                0.15,
                0.21,
                0.18,
            );
            let draw_tool_scroll =
                |ui: &mut Ui, tool_i: usize, state: &mut ToolkitViewState, out: &mut ToolkitViewOutput| {
                    ScrollArea::vertical()
                        .id_salt(("toolkit_body", tool_i))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            match tool_i {
                                0 => draw_tool_encoding(ui, palette, state, out),
                                1 => draw_tool_checksum(ui, palette, state, out),
                                2 => draw_tool_bit_register(ui, palette, state, out),
                                3 => draw_tool_float_endian(ui, palette, state, out),
                                4 => draw_tool_time_ascii(ui, palette, state, out),
                                5 => draw_tool_modbus_uart(ui, palette, state, out),
                                _ => draw_tool_hardware_net(ui, palette, state, out),
                            }
                            ui.add_space(10.0);
                        });
                };
            if slide.is_animating {
                if let Some((out_i, out_x, out_op)) = slide.outgoing {
                    let mut dummy_out = ToolkitViewOutput::default();
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(avail_r.translate(vec2(out_x, 0.0)))
                            .id_salt(("toolkit_pane_out", out_i)),
                        |ui| {
                            ui.set_clip_rect(avail_r);
                            ui.multiply_opacity(out_op);
                            ui.disable();
                            draw_tool_scroll(ui, out_i, state, &mut dummy_out);
                        },
                    );
                }
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(avail_r.translate(vec2(slide.in_x, 0.0)))
                        .id_salt(("toolkit_pane_in", selected_tool)),
                    |ui| {
                        ui.set_clip_rect(avail_r);
                        ui.multiply_opacity(slide.in_opacity);
                        draw_tool_scroll(ui, selected_tool, state, &mut out);
                    },
                );
            } else {
                draw_tool_scroll(ui, selected_tool, state, &mut out);
            }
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
                            let (ir, _) =
                                ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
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
                        vec2(64.0, 27.0),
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
                        vec2(52.0, 27.0),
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
                        27.0,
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
                                egui::TextEdit::multiline(&mut state.enc_text_input)
                                    .font(FontId::new(12.5, FontFamily::Monospace))
                                    .margin(Margin::symmetric(10, 8))
                                    .hint_text("输入或粘贴文本，右侧实时同步 HEX..."),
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
                                RichText::new("HEX 字节流（兼容 0x / 逗号 / C 数组）")
                                    .size(11.5)
                                    .color(palette.color32(idx::MUTED)),
                            );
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
                                egui::TextEdit::multiline(&mut state.enc_hex_input)
                                    .font(FontId::new(12.5, FontFamily::Monospace))
                                    .margin(Margin::symmetric(10, 8))
                                    .hint_text("如 AA 55 0D 0A、0xAA, 0x55 或 const uint8_t buf[] = { 0xAA, 0x55 };"),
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
                    RichText::new("多格式快捷输出")
                        .size(11.5)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("点击行末图标即可一键复制")
                            .size(11.0)
                            .color(palette.color32(idx::MUTED)),
                    );
                });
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
                ui.label(
                    RichText::new("与上方字节缓冲区实时双向同步")
                        .size(11.5)
                        .color(palette.color32(idx::MUTED)),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        None,
                        "清空",
                        vec2(48.0, 27.0),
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
                        vec2(102.0, 27.0),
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
                    egui::TextEdit::multiline(&mut state.enc_base64_input)
                        .font(FontId::new(12.5, FontFamily::Monospace))
                        .margin(Margin::symmetric(10, 8))
                        .hint_text("实时输出 Base64；也可直接粘贴 Base64 反向解码至上方文本与 HEX..."),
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
            ui.label(RichText::new("校验与 CRC 实时计算").size(13.0).strong());
            ui.separator();
            if segmented_control(
                ui,
                palette,
                "tk_ck_mode",
                &["HEX 字节", "文本"],
                &mut mode_idx,
                27.0,
                68.0,
            ) {
                state.settings.checksum_input_is_hex = Some(mode_idx == 0);
                out.settings_changed = true;
            }
            if mode_idx == 1
                && segmented_control(
                    ui,
                    palette,
                    "tk_ck_cs",
                    &["ASCII", "UTF-8", "GBK"],
                    &mut cs_idx,
                    27.0,
                    54.0,
                )
            {
                state.settings.checksum_text_charset_index = Some(cs_idx as i32);
                out.settings_changed = true;
            }
        });
        ui.add_space(7.0);
        ui.add(
            egui::TextEdit::multiline(&mut state.ck_input)
                .desired_width(ui.available_width())
                .desired_rows(3)
                .margin(Margin::symmetric(10, 7))
                .font(FontId::new(12.5, FontFamily::Monospace))
                .hint_text("输入待校验 HEX（支持 0x/逗号/C数组）或文本"),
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
                    ui.label(RichText::new("16 种常用校验实时全表").size(12.5).strong());
                    pill_badge(
                        ui,
                        &format!("输入 {} 字节", bytes.len()),
                        palette.color32(idx::TINT_BG),
                        palette.color32(idx::TINT_TEXT),
                    );
                });
                ui.add_space(8.0);
                egui::Grid::new("tk_ck_table")
                    .num_columns(5)
                    .spacing([14.0, 6.0])
                    .striped(true)
                    .show(ui, |ui| {
                        for h in ["算法", "数值 HEX", "大端序 (BE)", "小端序 (LE)", "快捷复制"] {
                            ui.label(
                                RichText::new(h)
                                    .size(11.0)
                                    .strong()
                                    .color(palette.color32(idx::MUTED)),
                            );
                        }
                        ui.end_row();
                        for r in &rows {
                            ui.label(RichText::new(&r.name).size(12.0));
                            ui.label(
                                RichText::new(&r.value_hex)
                                    .monospace()
                                    .size(12.0)
                                    .strong()
                                    .color(palette.color32(idx::TINT_TEXT)),
                            );
                            ui.label(RichText::new(&r.big_endian_hex).monospace().size(11.5));
                            ui.label(RichText::new(&r.little_endian_hex).monospace().size(11.5));
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                if borderless_icon_btn(
                                    ui,
                                    palette,
                                    IconId::Copy,
                                    24.0,
                                    12.5,
                                    &format!("复制 {} 校验值", r.name),
                                    false,
                                    false,
                                )
                                .clicked()
                                {
                                    copy_text_with_toast(ui, state, &r.name, r.default_wire_hex());
                                }
                                if icon_text_button(
                                    ui,
                                    palette,
                                    ButtonKind::Subtle,
                                    None,
                                    "整帧",
                                    vec2(44.0, 22.0),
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
                            });
                            ui.end_row();
                        }
                    });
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
                        if expanded {
                            "收起 Rocksoft 自定义 CRC"
                        } else {
                            "展开 Rocksoft 自定义 CRC"
                        },
                        vec2(190.0, 27.0),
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
                            26.0,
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
                                vec2(74.0, 26.0),
                                egui::TextEdit::singleline(&mut poly).font(FontId::monospace(12.0)),
                            )
                            .changed()
                        {
                            state.settings.custom_crc_poly = Some(poly.clone());
                            out.settings_changed = true;
                        }
                        ui.label("Init:");
                        if ui
                            .add_sized(
                                vec2(74.0, 26.0),
                                egui::TextEdit::singleline(&mut init).font(FontId::monospace(12.0)),
                            )
                            .changed()
                        {
                            state.settings.custom_crc_init = Some(init.clone());
                            out.settings_changed = true;
                        }
                        ui.label("XorOut:");
                        if ui
                            .add_sized(
                                vec2(74.0, 26.0),
                                egui::TextEdit::singleline(&mut xor_out)
                                    .font(FontId::monospace(12.0)),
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
fn draw_tool_bit_register(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut w_idx = state.settings.bit_width_index.unwrap_or(2).clamp(0, 3) as usize;
    let mut signed = state.settings.bit_signed.unwrap_or(false);
    let width = bit_width_from_idx(w_idx as i32);

    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            paint_icon(
                ui,
                ir.center(),
                15.0,
                IconId::ToolBits,
                palette.color32(idx::TINT_TEXT),
            );
            ui.label(RichText::new("进制转换与寄存器位图").size(13.0).strong());
            ui.separator();
            if segmented_control(
                ui,
                palette,
                "tk_bit_width",
                &["8 位", "16 位", "32 位", "64 位"],
                &mut w_idx,
                27.0,
                54.0,
            ) {
                state.settings.bit_width_index = Some(w_idx as i32);
                state.sync_reg_text_buffers();
                out.settings_changed = true;
            }
            ui.separator();
            ui.label(RichText::new("有符号").size(12.0));
            if ios_switch_xs(ui, palette, &mut signed).changed() {
                state.settings.bit_signed = Some(signed);
                state.sync_reg_text_buffers();
                out.settings_changed = true;
            }
            ui.separator();
            if icon_text_button(ui, palette, ButtonKind::Subtle, None, "清零", vec2(44.0, 26.0))
                .clicked()
            {
                state.reg_value = BitRegisterModel::clear_all();
                state.sync_reg_text_buffers();
            }
            if icon_text_button(ui, palette, ButtonKind::Subtle, None, "全 1", vec2(44.0, 26.0))
                .clicked()
            {
                state.reg_value = BitRegisterModel::set_all(width);
                state.sync_reg_text_buffers();
            }
            if icon_text_button(
                ui,
                palette,
                ButtonKind::Subtle,
                None,
                "按位取反",
                vec2(66.0, 26.0),
            )
            .clicked()
            {
                state.reg_value = BitRegisterModel::bitwise_not(state.reg_value, width);
                state.sync_reg_text_buffers();
            }
            if icon_text_button(
                ui,
                palette,
                ButtonKind::Subtle,
                None,
                "字节序翻转",
                vec2(78.0, 26.0),
            )
            .clicked()
            {
                state.reg_value = BitRegisterModel::endian_swap(state.reg_value, width);
                state.sync_reg_text_buffers();
            }
        });

        ui.add_space(9.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let input_w = (ui.available_width() - 96.0).clamp(240.0, 560.0);

            // HEX
            ui.horizontal(|ui| {
                ui.add_sized(
                    vec2(40.0, 26.0),
                    egui::Label::new(
                        RichText::new("HEX")
                            .monospace()
                            .strong()
                            .color(palette.color32(idx::MUTED)),
                    ),
                );
                if ui
                    .add_sized(
                        vec2(input_w, 28.0),
                        egui::TextEdit::singleline(&mut state.reg_hex_buf)
                            .font(FontId::monospace(12.5)),
                    )
                    .changed()
                {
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
                if borderless_icon_btn(ui, palette, IconId::Copy, 26.0, 13.0, "复制 HEX", false, false)
                    .clicked()
                {
                    let s = format!("0x{}", state.reg_hex_buf);
                    copy_text_with_toast(ui, state, "HEX", &s);
                }
            });

            // DEC
            ui.horizontal(|ui| {
                ui.add_sized(
                    vec2(40.0, 26.0),
                    egui::Label::new(
                        RichText::new("DEC")
                            .monospace()
                            .strong()
                            .color(palette.color32(idx::MUTED)),
                    ),
                );
                if ui
                    .add_sized(
                        vec2(input_w, 28.0),
                        egui::TextEdit::singleline(&mut state.reg_dec_buf)
                            .font(FontId::monospace(12.5)),
                    )
                    .changed()
                {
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
                if borderless_icon_btn(ui, palette, IconId::Copy, 26.0, 13.0, "复制 DEC", false, false)
                    .clicked()
                {
                    let s = state.reg_dec_buf.clone();
                    copy_text_with_toast(ui, state, "DEC", &s);
                }
            });

            // OCT
            ui.horizontal(|ui| {
                ui.add_sized(
                    vec2(40.0, 26.0),
                    egui::Label::new(
                        RichText::new("OCT")
                            .monospace()
                            .strong()
                            .color(palette.color32(idx::MUTED)),
                    ),
                );
                if ui
                    .add_sized(
                        vec2(input_w, 28.0),
                        egui::TextEdit::singleline(&mut state.reg_oct_buf)
                            .font(FontId::monospace(12.5)),
                    )
                    .changed()
                {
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
                if borderless_icon_btn(ui, palette, IconId::Copy, 26.0, 13.0, "复制 OCT", false, false)
                    .clicked()
                {
                    let s = state.reg_oct_buf.clone();
                    copy_text_with_toast(ui, state, "OCT", &s);
                }
            });

            // BIN
            ui.horizontal(|ui| {
                ui.add_sized(
                    vec2(40.0, 26.0),
                    egui::Label::new(
                        RichText::new("BIN")
                            .monospace()
                            .strong()
                            .color(palette.color32(idx::MUTED)),
                    ),
                );
                if ui
                    .add_sized(
                        vec2(input_w, 28.0),
                        egui::TextEdit::singleline(&mut state.reg_bin_buf)
                            .font(FontId::monospace(12.0)),
                    )
                    .changed()
                {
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
                if borderless_icon_btn(ui, palette, IconId::Copy, 26.0, 13.0, "复制 BIN", false, false)
                    .clicked()
                {
                    let s = state.reg_bin_buf.clone();
                    copy_text_with_toast(ui, state, "BIN", &s);
                }
            });
        });

        if let Some(ref err) = state.reg_error {
            ui.add_space(4.0);
            ui.label(RichText::new(err).size(11.5).color(palette.color32(idx::ERR)));
        }
    });

    ui.add_space(10.0);

    // Interactive byte-grouped bit toggle grid
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("交互式位图网格（点击任意位翻转，按字节分组）")
                .size(12.5)
                .strong(),
        );
        ui.add_space(7.0);

        let total_bits = width.bits();
        let rows = if total_bits <= 16 { 1 } else { total_bits / 16 };
        let mut toggled_bit: Option<usize> = None;

        for r in 0..rows {
            let row_hi = total_bits - 1 - r * 16;
            let row_lo = row_hi.saturating_sub(15);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.5;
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
                        ui.label(
                            RichText::new(format!("{bit:02}"))
                                .monospace()
                                .size(9.5)
                                .color(palette.color32(idx::MUTED)),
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
                        .min_size(vec2(27.0, 27.0));
                        if ui.add(btn).clicked() {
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
            if icon_text_button(ui, palette, ButtonKind::Subtle, None, "<< 左移", vec2(60.0, 25.0))
                .clicked()
            {
                state.reg_value =
                    BitRegisterModel::shift_left(state.reg_value, width, state.reg_shift_cnt);
                state.sync_reg_text_buffers();
            }
            if icon_text_button(ui, palette, ButtonKind::Subtle, None, ">> 右移", vec2(60.0, 25.0))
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
// Tool 4: 浮点与字节序 (2/4/8B Int & IEEE-754 + 4 Byte Orders + Bit Anatomy)
// =========================================================================
fn draw_tool_float_endian(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut bw_idx = state
        .settings
        .float_byte_width_index
        .unwrap_or(1)
        .clamp(0, 2) as usize;
    let byte_len = match bw_idx {
        0 => 2,
        2 => 8,
        _ => 4,
    };

    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            paint_icon(
                ui,
                ir.center(),
                15.0,
                IconId::ToolFloat,
                palette.color32(idx::TINT_TEXT),
            );
            ui.label(RichText::new("浮点与多字节序转换").size(13.0).strong());
            ui.separator();
            if segmented_control(
                ui,
                palette,
                "tk_flt_width",
                &["2 字节 (i16/u16)", "4 字节 (f32/i32)", "8 字节 (f64/i64)"],
                &mut bw_idx,
                27.0,
                104.0,
            ) {
                state.settings.float_byte_width_index = Some(bw_idx as i32);
                state.flt_hex_input = match bw_idx {
                    0 => "01 2C".into(),
                    2 => "40 39 00 00 00 00 00 00".into(),
                    _ => "41 C8 00 00".into(),
                };
                state.flt_error = None;
                out.settings_changed = true;
            }
        });
        ui.add_space(9.0);

        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{byte_len}B HEX 字节:"));
            ui.add_sized(
                vec2(240.0, 28.0),
                egui::TextEdit::singleline(&mut state.flt_hex_input).font(FontId::monospace(12.5)),
            );
            ui.separator();
            ui.label("或输入数值编码:");
            ui.add_sized(
                vec2(140.0, 28.0),
                egui::TextEdit::singleline(&mut state.flt_num_input).font(FontId::monospace(12.5)),
            );
            if icon_text_button(
                ui,
                palette,
                ButtonKind::Tinted,
                None,
                "数值 → HEX",
                vec2(86.0, 27.0),
            )
            .clicked()
            {
                match bw_idx {
                    0 => match state.flt_num_input.trim().parse::<i16>() {
                        Ok(v) => {
                            let rows = FloatEndianConverter::encode_all_16_i16(v);
                            state.flt_hex_input = rows[0].hex_bytes.clone();
                            state.flt_error = None;
                        }
                        Err(_) => state.flt_error = Some("请输入合法 16 位整数".into()),
                    },
                    1 => match state.flt_num_input.trim().parse::<f32>() {
                        Ok(v) => {
                            let rows = FloatEndianConverter::encode_all_32_f32(v);
                            state.flt_hex_input = rows[0].hex_bytes.clone();
                            state.flt_error = None;
                        }
                        Err(_) => state.flt_error = Some("请输入合法单精度浮点数值".into()),
                    },
                    _ => match state.flt_num_input.trim().parse::<f64>() {
                        Ok(v) => {
                            let rows = FloatEndianConverter::encode_all_64_f64(v);
                            state.flt_hex_input = rows[0].hex_bytes.clone();
                            state.flt_error = None;
                        }
                        Err(_) => state.flt_error = Some("请输入合法双精度浮点数值".into()),
                    },
                }
            }
        });
    });

    ui.add_space(10.0);
    match FloatEndianConverter::try_parse_fixed_bytes(Some(&state.flt_hex_input), byte_len) {
        Ok(bytes) => {
            state.flt_error = None;
            palette.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("多字节序对比表").size(12.5).strong());
                ui.add_space(7.0);
                match bw_idx {
                    0 => {
                        let rows = FloatEndianConverter::decode_all_16(&bytes);
                        egui::Grid::new("tk_flt16_grid")
                            .num_columns(4)
                            .spacing([14.0, 6.0])
                            .striped(true)
                            .show(ui, |ui| {
                                for h in ["字节序", "RAW HEX", "Int16", "UInt16"] {
                                    ui.label(
                                        RichText::new(h)
                                            .size(11.0)
                                            .strong()
                                            .color(palette.color32(idx::MUTED)),
                                    );
                                }
                                ui.end_row();
                                for r in &rows {
                                    ui.label(r.label_zh);
                                    ui.label(RichText::new(r.raw_hex()).monospace());
                                    ui.label(
                                        RichText::new(r.int16_value.to_string()).monospace().strong(),
                                    );
                                    ui.label(RichText::new(r.uint16_value.to_string()).monospace());
                                    ui.end_row();
                                }
                            });
                    }
                    1 => {
                        let rows = FloatEndianConverter::decode_all_32(&bytes);
                        egui::Grid::new("tk_flt32_grid")
                            .num_columns(5)
                            .spacing([14.0, 6.0])
                            .striped(true)
                            .show(ui, |ui| {
                                for h in ["字节序", "Float32", "Int32", "UInt32", "复制"] {
                                    ui.label(
                                        RichText::new(h)
                                            .size(11.0)
                                            .strong()
                                            .color(palette.color32(idx::MUTED)),
                                    );
                                }
                                ui.end_row();
                                for r in &rows {
                                    ui.label(r.label_zh);
                                    ui.label(
                                        RichText::new(&r.float32_text)
                                            .monospace()
                                            .strong()
                                            .color(palette.color32(idx::TINT_TEXT)),
                                    );
                                    ui.label(RichText::new(r.int32_value.to_string()).monospace());
                                    ui.label(RichText::new(r.uint32_value.to_string()).monospace());
                                    if borderless_icon_btn(
                                        ui,
                                        palette,
                                        IconId::Copy,
                                        24.0,
                                        12.5,
                                        "复制",
                                        false,
                                        false,
                                    )
                                    .clicked()
                                    {
                                        copy_text_with_toast(ui, state, r.order_code, &r.float32_text);
                                    }
                                    ui.end_row();
                                }
                            });

                        let bd = FloatEndianConverter::analyze_float32(rows[0].float32_value);
                        ui.add_space(10.0);
                        draw_ieee754_anatomy(
                            ui,
                            palette,
                            "IEEE-754 单精度位解剖（按大端 ABCD）",
                            &bd,
                        );
                    }
                    _ => {
                        let rows = FloatEndianConverter::decode_all_64(&bytes);
                        egui::Grid::new("tk_flt64_grid")
                            .num_columns(4)
                            .spacing([14.0, 6.0])
                            .striped(true)
                            .show(ui, |ui| {
                                for h in ["字节序", "Double64", "Int64", "复制"] {
                                    ui.label(
                                        RichText::new(h)
                                            .size(11.0)
                                            .strong()
                                            .color(palette.color32(idx::MUTED)),
                                    );
                                }
                                ui.end_row();
                                for r in &rows {
                                    ui.label(r.label_zh);
                                    ui.label(
                                        RichText::new(&r.double64_text)
                                            .monospace()
                                            .strong()
                                            .color(palette.color32(idx::TINT_TEXT)),
                                    );
                                    ui.label(RichText::new(r.int64_value.to_string()).monospace());
                                    if borderless_icon_btn(
                                        ui,
                                        palette,
                                        IconId::Copy,
                                        24.0,
                                        12.5,
                                        "复制",
                                        false,
                                        false,
                                    )
                                    .clicked()
                                    {
                                        copy_text_with_toast(
                                            ui,
                                            state,
                                            r.order_code,
                                            &r.double64_text,
                                        );
                                    }
                                    ui.end_row();
                                }
                            });

                        let bd = FloatEndianConverter::analyze_double64(rows[0].double64_value);
                        ui.add_space(10.0);
                        draw_ieee754_anatomy(
                            ui,
                            palette,
                            "IEEE-754 双精度位解剖（按大端 ABCDEFGH）",
                            &bd,
                        );
                    }
                }
            });
        }
        Err(err) => {
            palette.card_frame().show(ui, |ui| {
                ui.label(RichText::new(err).color(palette.color32(idx::ERR)));
            });
        }
    }
    if let Some(ref err) = state.flt_error {
        ui.add_space(4.0);
        ui.label(RichText::new(err).size(11.5).color(palette.color32(idx::ERR)));
    }
}

fn draw_ieee754_anatomy(
    ui: &mut Ui,
    palette: &Palette52,
    title: &str,
    bd: &serialtool_core::toolkit::Ieee754Breakdown,
) {
    palette.subcard_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).size(12.0).strong());
            pill_badge(
                ui,
                bd.classification_zh(),
                palette.color32(idx::TINT_BG),
                palette.color32(idx::TINT_TEXT),
            );
        });
        ui.add_space(7.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            egui::Frame::new()
                .fill(palette.color32(idx::DANGER_BG))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(9, 5))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("符号位 S")
                                .size(10.5)
                                .color(palette.color32(idx::ERR)),
                        );
                        ui.label(
                            RichText::new(bd.sign_bits)
                                .monospace()
                                .strong()
                                .color(palette.color32(idx::ERR)),
                        );
                    });
                });
            egui::Frame::new()
                .fill(palette.color32(idx::OK_BG))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(9, 5))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "指数位 E (raw={}, 无偏={}, bias={})",
                                bd.raw_exponent,
                                bd.unbiased_exponent,
                                bd.bias()
                            ))
                            .size(10.5)
                            .color(palette.ok_text_color()),
                        );
                        ui.label(
                            RichText::new(&bd.exponent_bits)
                                .monospace()
                                .strong()
                                .color(palette.ok_text_color()),
                        );
                    });
                });
            egui::Frame::new()
                .fill(palette.color32(idx::TINT_BG))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(9, 5))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!("尾数位 M (0x{:X})", bd.raw_mantissa))
                                .size(10.5)
                                .color(palette.color32(idx::TINT_TEXT)),
                        );
                        ui.label(
                            RichText::new(&bd.mantissa_bits)
                                .monospace()
                                .strong()
                                .color(palette.color32(idx::TINT_TEXT)),
                        );
                    });
                });
        });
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
        ui.horizontal(|ui| {
            let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            paint_icon(
                ui,
                ir.center(),
                15.0,
                IconId::ToolTime,
                palette.color32(idx::TINT_TEXT),
            );
            ui.label(RichText::new("时间与字符工具").size(13.0).strong());
            ui.separator();
            if segmented_control(
                ui,
                palette,
                "tk_time_subtab",
                &["时间戳 / BCD RTC", "ASCII 速查表 (128)"],
                &mut sub_tab,
                27.0,
                122.0,
            ) {
                state.settings.time_ascii_sub_tab = Some(sub_tab as i32);
                out.settings_changed = true;
            }
        });
    });
    ui.add_space(10.0);

    if sub_tab == 0 {
        let mut seven_byte = state.settings.rtc_seven_byte_mode.unwrap_or(false);
        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                if icon_text_button(
                    ui,
                    palette,
                    ButtonKind::Primary,
                    Some(IconId::Refresh),
                    "取当前时间",
                    vec2(100.0, 28.0),
                )
                .clicked()
                {
                    let snap = TimestampRtcConverter::from_now(state.ts_use_utc_bcd);
                    state.sync_timestamp_buffers(snap);
                }
                ui.separator();
                ui.label("BCD 7 字节(含星期):");
                if ios_switch_xs(ui, palette, &mut seven_byte).changed() {
                    state.settings.rtc_seven_byte_mode = Some(seven_byte);
                    let snap = state.ts_snapshot.clone();
                    state.sync_timestamp_buffers(snap);
                    out.settings_changed = true;
                }
                if rounded_checkbox(ui, palette, &mut state.ts_use_utc_bcd).changed()
                    && let Ok(snap) = TimestampRtcConverter::try_from_unix_milliseconds(
                        state.ts_snapshot.unix_milliseconds,
                        state.ts_use_utc_bcd,
                    )
                {
                    state.sync_timestamp_buffers(snap);
                }
                ui.label("BCD 使用 UTC");
            });
            ui.add_space(9.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.add_sized(vec2(96.0, 26.0), egui::Label::new("Unix 秒 (s)"));
                    ui.add_sized(
                        vec2(280.0, 28.0),
                        egui::TextEdit::singleline(&mut state.ts_unix_s_buf)
                            .font(FontId::monospace(12.5)),
                    );
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        None,
                        "转换",
                        vec2(54.0, 26.0),
                    )
                    .clicked()
                    {
                        match TimestampRtcConverter::try_from_unix_seconds_str(
                            Some(&state.ts_unix_s_buf),
                            state.ts_use_utc_bcd,
                        ) {
                            Ok(s) => state.sync_timestamp_buffers(s),
                            Err(e) => state.ts_error = Some(e),
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_sized(vec2(96.0, 26.0), egui::Label::new("Unix 毫秒 (ms)"));
                    ui.add_sized(
                        vec2(280.0, 28.0),
                        egui::TextEdit::singleline(&mut state.ts_unix_ms_buf)
                            .font(FontId::monospace(12.5)),
                    );
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        None,
                        "转换",
                        vec2(54.0, 26.0),
                    )
                    .clicked()
                    {
                        match TimestampRtcConverter::try_from_unix_milliseconds_str(
                            Some(&state.ts_unix_ms_buf),
                            state.ts_use_utc_bcd,
                        ) {
                            Ok(s) => state.sync_timestamp_buffers(s),
                            Err(e) => state.ts_error = Some(e),
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_sized(vec2(96.0, 26.0), egui::Label::new("日期时间文本"));
                    ui.add_sized(
                        vec2(280.0, 28.0),
                        egui::TextEdit::singleline(&mut state.ts_dt_buf)
                            .font(FontId::monospace(12.5)),
                    );
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        None,
                        "转换",
                        vec2(54.0, 26.0),
                    )
                    .clicked()
                    {
                        match TimestampRtcConverter::try_from_datetime_text(
                            Some(&state.ts_dt_buf),
                            false,
                            state.ts_use_utc_bcd,
                        ) {
                            Ok(s) => state.sync_timestamp_buffers(s),
                            Err(e) => state.ts_error = Some(e),
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_sized(
                        vec2(96.0, 26.0),
                        egui::Label::new(if seven_byte {
                            "7B BCD RTC"
                        } else {
                            "6B BCD RTC"
                        }),
                    );
                    ui.add_sized(
                        vec2(280.0, 28.0),
                        egui::TextEdit::singleline(&mut state.ts_bcd_buf)
                            .font(FontId::monospace(12.5)),
                    );
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        None,
                        "解析 BCD",
                        vec2(72.0, 26.0),
                    )
                    .clicked()
                    {
                        let layout = if seven_byte {
                            RtcBcdLayout::SevenByteYmdDowHms
                        } else {
                            RtcBcdLayout::SixByteYmdHms
                        };
                        match TimestampRtcConverter::try_from_bcd_str(
                            Some(&state.ts_bcd_buf),
                            layout,
                            state.ts_use_utc_bcd,
                        ) {
                            Ok(s) => state.sync_timestamp_buffers(s),
                            Err(e) => state.ts_error = Some(e),
                        }
                    }
                });
            });

            if let Some(ref err) = state.ts_error {
                ui.add_space(4.0);
                ui.label(RichText::new(err).color(palette.color32(idx::ERR)));
            }

            ui.add_space(9.0);
            ui.separator();
            ui.add_space(7.0);
            let snap = state.ts_snapshot.clone();
            let rows = [
                ("本地时间", snap.local_time_with_ms_text),
                ("UTC 时间", snap.utc_time_text),
                ("ISO-8601 (UTC)", snap.iso8601_utc),
                (
                    "UInt32 秒 (BE)",
                    snap.hex32_seconds_big_endian
                        .unwrap_or_else(|| "超出 32 位范围".into()),
                ),
                (
                    "UInt32 秒 (LE)",
                    snap.hex32_seconds_little_endian
                        .unwrap_or_else(|| "超出 32 位范围".into()),
                ),
                (
                    "6 字节 BCD (YYMMDD HHMMSS)",
                    snap.bcd6_hex.unwrap_or_else(|| "超出 BCD 年份范围".into()),
                ),
                (
                    "7 字节 BCD (含 ISO 星期)",
                    snap.bcd7_hex.unwrap_or_else(|| "超出 BCD 年份范围".into()),
                ),
                (
                    "7 字节 DS1307 (SSMMHH DW DDMMYY)",
                    snap.bcd7_ds1307_hex
                        .unwrap_or_else(|| "超出 BCD 年份范围".into()),
                ),
            ];
            egui::Grid::new("tk_ts_out_grid")
                .num_columns(3)
                .spacing([14.0, 5.0])
                .striped(true)
                .show(ui, |ui| {
                    for (k, v) in rows {
                        ui.label(RichText::new(k).size(11.5).color(palette.color32(idx::MUTED)));
                        ui.label(RichText::new(&v).monospace().size(12.0));
                        if borderless_icon_btn(
                            ui,
                            palette,
                            IconId::Copy,
                            22.0,
                            12.0,
                            &format!("复制 {k}"),
                            false,
                            false,
                        )
                        .clicked()
                        {
                            copy_text_with_toast(ui, state, k, &v);
                        }
                        ui.end_row();
                    }
                });
        });
    } else {
        let mut filter_idx = state
            .settings
            .ascii_filter_mode
            .unwrap_or(0)
            .clamp(0, 2) as usize;
        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.add_sized(
                    vec2(230.0, 28.0),
                    egui::TextEdit::singleline(&mut state.ascii_query)
                        .hint_text("搜索 DEC / HEX / 字符 / 名称（如 LF、0x0D）"),
                );
                if segmented_control(
                    ui,
                    palette,
                    "tk_ascii_filter",
                    &["全部 (128)", "控制字符 (33)", "可打印 (95)"],
                    &mut filter_idx,
                    27.0,
                    88.0,
                ) {
                    state.settings.ascii_filter_mode = Some(filter_idx as i32);
                    out.settings_changed = true;
                }
            });
            ui.add_space(8.0);
            let mode = match filter_idx {
                1 => AsciiFilterMode::ControlOnly,
                2 => AsciiFilterMode::PrintableOnly,
                _ => AsciiFilterMode::All,
            };
            let entries = AsciiTableData::filter(Some(&state.ascii_query), mode);
            egui::Grid::new("tk_ascii_grid")
                .num_columns(6)
                .spacing([14.0, 5.0])
                .striped(true)
                .show(ui, |ui| {
                    for h in ["DEC", "HEX", "BIN", "符号", "C 转义", "中文说明"] {
                        ui.label(
                            RichText::new(h)
                                .size(11.0)
                                .strong()
                                .color(palette.color32(idx::MUTED)),
                        );
                    }
                    ui.end_row();
                    for e in entries {
                        ui.label(RichText::new(&e.dec).monospace().size(11.5));
                        ui.label(
                            RichText::new(&e.hex)
                                .monospace()
                                .strong()
                                .size(11.5)
                                .color(palette.color32(idx::TINT_TEXT)),
                        );
                        ui.label(
                            RichText::new(&e.bin)
                                .monospace()
                                .size(11.0)
                                .color(palette.color32(idx::MUTED)),
                        );
                        ui.label(RichText::new(&e.symbol).monospace().strong().size(12.0));
                        ui.label(RichText::new(&e.c_escape).monospace().size(11.5));
                        ui.label(RichText::new(&e.description_zh).size(11.5));
                        ui.end_row();
                    }
                });
        });
    }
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
        ui.horizontal(|ui| {
            let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            paint_icon(
                ui,
                ir.center(),
                15.0,
                IconId::ToolProtocol,
                palette.color32(idx::TINT_TEXT),
            );
            ui.label(RichText::new("串口与协议助手").size(13.0).strong());
            ui.separator();
            if segmented_control(
                ui,
                palette,
                "tk_proto_subtab",
                &["Modbus RTU / TCP", "UART 时序与波特率误差"],
                &mut sub_tab,
                27.0,
                136.0,
            ) {
                state.settings.protocol_uart_sub_tab = Some(sub_tab as i32);
                out.settings_changed = true;
            }
        });
    });
    ui.add_space(10.0);

    if sub_tab == 0 {
        let mut tr_idx = state
            .settings
            .modbus_transport_index
            .unwrap_or(0)
            .clamp(0, 1) as usize;
        let transport = if tr_idx == 1 {
            ModbusTransport::Tcp
        } else {
            ModbusTransport::Rtu
        };
        let fcs = [
            (ModbusFunctionCode::ReadCoils, "01 读线圈"),
            (ModbusFunctionCode::ReadDiscreteInputs, "02 读离散输入"),
            (ModbusFunctionCode::ReadHoldingRegisters, "03 读保持寄存器"),
            (ModbusFunctionCode::ReadInputRegisters, "04 读输入寄存器"),
            (ModbusFunctionCode::WriteSingleCoil, "05 写单线圈"),
            (ModbusFunctionCode::WriteSingleRegister, "06 写单寄存器"),
            (ModbusFunctionCode::WriteMultipleCoils, "0F 写多线圈"),
            (ModbusFunctionCode::WriteMultipleRegisters, "10 写多寄存器"),
        ];
        let fc_labels: Vec<&str> = fcs.iter().map(|(_, l)| *l).collect();

        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Modbus 报文构造").size(12.5).strong());
                if segmented_control(
                    ui,
                    palette,
                    "tk_mb_transport",
                    &["Modbus RTU", "Modbus TCP"],
                    &mut tr_idx,
                    26.0,
                    92.0,
                ) {
                    state.settings.modbus_transport_index = Some(tr_idx as i32);
                    out.settings_changed = true;
                }
                ui.label("从站 ID:");
                ui.add(egui::DragValue::new(&mut state.mb_slave_id).range(0..=247));
                if transport == ModbusTransport::Tcp {
                    ui.label("事务 ID:");
                    ui.add(egui::DragValue::new(&mut state.mb_tx_id).range(0..=65535));
                }
                let mut cur_fc = state.mb_fc_idx.min(fcs.len() - 1);
                if styled_combo(
                    ui,
                    palette,
                    "tk_mb_fc",
                    fc_labels[cur_fc],
                    "功能码",
                    &fc_labels,
                    &mut cur_fc,
                    148.0,
                    26.0,
                    true,
                ) {
                    state.mb_fc_idx = cur_fc;
                }
            });
            ui.add_space(7.0);
            let fc = fcs[state.mb_fc_idx.min(fcs.len() - 1)].0;
            ui.horizontal_wrapped(|ui| {
                ui.label("起始地址:");
                ui.add_sized(
                    vec2(84.0, 27.0),
                    egui::TextEdit::singleline(&mut state.mb_start_addr)
                        .font(FontId::monospace(12.0)),
                );
                match fc {
                    ModbusFunctionCode::WriteSingleCoil => {
                        rounded_checkbox(ui, palette, &mut state.mb_single_coil_on);
                        ui.label("置 ON (0xFF00)");
                    }
                    ModbusFunctionCode::WriteSingleRegister => {
                        ui.label("写入值:");
                        ui.add_sized(
                            vec2(92.0, 27.0),
                            egui::TextEdit::singleline(&mut state.mb_single_val)
                                .font(FontId::monospace(12.0)),
                        );
                    }
                    ModbusFunctionCode::WriteMultipleCoils
                    | ModbusFunctionCode::WriteMultipleRegisters => {
                        ui.label("写入列表:");
                        ui.add_sized(
                            vec2(220.0, 27.0),
                            egui::TextEdit::singleline(&mut state.mb_multi_vals)
                                .font(FontId::monospace(12.0)),
                        );
                    }
                    _ => {
                        ui.label("数量:");
                        ui.add_sized(
                            vec2(68.0, 27.0),
                            egui::TextEdit::singleline(&mut state.mb_quantity)
                                .font(FontId::monospace(12.0)),
                        );
                    }
                }
            });

            let req = ModbusBuildRequest {
                transport,
                slave_id: state.mb_slave_id,
                function_code: fc,
                start_address: ModbusHelper::try_parse_u16_token(Some(&state.mb_start_addr))
                    .unwrap_or(0),
                quantity: ModbusHelper::try_parse_u16_token(Some(&state.mb_quantity)).unwrap_or(1),
                single_value: ModbusHelper::try_parse_u16_token(Some(&state.mb_single_val))
                    .unwrap_or(0),
                single_coil_on: state.mb_single_coil_on,
                coil_values: ModbusHelper::try_parse_coil_values(Some(&state.mb_multi_vals))
                    .unwrap_or_default(),
                register_values: ModbusHelper::try_parse_register_values(Some(
                    &state.mb_multi_vals,
                ))
                .unwrap_or_default(),
                transaction_id: state.mb_tx_id,
            };
            let res = ModbusHelper::build_frame(&req);
            ui.add_space(7.0);
            if res.is_success {
                palette.subcard_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&res.frame_hex)
                                .monospace()
                                .strong()
                                .size(13.0)
                                .color(palette.color32(idx::TINT_TEXT)),
                        );
                        if icon_text_button(
                            ui,
                            palette,
                            ButtonKind::Subtle,
                            Some(IconId::Copy),
                            "复制帧",
                            vec2(72.0, 24.0),
                        )
                        .clicked()
                        {
                            copy_text_with_toast(ui, state, "Modbus 帧", &res.frame_hex);
                        }
                        if icon_text_button(
                            ui,
                            palette,
                            ButtonKind::Tinted,
                            None,
                            "送入下方反解",
                            vec2(96.0, 24.0),
                        )
                        .clicked()
                        {
                            state.mb_decode_input = res.frame_hex.clone();
                        }
                    });
                });
            } else if let Some(err) = res.error_message {
                ui.label(RichText::new(err).color(palette.color32(idx::ERR)));
            }
        });

        ui.add_space(10.0);
        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Modbus 报文粘贴反解树").size(12.5).strong());
            ui.add_space(5.0);
            ui.add_sized(
                vec2(ui.available_width(), 30.0),
                egui::TextEdit::singleline(&mut state.mb_decode_input)
                    .font(FontId::monospace(12.5))
                    .hint_text("粘贴 Modbus RTU/TCP HEX 帧"),
            );
            ui.add_space(7.0);
            let dec = ModbusHelper::decode_frame_hex(Some(&state.mb_decode_input), transport);
            ui.horizontal_wrapped(|ui| {
                pill_badge(
                    ui,
                    if dec.is_valid { "结构有效" } else { "解析失败" },
                    palette.color32(if dec.is_valid {
                        idx::OK_BG
                    } else {
                        idx::DANGER_BG
                    }),
                    if dec.is_valid {
                        palette.ok_text_color()
                    } else {
                        palette.color32(idx::ERR)
                    },
                );
                if let Some(crc_ok) = dec.crc_valid {
                    pill_badge(
                        ui,
                        if crc_ok { "CRC16 通过" } else { "CRC16 错误" },
                        palette.color32(if crc_ok {
                            idx::OK_BG
                        } else {
                            idx::DANGER_BG
                        }),
                        if crc_ok {
                            palette.ok_text_color()
                        } else {
                            palette.color32(idx::ERR)
                        },
                    );
                }
                if !dec.function_name_zh.is_empty() {
                    ui.label(RichText::new(&dec.function_name_zh).strong());
                }
                if !dec.direction_hint.is_empty() {
                    ui.label(
                        RichText::new(&dec.direction_hint)
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                }
            });
            if let Some(err) = dec.error_message {
                ui.label(RichText::new(err).color(palette.color32(idx::ERR)));
            }
            if !dec.fields.is_empty() {
                ui.add_space(7.0);
                egui::Grid::new("tk_mb_dec_grid")
                    .num_columns(3)
                    .spacing([14.0, 5.0])
                    .striped(true)
                    .show(ui, |ui| {
                        for h in ["字段", "原始 HEX", "含义"] {
                            ui.label(
                                RichText::new(h)
                                    .size(11.0)
                                    .strong()
                                    .color(palette.color32(idx::MUTED)),
                            );
                        }
                        ui.end_row();
                        for f in &dec.fields {
                            ui.label(RichText::new(&f.name).strong());
                            ui.label(
                                RichText::new(&f.raw_hex)
                                    .monospace()
                                    .color(palette.color32(idx::TINT_TEXT)),
                            );
                            ui.label(&f.value_description);
                            ui.end_row();
                        }
                    });
            }
        });
    } else {
        let mut baud = state.settings.uart_baud_rate.unwrap_or(115_200.0);
        let mut data_bits = state.settings.uart_data_bits.unwrap_or(8);
        let mut parity_idx = state
            .settings
            .uart_parity_index
            .unwrap_or(0)
            .clamp(0, 4) as usize;
        let mut stop_idx = state
            .settings
            .uart_stop_bits_index
            .unwrap_or(0)
            .clamp(0, 2) as usize;
        let mut frame_bytes = state.settings.uart_frame_bytes.unwrap_or(16);
        let mut mcu_mhz = state.settings.mcu_clock_mhz.unwrap_or(72.0);
        let mut ovs_idx = if state.settings.mcu_oversampling == Some(8) {
            1
        } else {
            0
        };

        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("UART 字节耗时 / Modbus T3.5 / MCU 波特率误差")
                    .size(12.5)
                    .strong(),
            );
            ui.add_space(7.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("波特率:");
                if ui
                    .add(
                        egui::DragValue::new(&mut baud)
                            .range(50.0..=12_000_000.0)
                            .speed(100.0),
                    )
                    .changed()
                {
                    state.settings.uart_baud_rate = Some(baud);
                    out.settings_changed = true;
                }
                ui.label("数据位:");
                if ui
                    .add(egui::DragValue::new(&mut data_bits).range(5..=8))
                    .changed()
                {
                    state.settings.uart_data_bits = Some(data_bits);
                    out.settings_changed = true;
                }
                ui.label("校验:");
                if segmented_control(
                    ui,
                    palette,
                    "tk_uart_par",
                    &["N", "O", "E", "M", "S"],
                    &mut parity_idx,
                    25.0,
                    26.0,
                ) {
                    state.settings.uart_parity_index = Some(parity_idx as i32);
                    out.settings_changed = true;
                }
                ui.label("停止位:");
                if segmented_control(
                    ui,
                    palette,
                    "tk_uart_stp",
                    &["1", "1.5", "2"],
                    &mut stop_idx,
                    25.0,
                    32.0,
                ) {
                    state.settings.uart_stop_bits_index = Some(stop_idx as i32);
                    out.settings_changed = true;
                }
                ui.label("帧长(B):");
                if ui
                    .add(egui::DragValue::new(&mut frame_bytes).range(1..=65536))
                    .changed()
                {
                    state.settings.uart_frame_bytes = Some(frame_bytes);
                    out.settings_changed = true;
                }
            });

            let spec = UartFrameSpec {
                baud_rate: baud,
                data_bits,
                parity: match parity_idx {
                    1 => UartParityMode::Odd,
                    2 => UartParityMode::Even,
                    3 => UartParityMode::Mark,
                    4 => UartParityMode::Space,
                    _ => UartParityMode::None,
                },
                stop_bits: match stop_idx {
                    1 => 1.5,
                    2 => 2.0,
                    _ => 1.0,
                },
                frame_bytes,
            };
            ui.add_space(9.0);
            if let Ok(t) = UartTimingCalculator::try_calculate_timing(&spec) {
                egui::Grid::new("tk_uart_res_grid")
                    .num_columns(2)
                    .spacing([14.0, 5.0])
                    .striped(true)
                    .show(ui, |ui| {
                        let items = [
                            ("每字节总位数", format!("{:.1} bits", t.bits_per_byte)),
                            (
                                "单比特 / 单字节耗时",
                                format!("{:.2} µs / {:.2} µs", t.bit_duration_us, t.byte_duration_us),
                            ),
                            (
                                "整帧传输耗时",
                                format!("{:.3} ms ({frame_bytes} B)", t.frame_duration_ms),
                            ),
                            (
                                "理论极限吞吐",
                                format!(
                                    "{:.1} B/s ({:.2} KiB/s)",
                                    t.max_bytes_per_second,
                                    t.max_bytes_per_second / 1024.0
                                ),
                            ),
                            (
                                "Modbus T1.5 / T3.5 推荐静默",
                                format!(
                                    "{:.1} µs / {:.1} µs",
                                    t.recommended_modbus_t15_us, t.recommended_modbus_t35_us
                                ),
                            ),
                            (
                                "建议接收超时分帧 (RxTimeoutMs)",
                                format!("{} ms", t.suggested_rx_timeout_ms),
                            ),
                        ];
                        for (k, v) in items {
                            ui.label(RichText::new(k).color(palette.color32(idx::MUTED)));
                            ui.label(RichText::new(v).monospace().strong());
                            ui.end_row();
                        }
                    });
            }

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(7.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("MCU 外设时钟 (MHz):").strong());
                if ui
                    .add(
                        egui::DragValue::new(&mut mcu_mhz)
                            .range(0.1..=1000.0)
                            .speed(1.0),
                    )
                    .changed()
                {
                    state.settings.mcu_clock_mhz = Some(mcu_mhz);
                    out.settings_changed = true;
                }
                ui.label("过采样:");
                if segmented_control(
                    ui,
                    palette,
                    "tk_mcu_ovs",
                    &["16x", "8x"],
                    &mut ovs_idx,
                    25.0,
                    44.0,
                ) {
                    state.settings.mcu_oversampling = Some(if ovs_idx == 1 { 8 } else { 16 });
                    out.settings_changed = true;
                }
            });
            ui.add_space(7.0);
            let ovs = if ovs_idx == 1 { 8 } else { 16 };
            if let Ok(m) =
                UartTimingCalculator::try_evaluate_mcu_baud(mcu_mhz * 1_000_000.0, baud, ovs)
            {
                ui.horizontal_wrapped(|ui| {
                    pill_badge(
                        ui,
                        m.rating_zh,
                        palette.color32(if m.is_safe {
                            idx::OK_BG
                        } else {
                            idx::DANGER_BG
                        }),
                        if m.is_safe {
                            palette.ok_text_color()
                        } else {
                            palette.color32(idx::ERR)
                        },
                    );
                    ui.label(
                        RichText::new(format!(
                            "实际波特率: {:.1} bps  |  误差: {:+.3}%  |  STM32 BRR: {} (整数 {} / 小数 {})",
                            m.actual_baud_rate,
                            m.error_percent,
                            m.brr_register_hex(),
                            m.brr_mantissa,
                            m.brr_fraction
                        ))
                        .monospace()
                        .size(12.0),
                    );
                });
            }
        });
    }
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
    let mut sub_tab = state
        .settings
        .hardware_net_sub_tab
        .unwrap_or(0)
        .clamp(0, 2) as usize;
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            paint_icon(
                ui,
                ir.center(),
                15.0,
                IconId::ToolHardware,
                palette.color32(idx::TINT_TEXT),
            );
            ui.label(RichText::new("硬件与网络换算").size(13.0).strong());
            ui.separator();
            if segmented_control(
                ui,
                palette,
                "tk_hw_subtab",
                &["RGB565 色块", "ADC 分压反推", "IPv4 CIDR & MAC"],
                &mut sub_tab,
                27.0,
                104.0,
            ) {
                state.settings.hardware_net_sub_tab = Some(sub_tab as i32);
                out.settings_changed = true;
            }
        });
    });
    ui.add_space(10.0);

    match sub_tab {
        0 => {
            palette.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label("颜色输入（#RRGGBB / R,G,B / 0xRGB565）:");
                    ui.add_sized(
                        vec2(200.0, 28.0),
                        egui::TextEdit::singleline(&mut state.rgb_input)
                            .font(FontId::monospace(12.5)),
                    );
                });
                ui.add_space(10.0);
                match HardwareNetworkConverter::try_parse_color_auto(Some(&state.rgb_input)) {
                    Ok(res) => {
                        state.rgb_error = None;
                        ui.horizontal(|ui| {
                            for (label, r, g, b) in [
                                ("原始 RGB888", res.input_r, res.input_g, res.input_b),
                                ("RGB565 还原预览", res.expanded_r, res.expanded_g, res.expanded_b),
                            ] {
                                ui.vertical(|ui| {
                                    let (rect, _) =
                                        ui.allocate_exact_size(vec2(120.0, 52.0), Sense::hover());
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(10),
                                        Color32::from_rgb(r, g, b),
                                    );
                                    ui.painter().rect_stroke(
                                        rect,
                                        CornerRadius::same(10),
                                        Stroke::new(1.0, palette.color32(idx::CONTROL_BORDER)),
                                        egui::StrokeKind::Inside,
                                    );
                                    ui.label(
                                        RichText::new(label)
                                            .size(11.0)
                                            .color(palette.color32(idx::MUTED)),
                                    );
                                });
                            }
                            ui.add_space(12.0);
                            egui::Grid::new("tk_rgb_grid")
                                .num_columns(3)
                                .spacing([12.0, 5.0])
                                .show(ui, |ui| {
                                    for (k, v) in [
                                        ("RGB565 值", res.hex565.as_str()),
                                        ("大端字节 (BE)", res.big_endian_bytes_hex.as_str()),
                                        ("小端字节 (LE)", res.little_endian_bytes_hex.as_str()),
                                        ("C 宏定义", res.c_macro.as_str()),
                                        ("还原 RGB888", res.expanded_rgb888_hex.as_str()),
                                    ] {
                                        ui.label(RichText::new(k).color(palette.color32(idx::MUTED)));
                                        ui.label(RichText::new(v).monospace().strong());
                                        if borderless_icon_btn(
                                            ui,
                                            palette,
                                            IconId::Copy,
                                            22.0,
                                            12.0,
                                            &format!("复制 {k}"),
                                            false,
                                            false,
                                        )
                                        .clicked()
                                        {
                                            copy_text_with_toast(ui, state, k, v);
                                        }
                                        ui.end_row();
                                    }
                                });
                        });
                    }
                    Err(e) => {
                        state.rgb_error = Some(e.clone());
                        ui.label(RichText::new(e).color(palette.color32(idx::ERR)));
                    }
                }
            });
        }
        1 => {
            let mut bits = state.settings.adc_resolution_bits.unwrap_or(12);
            let mut vref = state.settings.adc_vref.unwrap_or(3.3);
            let mut div_on = state.settings.adc_divider_enabled.unwrap_or(false);
            let mut r1 = state.settings.adc_r1_kohm.unwrap_or(10.0);
            let mut r2 = state.settings.adc_r2_kohm.unwrap_or(10.0);

            palette.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label("分辨率(bit):");
                    if ui
                        .add(egui::DragValue::new(&mut bits).range(8..=24))
                        .changed()
                    {
                        state.settings.adc_resolution_bits = Some(bits);
                        out.settings_changed = true;
                    }
                    ui.label("Vref(V):");
                    if ui
                        .add(
                            egui::DragValue::new(&mut vref)
                                .range(0.1..=100.0)
                                .speed(0.05),
                        )
                        .changed()
                    {
                        state.settings.adc_vref = Some(vref);
                        out.settings_changed = true;
                    }
                    ui.label("启用分压:");
                    if ios_switch_xs(ui, palette, &mut div_on).changed() {
                        state.settings.adc_divider_enabled = Some(div_on);
                        out.settings_changed = true;
                    }
                    if div_on {
                        ui.label("R1上拉(kΩ):");
                        if ui
                            .add(
                                egui::DragValue::new(&mut r1)
                                    .range(0.01..=10000.0)
                                    .speed(0.5),
                            )
                            .changed()
                        {
                            state.settings.adc_r1_kohm = Some(r1);
                            out.settings_changed = true;
                        }
                        ui.label("R2下拉(kΩ):");
                        if ui
                            .add(
                                egui::DragValue::new(&mut r2)
                                    .range(0.01..=10000.0)
                                    .speed(0.5),
                            )
                            .changed()
                        {
                            state.settings.adc_r2_kohm = Some(r2);
                            out.settings_changed = true;
                        }
                    }
                });
                ui.add_space(7.0);
                segmented_control(
                    ui,
                    palette,
                    "tk_adc_mode",
                    &["码值 → 电压", "引脚电压 → 码值", "输入电压 Vin → 码值"],
                    &mut state.adc_mode,
                    26.0,
                    112.0,
                );
                ui.add_space(7.0);
                let (r1_opt, r2_opt) = if div_on {
                    (Some(r1 * 1000.0), Some(r2 * 1000.0))
                } else {
                    (None, None)
                };
                let adc_res = match state.adc_mode {
                    0 => {
                        ui.horizontal(|ui| {
                            ui.label("ADC 原始码值:");
                            ui.add_sized(
                                vec2(140.0, 28.0),
                                egui::TextEdit::singleline(&mut state.adc_raw_buf)
                                    .font(FontId::monospace(12.5)),
                            );
                        });
                        state
                            .adc_raw_buf
                            .trim()
                            .parse::<u64>()
                            .map_err(|_| "请输入非负整数 ADC 码值".to_owned())
                            .and_then(|raw| {
                                HardwareNetworkConverter::try_adc_from_raw(
                                    bits, vref, raw, r1_opt, r2_opt,
                                )
                            })
                    }
                    1 => {
                        ui.horizontal(|ui| {
                            ui.label("引脚电压 (V):");
                            ui.add_sized(
                                vec2(140.0, 28.0),
                                egui::TextEdit::singleline(&mut state.adc_pin_v_buf)
                                    .font(FontId::monospace(12.5)),
                            );
                        });
                        state
                            .adc_pin_v_buf
                            .trim()
                            .parse::<f64>()
                            .map_err(|_| "请输入合法引脚电压数值".to_owned())
                            .and_then(|v| {
                                HardwareNetworkConverter::try_adc_from_pin_voltage(
                                    bits, vref, v, r1_opt, r2_opt,
                                )
                            })
                    }
                    _ => {
                        ui.horizontal(|ui| {
                            ui.label("分压前输入电压 Vin (V):");
                            ui.add_sized(
                                vec2(140.0, 28.0),
                                egui::TextEdit::singleline(&mut state.adc_vin_buf)
                                    .font(FontId::monospace(12.5)),
                            );
                        });
                        if !div_on {
                            Err("按输入电压反推请先打开「启用分压」开关".into())
                        } else {
                            state
                                .adc_vin_buf
                                .trim()
                                .parse::<f64>()
                                .map_err(|_| "请输入合法输入电压数值".to_owned())
                                .and_then(|v| {
                                    HardwareNetworkConverter::try_adc_from_input_voltage(
                                        bits,
                                        vref,
                                        v,
                                        r1 * 1000.0,
                                        r2 * 1000.0,
                                    )
                                })
                        }
                    }
                };
                ui.add_space(7.0);
                match adc_res {
                    Ok(r) => {
                        egui::Grid::new("tk_adc_res_grid")
                            .num_columns(2)
                            .spacing([14.0, 5.0])
                            .striped(true)
                            .show(ui, |ui| {
                                ui.label("原始码值");
                                ui.label(
                                    RichText::new(format!(
                                        "{} ({}) · {:.2}% FS",
                                        r.raw_dec, r.raw_hex, r.full_scale_percent
                                    ))
                                    .monospace()
                                    .strong(),
                                );
                                ui.end_row();
                                ui.label("1 LSB 步进");
                                ui.label(
                                    RichText::new(format!(
                                        "{:.4} mV ({:.1} µV)",
                                        r.lsb_mv, r.lsb_uv
                                    ))
                                    .monospace(),
                                );
                                ui.end_row();
                                ui.label("ADC 引脚电压");
                                ui.label(
                                    RichText::new(format!(
                                        "{:.4} V ({:.2} mV)",
                                        r.pin_voltage_v, r.pin_voltage_mv
                                    ))
                                    .monospace()
                                    .strong()
                                    .color(palette.color32(idx::TINT_TEXT)),
                                );
                                ui.end_row();
                                if let Some(vin) = r.input_voltage_v {
                                    ui.label("分压前实际输入 Vin");
                                    ui.label(
                                        RichText::new(format!(
                                            "{vin:.4} V (最大允许 {:.3} V)",
                                            r.max_input_voltage_v.unwrap_or(0.0)
                                        ))
                                        .monospace()
                                        .strong()
                                        .color(palette.ok_text_color()),
                                    );
                                    ui.end_row();
                                }
                            });
                    }
                    Err(e) => {
                        ui.label(RichText::new(e).color(palette.color32(idx::ERR)));
                    }
                }
            });
        }
        _ => {
            let mut prefix = state.settings.ip_cidr_prefix.unwrap_or(24);
            palette.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("IPv4 CIDR 子网掩码分析").size(12.5).strong());
                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    ui.label("IPv4:");
                    ui.add_sized(
                        vec2(160.0, 28.0),
                        egui::TextEdit::singleline(&mut state.ip_input)
                            .font(FontId::monospace(12.5)),
                    );
                    ui.label("/");
                    if ui
                        .add(egui::DragValue::new(&mut prefix).range(0..=32))
                        .changed()
                    {
                        state.settings.ip_cidr_prefix = Some(prefix);
                        out.settings_changed = true;
                    }
                });
                ui.add_space(7.0);
                match HardwareNetworkConverter::try_analyze_ipv4(Some(&state.ip_input), prefix) {
                    Ok(ip) => {
                        egui::Grid::new("tk_ip_grid")
                            .num_columns(2)
                            .spacing([14.0, 5.0])
                            .striped(true)
                            .show(ui, |ui| {
                                for (k, v) in [
                                    (
                                        "子网掩码 / 通配符",
                                        format!("{}  /  {}", ip.subnet_mask, ip.wildcard_mask),
                                    ),
                                    (
                                        "网络地址 / 广播地址",
                                        format!(
                                            "{}  /  {}",
                                            ip.network_address, ip.broadcast_address
                                        ),
                                    ),
                                    (
                                        "可用主机范围",
                                        format!(
                                            "{} ~ {} ({} 个)",
                                            ip.first_host, ip.last_host, ip.usable_host_count
                                        ),
                                    ),
                                    (
                                        "UInt32 (BE / LE)",
                                        format!(
                                            "{} / {}",
                                            ip.uint32_big_endian_hex, ip.uint32_little_endian_hex
                                        ),
                                    ),
                                ] {
                                    ui.label(RichText::new(k).color(palette.color32(idx::MUTED)));
                                    ui.label(RichText::new(v).monospace().strong());
                                    ui.end_row();
                                }
                            });
                    }
                    Err(e) => {
                        ui.label(RichText::new(e).color(palette.color32(idx::ERR)));
                    }
                }
            });

            ui.add_space(10.0);
            palette.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("MAC 地址格式化与属性判定").size(12.5).strong());
                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    ui.label("MAC:");
                    ui.add_sized(
                        vec2(200.0, 28.0),
                        egui::TextEdit::singleline(&mut state.mac_input)
                            .font(FontId::monospace(12.5)),
                    );
                });
                ui.add_space(7.0);
                match HardwareNetworkConverter::try_convert_mac(Some(&state.mac_input)) {
                    Ok(mac) => {
                        egui::Grid::new("tk_mac_grid")
                            .num_columns(2)
                            .spacing([14.0, 5.0])
                            .striped(true)
                            .show(ui, |ui| {
                                for (k, v) in [
                                    (
                                        "冒号 / 短横线 / Cisco点分",
                                        format!(
                                            "{}  |  {}  |  {}",
                                            mac.colon_format, mac.dash_format, mac.dot_format
                                        ),
                                    ),
                                    ("C 数组", mac.c_array.clone()),
                                    (
                                        "传输 / 管理类型",
                                        format!(
                                            "{} · {}",
                                            mac.transmission_type_zh, mac.administration_type_zh
                                        ),
                                    ),
                                ] {
                                    ui.label(RichText::new(k).color(palette.color32(idx::MUTED)));
                                    ui.label(RichText::new(v).monospace().strong());
                                    ui.end_row();
                                }
                            });
                    }
                    Err(e) => {
                        ui.label(RichText::new(e).color(palette.color32(idx::ERR)));
                    }
                }
            });
        }
    }
}

fn bit_width_from_idx(idx_val: i32) -> BitWidth {
    match idx_val {
        0 => BitWidth::Bits8,
        1 => BitWidth::Bits16,
        3 => BitWidth::Bits64,
        _ => BitWidth::Bits32,
    }
}
