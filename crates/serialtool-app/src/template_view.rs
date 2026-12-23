//! View 4: Protocol Template Studio (`TemplateStudioView`) — 1:1 port of v1.8.5 `TemplateViewPanel.xaml/.cs`.
//!
//! Features:
//! - Left template list: enable checkbox, New / Duplicate / Delete / Restore 5 default presets.
//! - Right 5 cards:
//!   1. Interactive frame structure anatomy strip (color-coded byte blocks + canonical sample HEX)
//!   2. Frame boundary & framing mode settings (`binary/ascii`, `length/fixed/footer/timeout`, header/footer/timeout/endian/maxLen)
//!   3. Reorderable field chain (`addr/cmd/fixed/length/data` + inline payload subfields `u8..f32/ascii`)
//!   4. Checksum settings (algorithm / endian / scope)
//!   5. Real-time colored packet test bench powered by `FrameTester::test()` + decoded physical values table.

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, RichText, ScrollArea, Sense,
    Stroke, Ui, vec2,
};
use serialtool_core::framing::{
    FrameField, FrameTemplate, FrameTestResult, FrameTester, PayloadSubField,
};
use serialtool_ui::{
    Palette52, VectorIcon, icon_button, ios_switch, pill_badge, primary_button, segmented_control,
    subtle_button, tinted_button, idx,
};

const FIELD_KINDS: &[(&str, &str)] = &[
    ("addr", "地址 Addr"),
    ("cmd", "命令 Cmd"),
    ("fixed", "固定 Fixed"),
    ("length", "长度 Len"),
    ("data", "载荷 Data"),
];

const LENGTH_SCOPES: &[(&str, &str)] = &[
    ("payload", "仅载荷"),
    ("cmdAndPayload", "命令+载荷"),
    ("total", "全帧总长"),
];

const SUBFIELD_TYPES: &[&str] = &["u8", "i8", "u16", "i16", "u32", "i32", "f32", "ascii"];

const CHECKSUM_ALGOS: &[(&str, &str)] = &[
    ("none", "无校验"),
    ("xor", "XOR8"),
    ("sum8", "Sum8"),
    ("crc8", "CRC8"),
    ("crc16Modbus", "CRC16-Modbus"),
    ("crc16Ccitt", "CRC16-CCITT"),
    ("crc32", "CRC32"),
];

const CHECKSUM_SCOPES: &[(&str, &str)] = &[
    ("all", "含帧头全部"),
    ("afterHeader", "帧头之后"),
    ("payload", "仅载荷"),
];

/// Persistent UI state for View 4 (`TemplateStudioView`).
#[derive(Debug, Clone)]
pub struct TemplateStudioState {
    pub selected_idx: usize,
    pub test_input: String,
    pub last_synced_idx: usize,
    pub status_hint: Option<String>,
}

impl Default for TemplateStudioState {
    fn default() -> Self {
        Self {
            selected_idx: 0,
            test_input: String::new(),
            last_synced_idx: usize::MAX,
            status_hint: None,
        }
    }
}

impl TemplateStudioState {
    pub fn sync_test_input_from_template(&mut self, templates: &[FrameTemplate]) {
        if templates.is_empty() {
            self.selected_idx = 0;
            self.test_input.clear();
            self.last_synced_idx = usize::MAX;
            return;
        }
        if self.selected_idx >= templates.len() {
            self.selected_idx = templates.len() - 1;
        }
        if self.last_synced_idx != self.selected_idx {
            let tpl = &templates[self.selected_idx];
            self.test_input = if !tpl.sample_hex.trim().is_empty() {
                tpl.sample_hex.clone()
            } else {
                FrameTester::build_sample_hex(tpl, None, None)
            };
            self.last_synced_idx = self.selected_idx;
        }
    }
}

/// Events emitted by `draw_template_studio_view`.
#[derive(Debug, Clone, Default)]
pub struct TemplateStudioOutput {
    pub templates_changed: bool,
}

