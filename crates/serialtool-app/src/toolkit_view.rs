//! View 5: Embedded Developer Toolkit (`ToolkitView`) — 1:1 port of v1.8.5 `ToolsViewPanel.xaml/.cs`
//! & all 7 embedded engineering panels wired directly to `serialtool-core::toolkit`.
//!
//! Settings persistence discipline:
//! - Only preferences (`ToolsSettingsDto`) are persisted to `Config/tools_settings.json` (300ms debounce).
//! - User input drafts (text, HEX, Modbus frames, IP, MAC, etc.) are strictly kept in memory and NEVER saved!

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, RichText, ScrollArea, Sense,
    Stroke, Ui, vec2,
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
    Palette52, ios_switch, pill_badge, primary_button, segmented_control, subtle_button,
    tinted_button, idx,
};

const TOOL_NAV_ITEMS: &[(&str, &str)] = &[
    ("1. 编码互转", "ASCII/UTF-8/GBK · HEX · C数组 · Base64"),
    ("2. 校验与 CRC", "16 种实时校验表 · Rocksoft 自定义"),
    ("3. 进制与位图", "8/16/32/64 位可点位网格 · 位段提取"),
    ("4. 浮点与字节序", "IEEE-754 解剖 · ABCD/DCBA/BADC/CDAB"),
    ("5. 时间与字符", "Unix/BCD RTC 互转 · 128 项 ASCII 表"),
    ("6. 串口与协议", "Modbus RTU/TCP 构造解析 · UART 时序"),
    ("7. 硬件与网络", "RGB565 色块 · ADC 分压 · CIDR / MAC"),
];

/// Persistent & ephemeral UI state for View 5 (`ToolkitView`).
#[derive(Debug, Clone)]
pub struct ToolkitViewState {
    pub settings: ToolsSettingsDto,
    pub copy_toast: Option<String>,

    // Tool 1: Encoding (ephemeral drafts)
    pub enc_text_input: String,
    pub enc_hex_input: String,
    pub enc_base64_input: String,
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
    pub adc_mode: usize, // 0=Raw -> V, 1=Pin V -> Raw, 2=Vin -> Raw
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

            enc_text_input: "AT+VER?\r\n".into(),
            enc_hex_input: "41 54 2B 56 45 52 3F 0D 0A".into(),
            enc_base64_input: "QVQrVkVSPw0K".into(),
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
            mb_fc_idx: 2, // 0x03 Read Holding Registers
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
}

/// Output emitted by `draw_toolkit_view`.
#[derive(Debug, Clone, Default)]
pub struct ToolkitViewOutput {
    pub settings_changed: bool,
}

/// Draw View 5 (`ToolkitView`) with left 7-tool navigation rail & active tool workspace.
pub fn draw_toolkit_view(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
) -> ToolkitViewOutput {
    let mut out = ToolkitViewOutput::default();
    let bg = palette.color32(idx::TOOLS_BG);
    let selected_tool = state.settings.selected_tool_index.unwrap_or(0).clamp(0, 6) as usize;

    // Left fixed-width 7-tool navigation rail
    egui::Panel::left("toolkit_nav_rail")
        .exact_size(224.0)
        .frame(
            egui::Frame::new()
                .fill(bg)
                .inner_margin(Margin {
                    left: 10,
                    right: 4,
                    top: 8,
                    bottom: 8,
                }),
        )
        .show(ui, |ui| {
            palette.card_frame().inner_margin(Margin::same(8)).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.label(
                    RichText::new("嵌入式开发工具箱")
                        .size(13.0)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );
                ui.label(
                    RichText::new("7 大离线工程换算面板")
                        .size(11.0)
                        .color(palette.color32(idx::MUTED)),
                );
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);

                for (i, &(title, sub)) in TOOL_NAV_ITEMS.iter().enumerate() {
                    let active = i == selected_tool;
                    let fill = if active {
                        palette.color32(idx::TINT_BG)
                    } else {
                        Color32::TRANSPARENT
                    };
                    let stroke = if active {
                        Stroke::new(1.0, palette.color32(idx::ACCENT))
                    } else {
                        Stroke::NONE
                    };
                    let resp = egui::Frame::new()
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(9, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(title)
                                        .size(12.5)
                                        .strong()
                                        .color(if active {
                                            palette.color32(idx::TINT_TEXT)
                                        } else {
                                            palette.color32(idx::TEXT)
                                        }),
                                );
                                ui.label(
                                    RichText::new(sub)
                                        .size(10.5)
                                        .color(palette.color32(idx::MUTED)),
                                );
                            });
                        })
                        .response
                        .interact(Sense::click());
                    if resp.clicked() && selected_tool != i {
                        state.settings.selected_tool_index = Some(i as i32);
                        out.settings_changed = true;
                    }
                    ui.add_space(3.0);
                }

                if let Some(ref toast) = state.copy_toast {
                    ui.add_space(8.0);
                    pill_badge(
                        ui,
                        toast,
                        palette.color32(idx::OK_BG),
                        palette.color32(idx::OK),
                    );
                }
            });
        });

    // Right active tool workspace
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(bg)
                .inner_margin(Margin {
                    left: 4,
                    right: 10,
                    top: 8,
                    bottom: 8,
                }),
        )
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt(("toolkit_body", selected_tool))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match selected_tool {
                        0 => draw_tool_encoding(ui, palette, state, &mut out),
                        1 => draw_tool_checksum(ui, palette, state, &mut out),
                        2 => draw_tool_bit_register(ui, palette, state, &mut out),
                        3 => draw_tool_float_endian(ui, palette, state, &mut out),
                        4 => draw_tool_time_ascii(ui, palette, state, &mut out),
                        5 => draw_tool_modbus_uart(ui, palette, state, &mut out),
                        _ => draw_tool_hardware_net(ui, palette, state, &mut out),
                    }
                    ui.add_space(10.0);
                });
        });

    out
}

fn copy_text_with_toast(ui: &Ui, state: &mut ToolkitViewState, label: &str, text: &str) {
    ui.ctx().copy_text(text.to_owned());
    state.copy_toast = Some(format!("已复制: {label}"));
}