/// Draw View 4 (`TemplateStudioView`).
pub fn draw_template_studio_view(
    ui: &mut Ui,
    palette: &Palette52,
    templates: &mut Vec<FrameTemplate>,
    state: &mut TemplateStudioState,
) -> TemplateStudioOutput {
    let mut out = TemplateStudioOutput::default();
    state.sync_test_input_from_template(templates);

    let bg = palette.color32(idx::TEMPLATE_BG);
    egui::Panel::left("tpl_studio_list_panel")
        .exact_size(256.0)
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
            draw_template_list_card(ui, palette, templates, state, &mut out);
        });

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
            if templates.is_empty() {
                palette.card_frame().show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new("暂无协议模板，请点击左侧「+」新建或「恢复默认」")
                                .color(palette.color32(idx::MUTED)),
                        );
                    });
                });
                return;
            }
            if state.selected_idx >= templates.len() {
                state.selected_idx = templates.len() - 1;
            }
            state.sync_test_input_from_template(templates);

            ScrollArea::vertical()
                .id_salt("tpl_studio_main_scroll")
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let tpl = &mut templates[state.selected_idx];

                    draw_anatomy_card(ui, palette, tpl);
                    ui.add_space(8.0);
                    if draw_boundary_card(ui, palette, tpl) {
                        out.templates_changed = true;
                    }
                    ui.add_space(8.0);
                    if draw_field_chain_card(ui, palette, tpl) {
                        out.templates_changed = true;
                    }
                    ui.add_space(8.0);
                    if draw_checksum_card(ui, palette, tpl) {
                        out.templates_changed = true;
                    }
                    ui.add_space(8.0);
                    if draw_test_bench_card(ui, palette, tpl, state) {
                        out.templates_changed = true;
                    }
                    ui.add_space(8.0);
                });
        });

    out
}

fn draw_template_list_card(
    ui: &mut Ui,
    palette: &Palette52,
    templates: &mut Vec<FrameTemplate>,
    state: &mut TemplateStudioState,
    out: &mut TemplateStudioOutput,
) {
    egui::Frame::new()
        .fill(palette.color32(idx::PANEL))
        .stroke(Stroke::new(1.0, palette.color32(idx::BORDER)))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(0))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());

            // Card Header
            egui::Frame::new()
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("协议模板")
                                .size(13.0)
                                .strong()
                                .color(palette.color32(idx::TEXT)),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(
                                ui,
                                palette,
                                VectorIcon::Trash,
                                "删除当前模板",
                                false,
                                true,
                            )
                            .clicked()
                                && !templates.is_empty()
                                && state.selected_idx < templates.len()
                            {
                                templates.remove(state.selected_idx);
                                if state.selected_idx >= templates.len() && !templates.is_empty() {
                                    state.selected_idx = templates.len() - 1;
                                }
                                state.last_synced_idx = usize::MAX;
                                out.templates_changed = true;
                            }
                            if subtle_button(ui, palette, "复制", vec2(40.0, 24.0))
                                .on_hover_text("复制当前协议模板")
                                .clicked()
                                && let Some(cur) = templates.get(state.selected_idx).cloned()
                            {
                                let mut copy = cur;
                                copy.name = format!("{} (副本)", copy.name);
                                templates.push(copy);
                                state.selected_idx = templates.len() - 1;
                                state.last_synced_idx = usize::MAX;
                                out.templates_changed = true;
                            }
                            if icon_button(
                                ui,
                                palette,
                                VectorIcon::Plus,
                                "新增协议模板",
                                false,
                                false,
                            )
                            .clicked()
                            {
                                let mut t = FrameTemplate {
                                    name: format!("自定义协议 {}", templates.len() + 1),
                                    fields: vec![
                                        FrameField {
                                            kind: "cmd".into(),
                                            label: "命令".into(),
                                            size: 1,
                                            ..Default::default()
                                        },
                                        FrameField {
                                            kind: "length".into(),
                                            label: "长度".into(),
                                            size: 1,
                                            length_scope: "payload".into(),
                                            ..Default::default()
                                        },
                                        FrameField {
                                            kind: "data".into(),
                                            label: "载荷".into(),
                                            ..Default::default()
                                        },
                                    ],
                                    ..Default::default()
                                };
                                t.sample_hex = FrameTester::build_sample_hex(&t, None, None);
                                templates.push(t);
                                state.selected_idx = templates.len() - 1;
                                state.last_synced_idx = usize::MAX;
                                out.templates_changed = true;
                            }
                        });
                    });
                });
            ui.separator();

            // List Body
            let footer_h = 44.0;
            let list_h = (ui.available_height() - footer_h).max(120.0);
            ScrollArea::vertical()
                .id_salt("tpl_list_scroll")
                .max_height(list_h)
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            for i in 0..templates.len() {
                                let is_sel = i == state.selected_idx;
                                let fill = if is_sel {
                                    palette.color32(idx::TINT_BG)
                                } else {
                                    Color32::TRANSPARENT
                                };
                                let stroke = if is_sel {
                                    Stroke::new(1.0, palette.color32(idx::ACCENT))
                                } else {
                                    Stroke::new(0.6, palette.color32(idx::SEPARATOR))
                                };
                                let resp = egui::Frame::new()
                                    .fill(fill)
                                    .stroke(stroke)
                                    .corner_radius(CornerRadius::same(9))
                                    .inner_margin(Margin::symmetric(8, 7))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            if ui.checkbox(&mut templates[i].enabled, "").changed() {
                                                out.templates_changed = true;
                                            }
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    RichText::new(&templates[i].name)
                                                        .size(12.5)
                                                        .strong()
                                                        .color(if is_sel {
                                                            palette.color32(idx::TINT_TEXT)
                                                        } else {
                                                            palette.color32(idx::TEXT)
                                                        }),
                                                );
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 4.0;
                                                    pill_badge(
                                                        ui,
                                                        framing_label(&templates[i].framing_mode),
                                                        palette.color32(idx::FILL),
                                                        palette.color32(idx::MUTED),
                                                    );
                                                    pill_badge(
                                                        ui,
                                                        checksum_label(&templates[i].checksum),
                                                        palette.color32(idx::FILL),
                                                        palette.color32(idx::MUTED),
                                                    );
                                                });
                                            });
                                        });
                                    })
                                    .response
                                    .interact(Sense::click());
                                if resp.clicked() {
                                    state.selected_idx = i;
                                    state.last_synced_idx = usize::MAX;
                                }
                                ui.add_space(5.0);
                            }
                        });
                });

            ui.separator();
            egui::Frame::new()
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let enabled_cnt = templates.iter().filter(|t| t.enabled).count();
                        ui.label(
                            RichText::new(format!("已启用 {enabled_cnt}/{}", templates.len()))
                                .size(11.0)
                                .color(palette.color32(idx::MUTED)),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if subtle_button(ui, palette, "恢复默认 5 套", vec2(96.0, 24.0))
                                .on_hover_text("恢复 v1.8.5 内置 5 套协议模板（Modbus / AA55 / EM / NMEA）")
                                .clicked()
                            {
                                *templates = FrameTemplate::default_presets();
                                state.selected_idx = 0;
                                state.last_synced_idx = usize::MAX;
                                state.status_hint = Some("已恢复 5 套内置默认协议模板".into());
                                out.templates_changed = true;
                            }
                        });
                    });
                });
        });
}

fn draw_anatomy_card(ui: &mut Ui, palette: &Palette52, tpl: &FrameTemplate) {
    let sample = if !tpl.sample_hex.trim().is_empty() {
        tpl.sample_hex.clone()
    } else {
        FrameTester::build_sample_hex(tpl, None, None)
    };
    let sample_bytes = serialtool_core::hex::try_parse(Some(&sample))
        .map_or(0, |b| b.len());
    let validation = tpl.validate();

    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("帧结构解剖图")
                    .size(13.0)
                    .strong()
                    .color(palette.color32(idx::TEXT)),
            );
            pill_badge(
                ui,
                &format!("示例 {sample_bytes} B"),
                palette.color32(idx::FILL),
                palette.color32(idx::MUTED),
            );
            match validation {
                Ok(()) => {
                    pill_badge(
                        ui,
                        "结构有效",
                        palette.color32(idx::OK_BG),
                        palette.color32(idx::OK),
                    );
                }
                Err(ref err) => {
                    pill_badge(
                        ui,
                        &format!("校验告警: {err}"),
                        palette.color32(idx::DANGER_BG),
                        palette.color32(idx::ERR),
                    );
                }
            }
        });
        ui.add_space(8.0);

        // Horizontal color-coded byte-block strip
        ScrollArea::horizontal()
            .id_salt("tpl_anatomy_strip")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    // Header block
                    draw_anatomy_block(
                        ui,
                        palette,
                        "帧头 Sync",
                        if tpl.header.trim().is_empty() { "(空)" } else { tpl.header.trim() },
                        palette.color32(idx::TINT_BG),
                        palette.color32(idx::TINT_TEXT),
                    );
                    for f in &tpl.fields {
                        let (bg, fg) = field_kind_colors(palette, &f.kind);
                        let title = if f.label.trim().is_empty() {
                            kind_display(&f.kind).to_owned()
                        } else {
                            f.label.clone()
                        };
                        let sub = if f.kind == "data" {
                            if f.scan_to_footer {
                                "变长→帧尾".into()
                            } else if f.data_fixed_size > 0 {
                                format!("定长 {} B", f.data_fixed_size)
                            } else {
                                format!("载荷 ({} 子字段)", f.sub_fields.len())
                            }
                        } else if !f.match_hex.trim().is_empty() {
                            format!("{}B = {}", f.size, f.match_hex.trim())
                        } else {
                            format!("{} B", f.size)
                        };
                        draw_anatomy_block(ui, palette, &title, &sub, bg, fg);
                    }
                    if tpl.checksum != "none" && !tpl.checksum.is_empty() {
                        draw_anatomy_block(
                            ui,
                            palette,
                            checksum_label(&tpl.checksum),
                            if tpl.checksum_big_endian { "大端" } else { "小端" },
                            palette.color32(idx::WARN_BG),
                            palette.color32(idx::TAIL),
                        );
                    }
                    if !tpl.footer.trim().is_empty() {
                        draw_anatomy_block(
                            ui,
                            palette,
                            "帧尾 Tail",
                            tpl.footer.trim(),
                            palette.color32(idx::FILL),
                            palette.color32(idx::MUTED),
                        );
                    }
                });
            });

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("规范示例帧：")
                    .size(11.5)
                    .color(palette.color32(idx::MUTED)),
            );
            ui.label(
                RichText::new(if sample.is_empty() { "（请完善字段后生成）" } else { &sample })
                    .monospace()
                    .size(11.5)
                    .color(palette.color32(idx::TEXT)),
            );
        });
    });
}