// =========================================================================
// Tool 1: 编码互转 (ASCII / UTF-8 / GBK <-> 5 HEX / C-Array / Base64)
// =========================================================================
fn draw_tool_encoding(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut charset_idx = state.settings.encode_charset_index.unwrap_or(1).clamp(0, 2) as usize;
    let mut fmt_idx = state.settings.encode_hex_format_index.unwrap_or(0).clamp(0, 4) as usize;
    let kind = match charset_idx {
        0 => TextEncodingKind::Ascii,
        2 => TextEncodingKind::Gbk,
        _ => TextEncodingKind::Utf8,
    };
    let fmt = match fmt_idx {
        1 => HexOutputFormat::CompactHex,
        2 => HexOutputFormat::Prefix0x,
        3 => HexOutputFormat::CArray,
        4 => HexOutputFormat::CEscape,
        _ => HexOutputFormat::SpacedHex,
    };

    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("编码互转").size(13.5).strong());
            ui.separator();
            ui.label(RichText::new("字符集:").size(11.5).color(palette.color32(idx::MUTED)));
            if segmented_control(
                ui,
                palette,
                "tk_enc_charset",
                &["ASCII", "UTF-8", "GBK"],
                &mut charset_idx,
                26.0,
                56.0,
            ) {
                state.settings.encode_charset_index = Some(charset_idx as i32);
                let new_kind = match charset_idx {
                    0 => TextEncodingKind::Ascii,
                    2 => TextEncodingKind::Gbk,
                    _ => TextEncodingKind::Utf8,
                };
                let bytes = EncodingConverter::text_to_bytes(Some(&state.enc_text_input), new_kind);
                state.enc_hex_input = EncodingConverter::format_bytes(&bytes, fmt);
                state.enc_base64_input = EncodingConverter::bytes_to_base64(&bytes);
                state.enc_error = None;
                out.settings_changed = true;
            }
            ui.separator();
            ui.label(RichText::new("HEX 输出格式:").size(11.5).color(palette.color32(idx::MUTED)));
            if segmented_control(
                ui,
                palette,
                "tk_enc_fmt",
                &["空格 HEX", "紧凑", "0x前缀", "C数组", "C转义"],
                &mut fmt_idx,
                26.0,
                56.0,
            ) {
                state.settings.encode_hex_format_index = Some(fmt_idx as i32);
                let new_fmt = match fmt_idx {
                    1 => HexOutputFormat::CompactHex,
                    2 => HexOutputFormat::Prefix0x,
                    3 => HexOutputFormat::CArray,
                    4 => HexOutputFormat::CEscape,
                    _ => HexOutputFormat::SpacedHex,
                };
                let bytes = EncodingConverter::text_to_bytes(Some(&state.enc_text_input), kind);
                state.enc_hex_input = EncodingConverter::format_bytes(&bytes, new_fmt);
                out.settings_changed = true;
            }
        });
    });

    ui.add_space(8.0);

    // Text box
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("文本输入 / 解码结果").size(12.5).strong());
            let byte_len = EncodingConverter::text_to_bytes(Some(&state.enc_text_input), kind).len();
            pill_badge(
                ui,
                &format!("{byte_len} 字节"),
                palette.color32(idx::FILL),
                palette.color32(idx::MUTED),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if subtle_button(ui, palette, "复制文本", vec2(68.0, 24.0)).clicked() {
                    let s = state.enc_text_input.clone();
                    copy_text_with_toast(ui, state, "文本", &s);
                }
            });
        });
        ui.add_space(4.0);
        if ui
            .add(
                egui::TextEdit::multiline(&mut state.enc_text_input)
                    .desired_width(ui.available_width())
                    .desired_rows(4)
                    .font(FontId::new(12.5, FontFamily::Monospace)),
            )
            .changed()
        {
            let bytes = EncodingConverter::text_to_bytes(Some(&state.enc_text_input), kind);
            state.enc_hex_input = EncodingConverter::format_bytes(&bytes, fmt);
            state.enc_base64_input = EncodingConverter::bytes_to_base64(&bytes);
            state.enc_error = None;
        }
    });

    ui.add_space(8.0);

    // HEX / C-Array box
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("HEX / C 数组 / C 转义（容错双向解析）").size(12.5).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if subtle_button(ui, palette, "复制 HEX", vec2(68.0, 24.0)).clicked() {
                    let s = state.enc_hex_input.clone();
                    copy_text_with_toast(ui, state, "HEX", &s);
                }
            });
        });
        ui.add_space(4.0);
        if ui
            .add(
                egui::TextEdit::multiline(&mut state.enc_hex_input)
                    .desired_width(ui.available_width())
                    .desired_rows(4)
                    .font(FontId::new(12.5, FontFamily::Monospace)),
            )
            .changed()
        {
            let parsed = if fmt == HexOutputFormat::CEscape {
                EncodingConverter::try_unescape_c_string(Some(&state.enc_hex_input), kind)
            } else {
                EncodingConverter::try_parse_hex(Some(&state.enc_hex_input))
            };
            match parsed {
                Ok(bytes) => {
                    state.enc_text_input = EncodingConverter::bytes_to_text(&bytes, kind, false);
                    state.enc_base64_input = EncodingConverter::bytes_to_base64(&bytes);
                    state.enc_error = None;
                }
                Err(err) => state.enc_error = Some(err),
            }
        }
    });

    ui.add_space(8.0);

    // Base64 box
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("Base64 互转").size(12.5).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if subtle_button(ui, palette, "复制 Base64", vec2(78.0, 24.0)).clicked() {
                    let s = state.enc_base64_input.clone();
                    copy_text_with_toast(ui, state, "Base64", &s);
                }
            });
        });
        ui.add_space(4.0);
        if ui
            .add(
                egui::TextEdit::multiline(&mut state.enc_base64_input)
                    .desired_width(ui.available_width())
                    .desired_rows(2)
                    .font(FontId::new(12.5, FontFamily::Monospace)),
            )
            .changed()
        {
            match EncodingConverter::try_base64_to_bytes(Some(&state.enc_base64_input)) {
                Ok(bytes) => {
                    state.enc_text_input = EncodingConverter::bytes_to_text(&bytes, kind, false);
                    state.enc_hex_input = EncodingConverter::format_bytes(&bytes, fmt);
                    state.enc_error = None;
                }
                Err(err) => state.enc_error = Some(err),
            }
        }
        if let Some(ref err) = state.enc_error {
            ui.add_space(4.0);
            ui.label(RichText::new(err).size(11.5).color(palette.color32(idx::ERR)));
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
            ui.label(RichText::new("校验与 CRC 实时计算").size(13.5).strong());
            ui.separator();
            if segmented_control(
                ui,
                palette,
                "tk_ck_mode",
                &["HEX 字节", "文本"],
                &mut mode_idx,
                26.0,
                68.0,
            ) {
                state.settings.checksum_input_is_hex = Some(mode_idx == 0);
                out.settings_changed = true;
            }
            if mode_idx == 1 {
                if segmented_control(
                    ui,
                    palette,
                    "tk_ck_cs",
                    &["ASCII", "UTF-8", "GBK"],
                    &mut cs_idx,
                    26.0,
                    54.0,
                ) {
                    state.settings.checksum_text_charset_index = Some(cs_idx as i32);
                    out.settings_changed = true;
                }
            }
        });
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::multiline(&mut state.ck_input)
                .desired_width(ui.available_width())
                .desired_rows(3)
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

    ui.add_space(8.0);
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
                ui.add_space(6.0);
                egui::Grid::new("tk_ck_table")
                    .num_columns(5)
                    .spacing([12.0, 5.0])
                    .striped(true)
                    .show(ui, |ui| {
                        for h in ["算法", "数值 HEX", "大端序 (BE)", "小端序 (LE)", "操作"] {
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
                                if ui.small_button("复制").clicked() {
                                    copy_text_with_toast(ui, state, &r.name, r.default_wire_hex());
                                }
                                if ui.small_button("整帧").clicked() {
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
            ui.add_space(8.0);
            let mut expanded = state.settings.custom_crc_expanded.unwrap_or(false);
            palette.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if subtle_button(
                        ui,
                        palette,
                        if expanded { "收起 Rocksoft 自定义 CRC" } else { "展开 Rocksoft 自定义 CRC" },
                        vec2(176.0, 26.0),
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
                            24.0,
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
                            .add(egui::TextEdit::singleline(&mut poly).desired_width(74.0).font(FontId::monospace(12.0)))
                            .changed()
                        {
                            state.settings.custom_crc_poly = Some(poly.clone());
                            out.settings_changed = true;
                        }
                        ui.label("Init:");
                        if ui
                            .add(egui::TextEdit::singleline(&mut init).desired_width(74.0).font(FontId::monospace(12.0)))
                            .changed()
                        {
                            state.settings.custom_crc_init = Some(init.clone());
                            out.settings_changed = true;
                        }
                        ui.label("XorOut:");
                        if ui
                            .add(egui::TextEdit::singleline(&mut xor_out).desired_width(74.0).font(FontId::monospace(12.0)))
                            .changed()
                        {
                            state.settings.custom_crc_xor_out = Some(xor_out.clone());
                            out.settings_changed = true;
                        }
                        if ui.checkbox(&mut ref_in, "RefIn").changed() {
                            state.settings.custom_crc_ref_in = Some(ref_in);
                            out.settings_changed = true;
                        }
                        if ui.checkbox(&mut ref_out, "RefOut").changed() {
                            state.settings.custom_crc_ref_out = Some(ref_out);
                            out.settings_changed = true;
                        }
                    });
                    ui.add_space(6.0);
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
                                                row.value_hex, row.big_endian_hex, row.little_endian_hex
                                            ))
                                            .monospace()
                                            .strong()
                                            .color(palette.color32(idx::OK)),
                                        );
                                        if ui.small_button("复制").clicked() {
                                            copy_text_with_toast(ui, state, "Custom CRC", &row.value_hex);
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
            ui.label(RichText::new("进制转换与寄存器位图").size(13.5).strong());
            ui.separator();
            if segmented_control(
                ui,
                palette,
                "tk_bit_width",
                &["8 位", "16 位", "32 位", "64 位"],
                &mut w_idx,
                26.0,
                54.0,
            ) {
                state.settings.bit_width_index = Some(w_idx as i32);
                state.sync_reg_text_buffers();
                out.settings_changed = true;
            }
            ui.separator();
            ui.label("有符号:");
            if ios_switch(ui, palette, &mut signed).changed() {
                state.settings.bit_signed = Some(signed);
                state.sync_reg_text_buffers();
                out.settings_changed = true;
            }
            ui.separator();
            if subtle_button(ui, palette, "清零", vec2(44.0, 24.0)).clicked() {
                state.reg_value = BitRegisterModel::clear_all();
                state.sync_reg_text_buffers();
            }
            if subtle_button(ui, palette, "全 1", vec2(44.0, 24.0)).clicked() {
                state.reg_value = BitRegisterModel::set_all(width);
                state.sync_reg_text_buffers();
            }
            if subtle_button(ui, palette, "按位取反", vec2(66.0, 24.0)).clicked() {
                state.reg_value = BitRegisterModel::bitwise_not(state.reg_value, width);
                state.sync_reg_text_buffers();
            }
            if subtle_button(ui, palette, "字节序翻转", vec2(78.0, 24.0)).clicked() {
                state.reg_value = BitRegisterModel::endian_swap(state.reg_value, width);
                state.sync_reg_text_buffers();
            }
        });

        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let input_w = (ui.available_width() - 120.0).clamp(240.0, 560.0);

            ui.horizontal(|ui| {
                ui.add_sized(vec2(38.0, 24.0), egui::Label::new(RichText::new("HEX").monospace().strong()));
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut state.reg_hex_buf)
                            .desired_width(input_w)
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
                if ui.small_button("复制").clicked() {
                    let s = format!("0x{}", state.reg_hex_buf);
                    copy_text_with_toast(ui, state, "HEX", &s);
                }
            });

            ui.horizontal(|ui| {
                ui.add_sized(vec2(38.0, 24.0), egui::Label::new(RichText::new("DEC").monospace().strong()));
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut state.reg_dec_buf)
                            .desired_width(input_w)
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
                if ui.small_button("复制").clicked() {
                    let s = state.reg_dec_buf.clone();
                    copy_text_with_toast(ui, state, "DEC", &s);
                }
            });

            ui.horizontal(|ui| {
                ui.add_sized(vec2(38.0, 24.0), egui::Label::new(RichText::new("OCT").monospace().strong()));
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut state.reg_oct_buf)
                            .desired_width(input_w)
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
                if ui.small_button("复制").clicked() {
                    let s = state.reg_oct_buf.clone();
                    copy_text_with_toast(ui, state, "OCT", &s);
                }
            });

            ui.horizontal(|ui| {
                ui.add_sized(vec2(38.0, 24.0), egui::Label::new(RichText::new("BIN").monospace().strong()));
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut state.reg_bin_buf)
                            .desired_width(input_w)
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
                if ui.small_button("复制").clicked() {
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

    ui.add_space(8.0);

    // Interactive byte-grouped bit toggle grid
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("交互式位图网格（点击任意位翻转，按字节分组）").size(12.5).strong());
        ui.add_space(6.0);

        let total_bits = width.bits();
        let rows = if total_bits <= 16 { 1 } else { total_bits / 16 };
        let mut toggled_bit: Option<usize> = None;

        for r in 0..rows {
            let row_hi = total_bits - 1 - r * 16;
            let row_lo = row_hi.saturating_sub(15);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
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
                        Stroke::new(1.2, palette.color32(idx::ACCENT))
                    } else {
                        Stroke::new(0.6, palette.color32(idx::SEPARATOR))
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
                        .corner_radius(CornerRadius::same(5))
                        .min_size(vec2(26.0, 26.0));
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
            ui.add_space(5.0);
        }

        if let Some(bit) = toggled_bit {
            state.reg_value = BitRegisterModel::flip_bit(state.reg_value, bit, width);
            state.sync_reg_text_buffers();
        }
    });

    ui.add_space(8.0);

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
            if subtle_button(ui, palette, "<< 左移", vec2(60.0, 24.0)).clicked() {
                state.reg_value =
                    BitRegisterModel::shift_left(state.reg_value, width, state.reg_shift_cnt);
                state.sync_reg_text_buffers();
            }
            if subtle_button(ui, palette, ">> 右移", vec2(60.0, 24.0)).clicked() {
                state.reg_value = BitRegisterModel::shift_right_logical(
                    state.reg_value,
                    width,
                    state.reg_shift_cnt,
                );
                state.sync_reg_text_buffers();
            }
        });
        ui.add_space(6.0);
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
                    if ui.small_button("复制").clicked() {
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
            ui.label(RichText::new("浮点与多字节序转换").size(13.5).strong());
            ui.separator();
            if segmented_control(
                ui,
                palette,
                "tk_flt_width",
                &["2 字节 (i16/u16)", "4 字节 (f32/i32)", "8 字节 (f64/i64)"],
                &mut bw_idx,
                26.0,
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
        ui.add_space(8.0);

        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{byte_len}B HEX 字节:"));
            ui.add(
                egui::TextEdit::singleline(&mut state.flt_hex_input)
                    .desired_width(240.0)
                    .font(FontId::monospace(12.5)),
            );
            ui.separator();
            ui.label("或输入数值编码:");
            ui.add(
                egui::TextEdit::singleline(&mut state.flt_num_input)
                    .desired_width(140.0)
                    .font(FontId::monospace(12.5)),
            );
            if tinted_button(ui, palette, "数值 → HEX", vec2(84.0, 24.0)).clicked() {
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

    ui.add_space(8.0);
    match FloatEndianConverter::try_parse_fixed_bytes(Some(&state.flt_hex_input), byte_len) {
        Ok(bytes) => {
            state.flt_error = None;
            palette.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("多字节序对比表").size(12.5).strong());
                ui.add_space(6.0);
                match bw_idx {
                    0 => {
                        let rows = FloatEndianConverter::decode_all_16(&bytes);
                        egui::Grid::new("tk_flt16_grid")
                            .num_columns(4)
                            .spacing([14.0, 5.0])
                            .striped(true)
                            .show(ui, |ui| {
                                for h in ["字节序", "RAW HEX", "Int16", "UInt16"] {
                                    ui.label(RichText::new(h).size(11.0).strong().color(palette.color32(idx::MUTED)));
                                }
                                ui.end_row();
                                for r in &rows {
                                    ui.label(r.label_zh);
                                    ui.label(RichText::new(r.raw_hex()).monospace());
                                    ui.label(RichText::new(r.int16_value.to_string()).monospace().strong());
                                    ui.label(RichText::new(r.uint16_value.to_string()).monospace());
                                    ui.end_row();
                                }
                            });
                    }
                    1 => {
                        let rows = FloatEndianConverter::decode_all_32(&bytes);
                        egui::Grid::new("tk_flt32_grid")
                            .num_columns(5)
                            .spacing([12.0, 5.0])
                            .striped(true)
                            .show(ui, |ui| {
                                for h in ["字节序", "Float32", "Int32", "UInt32", "操作"] {
                                    ui.label(RichText::new(h).size(11.0).strong().color(palette.color32(idx::MUTED)));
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
                                    if ui.small_button("复制").clicked() {
                                        copy_text_with_toast(ui, state, r.order_code, &r.float32_text);
                                    }
                                    ui.end_row();
                                }
                            });

                        // IEEE-754 Single Precision Anatomy
                        let bd = FloatEndianConverter::analyze_float32(rows[0].float32_value);
                        ui.add_space(10.0);
                        draw_ieee754_anatomy(ui, palette, "IEEE-754 单精度位解剖（按大端 ABCD）", &bd);
                    }
                    _ => {
                        let rows = FloatEndianConverter::decode_all_64(&bytes);
                        egui::Grid::new("tk_flt64_grid")
                            .num_columns(4)
                            .spacing([12.0, 5.0])
                            .striped(true)
                            .show(ui, |ui| {
                                for h in ["字节序", "Double64", "Int64", "操作"] {
                                    ui.label(RichText::new(h).size(11.0).strong().color(palette.color32(idx::MUTED)));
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
                                    if ui.small_button("复制").clicked() {
                                        copy_text_with_toast(ui, state, r.order_code, &r.double64_text);
                                    }
                                    ui.end_row();
                                }
                            });

                        let bd = FloatEndianConverter::analyze_double64(rows[0].double64_value);
                        ui.add_space(10.0);
                        draw_ieee754_anatomy(ui, palette, "IEEE-754 双精度位解剖（按大端 ABCDEFGH）", &bd);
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
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            // Sign bit
            egui::Frame::new()
                .fill(palette.color32(idx::DANGER_BG))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("符号位 S").size(10.5).color(palette.color32(idx::ERR)));
                        ui.label(RichText::new(bd.sign_bits).monospace().strong().color(palette.color32(idx::ERR)));
                    });
                });
            // Exponent bits
            egui::Frame::new()
                .fill(palette.color32(idx::OK_BG))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(8, 4))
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
                            .color(palette.color32(idx::OK)),
                        );
                        ui.label(RichText::new(&bd.exponent_bits).monospace().strong().color(palette.color32(idx::OK)));
                    });
                });
            // Mantissa bits
            egui::Frame::new()
                .fill(palette.color32(idx::TINT_BG))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(8, 4))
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
            ui.label(RichText::new("时间与字符工具").size(13.5).strong());
            ui.separator();
            if segmented_control(
                ui,
                palette,
                "tk_time_subtab",
                &["时间戳 / BCD RTC", "ASCII 速查表 (128)"],
                &mut sub_tab,
                26.0,
                122.0,
            ) {
                state.settings.time_ascii_sub_tab = Some(sub_tab as i32);
                out.settings_changed = true;
            }
        });
    });
    ui.add_space(8.0);

    if sub_tab == 0 {
        let mut seven_byte = state.settings.rtc_seven_byte_mode.unwrap_or(false);
        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                if primary_button(ui, palette, "取当前时间", vec2(88.0, 26.0)).clicked() {
                    let snap = TimestampRtcConverter::from_now(state.ts_use_utc_bcd);
                    state.sync_timestamp_buffers(snap);
                }
                ui.separator();
                ui.label("BCD 7 字节(含星期):");
                if ios_switch(ui, palette, &mut seven_byte).changed() {
                    state.settings.rtc_seven_byte_mode = Some(seven_byte);
                    let snap = state.ts_snapshot.clone();
                    state.sync_timestamp_buffers(snap);
                    out.settings_changed = true;
                }
                if ui.checkbox(&mut state.ts_use_utc_bcd, "BCD 使用 UTC").changed() {
                    if let Ok(snap) = TimestampRtcConverter::try_from_unix_milliseconds(
                        state.ts_snapshot.unix_milliseconds,
                        state.ts_use_utc_bcd,
                    ) {
                        state.sync_timestamp_buffers(snap);
                    }
                }
            });
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.add_sized(vec2(96.0, 24.0), egui::Label::new("Unix 秒 (s)"));
                    ui.add(egui::TextEdit::singleline(&mut state.ts_unix_s_buf).desired_width(280.0).font(FontId::monospace(12.5)));
                    if subtle_button(ui, palette, "转换", vec2(54.0, 24.0)).clicked() {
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
                    ui.add_sized(vec2(96.0, 24.0), egui::Label::new("Unix 毫秒 (ms)"));
                    ui.add(egui::TextEdit::singleline(&mut state.ts_unix_ms_buf).desired_width(280.0).font(FontId::monospace(12.5)));
                    if subtle_button(ui, palette, "转换", vec2(54.0, 24.0)).clicked() {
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
                    ui.add_sized(vec2(96.0, 24.0), egui::Label::new("日期时间文本"));
                    ui.add(egui::TextEdit::singleline(&mut state.ts_dt_buf).desired_width(280.0).font(FontId::monospace(12.5)));
                    if subtle_button(ui, palette, "转换", vec2(54.0, 24.0)).clicked() {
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
                        vec2(96.0, 24.0),
                        egui::Label::new(if seven_byte { "7B BCD RTC" } else { "6B BCD RTC" }),
                    );
                    ui.add(egui::TextEdit::singleline(&mut state.ts_bcd_buf).desired_width(280.0).font(FontId::monospace(12.5)));
                    if subtle_button(ui, palette, "解析 BCD", vec2(72.0, 24.0)).clicked() {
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

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);
            let snap = &state.ts_snapshot;
            egui::Grid::new("tk_ts_out_grid")
                .num_columns(2)
                .spacing([14.0, 4.0])
                .striped(true)
                .show(ui, |ui| {
                    let rows = [
                        ("本地时间", snap.local_time_with_ms_text.clone()),
                        ("UTC 时间", snap.utc_time_text.clone()),
                        ("ISO-8601 (UTC)", snap.iso8601_utc.clone()),
                        ("UInt32 秒 (BE)", snap.hex32_seconds_big_endian.clone().unwrap_or_else(|| "超出 32 位范围".into())),
                        ("UInt32 秒 (LE)", snap.hex32_seconds_little_endian.clone().unwrap_or_else(|| "超出 32 位范围".into())),
                        ("6 字节 BCD (YYMMDD HHMMSS)", snap.bcd6_hex.clone().unwrap_or_else(|| "超出 BCD 年份范围".into())),
                        ("7 字节 BCD (含 ISO 星期)", snap.bcd7_hex.clone().unwrap_or_else(|| "超出 BCD 年份范围".into())),
                        ("7 字节 DS1307 (SSMMHH DW DDMMYY)", snap.bcd7_ds1307_hex.clone().unwrap_or_else(|| "超出 BCD 年份范围".into())),
                    ];
                    for (k, v) in rows {
                        ui.label(RichText::new(k).size(11.5).color(palette.color32(idx::MUTED)));
                        ui.label(RichText::new(v).monospace().size(12.0));
                        ui.end_row();
                    }
                });
        });
    } else {
        let mut filter_idx = state.settings.ascii_filter_mode.unwrap_or(0).clamp(0, 2) as usize;
        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.ascii_query)
                        .desired_width(220.0)
                        .hint_text("搜索 DEC / HEX / 字符 / 名称（如 LF、0x0D）"),
                );
                if segmented_control(
                    ui,
                    palette,
                    "tk_ascii_filter",
                    &["全部 (128)", "控制字符 (33)", "可打印 (95)"],
                    &mut filter_idx,
                    26.0,
                    88.0,
                ) {
                    state.settings.ascii_filter_mode = Some(filter_idx as i32);
                    out.settings_changed = true;
                }
            });
            ui.add_space(6.0);
            let mode = match filter_idx {
                1 => AsciiFilterMode::ControlOnly,
                2 => AsciiFilterMode::PrintableOnly,
                _ => AsciiFilterMode::All,
            };
            let entries = AsciiTableData::filter(Some(&state.ascii_query), mode);
            egui::Grid::new("tk_ascii_grid")
                .num_columns(6)
                .spacing([12.0, 4.0])
                .striped(true)
                .show(ui, |ui| {
                    for h in ["DEC", "HEX", "BIN", "符号", "C 转义", "中文说明"] {
                        ui.label(RichText::new(h).size(11.0).strong().color(palette.color32(idx::MUTED)));
                    }
                    ui.end_row();
                    for e in entries {
                        ui.label(RichText::new(&e.dec).monospace().size(11.5));
                        ui.label(RichText::new(&e.hex).monospace().strong().size(11.5).color(palette.color32(idx::TINT_TEXT)));
                        ui.label(RichText::new(&e.bin).monospace().size(11.0).color(palette.color32(idx::MUTED)));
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
    let mut sub_tab = state.settings.protocol_uart_sub_tab.unwrap_or(0).clamp(0, 1) as usize;
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("串口与协议助手").size(13.5).strong());
            ui.separator();
            if segmented_control(
                ui,
                palette,
                "tk_proto_subtab",
                &["Modbus RTU / TCP", "UART 时序与波特率误差"],
                &mut sub_tab,
                26.0,
                136.0,
            ) {
                state.settings.protocol_uart_sub_tab = Some(sub_tab as i32);
                out.settings_changed = true;
            }
        });
    });
    ui.add_space(8.0);

    if sub_tab == 0 {
        let mut tr_idx = state.settings.modbus_transport_index.unwrap_or(0).clamp(0, 1) as usize;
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
                    24.0,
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
                egui::ComboBox::from_id_salt("tk_mb_fc")
                    .selected_text(fcs[state.mb_fc_idx.min(fcs.len() - 1)].1)
                    .width(136.0)
                    .show_ui(ui, |ui| {
                        for (i, (_, label)) in fcs.iter().enumerate() {
                            if ui.selectable_label(state.mb_fc_idx == i, *label).clicked() {
                                state.mb_fc_idx = i;
                            }
                        }
                    });
            });
            ui.add_space(6.0);
            let fc = fcs[state.mb_fc_idx.min(fcs.len() - 1)].0;
            ui.horizontal_wrapped(|ui| {
                ui.label("起始地址:");
                ui.add(egui::TextEdit::singleline(&mut state.mb_start_addr).desired_width(82.0).font(FontId::monospace(12.0)));
                match fc {
                    ModbusFunctionCode::WriteSingleCoil => {
                        ui.checkbox(&mut state.mb_single_coil_on, "置 ON (0xFF00)");
                    }
                    ModbusFunctionCode::WriteSingleRegister => {
                        ui.label("写入值:");
                        ui.add(egui::TextEdit::singleline(&mut state.mb_single_val).desired_width(90.0).font(FontId::monospace(12.0)));
                    }
                    ModbusFunctionCode::WriteMultipleCoils
                    | ModbusFunctionCode::WriteMultipleRegisters => {
                        ui.label("写入列表:");
                        ui.add(egui::TextEdit::singleline(&mut state.mb_multi_vals).desired_width(220.0).font(FontId::monospace(12.0)));
                    }
                    _ => {
                        ui.label("数量:");
                        ui.add(egui::TextEdit::singleline(&mut state.mb_quantity).desired_width(68.0).font(FontId::monospace(12.0)));
                    }
                }
            });

            let req = ModbusBuildRequest {
                transport,
                slave_id: state.mb_slave_id,
                function_code: fc,
                start_address: ModbusHelper::try_parse_u16_token(Some(&state.mb_start_addr)).unwrap_or(0),
                quantity: ModbusHelper::try_parse_u16_token(Some(&state.mb_quantity)).unwrap_or(1),
                single_value: ModbusHelper::try_parse_u16_token(Some(&state.mb_single_val)).unwrap_or(0),
                single_coil_on: state.mb_single_coil_on,
                coil_values: ModbusHelper::try_parse_coil_values(Some(&state.mb_multi_vals)).unwrap_or_default(),
                register_values: ModbusHelper::try_parse_register_values(Some(&state.mb_multi_vals)).unwrap_or_default(),
                transaction_id: state.mb_tx_id,
            };
            let res = ModbusHelper::build_frame(&req);
            ui.add_space(6.0);
            if res.is_success {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&res.frame_hex)
                            .monospace()
                            .strong()
                            .size(13.0)
                            .color(palette.color32(idx::TINT_TEXT)),
                    );
                    if subtle_button(ui, palette, "复制帧", vec2(56.0, 22.0)).clicked() {
                        copy_text_with_toast(ui, state, "Modbus 帧", &res.frame_hex);
                    }
                    if tinted_button(ui, palette, "送入下方反解", vec2(92.0, 22.0)).clicked() {
                        state.mb_decode_input = res.frame_hex.clone();
                    }
                });
            } else if let Some(err) = res.error_message {
                ui.label(RichText::new(err).color(palette.color32(idx::ERR)));
            }
        });

        ui.add_space(8.0);
        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Modbus 报文粘贴反解树").size(12.5).strong());
            ui.add_space(4.0);
            ui.add(
                egui::TextEdit::singleline(&mut state.mb_decode_input)
                    .desired_width(ui.available_width())
                    .font(FontId::monospace(12.5))
                    .hint_text("粘贴 Modbus RTU/TCP HEX 帧"),
            );
            ui.add_space(6.0);
            let dec = ModbusHelper::decode_frame_hex(Some(&state.mb_decode_input), transport);
            ui.horizontal_wrapped(|ui| {
                pill_badge(
                    ui,
                    if dec.is_valid { "结构有效" } else { "解析失败" },
                    palette.color32(if dec.is_valid { idx::OK_BG } else { idx::DANGER_BG }),
                    palette.color32(if dec.is_valid { idx::OK } else { idx::ERR }),
                );
                if let Some(crc_ok) = dec.crc_valid {
                    pill_badge(
                        ui,
                        if crc_ok { "CRC16 通过" } else { "CRC16 错误" },
                        palette.color32(if crc_ok { idx::OK_BG } else { idx::DANGER_BG }),
                        palette.color32(if crc_ok { idx::OK } else { idx::ERR }),
                    );
                }
                if !dec.function_name_zh.is_empty() {
                    ui.label(RichText::new(&dec.function_name_zh).strong());
                }
                if !dec.direction_hint.is_empty() {
                    ui.label(RichText::new(&dec.direction_hint).size(11.5).color(palette.color32(idx::MUTED)));
                }
            });
            if let Some(err) = dec.error_message {
                ui.label(RichText::new(err).color(palette.color32(idx::ERR)));
            }
            if !dec.fields.is_empty() {
                ui.add_space(6.0);
                egui::Grid::new("tk_mb_dec_grid")
                    .num_columns(3)
                    .spacing([12.0, 4.0])
                    .striped(true)
                    .show(ui, |ui| {
                        for h in ["字段", "原始 HEX", "含义"] {
                            ui.label(RichText::new(h).size(11.0).strong().color(palette.color32(idx::MUTED)));
                        }
                        ui.end_row();
                        for f in &dec.fields {
                            ui.label(RichText::new(&f.name).strong());
                            ui.label(RichText::new(&f.raw_hex).monospace().color(palette.color32(idx::TINT_TEXT)));
                            ui.label(&f.value_description);
                            ui.end_row();
                        }
                    });
            }
        });
    } else {
        let mut baud = state.settings.uart_baud_rate.unwrap_or(115_200.0);
        let mut data_bits = state.settings.uart_data_bits.unwrap_or(8);
        let mut parity_idx = state.settings.uart_parity_index.unwrap_or(0).clamp(0, 4) as usize;
        let mut stop_idx = state.settings.uart_stop_bits_index.unwrap_or(0).clamp(0, 2) as usize;
        let mut frame_bytes = state.settings.uart_frame_bytes.unwrap_or(16);
        let mut mcu_mhz = state.settings.mcu_clock_mhz.unwrap_or(72.0);
        let mut ovs_idx = if state.settings.mcu_oversampling == Some(8) { 1 } else { 0 };

        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("UART 字节耗时 / Modbus T3.5 / MCU 波特率误差").size(12.5).strong());
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("波特率:");
                if ui.add(egui::DragValue::new(&mut baud).range(50.0..=12_000_000.0).speed(100.0)).changed() {
                    state.settings.uart_baud_rate = Some(baud);
                    out.settings_changed = true;
                }
                ui.label("数据位:");
                if ui.add(egui::DragValue::new(&mut data_bits).range(5..=8)).changed() {
                    state.settings.uart_data_bits = Some(data_bits);
                    out.settings_changed = true;
                }
                ui.label("校验:");
                if segmented_control(ui, palette, "tk_uart_par", &["N", "O", "E", "M", "S"], &mut parity_idx, 24.0, 26.0) {
                    state.settings.uart_parity_index = Some(parity_idx as i32);
                    out.settings_changed = true;
                }
                ui.label("停止位:");
                if segmented_control(ui, palette, "tk_uart_stp", &["1", "1.5", "2"], &mut stop_idx, 24.0, 32.0) {
                    state.settings.uart_stop_bits_index = Some(stop_idx as i32);
                    out.settings_changed = true;
                }
                ui.label("帧长(B):");
                if ui.add(egui::DragValue::new(&mut frame_bytes).range(1..=65536)).changed() {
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
            ui.add_space(8.0);
            if let Ok(t) = UartTimingCalculator::try_calculate_timing(&spec) {
                egui::Grid::new("tk_uart_res_grid")
                    .num_columns(2)
                    .spacing([14.0, 4.0])
                    .striped(true)
                    .show(ui, |ui| {
                        let items = [
                            ("每字节总位数", format!("{:.1} bits", t.bits_per_byte)),
                            ("单比特 / 单字节耗时", format!("{:.2} µs / {:.2} µs", t.bit_duration_us, t.byte_duration_us)),
                            ("整帧传输耗时", format!("{:.3} ms ({frame_bytes} B)", t.frame_duration_ms)),
                            ("理论极限吞吐", format!("{:.1} B/s ({:.2} KiB/s)", t.max_bytes_per_second, t.max_bytes_per_second / 1024.0)),
                            ("Modbus T1.5 / T3.5 推荐静默", format!("{:.1} µs / {:.1} µs", t.recommended_modbus_t15_us, t.recommended_modbus_t35_us)),
                            ("建议接收超时分帧 (RxTimeoutMs)", format!("{} ms", t.suggested_rx_timeout_ms)),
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
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("MCU 外设时钟 (MHz):").strong());
                if ui.add(egui::DragValue::new(&mut mcu_mhz).range(0.1..=1000.0).speed(1.0)).changed() {
                    state.settings.mcu_clock_mhz = Some(mcu_mhz);
                    out.settings_changed = true;
                }
                ui.label("过采样:");
                if segmented_control(ui, palette, "tk_mcu_ovs", &["16x", "8x"], &mut ovs_idx, 24.0, 44.0) {
                    state.settings.mcu_oversampling = Some(if ovs_idx == 1 { 8 } else { 16 });
                    out.settings_changed = true;
                }
            });
            ui.add_space(6.0);
            let ovs = if ovs_idx == 1 { 8 } else { 16 };
            if let Ok(m) = UartTimingCalculator::try_evaluate_mcu_baud(mcu_mhz * 1_000_000.0, baud, ovs) {
                ui.horizontal_wrapped(|ui| {
                    pill_badge(
                        ui,
                        m.rating_zh,
                        palette.color32(if m.is_safe { idx::OK_BG } else { idx::DANGER_BG }),
                        palette.color32(if m.is_safe { idx::OK } else { idx::ERR }),
                    );
                    ui.label(
                        RichText::new(format!(
                            "实际波特率: {:.1} bps  |  误差: {:+.3}%  |  STM32 BRR: {} (整数 {} / 小数 {})",
                            m.actual_baud_rate, m.error_percent, m.brr_register_hex(), m.brr_mantissa, m.brr_fraction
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
    let mut sub_tab = state.settings.hardware_net_sub_tab.unwrap_or(0).clamp(0, 2) as usize;
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("硬件与网络换算").size(13.5).strong());
            ui.separator();
            if segmented_control(
                ui,
                palette,
                "tk_hw_subtab",
                &["RGB565 色块", "ADC 分压反推", "IPv4 CIDR & MAC"],
                &mut sub_tab,
                26.0,
                104.0,
            ) {
                state.settings.hardware_net_sub_tab = Some(sub_tab as i32);
                out.settings_changed = true;
            }
        });
    });
    ui.add_space(8.0);

    match sub_tab {
        0 => {
            palette.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label("颜色输入（#RRGGBB / R,G,B / 0xRGB565）:");
                    ui.add(
                        egui::TextEdit::singleline(&mut state.rgb_input)
                            .desired_width(200.0)
                            .font(FontId::monospace(12.5)),
                    );
                });
                ui.add_space(8.0);
                match HardwareNetworkConverter::try_parse_color_auto(Some(&state.rgb_input)) {
                    Ok(res) => {
                        state.rgb_error = None;
                        ui.horizontal(|ui| {
                            // Live original vs RGB565 quantized swatch comparison
                            for (label, r, g, b) in [
                                ("原始 RGB888", res.input_r, res.input_g, res.input_b),
                                ("RGB565 还原预览", res.expanded_r, res.expanded_g, res.expanded_b),
                            ] {
                                ui.vertical(|ui| {
                                    let (rect, _) = ui.allocate_exact_size(vec2(116.0, 48.0), Sense::hover());
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(8),
                                        Color32::from_rgb(r, g, b),
                                    );
                                    ui.painter().rect_stroke(
                                        rect,
                                        CornerRadius::same(8),
                                        Stroke::new(1.0, palette.color32(idx::CONTROL_BORDER)),
                                        egui::StrokeKind::Inside,
                                    );
                                    ui.label(RichText::new(label).size(11.0).color(palette.color32(idx::MUTED)));
                                });
                            }
                            ui.add_space(10.0);
                            egui::Grid::new("tk_rgb_grid")
                                .num_columns(2)
                                .spacing([12.0, 4.0])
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
                    if ui.add(egui::DragValue::new(&mut bits).range(8..=24)).changed() {
                        state.settings.adc_resolution_bits = Some(bits);
                        out.settings_changed = true;
                    }
                    ui.label("Vref(V):");
                    if ui.add(egui::DragValue::new(&mut vref).range(0.1..=100.0).speed(0.05)).changed() {
                        state.settings.adc_vref = Some(vref);
                        out.settings_changed = true;
                    }
                    ui.label("启用分压:");
                    if ios_switch(ui, palette, &mut div_on).changed() {
                        state.settings.adc_divider_enabled = Some(div_on);
                        out.settings_changed = true;
                    }
                    if div_on {
                        ui.label("R1上拉(kΩ):");
                        if ui.add(egui::DragValue::new(&mut r1).range(0.01..=10000.0).speed(0.5)).changed() {
                            state.settings.adc_r1_kohm = Some(r1);
                            out.settings_changed = true;
                        }
                        ui.label("R2下拉(kΩ):");
                        if ui.add(egui::DragValue::new(&mut r2).range(0.01..=10000.0).speed(0.5)).changed() {
                            state.settings.adc_r2_kohm = Some(r2);
                            out.settings_changed = true;
                        }
                    }
                });
                ui.add_space(6.0);
                segmented_control(
                    ui,
                    palette,
                    "tk_adc_mode",
                    &["码值 → 电压", "引脚电压 → 码值", "输入电压 Vin → 码值"],
                    &mut state.adc_mode,
                    24.0,
                    112.0,
                );
                ui.add_space(6.0);
                let (r1_opt, r2_opt) = if div_on {
                    (Some(r1 * 1000.0), Some(r2 * 1000.0))
                } else {
                    (None, None)
                };
                let adc_res = match state.adc_mode {
                    0 => {
                        ui.horizontal(|ui| {
                            ui.label("ADC 原始码值:");
                            ui.add(egui::TextEdit::singleline(&mut state.adc_raw_buf).desired_width(140.0).font(FontId::monospace(12.5)));
                        });
                        state
                            .adc_raw_buf
                            .trim()
                            .parse::<u64>()
                            .map_err(|_| "请输入非负整数 ADC 码值".to_owned())
                            .and_then(|raw| HardwareNetworkConverter::try_adc_from_raw(bits, vref, raw, r1_opt, r2_opt))
                    }
                    1 => {
                        ui.horizontal(|ui| {
                            ui.label("引脚电压 (V):");
                            ui.add(egui::TextEdit::singleline(&mut state.adc_pin_v_buf).desired_width(140.0).font(FontId::monospace(12.5)));
                        });
                        state
                            .adc_pin_v_buf
                            .trim()
                            .parse::<f64>()
                            .map_err(|_| "请输入合法引脚电压数值".to_owned())
                            .and_then(|v| HardwareNetworkConverter::try_adc_from_pin_voltage(bits, vref, v, r1_opt, r2_opt))
                    }
                    _ => {
                        ui.horizontal(|ui| {
                            ui.label("分压前输入电压 Vin (V):");
                            ui.add(egui::TextEdit::singleline(&mut state.adc_vin_buf).desired_width(140.0).font(FontId::monospace(12.5)));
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
                ui.add_space(6.0);
                match adc_res {
                    Ok(r) => {
                        egui::Grid::new("tk_adc_res_grid")
                            .num_columns(2)
                            .spacing([14.0, 4.0])
                            .striped(true)
                            .show(ui, |ui| {
                                ui.label("原始码值");
                                ui.label(RichText::new(format!("{} ({}) · {:.2}% FS", r.raw_dec, r.raw_hex, r.full_scale_percent)).monospace().strong());
                                ui.end_row();
                                ui.label("1 LSB 步进");
                                ui.label(RichText::new(format!("{:.4} mV ({:.1} µV)", r.lsb_mv, r.lsb_uv)).monospace());
                                ui.end_row();
                                ui.label("ADC 引脚电压");
                                ui.label(RichText::new(format!("{:.4} V ({:.2} mV)", r.pin_voltage_v, r.pin_voltage_mv)).monospace().strong().color(palette.color32(idx::TINT_TEXT)));
                                ui.end_row();
                                if let Some(vin) = r.input_voltage_v {
                                    ui.label("分压前实际输入 Vin");
                                    ui.label(RichText::new(format!("{vin:.4} V (最大允许 {:.3} V)", r.max_input_voltage_v.unwrap_or(0.0))).monospace().strong().color(palette.color32(idx::OK)));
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
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("IPv4:");
                    ui.add(egui::TextEdit::singleline(&mut state.ip_input).desired_width(160.0).font(FontId::monospace(12.5)));
                    ui.label("/");
                    if ui.add(egui::DragValue::new(&mut prefix).range(0..=32)).changed() {
                        state.settings.ip_cidr_prefix = Some(prefix);
                        out.settings_changed = true;
                    }
                });
                ui.add_space(6.0);
                match HardwareNetworkConverter::try_analyze_ipv4(Some(&state.ip_input), prefix) {
                    Ok(ip) => {
                        egui::Grid::new("tk_ip_grid")
                            .num_columns(2)
                            .spacing([14.0, 4.0])
                            .striped(true)
                            .show(ui, |ui| {
                                for (k, v) in [
                                    ("子网掩码 / 通配符", format!("{}  /  {}", ip.subnet_mask, ip.wildcard_mask)),
                                    ("网络地址 / 广播地址", format!("{}  /  {}", ip.network_address, ip.broadcast_address)),
                                    ("可用主机范围", format!("{} ~ {} ({} 个)", ip.first_host, ip.last_host, ip.usable_host_count)),
                                    ("UInt32 (BE / LE)", format!("{} / {}", ip.uint32_big_endian_hex, ip.uint32_little_endian_hex)),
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

            ui.add_space(8.0);
            palette.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("MAC 地址格式化与属性判定").size(12.5).strong());
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("MAC:");
                    ui.add(egui::TextEdit::singleline(&mut state.mac_input).desired_width(200.0).font(FontId::monospace(12.5)));
                });
                ui.add_space(6.0);
                match HardwareNetworkConverter::try_convert_mac(Some(&state.mac_input)) {
                    Ok(mac) => {
                        egui::Grid::new("tk_mac_grid")
                            .num_columns(2)
                            .spacing([14.0, 4.0])
                            .striped(true)
                            .show(ui, |ui| {
                                for (k, v) in [
                                    ("冒号 / 短横线 / Cisco点分", format!("{}  |  {}  |  {}", mac.colon_format, mac.dash_format, mac.dot_format)),
                                    ("C 数组", mac.c_array.clone()),
                                    ("传输 / 管理类型", format!("{} · {}", mac.transmission_type_zh, mac.administration_type_zh)),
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