fn draw_anatomy_block(
    ui: &mut Ui,
    palette: &Palette52,
    title: &str,
    sub: &str,
    bg: Color32,
    fg: Color32,
) {
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(0.8, palette.color32(idx::SEPARATOR)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(title).size(11.5).strong().color(fg));
                ui.label(
                    RichText::new(sub)
                        .monospace()
                        .size(10.5)
                        .color(palette.color32(idx::MUTED)),
                );
            });
        });
}

fn draw_boundary_card(ui: &mut Ui, palette: &Palette52, tpl: &mut FrameTemplate) -> bool {
    let mut changed = false;
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("帧边界与定界约定")
                    .size(13.0)
                    .strong()
                    .color(palette.color32(idx::TEXT)),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ios_switch(ui, palette, &mut tpl.enabled).changed() {
                    changed = true;
                }
                ui.label(
                    RichText::new("启用并行仲裁")
                        .size(11.5)
                        .color(palette.color32(idx::MUTED)),
                );
            });
        });
        ui.add_space(8.0);

        // Row 1: Name + Format + Framing Mode
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.vertical(|ui| {
                ui.label(RichText::new("协议名称").size(11.0).color(palette.color32(idx::MUTED)));
                if ui
                    .add(egui::TextEdit::singleline(&mut tpl.name).desired_width(196.0))
                    .changed()
                {
                    changed = true;
                }
            });

            ui.vertical(|ui| {
                ui.label(RichText::new("编码格式").size(11.0).color(palette.color32(idx::MUTED)));
                let mut fmt_idx = if tpl.format.eq_ignore_ascii_case("ascii") { 1 } else { 0 };
                if segmented_control(
                    ui,
                    palette,
                    "tpl_format_seg",
                    &["二进制", "ASCII"],
                    &mut fmt_idx,
                    26.0,
                    62.0,
                ) {
                    tpl.format = if fmt_idx == 1 { "ascii".into() } else { "binary".into() };
                    changed = true;
                }
            });

            ui.vertical(|ui| {
                ui.label(RichText::new("定界方式").size(11.0).color(palette.color32(idx::MUTED)));
                let mut fm_idx = match tpl.framing_mode.as_str() {
                    "fixed" => 1,
                    "footer" => 2,
                    "timeout" => 3,
                    _ => 0,
                };
                if segmented_control(
                    ui,
                    palette,
                    "tpl_framing_seg",
                    &["长度域", "定长", "帧尾", "超时"],
                    &mut fm_idx,
                    26.0,
                    58.0,
                ) {
                    tpl.framing_mode = match fm_idx {
                        1 => "fixed",
                        2 => "footer",
                        3 => "timeout",
                        _ => "length",
                    }
                    .into();
                    changed = true;
                }
            });
        });

        ui.add_space(8.0);

        // Row 2: Header HEX + Footer HEX / Timeout ms + Default Endian + Max Frame Length
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("帧头 Sync (HEX)")
                        .size(11.0)
                        .color(palette.color32(idx::MUTED)),
                );
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut tpl.header)
                            .desired_width(140.0)
                            .font(FontId::new(12.0, FontFamily::Monospace)),
                    )
                    .changed()
                {
                    changed = true;
                }
            });

            if tpl.framing_mode == "timeout" {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("静默超时 (ms)")
                            .size(11.0)
                            .color(palette.color32(idx::MUTED)),
                    );
                    if ui
                        .add(
                            egui::DragValue::new(&mut tpl.timeout_ms)
                                .range(0..=10_000)
                                .suffix(" ms"),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                });
            } else {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(if tpl.framing_mode == "footer" {
                            "帧尾 Tail (必填 · HEX)"
                        } else {
                            "帧尾 Tail (可选 · HEX)"
                        })
                        .size(11.0)
                        .color(palette.color32(idx::MUTED)),
                    );
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut tpl.footer)
                                .desired_width(140.0)
                                .font(FontId::new(12.0, FontFamily::Monospace)),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                });
            }

            ui.vertical(|ui| {
                ui.label(
                    RichText::new("默认字节序")
                        .size(11.0)
                        .color(palette.color32(idx::MUTED)),
                );
                let mut end_idx = if tpl.default_big_endian { 0 } else { 1 };
                if segmented_control(
                    ui,
                    palette,
                    "tpl_default_endian",
                    &["大端 BE", "小端 LE"],
                    &mut end_idx,
                    26.0,
                    64.0,
                ) {
                    tpl.default_big_endian = end_idx == 0;
                    changed = true;
                }
            });

            ui.vertical(|ui| {
                ui.label(
                    RichText::new("帧长上限 (B)")
                        .size(11.0)
                        .color(palette.color32(idx::MUTED)),
                );
                if ui
                    .add(
                        egui::DragValue::new(&mut tpl.max_frame_length)
                            .range(16..=65_536)
                            .suffix(" B"),
                    )
                    .changed()
                {
                    changed = true;
                }
            });
        });
    });
    changed
}

fn draw_field_chain_card(ui: &mut Ui, palette: &Palette52, tpl: &mut FrameTemplate) -> bool {
    let mut changed = false;
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("帧结构段链")
                    .size(13.0)
                    .strong()
                    .color(palette.color32(idx::TEXT)),
            );
            ui.label(
                RichText::new("帧头之后 → 校验之前，按通信字节序排列")
                    .size(11.5)
                    .color(palette.color32(idx::MUTED)),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tinted_button(ui, palette, "+ 添加段", vec2(74.0, 26.0)).clicked() {
                    let has_data = tpl.fields.iter().any(|f| f.kind == "data");
                    let next_kind = if has_data { "fixed" } else { "data" };
                    tpl.fields.push(FrameField {
                        kind: next_kind.into(),
                        label: if next_kind == "data" { "载荷".into() } else { "固定域".into() },
                        size: if next_kind == "data" { 0 } else { 1 },
                        big_endian: tpl.default_big_endian,
                        ..Default::default()
                    });
                    changed = true;
                }
            });
        });
        ui.add_space(6.0);

        let mut swap_pair: Option<(usize, usize)> = None;
        let mut remove_field_idx: Option<usize> = None;
        let field_count = tpl.fields.len();
        let framing_mode = tpl.framing_mode.clone();

        for i in 0..field_count {
            let f = &mut tpl.fields[i];
            palette.subcard_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    // Reorder buttons
                    if i > 0 && ui.small_button("↑").on_hover_text("上移").clicked() {
                        swap_pair = Some((i, i - 1));
                    }
                    if i + 1 < field_count && ui.small_button("↓").on_hover_text("下移").clicked() {
                        swap_pair = Some((i, i + 1));
                    }

                    // Field Kind Combo
                    egui::ComboBox::from_id_salt(("tpl_field_kind", i))
                        .selected_text(kind_display(&f.kind))
                        .width(96.0)
                        .show_ui(ui, |ui| {
                            for &(k, label) in FIELD_KINDS {
                                if ui.selectable_label(f.kind == k, label).clicked() {
                                    f.kind = k.into();
                                    if k != "data" && f.size <= 0 {
                                        f.size = 1;
                                    }
                                    changed = true;
                                }
                            }
                        });

                    // Label
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut f.label)
                                .desired_width(96.0)
                                .hint_text("段名称"),
                        )
                        .changed()
                    {
                        changed = true;
                    }

                    // Dynamic per-kind parameters
                    match f.kind.as_str() {
                        "addr" | "cmd" | "fixed" => {
                            ui.label(RichText::new("字节:").size(11.0).color(palette.color32(idx::MUTED)));
                            if ui.add(egui::DragValue::new(&mut f.size).range(1..=4)).changed() {
                                changed = true;
                            }
                            ui.label(RichText::new("匹配HEX:").size(11.0).color(palette.color32(idx::MUTED)));
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut f.match_hex)
                                        .desired_width(72.0)
                                        .hint_text("任意")
                                        .font(FontId::new(11.5, FontFamily::Monospace)),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                        }
                        "length" => {
                            ui.label(RichText::new("字节:").size(11.0).color(palette.color32(idx::MUTED)));
                            if ui.add(egui::DragValue::new(&mut f.size).range(1..=4)).changed() {
                                changed = true;
                            }
                            if ui.checkbox(&mut f.big_endian, "大端").changed() {
                                changed = true;
                            }
                            egui::ComboBox::from_id_salt(("tpl_len_scope", i))
                                .selected_text(scope_display(&f.length_scope))
                                .width(84.0)
                                .show_ui(ui, |ui| {
                                    for &(k, label) in LENGTH_SCOPES {
                                        if ui.selectable_label(f.length_scope == k, label).clicked() {
                                            f.length_scope = k.into();
                                            changed = true;
                                        }
                                    }
                                });
                            ui.label(RichText::new("偏移:").size(11.0).color(palette.color32(idx::MUTED)));
                            if ui.add(egui::DragValue::new(&mut f.length_offset).range(-64..=64)).changed() {
                                changed = true;
                            }
                        }
                        "data" => {
                            if framing_mode == "fixed" {
                                ui.label(RichText::new("定长(B):").size(11.0).color(palette.color32(idx::MUTED)));
                                if ui.add(egui::DragValue::new(&mut f.data_fixed_size).range(0..=4096)).changed() {
                                    changed = true;
                                }
                            } else if framing_mode == "footer" {
                                if ui.checkbox(&mut f.scan_to_footer, "扫描至帧尾").changed() {
                                    changed = true;
                                }
                            } else {
                                ui.label(
                                    RichText::new("长度由长度域/超时自动决定")
                                        .size(11.0)
                                        .color(palette.color32(idx::MUTED)),
                                );
                            }
                            if subtle_button(ui, palette, "+ 子字段", vec2(64.0, 22.0)).clicked() {
                                let next_off: i32 = f
                                    .sub_fields
                                    .iter()
                                    .map(|sf| sf.offset + sf.byte_width().max(1) as i32)
                                    .max()
                                    .unwrap_or(0);
                                f.sub_fields.push(PayloadSubField {
                                    name: format!("ch{}", f.sub_fields.len() + 1),
                                    offset: next_off,
                                    big_endian: true,
                                    ..Default::default()
                                });
                                changed = true;
                            }
                        }
                        _ => {}
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, palette, VectorIcon::Trash, "删除该段", false, true)
                            .clicked()
                        {
                            remove_field_idx = Some(i);
                        }
                    });
                });

                // Nested payload subfields editor for `data` field
                if f.kind == "data" && !f.sub_fields.is_empty() {
                    ui.add_space(5.0);
                    ui.separator();
                    ui.add_space(4.0);
                    let mut del_sub: Option<usize> = None;
                    for (si, sf) in f.sub_fields.iter_mut().enumerate() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            ui.label(
                                RichText::new(format!("#{}", si + 1))
                                    .monospace()
                                    .size(11.0)
                                    .color(palette.color32(idx::MUTED)),
                            );
                            if ui
                                .add(egui::TextEdit::singleline(&mut sf.name).desired_width(82.0).hint_text("名称"))
                                .changed()
                            {
                                changed = true;
                            }
                            egui::ComboBox::from_id_salt(("tpl_sf_type", i, si))
                                .selected_text(&sf.data_type)
                                .width(64.0)
                                .show_ui(ui, |ui| {
                                    for &dt in SUBFIELD_TYPES {
                                        if ui.selectable_label(sf.data_type == dt, dt).clicked() {
                                            sf.data_type = dt.into();
                                            changed = true;
                                        }
                                    }
                                });
                            ui.label(RichText::new("偏").size(11.0).color(palette.color32(idx::MUTED)));
                            if ui.add(egui::DragValue::new(&mut sf.offset).range(0..=4096)).changed() {
                                changed = true;
                            }
                            if sf.data_type == "ascii" {
                                ui.label(RichText::new("长").size(11.0).color(palette.color32(idx::MUTED)));
                                if ui.add(egui::DragValue::new(&mut sf.length).range(0..=512)).changed() {
                                    changed = true;
                                }
                            } else {
                                if ui.checkbox(&mut sf.big_endian, "BE").changed() {
                                    changed = true;
                                }
                                ui.label(RichText::new("×").size(11.0).color(palette.color32(idx::MUTED)));
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut sf.scale)
                                            .speed(0.01)
                                            .max_decimals(6),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                            }
                            if ui
                                .add(egui::TextEdit::singleline(&mut sf.unit).desired_width(48.0).hint_text("单位"))
                                .changed()
                            {
                                changed = true;
                            }
                            if ui.small_button("×").on_hover_text("删除子字段").clicked() {
                                del_sub = Some(si);
                            }
                        });
                    }
                    if let Some(di) = del_sub {
                        f.sub_fields.remove(di);
                        changed = true;
                    }
                }
            });
            ui.add_space(4.0);
        }

        if let Some((a, b)) = swap_pair {
            tpl.fields.swap(a, b);
            changed = true;
        }
        if let Some(di) = remove_field_idx {
            tpl.fields.remove(di);
            changed = true;
        }
    });
    changed
}

fn draw_checksum_card(ui: &mut Ui, palette: &Palette52, tpl: &mut FrameTemplate) -> bool {
    let mut changed = false;
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("校验与完整性配置")
                .size(13.0)
                .strong()
                .color(palette.color32(idx::TEXT)),
        );
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.vertical(|ui| {
                ui.label(RichText::new("校验算法").size(11.0).color(palette.color32(idx::MUTED)));
                egui::ComboBox::from_id_salt("tpl_ck_algo")
                    .selected_text(checksum_label(&tpl.checksum))
                    .width(142.0)
                    .show_ui(ui, |ui| {
                        for &(k, label) in CHECKSUM_ALGOS {
                            if ui.selectable_label(tpl.checksum == k, label).clicked() {
                                tpl.checksum = k.into();
                                changed = true;
                            }
                        }
                    });
            });

            if tpl.checksum != "none" && !tpl.checksum.is_empty() {
                ui.vertical(|ui| {
                    ui.label(RichText::new("校验字节序").size(11.0).color(palette.color32(idx::MUTED)));
                    let mut end_idx = if tpl.checksum_big_endian { 0 } else { 1 };
                    if segmented_control(
                        ui,
                        palette,
                        "tpl_ck_endian",
                        &["大端 BE", "小端 LE"],
                        &mut end_idx,
                        26.0,
                        64.0,
                    ) {
                        tpl.checksum_big_endian = end_idx == 0;
                        changed = true;
                    }
                });

                ui.vertical(|ui| {
                    ui.label(RichText::new("校验范围").size(11.0).color(palette.color32(idx::MUTED)));
                    let mut sc_idx = match tpl.checksum_scope.as_str() {
                        "afterHeader" => 1,
                        "payload" | "payloadOnly" => 2,
                        _ => 0,
                    };
                    if segmented_control(
                        ui,
                        palette,
                        "tpl_ck_scope",
                        &["含帧头全部", "帧头之后", "仅载荷"],
                        &mut sc_idx,
                        26.0,
                        72.0,
                    ) {
                        tpl.checksum_scope = CHECKSUM_SCOPES[sc_idx].0.into();
                        changed = true;
                    }
                });
            }
        });
    });
    changed
}

fn draw_test_bench_card(
    ui: &mut Ui,
    palette: &Palette52,
    tpl: &mut FrameTemplate,
    state: &mut TemplateStudioState,
) -> bool {
    let mut changed = false;
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("实时报文着色测试台")
                    .size(13.0)
                    .strong()
                    .color(palette.color32(idx::TEXT)),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if subtle_button(ui, palette, "存为示例", vec2(66.0, 24.0))
                    .on_hover_text("将当前测试报文保存到模板的 sampleHex")
                    .clicked()
                {
                    tpl.sample_hex = state.test_input.trim().to_owned();
                    changed = true;
                }
                if tinted_button(ui, palette, "生成规范帧", vec2(78.0, 24.0))
                    .on_hover_text("根据当前模板结构与校验算法自动生成合法测试帧")
                    .clicked()
                {
                    state.test_input = FrameTester::build_sample_hex(tpl, None, None);
                }
                if subtle_button(ui, palette, "填入示例", vec2(66.0, 24.0))
                    .on_hover_text("填入模板内置 sampleHex")
                    .clicked()
                {
                    state.test_input = if !tpl.sample_hex.trim().is_empty() {
                        tpl.sample_hex.clone()
                    } else {
                        FrameTester::build_sample_hex(tpl, None, None)
                    };
                }
            });
        });
        ui.add_space(6.0);

        ui.add(
            egui::TextEdit::singleline(&mut state.test_input)
                .desired_width(ui.available_width())
                .font(FontId::new(12.5, FontFamily::Monospace))
                .hint_text("输入待测试 HEX 报文（如 AA 55 01 81 04 09 E8 14 78 ...）"),
        );
        ui.add_space(8.0);

        let res: FrameTestResult = FrameTester::test(tpl, &state.test_input);

        // Diagnostic status banner
        let (banner_bg, banner_fg, status_prefix) = if res.ok {
            (palette.color32(idx::OK_BG), palette.color32(idx::OK), "[通过]")
        } else {
            (palette.color32(idx::DANGER_BG), palette.color32(idx::ERR), "[错误]")
        };
        egui::Frame::new()
            .fill(banner_bg)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{status_prefix} {}",
                            if res.ok { &res.summary } else { &res.error }
                        ))
                        .size(12.0)
                        .strong()
                        .color(banner_fg),
                    );
                    if let Some(ck_ok) = res.checksum_ok {
                        let ck_msg = if ck_ok {
                            format!("校验匹配 ({})", res.actual_checksum_hex)
                        } else {
                            format!(
                                "校验不匹配: 实收 {} / 期望 {}",
                                res.actual_checksum_hex, res.expected_checksum_hex
                            )
                        };
                        pill_badge(
                            ui,
                            &ck_msg,
                            palette.color32(idx::PANEL),
                            if ck_ok {
                                palette.color32(idx::OK)
                            } else {
                                palette.color32(idx::ERR)
                            },
                        );
                    }
                });
            });

        // Color-coded parsed segment badges
        if !res.segments.is_empty() {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for seg in &res.segments {
                    let (bg, fg) = if seg.is_error {
                        (palette.color32(idx::DANGER_BG), palette.color32(idx::ERR))
                    } else {
                        field_kind_colors(palette, &seg.kind)
                    };
                    egui::Frame::new()
                        .fill(bg)
                        .stroke(Stroke::new(0.8, if seg.is_error { fg } else { palette.color32(idx::SEPARATOR) }))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(format!("@{} · {}", seg.offset, seg.label))
                                        .size(10.5)
                                        .color(palette.color32(idx::MUTED)),
                                );
                                ui.label(
                                    RichText::new(&seg.display_text)
                                        .monospace()
                                        .size(12.0)
                                        .strong()
                                        .color(fg),
                                );
                            });
                        });
                }
            });
        }

        // Decoded physical subfield table
        if !res.sub_fields.is_empty() {
            ui.add_space(8.0);
            ui.label(
                RichText::new("载荷物理量解码")
                    .size(11.5)
                    .strong()
                    .color(palette.color32(idx::MUTED)),
            );
            ui.add_space(4.0);
            palette.subcard_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::Grid::new("tpl_decoded_subfields_grid")
                    .num_columns(4)
                    .spacing([14.0, 4.0])
                    .striped(true)
                    .show(ui, |ui| {
                        for hdr in ["字段", "类型", "原始字节", "物理值"] {
                            ui.label(
                                RichText::new(hdr)
                                    .size(11.0)
                                    .strong()
                                    .color(palette.color32(idx::MUTED)),
                            );
                        }
                        ui.end_row();
                        for sf in &res.sub_fields {
                            ui.label(RichText::new(&sf.name).size(12.0).strong());
                            ui.label(
                                RichText::new(&sf.data_type)
                                    .monospace()
                                    .size(11.5)
                                    .color(palette.color32(idx::MUTED)),
                            );
                            ui.label(
                                RichText::new(&sf.raw_text)
                                    .monospace()
                                    .size(11.5)
                                    .color(palette.color32(idx::TEXT)),
                            );
                            let val_disp = if sf.unit.is_empty() {
                                sf.value_text.clone()
                            } else {
                                format!("{} {}", sf.value_text, sf.unit)
                            };
                            ui.label(
                                RichText::new(val_disp)
                                    .monospace()
                                    .size(12.0)
                                    .strong()
                                    .color(palette.color32(idx::TINT_TEXT)),
                            );
                            ui.end_row();
                        }
                    });
            });
        }

        // Quick action button to re-sync sample
        if !res.ok && !tpl.sample_hex.is_empty() && state.test_input != tpl.sample_hex {
            ui.add_space(6.0);
            if primary_button(ui, palette, "重置为合法示例", vec2(118.0, 26.0)).clicked() {
                state.test_input = tpl.sample_hex.clone();
            }
        }
    });
    changed
}

fn framing_label(mode: &str) -> &'static str {
    match mode {
        "fixed" => "定长",
        "footer" => "帧尾",
        "timeout" => "超时",
        _ => "长度域",
    }
}

fn checksum_label(ck: &str) -> &'static str {
    CHECKSUM_ALGOS
        .iter()
        .find(|(k, _)| *k == ck)
        .map_or("无校验", |(_, l)| *l)
}

fn kind_display(kind: &str) -> &'static str {
    FIELD_KINDS
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or("数据", |(_, l)| *l)
}

fn scope_display(scope: &str) -> &'static str {
    LENGTH_SCOPES
        .iter()
        .find(|(k, _)| *k == scope)
        .map_or("仅载荷", |(_, l)| *l)
}

fn field_kind_colors(palette: &Palette52, kind: &str) -> (Color32, Color32) {
    match kind {
        "head" => (palette.color32(idx::TINT_BG), palette.color32(idx::TINT_TEXT)),
        "cmd" => (palette.color32(idx::FILL), palette.color32(idx::CMD)),
        "addr" | "fixed" => (palette.color32(idx::FILL), palette.color32(idx::TEXT)),
        "length" => (palette.color32(idx::OK_BG), palette.color32(idx::OK)),
        "data" => (palette.color32(idx::TINT_BG), palette.color32(idx::TX)),
        "checksum" => (palette.color32(idx::WARN_BG), palette.color32(idx::TAIL)),
        _ => (palette.color32(idx::FILL), palette.color32(idx::MUTED)),
    }
}
