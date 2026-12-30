//! View 4: Protocol Template Studio (`TemplateStudioView`) — 1:1 visual & functional port of v1.8.5
//! `Views/TemplateViewPanel.xaml(.cs)` matching `parity_audit/v185/05_template.png`.
//!
//! Layout & features:
//! Template names, enable switches and on-demand format details on the left.
//! The editor keeps its frame diagram, fields, validation and test bench on the right.

use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Pos2, RichText,
    ScrollArea, Sense, Stroke, Ui, vec2,
};
use serialtool_core::framing::{
    FrameField, FrameTemplate, FrameTestResult, FrameTester, PayloadSubField,
};
use serialtool_ui::{
    input, widgets::CONTROL_HEIGHT,
    ButtonKind, IconId, Palette52, animate_bool_cubic, animate_hover, animate_pulse_seq,
    borderless_icon_btn, icon_text_button, idx, ios_switch, ios_switch_xs, lerp_color, lerp_f32,
    paint_icon, paint_icon_stroke, pill_badge, rounded_checkbox, scale_alpha, segmented_control,
    styled_combo,
};

#[cfg(test)]
mod tests;

const FIELD_KINDS: &[(&str, &str)] = &[
    ("addr", "地址/站号"),
    ("cmd", "命令/功能码"),
    ("fixed", "固定常量"),
    ("length", "长度域"),
    ("data", "载荷数据"),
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

/// Which editor card/row was clicked from the interactive anatomy diagram.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnatomyTarget {
    None,
    Boundary,
    Field(usize),
    SubField(usize, usize),
    Checksum,
}

/// Persistent UI state for View 4 (`TemplateStudioView`).
#[derive(Debug, Clone)]
pub struct TemplateStudioState {
    pub selected_idx: usize,
    pub test_input: String,
    pub last_synced_idx: usize,
    pub status_hint: Option<String>,
    pub focused_target: AnatomyTarget,
    pub scroll_to_target: Option<AnatomyTarget>,
    pub focus_pulse_seq: u64,
    reset_scroll: bool,
}

impl Default for TemplateStudioState {
    fn default() -> Self {
        Self {
            selected_idx: 0,
            test_input: String::new(),
            last_synced_idx: usize::MAX,
            status_hint: None,
            focused_target: AnatomyTarget::None,
            scroll_to_target: None,
            focus_pulse_seq: 0,
            reset_scroll: true,
        }
    }
}

impl TemplateStudioState {
    pub fn sync_test_input_from_template(&mut self, templates: &[FrameTemplate]) {
        if templates.is_empty() {
            self.selected_idx = 0;
            self.test_input.clear();
            self.last_synced_idx = usize::MAX;
            self.focused_target = AnatomyTarget::None;
            self.scroll_to_target = None;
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
            self.focused_target = AnatomyTarget::None;
            self.scroll_to_target = None;
            self.reset_scroll = true;
        }
    }

    fn jump_to(&mut self, target: AnatomyTarget) {
        self.focused_target = target;
        self.scroll_to_target = Some(target);
        self.focus_pulse_seq = self.focus_pulse_seq.wrapping_add(1);
    }

    fn show_target(
        &mut self,
        ui: &Ui,
        palette: &Palette52,
        target: AnatomyTarget,
        rect: egui::Rect,
        pulse: f32,
    ) {
        if self.focused_target == target && pulse > 0.01 {
            paint_card_pulse_glow(ui, palette, rect, pulse);
        }
        if self.scroll_to_target == Some(target) {
            // A data field may contain more rows than fit. In that case show its controls first.
            let align = if rect.height() > ui.clip_rect().height() {
                Align::TOP
            } else {
                Align::Center
            };
            ui.scroll_to_rect(rect, Some(align));
            self.scroll_to_target = None;
        }
    }

    fn scroll_area(&self, ui: &Ui, area: ScrollArea, id: &'static str) -> ScrollArea {
        if self.reset_scroll {
            // A removed template can be replaced at the same index. Drop ongoing scroll animations too.
            let scroll_id = ui.make_persistent_id(egui::IdSalt::new(id));
            egui::scroll_area::State::default().store(ui.ctx(), scroll_id);
        }
        area.id_salt(id)
    }

    fn preview_strip(&self, ui: &Ui, id: &'static str) -> ScrollArea {
        use egui::scroll_area::ScrollSource;
        self.scroll_area(ui, ScrollArea::horizontal(), id)
            .scroll_source(ScrollSource::SCROLL_BAR | ScrollSource::MOUSE_WHEEL)
            .animated(false)
            .auto_shrink([false, true])
            .content_margin(Margin::symmetric(2, 0))
    }
}

/// Events emitted by `draw_template_studio_view`.
#[derive(Debug, Clone, Default)]
pub struct TemplateStudioOutput {
    pub templates_changed: bool,
    pub return_to_debug: bool,
    pub save_and_return: bool,
}

/// Draw View 4 (`TemplateStudioView`) matching `05_template.png` 1:1.
pub fn draw_template_studio_view(
    ui: &mut Ui,
    palette: &Palette52,
    templates: &mut Vec<FrameTemplate>,
    state: &mut TemplateStudioState,
) -> TemplateStudioOutput {
    let mut out = TemplateStudioOutput::default();
    state.sync_test_input_from_template(templates);

    let bg = palette.color32(idx::TEMPLATE_BG);

    // 1. Fixed bottom 54px action bar (exact v1.8.5 `TemplateViewPanel.xaml`)
    let bar_argb = palette.composited_bar_argb(idx::TEMPLATE_BG);
    egui::Panel::bottom("tpl_studio_footer")
        .exact_size(54.0)
        .frame(
            egui::Frame::new()
                .fill(bar_argb.to_color32())
                .stroke(Stroke::new(1.0, palette.composited_separator_over(bar_argb)))
                .inner_margin(Margin::symmetric(14, 0)),
        )
        .show(ui, |ui| {
            ui.set_min_height(52.0);
            ui.horizontal_centered(|ui| {
                if let Some(status) = state.status_hint.as_deref() {
                    ui.label(RichText::new(status).size(12.0).color(palette.color32(idx::MUTED)));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Primary,
                        None,
                        "保存并返回",
                        vec2(116.0, 32.0),
                    )
                    .clicked()
                    {
                        out.save_and_return = true;
                    }
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Ghost,
                        None,
                        "返回调试",
                        vec2(88.0, 32.0),
                    )
                    .clicked()
                    {
                        out.return_to_debug = true;
                    }
                });
            });
        });

    // 2. Left 248px template list card
    egui::Panel::left("tpl_studio_list_panel")
        .resizable(false)
        .show_separator_line(false)
        .exact_size(258.0)
        .frame(
            egui::Frame::new().fill(bg).inner_margin(Margin {
                left: 10,
                right: 4,
                top: 10,
                bottom: 10,
            }),
        )
        .show(ui, |ui| {
            draw_template_list_card(ui, palette, templates, state, &mut out);
        });

    // 3. The diagram and the editor are siblings, each with its own clip and wheel target.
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
            state.sync_test_input_from_template(templates);
            if templates.is_empty() {
                palette.card_frame().show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new("暂无协议模板")
                                .color(palette.color32(idx::MUTED)),
                        );
                    });
                });
                return;
            }
            let tpl = &mut templates[state.selected_idx];
            draw_anatomy_card(ui, palette, tpl, state);
            ui.add_space(10.0);

            state
                .scroll_area(ui, ScrollArea::vertical(), "tpl_studio_main_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let pulse = animate_pulse_seq(
                        ui.ctx(),
                        egui::Id::NULL.with("tpl_anatomy_jump_pulse"),
                        state.focus_pulse_seq,
                        0.68,
                    );

                    let (changed, boundary) = draw_boundary_card(ui, palette, tpl, state);
                    out.templates_changed |= changed;
                    state.show_target(ui, palette, AnatomyTarget::Boundary, boundary, pulse);
                    ui.add_space(10.0);

                    out.templates_changed |= draw_field_chain_card(ui, palette, tpl, state, pulse);
                    ui.add_space(10.0);

                    let (changed, checksum) = draw_checksum_card(ui, palette, tpl, state);
                    out.templates_changed |= changed;
                    state.show_target(ui, palette, AnatomyTarget::Checksum, checksum, pulse);
                    ui.add_space(10.0);

                    out.templates_changed |= draw_test_bench_card(ui, palette, tpl, state);
                    ui.add_space(6.0);
                });
            state.reset_scroll = false;
        });

    out
}

fn template_name(
    ui: &mut Ui,
    palette: &Palette52,
    tpl: &FrameTemplate,
    selected: bool,
) -> egui::Response {
    let name = if tpl.name.trim().is_empty() {
        "未命名"
    } else {
        tpl.name.trim()
    };
    let (id, row) = ui.allocate_space(vec2(ui.available_width(), 24.));
    let help = row.with_min_x(row.right() - 24.);
    let label = row.with_max_x(help.left() - 3.);
    let select = ui
        .interact(row.with_max_x(help.left()), id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    select.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    let color = palette.color32(if selected { idx::TINT_TEXT } else { idx::TEXT });
    serialtool_ui::widgets::control_text(
        ui,
        label,
        Align::LEFT,
        name,
        FontId::proportional(12.5),
        color,
    );

    let hint = ui.interact(help, id.with("details"), Sense::click());
    let encoding = if tpl.format.eq_ignore_ascii_case("ascii") {
        "ASCII"
    } else {
        "BIN"
    };
    let header = if tpl.header.trim().is_empty() {
        "无"
    } else {
        tpl.header.trim()
    };
    let detail = format!(
        "{name}\n{encoding} · {} · {}\n帧头  {header}",
        framing_short_badge(tpl),
        checksum_label(&tpl.checksum)
    );
    serialtool_ui::widgets::help_at(ui, palette, row, hint, name, &detail);
    select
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

            // Card Header: `协议模板` + `+` / `Copy` / `Trash`
            egui::Frame::new()
                .inner_margin(Margin {
                    left: 14,
                    right: 10,
                    top: 10,
                    bottom: 8,
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("协议模板")
                                .size(13.5)
                                .strong()
                                .color(palette.color32(idx::TEXT)),
                        );
                        serialtool_ui::widgets::help_button(ui, palette, "协议模板", "点击「+」新建模板，也可以恢复默认预设。模板修改会实时同步。");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if borderless_icon_btn(
                                ui,
                                palette,
                                IconId::Trash,
                                26.0,
                                13.5,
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
                            if borderless_icon_btn(
                                ui,
                                palette,
                                IconId::Copy,
                                26.0,
                                13.5,
                                "复制当前协议模板",
                                false,
                                false,
                            )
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
                            if borderless_icon_btn(
                                ui,
                                palette,
                                IconId::Plus,
                                26.0,
                                13.5,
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
                                            label: "功能码".into(),
                                            size: 1,
                                            ..Default::default()
                                        },
                                        FrameField {
                                            kind: "length".into(),
                                            label: "字节数".into(),
                                            size: 1,
                                            length_scope: "payload".into(),
                                            ..Default::default()
                                        },
                                        FrameField {
                                            kind: "data".into(),
                                            label: "载荷数据".into(),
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

            let footer_h = 38.0;
            let list_h = (ui.available_height() - footer_h).max(120.0);
            ScrollArea::vertical()
                .id_salt("tpl_list_scroll")
                .max_height(list_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            for i in 0..templates.len() {
                                let is_sel = i == state.selected_idx;
                                let sel_t = animate_bool_cubic(
                                    ui.ctx(),
                                    egui::Id::NULL.with(("tpl_card_sel", i)),
                                    is_sel,
                                    0.16,
                                    0.14,
                                );
                                let hov_id = egui::Id::NULL.with(("tpl_card_hov_prev", i));
                                let prev_hov = ui.ctx().data(|d| d.get_temp::<bool>(hov_id).unwrap_or(false));
                                let hov_t = animate_hover(
                                    ui.ctx(),
                                    egui::Id::NULL.with(("tpl_card_hov", i)),
                                    !is_sel && prev_hov,
                                );
                                let fill = lerp_color(
                                    lerp_color(Color32::TRANSPARENT, palette.color32(idx::HOVER), hov_t),
                                    palette.color32(idx::TINT_BG),
                                    sel_t,
                                );
                                let stroke = if sel_t > 0.01 {
                                    Stroke::new(1.5, scale_alpha(palette.color32(idx::ACCENT), sel_t))
                                } else {
                                    Stroke::NONE
                                };
                                let resp = egui::Frame::new()
                                    .fill(fill)
                                    .stroke(stroke)
                                    .corner_radius(CornerRadius::same(11))
                                    .inner_margin(Margin::symmetric(9, 8))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 9.0;
                                            if ios_switch_xs(ui, palette, &mut templates[i].enabled)
                                                .changed()
                                            {
                                                out.templates_changed = true;
                                            }
                                            template_name(ui, palette, &templates[i], is_sel)
                                        }).inner
                                    }).inner;
                                ui.ctx().data_mut(|d| d.insert_temp(hov_id, resp.hovered()));
                                if resp.clicked() {
                                    state.selected_idx = i;
                                    state.last_synced_idx = usize::MAX;
                                }
                                ui.add_space(4.0);
                            }
                        });
                });

            // Subtle bottom reset bar
            ui.add_space(2.0);
            egui::Frame::new()
                .stroke(Stroke::new(0.75, palette.color32(idx::SEPARATOR)))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let enabled_cnt = templates.iter().filter(|t| t.enabled).count();
                        ui.label(
                            RichText::new(format!("已启用 {enabled_cnt}/{}", templates.len()))
                                .size(11.0)
                                .color(palette.color32(idx::MUTED)),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Ghost,
                                Some(IconId::Refresh),
                                "恢复默认",
                                vec2(74.0, 22.0),
                            )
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

fn draw_anatomy_card(
    ui: &mut Ui,
    palette: &Palette52,
    tpl: &FrameTemplate,
    state: &mut TemplateStudioState,
) {
    let sample = if !tpl.sample_hex.trim().is_empty() {
        tpl.sample_hex.clone()
    } else {
        FrameTester::build_sample_hex(tpl, None, None)
    };
    let sample_bytes = serialtool_core::hex::try_parse(Some(&sample)).map_or(0, |b| b.len());
    let validation = tpl.validate();

    palette
        .card_frame()
        .inner_margin(Margin {
            left: 14,
            right: 14,
            top: 11,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Frame diagram header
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
                    RichText::new("帧结构")
                        .size(13.0)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );
                pill_badge(
                    ui,
                    &format!("示例 {sample_bytes} 字节 · 上限 {} 字节", tpl.max_frame_length),
                    palette.color32(idx::FILL),
                    palette.color32(idx::MUTED),
                );
                if let Err(ref err) = validation {
                    egui::Frame::new()
                        .fill(palette.color32(idx::DANGER_BG))
                        .corner_radius(9)
                        .inner_margin(Margin::symmetric(7, 2))
                        .show(ui, |ui| {
                            ui.set_max_width((ui.available_width() - 38.0).max(30.0));
                            let warning = format!("告警: {err}").replace(['\r', '\n'], " ");
                            ui.add(egui::Label::new(
                                RichText::new(warning).size(11.0).color(palette.color32(idx::ERR)),
                            ).truncate());
                        });
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    serialtool_ui::widgets::help_button(ui, palette, "帧结构", "滚动或拖动横向查看，点击字段或子字段定位到配置行。「载荷 +偏移」从载荷首字节开始计数，不增加帧长。");
                });
            });
            ui.add_space(6.0);

            // Keep the bars below the content and accept ordinary wheels as well as horizontal ones.
            let style = ui.style_mut();
            style.always_scroll_the_only_direction = true;
            style.spacing.scroll = egui::style::ScrollStyle::solid();
            style.spacing.scroll.kinetic.rubber_band = false;
            style.visuals.widgets.inactive.bg_fill = palette.color32(idx::MUTED);
            style.visuals.widgets.hovered.bg_fill = palette.color32(idx::TINT_TEXT);
            style.visuals.extreme_bg_color = palette.color32(idx::FILL);
            state
                .preview_strip(ui, "tpl_anatomy_strip")
                .show(ui, |ui| {
                    let builder = egui::UiBuilder::new()
                        .layout(Layout::left_to_right(Align::Min))
                        .sense(Sense::click_and_drag());
                    let row = ui.scope_builder(builder, |ui| {
                        ui.set_min_height(ANATOMY_BLOCK_HEIGHT);
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let mut byte_cursor: usize = 0;

                        // Header block
                        let hdr_bytes =
                            serialtool_core::hex::try_parse(Some(&tpl.header)).map_or(0, |v| v.len());
                        if hdr_bytes > 0 || !tpl.header.trim().is_empty() {
                            let pos_str = format_byte_range(byte_cursor, hdr_bytes.max(1));
                            let sub = format!(
                                "{} 字节 · {}",
                                hdr_bytes.max(1),
                                tpl.header.trim()
                            );
                            let (bg, border, fg) = anatomy_block_style(palette, "head");
                            let active = state.focused_target == AnatomyTarget::Boundary;
                            if draw_anatomy_block(
                                ui, palette, &pos_str, "帧头", &sub, bg, border, fg, active,
                                84.0,
                            ) {
                                state.jump_to(AnatomyTarget::Boundary);
                            }
                            byte_cursor += hdr_bytes.max(1);
                        }

                        // Field chain blocks
                        let mut dynamic_pos = false;
                        for (fi, f) in tpl.fields.iter().enumerate() {
                            let (bg, border, fg) = anatomy_block_style(palette, &f.kind);
                            let title = if !f.label.trim().is_empty() {
                                f.label.clone()
                            } else {
                                field_short_title(&f.kind).to_owned()
                            };
                            let (pos_str, sub, min_w) = if f.kind == "data" {
                                let pos = if !dynamic_pos {
                                    format!("B{byte_cursor}..N")
                                } else {
                                    "载荷".into()
                                };
                                dynamic_pos = true;
                                let sub = if f.scan_to_footer || tpl.framing_mode == "footer" {
                                    "扫描至帧尾".into()
                                } else if tpl.framing_mode == "fixed" && f.data_fixed_size > 0 {
                                    format!("固定 {} 字节", f.data_fixed_size)
                                } else if tpl.framing_mode == "timeout" {
                                    "超时分帧".into()
                                } else {
                                    "长度域定界".into()
                                };
                                (pos, sub, 126.0)
                            } else {
                                let sz = f.size.max(1) as usize;
                                let pos = if dynamic_pos {
                                    format!("{sz} 字节")
                                } else {
                                    let s = format_byte_range(byte_cursor, sz);
                                    byte_cursor += sz;
                                    s
                                };
                                let sub = if f.kind == "length" {
                                    format!(
                                        "{sz} 字节 · {}",
                                        if f.big_endian { "BE" } else { "LE" }
                                    )
                                } else if !f.match_hex.trim().is_empty() {
                                    format!("{sz} 字节 · {}", f.match_hex.trim())
                                } else {
                                    format!("{sz} 字节")
                                };
                                (pos, sub, 84.0)
                            };
                            let active = state.focused_target == AnatomyTarget::Field(fi);
                            if draw_anatomy_block(
                                ui, palette, &pos_str, &title, &sub, bg, border, fg, active, min_w,
                            ) {
                                state.jump_to(AnatomyTarget::Field(fi));
                            }
                            if f.kind == "data" {
                                for (si, sf) in f.sub_fields.iter().enumerate() {
                                    let target = AnatomyTarget::SubField(fi, si);
                                    let pos = format!("载荷 +{}", sf.offset);
                                    let name = if sf.name.trim().is_empty() {
                                        format!("子字段 {}", si + 1)
                                    } else {
                                        sf.name.clone()
                                    };
                                    if draw_anatomy_block(
                                        ui, palette, &pos, &name, &sf.data_type, bg, border, fg,
                                        state.focused_target == target, 76.0,
                                    ) {
                                        state.jump_to(target);
                                    }
                                }
                            }
                        }

                        // Both positions are relative to the end of the complete frame.
                        let footer_len = if tpl.footer.trim().is_empty() {
                            0
                        } else {
                            serialtool_core::hex::try_parse(Some(&tpl.footer))
                                .map_or(1, |v| v.len().max(1))
                        };
                        if tpl.checksum != "none" && !tpl.checksum.is_empty() {
                            let ck_sz = checksum_byte_len(&tpl.checksum);
                            let pos_str = format!("尾-{} 字节", ck_sz + footer_len);
                            let sub = format!(
                                "{ck_sz} 字节 · {}",
                                if tpl.checksum_big_endian { "BE" } else { "LE" }
                            );
                            let (bg, border, fg) = anatomy_block_style(palette, "checksum");
                            let active = state.focused_target == AnatomyTarget::Checksum;
                            if draw_anatomy_block(
                                ui,
                                palette,
                                &pos_str,
                                checksum_label(&tpl.checksum),
                                &sub,
                                bg,
                                border,
                                fg,
                                active,
                                114.0,
                            ) {
                                state.jump_to(AnatomyTarget::Checksum);
                            }
                        }

                        // Footer block
                        if footer_len > 0 {
                            let (bg, border, fg) = anatomy_block_style(palette, "footer");
                            let active = state.focused_target == AnatomyTarget::Boundary;
                            if draw_anatomy_block(
                                ui,
                                palette,
                                &format!("尾-{footer_len} 字节"),
                                "帧尾",
                                tpl.footer.trim(),
                                bg,
                                border,
                                fg,
                                active,
                                86.0,
                            ) {
                                state.jump_to(AnatomyTarget::Boundary);
                            }
                        }
                    });
                    drag_preview(ui, &row.response);
                });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("示例帧")
                        .size(11.5)
                        .color(palette.color32(idx::MUTED)),
                );
                // The sample may be thousands of bytes. Its width must not determine the diagram's end.
                state
                    .preview_strip(ui, "tpl_sample_strip")
                    .show(ui, |ui| {
                        let text = if sample.is_empty() {
                            "暂无示例帧".to_owned()
                        } else {
                            sample.replace(['\r', '\n'], " ")
                        };
                        let label = ui.add(
                            egui::Label::new(
                                RichText::new(text)
                                    .monospace()
                                    .size(12.0)
                                    .color(palette.color32(idx::TEXT)),
                            )
                            .extend()
                            .selectable(false)
                            .sense(Sense::click_and_drag()),
                        );
                        drag_preview(ui, &label);
                    });
            });
        });
}

// ScrollArea's drag-only background starts on press, including pointer travel *before* the press.
// A click-and-drag response waits for egui's drag threshold, leaving clicks on the blocks intact.
fn drag_preview(ui: &Ui, response: &egui::Response) {
    if response.dragged_by(egui::PointerButton::Primary) {
        ui.set_cursor_icon(egui::CursorIcon::Grabbing);
        let delta = if response.drag_started() {
            response.total_drag_delta().unwrap_or_default()
        } else {
            response.drag_delta()
        };
        ui.scroll_with_delta(vec2(delta.x, 0.0));
    }
}

const ANATOMY_BLOCK_HEIGHT: f32 = 62.0;

#[allow(clippy::too_many_arguments)]
fn draw_anatomy_block(
    ui: &mut Ui,
    palette: &Palette52,
    pos_label: &str,
    title: &str,
    sub: &str,
    bg: Color32,
    border: Color32,
    fg: Color32,
    active: bool,
    min_w: f32,
) -> bool {
    let title = title.replace(['\r', '\n'], " ");
    let sub = sub.replace(['\r', '\n'], " ");
    let pos_fid = FontId::new(10.0, FontFamily::Monospace);
    let title_fid = FontId::new(12.5, FontFamily::Proportional);
    let sub_fid = FontId::new(10.5, FontFamily::Monospace);
    let text_w = ui.fonts_mut(|f| {
        let w1 = f
            .layout_no_wrap(pos_label.to_owned(), pos_fid.clone(), fg)
            .size()
            .x;
        let w2 = f
            .layout_no_wrap(title.to_owned(), title_fid.clone(), fg)
            .size()
            .x;
        let w3 = f
            .layout_no_wrap(sub.to_owned(), sub_fid.clone(), fg)
            .size()
            .x;
        w1.max(w2).max(w3)
    });
    let block_w = (text_w + 26.0).max(min_w);
    let (rect, resp) = ui.allocate_exact_size(vec2(block_w, ANATOMY_BLOCK_HEIGHT), Sense::click());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);

    let hov_t = animate_hover(ui.ctx(), resp.id.with("anat_hov"), resp.hovered());
    let act_t = animate_bool_cubic(ui.ctx(), resp.id.with("anat_act"), active, 0.16, 0.14);
    let accent = palette.color32(idx::ACCENT);
    let bd_col = lerp_color(lerp_color(border, accent, hov_t), accent, act_t);
    let bd_w = lerp_f32(lerp_f32(1.0, 1.35, hov_t), 1.85, act_t);
    let stroke = Stroke::new(bd_w, bd_col);
    ui.painter().rect_filled(rect, CornerRadius::same(11), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(11),
        stroke,
        egui::StrokeKind::Inside,
    );

    let cx = rect.center().x;
    let sub_col = fg.linear_multiply(0.88);
    ui.painter().text(
        Pos2::new(cx, rect.top() + 14.0),
        Align2::CENTER_CENTER,
        pos_label,
        pos_fid,
        sub_col,
    );
    ui.painter().text(
        Pos2::new(cx, rect.center().y),
        Align2::CENTER_CENTER,
        title,
        title_fid,
        fg,
    );
    ui.painter().text(
        Pos2::new(cx, rect.bottom() - 14.0),
        Align2::CENTER_CENTER,
        sub,
        sub_fid,
        sub_col,
    );
    resp.clicked()
}

/// Subtle transient accent glow ring when clicking an anatomy block to jump to a card.
fn paint_card_pulse_glow(ui: &Ui, palette: &Palette52, rect: egui::Rect, intensity: f32) {
    let ac = palette.color32(idx::ACCENT);
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(14),
        scale_alpha(palette.color32(idx::TINT_BG), intensity * 0.45),
    );
    ui.painter().rect_stroke(
        rect.expand(1.0),
        CornerRadius::same(14),
        Stroke::new(lerp_f32(1.0, 2.4, intensity), scale_alpha(ac, intensity)),
        egui::StrokeKind::Inside,
    );
}

fn draw_boundary_card(
    ui: &mut Ui,
    palette: &Palette52,
    tpl: &mut FrameTemplate,
    state: &TemplateStudioState,
) -> (bool, egui::Rect) {
    let mut changed = false;
    let is_focused = state.focused_target == AnatomyTarget::Boundary;
    let frame = if is_focused {
        palette
            .card_frame()
            .stroke(Stroke::new(1.4, palette.color32(idx::ACCENT)))
    } else {
        palette.card_frame()
    };
    let resp = frame
        .inner_margin(Margin {
            left: 14,
            right: 14,
            top: 11,
            bottom: 13,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Header: `IcoGear` `帧边界与定界约定` | right `[green switch] 启用并行仲裁`
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
                paint_icon(
                    ui,
                    ir.center(),
                    14.5,
                    IconId::Gear,
                    palette.color32(idx::MUTED),
                );
                ui.label(
                    RichText::new("帧边界")
                        .size(13.0)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("启用并行仲裁")
                            .size(12.0)
                            .color(palette.color32(idx::TEXT)),
                    );
                    if ios_switch(ui, palette, &mut tpl.enabled).changed() {
                        changed = true;
                    }
                });
            });
            ui.add_space(10.0);

            let total_w = ui.available_width();
            // Row 1: 协议名称 | 编码格式 | 定界方式 (matching `05_template.png`!)
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let fmt_w = 170.0;
                let mode_width = if total_w < 700.0 { 72.0 } else { 82.0 };
                let fm_w = 4.0 * mode_width + 16.0;
                let name_w = (total_w - fmt_w - fm_w - 24.0).max(96.0);

                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("协议名称")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                    if ui
                        .add_sized(
                            vec2(name_w, 30.0),
                            input::centered_text(&mut tpl.name),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                });

                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("编码格式")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                    let mut fmt_idx = if tpl.format.eq_ignore_ascii_case("ascii") {
                        1
                    } else {
                        0
                    };
                    if segmented_control(
                        ui,
                        palette,
                        "tpl_format_seg",
                        &["二进制 HEX", "ASCII 文本"],
                        &mut fmt_idx,
                        30.0,
                        80.0,
                    ) {
                        tpl.format = if fmt_idx == 1 {
                            "ascii".into()
                        } else {
                            "binary".into()
                        };
                        changed = true;
                    }
                });

                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("定界方式")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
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
                        &["长度域", "固定总长", "帧尾定界", "超时分帧"],
                        &mut fm_idx,
                        30.0,
                        mode_width,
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

            ui.add_space(10.0);

            // Row 2: 帧头 Sync (HEX) | 帧尾 Tail (可选 · HEX) | 默认字节序 | 帧长上限（字节）
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let end_w = 148.0;
                let max_w = 104.0;
                let half_hex = ((total_w - end_w - max_w - 36.0) * 0.5).max(120.0);

                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("帧头 (HEX)")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                    if ui
                        .add_sized(
                            vec2(half_hex, 30.0),
                            input::centered_value(ui, &mut tpl.header)
                                .hint_text("AA 55"),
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
                                .size(11.5)
                                .color(palette.color32(idx::MUTED)),
                        );
                        let mut s = tpl.timeout_ms.to_string();
                        if ui
                            .add_sized(
                                vec2(half_hex, 30.0),
                                input::centered_value(ui, &mut s),
                            )
                            .changed()
                            && let Ok(v) = s.trim().parse::<i32>()
                        {
                            tpl.timeout_ms = v.clamp(0, 10_000);
                            changed = true;
                        }
                    });
                } else {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(if tpl.framing_mode == "footer" {
                                "帧尾 (HEX) *"
                            } else {
                                "帧尾 (HEX)"
                            })
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                        );
                        if ui
                            .add_sized(
                                vec2(half_hex, 30.0),
                                input::centered_value(ui, &mut tpl.footer)
                                    .hint_text(if tpl.framing_mode == "footer" { "必填" } else { "可选" }),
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
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                    let mut end_idx = if tpl.default_big_endian { 0 } else { 1 };
                    if segmented_control(
                        ui,
                        palette,
                        "tpl_default_endian",
                        &["大端 BE", "小端 LE"],
                        &mut end_idx,
                        30.0,
                        68.0,
                    ) {
                        tpl.default_big_endian = end_idx == 0;
                        changed = true;
                    }
                });

                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("帧长上限（字节）")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                    let mut max_s = tpl.max_frame_length.to_string();
                    if ui
                        .add_sized(
                            vec2(max_w, 30.0),
                            input::centered_value(ui, &mut max_s),
                        )
                        .changed()
                        && let Ok(v) = max_s.trim().parse::<i32>()
                    {
                        tpl.max_frame_length = v.clamp(16, 65_536);
                        changed = true;
                    }
                });
            });
        });
    (changed, resp.response.rect)
}

fn draw_field_chain_card(
    ui: &mut Ui,
    palette: &Palette52,
    tpl: &mut FrameTemplate,
    state: &mut TemplateStudioState,
    pulse: f32,
) -> bool {
    let mut changed = false;
    palette
        .card_frame()
        .inner_margin(Margin {
            left: 14,
            right: 14,
            top: 11,
            bottom: 13,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Header: `IcoTemplate` `帧结构段链` + hint | right tinted `+ 添加段`
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
                paint_icon(
                    ui,
                    ir.center(),
                    14.5,
                    IconId::Template,
                    palette.color32(idx::MUTED),
                );
                ui.label(
                    RichText::new("帧字段")
                        .size(13.0)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );
                serialtool_ui::widgets::help_button(
                    ui, palette, "帧字段",
                    "按报文字节顺序排列字段。读取载荷首字节时，在「载荷数据」添加子字段，名称填 cmd，类型选 u8，偏移填 0。\n\n名称不参与命令匹配。若要匹配命令或按命令筛选曲线，请添加「命令/功能码」段。长度含命令时选「命令+载荷」，校验选「仅载荷」时不含独立命令。",
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Tinted,
                        Some(IconId::Plus),
                        "添加段",
                        vec2(76.0, CONTROL_HEIGHT),
                    )
                    .clicked()
                    {
                        let has_data = tpl.fields.iter().any(|f| f.kind == "data");
                        let next_kind = if has_data { "fixed" } else { "data" };
                        tpl.fields.push(FrameField {
                            kind: next_kind.into(),
                            label: if next_kind == "data" {
                                "载荷数据".into()
                            } else {
                                "固定域".into()
                            },
                            size: if next_kind == "data" { 0 } else { 1 },
                            big_endian: tpl.default_big_endian,
                            ..Default::default()
                        });
                        changed = true;
                    }
                });
            });
            ui.add_space(8.0);

            let mut swap_pair: Option<(usize, usize)> = None;
            let mut remove_field_idx: Option<usize> = None;
            let field_count = tpl.fields.len();
            let framing_mode = tpl.framing_mode.clone();

            // Rounded table shell matching `05_template.png`!
            egui::Frame::new()
                .fill(palette.color32(idx::PANEL))
                .stroke(Stroke::new(1.0, palette.color32(idx::SEPARATOR)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());

                    // Table Header (`顺序` | `段类型` | `动态参数配置`)
                    egui::Frame::new()
                        .fill(palette.color32(idx::FILL))
                        .inner_margin(Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.add_sized(
                                    vec2(48.0, 16.0),
                                    egui::Label::new(
                                        RichText::new("顺序")
                                            .size(11.5)
                                            .strong()
                                            .color(palette.color32(idx::MUTED)),
                                    ),
                                );
                                ui.add_sized(
                                    vec2(162.0, 16.0),
                                    egui::Label::new(
                                        RichText::new("段类型")
                                            .size(11.5)
                                            .strong()
                                            .color(palette.color32(idx::MUTED)),
                                    ),
                                );
                                ui.label(
                                    RichText::new("动态参数配置")
                                        .size(11.5)
                                        .strong()
                                        .color(palette.color32(idx::MUTED)),
                                );
                            });
                        });

                    let kind_labels: Vec<&str> = FIELD_KINDS.iter().map(|(_, l)| *l).collect();
                    let scope_labels: Vec<&str> = LENGTH_SCOPES.iter().map(|(_, l)| *l).collect();

                    for i in 0..field_count {
                        let f = &mut tpl.fields[i];
                        let is_row_hl = state.focused_target == AnatomyTarget::Field(i);
                        let row_bg = if is_row_hl {
                            palette.color32(idx::TINT_BG)
                        } else {
                            palette.color32(idx::PANEL)
                        };
                        let row = egui::Frame::new()
                            .fill(row_bg)
                            .stroke(Stroke::new(0.6, palette.color32(idx::SEPARATOR)))
                            .inner_margin(Margin::symmetric(8, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    // Order arrows (48px)
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 2.0;
                                        ui.add_enabled_ui(i > 0, |ui| {
                                            if borderless_icon_btn(
                                                ui,
                                                palette,
                                                IconId::ChevronUp,
                                                22.0,
                                                11.0,
                                                "上移",
                                                false,
                                                false,
                                            )
                                            .clicked()
                                            {
                                                swap_pair = Some((i, i - 1));
                                            }
                                        });
                                        ui.add_enabled_ui(i + 1 < field_count, |ui| {
                                            if borderless_icon_btn(
                                                ui,
                                                palette,
                                                IconId::ChevronDown,
                                                22.0,
                                                11.0,
                                                "下移",
                                                false,
                                                false,
                                            )
                                            .clicked()
                                            {
                                                swap_pair = Some((i, i + 1));
                                            }
                                        });
                                    });

                                    // Field Kind Styled Combo (162px)
                                    let mut k_idx = FIELD_KINDS
                                        .iter()
                                        .position(|(k, _)| *k == f.kind)
                                        .unwrap_or(4);
                                    if styled_combo(
                                        ui,
                                        palette,
                                        ("tpl_field_kind", i),
                                        kind_labels[k_idx],
                                        "段类型",
                                        &kind_labels,
                                        &mut k_idx,
                                        162.0,
                                        28.0,
                                        true,
                                    ) {
                                        let next_k = FIELD_KINDS[k_idx].0;
                                        // Only follow the kind change for the autogenerated label.
                                        if f.label == field_short_title(&f.kind) {
                                            f.label = field_short_title(next_k).into();
                                        }
                                        f.kind = next_k.into();
                                        if matches!(state.focused_target, AnatomyTarget::SubField(fi, _) if fi == i) {
                                            state.focused_target = AnatomyTarget::Field(i);
                                        }
                                        if next_k != "data" && f.size <= 0 {
                                            f.size = 1;
                                        }
                                        changed = true;
                                    }

                                    // Dynamic per-kind inline controls (fixed width so right Trash icon stays flush-right)
                                    let param_w = (ui.available_width() - 32.0).max(160.0);
                                    ui.allocate_ui_with_layout(
                                        vec2(param_w, 28.0),
                                        Layout::left_to_right(Align::Center).with_main_wrap(true),
                                        |ui| {
                                            ui.set_min_width(param_w);
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            match f.kind.as_str() {
                                                "addr" | "cmd" | "fixed" => {
                                                    ui.label(
                                                        RichText::new("字节数")
                                                            .size(11.5)
                                                            .color(palette.color32(idx::MUTED)),
                                                    );
                                                    let mut sz_s = f.size.to_string();
                                                    if ui
                                                        .add_sized(
                                                            vec2(44.0, CONTROL_HEIGHT),
                                                            input::centered_value(ui, &mut sz_s),
                                                        )
                                                        .changed()
                                                        && let Ok(v) = sz_s.trim().parse::<i32>()
                                                    {
                                                        f.size = v.clamp(1, 4);
                                                        changed = true;
                                                    }
                                                    ui.label(
                                                        RichText::new("匹配 HEX")
                                                            .size(11.5)
                                                            .color(palette.color32(idx::MUTED)),
                                                    );
                                                    if ui
                                                        .add_sized(
                                                            vec2(72.0, CONTROL_HEIGHT),
                                                            input::centered_value(ui, &mut f.match_hex)
                                                                .hint_text("任意"),
                                                        )
                                                        .changed()
                                                    {
                                                        changed = true;
                                                    }

                                                }
                                                "length" => {
                                                    ui.label(
                                                        RichText::new("宽")
                                                            .size(11.5)
                                                            .color(palette.color32(idx::MUTED)),
                                                    );
                                                    let mut sz_s = f.size.to_string();
                                                    if ui
                                                        .add_sized(
                                                            vec2(40.0, CONTROL_HEIGHT),
                                                            input::centered_value(ui, &mut sz_s),
                                                        )
                                                        .changed()
                                                        && let Ok(v) = sz_s.trim().parse::<i32>()
                                                    {
                                                        f.size = v.clamp(1, 4);
                                                        changed = true;
                                                    }
                                                    ui.label(
                                                        RichText::new("字节")
                                                            .size(11.5)
                                                            .color(palette.color32(idx::MUTED)),
                                                    );
                                                    if icon_text_button(
                                                        ui,
                                                        palette,
                                                        ButtonKind::Pill,
                                                        None,
                                                        if f.big_endian {
                                                            "大端 BE"
                                                        } else {
                                                            "小端 LE"
                                                        },
                                                        vec2(58.0, CONTROL_HEIGHT),
                                                    )
                                                    .clicked()
                                                    {
                                                        f.big_endian = !f.big_endian;
                                                        changed = true;
                                                    }
                                                    ui.label(
                                                        RichText::new("口径")
                                                            .size(11.5)
                                                            .color(palette.color32(idx::MUTED)),
                                                    );
                                                    let mut sc_i = match f.length_scope.as_str() {
                                                        "cmdAndPayload" | "cmdPayload" => 1,
                                                        "total" | "full" => 2,
                                                        _ => 0,
                                                    };
                                                    if styled_combo(
                                                        ui,
                                                        palette,
                                                        ("tpl_len_scope", i),
                                                        scope_labels[sc_i],
                                                        "口径",
                                                        &scope_labels,
                                                        &mut sc_i,
                                                        98.0,
                                                        28.0,
                                                        true,
                                                    ) {
                                                        f.length_scope =
                                                            LENGTH_SCOPES[sc_i].0.into();
                                                        changed = true;
                                                    }
                                                    ui.label(
                                                        RichText::new("补偿")
                                                            .size(11.5)
                                                            .color(palette.color32(idx::MUTED)),
                                                    );
                                                    let mut off_s = f.length_offset.to_string();
                                                    if ui
                                                        .add_sized(
                                                            vec2(44.0, CONTROL_HEIGHT),
                                                            input::centered_value(ui, &mut off_s),
                                                        )
                                                        .changed()
                                                        && let Ok(v) = off_s.trim().parse::<i32>()
                                                    {
                                                        f.length_offset = v.clamp(-64, 64);
                                                        changed = true;
                                                    }
                                                }
                                                "data" => {
                                                    if framing_mode == "fixed" {
                                                        ui.label(
                                                            RichText::new("定长字节数")
                                                                .size(11.5)
                                                                .color(palette.color32(idx::MUTED)),
                                                        );
                                                        let mut ds = f.data_fixed_size.to_string();
                                                        if ui
                                                            .add_sized(
                                                                vec2(56.0, CONTROL_HEIGHT),
                                                                input::centered_value(ui, &mut ds),
                                                            )
                                                            .changed()
                                                            && let Ok(v) = ds.trim().parse::<i32>()
                                                        {
                                                            f.data_fixed_size = v.clamp(0, 4096);
                                                            changed = true;
                                                        }
                                                    } else if framing_mode == "footer" {
                                                        if rounded_checkbox(
                                                            ui,
                                                            palette,
                                                            &mut f.scan_to_footer,
                                                        )
                                                        .changed()
                                                        {
                                                            changed = true;
                                                        }
                                                        ui.label(
                                                            RichText::new("扫描至帧尾")
                                                                .size(11.5)
                                                                .color(palette.color32(idx::TEXT)),
                                                        );
                                                    } else {
                                                        pill_badge(
                                                            ui,
                                                            if framing_mode == "timeout" {
                                                                "超时分帧"
                                                            } else {
                                                                "长度域定界"
                                                            },
                                                            palette.color32(idx::FILL),
                                                            palette.color32(idx::MUTED),
                                                        );
                                                    }
                                                    if icon_text_button(
                                                        ui,
                                                        palette,
                                                        ButtonKind::Tinted,
                                                        Some(IconId::Plus),
                                                        "子字段",
                                                        vec2(72.0, 24.0),
                                                    )
                                                    .clicked()
                                                    {
                                                        let next_off: i32 = f
                                                            .sub_fields
                                                            .iter()
                                                            .map(|sf| {
                                                                sf.offset
                                                                    + sf.byte_width().max(1) as i32
                                                            })
                                                            .max()
                                                            .unwrap_or(0);
                                                        f.sub_fields.push(PayloadSubField {
                                                            name: format!(
                                                                "ch{}",
                                                                f.sub_fields.len() + 1
                                                            ),
                                                            offset: next_off,
                                                            big_endian: true,
                                                            ..Default::default()
                                                        });
                                                        changed = true;
                                                    }
                                                }
                                                _ => {}
                                            }
                                        },
                                    );

                                    if borderless_icon_btn(
                                        ui,
                                        palette,
                                        IconId::Trash,
                                        24.0,
                                        13.0,
                                        "删除该段",
                                        false,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        remove_field_idx = Some(i);
                                    }
                                });

                                // Inline payload subfields table for `data` segment
                                if f.kind == "data" && !f.sub_fields.is_empty() {
                                    ui.add_space(6.0);
                                    egui::Frame::new()
                                        .fill(palette.color32(idx::SUB_CARD))
                                        .stroke(Stroke::new(0.8, palette.color32(idx::SEPARATOR)))
                                        .corner_radius(CornerRadius::same(8))
                                        .inner_margin(Margin::symmetric(10, 6))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            let mut del_sub: Option<usize> = None;
                                            for (si, sf) in f.sub_fields.iter_mut().enumerate() {
                                                let target = AnatomyTarget::SubField(i, si);
                                                let sub_row = ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 5.0;
                                                    ui.label(
                                                        RichText::new(format!("#{}", si + 1))
                                                            .monospace()
                                                            .size(11.0)
                                                            .color(palette.color32(idx::MUTED)),
                                                    );
                                                    if ui
                                                        .add_sized(
                                                            vec2(86.0, CONTROL_HEIGHT),
                                                            input::centered_text(&mut sf.name)
                                                                .hint_text("名称"),
                                                        )
                                                        .changed()
                                                    {
                                                        changed = true;
                                                    }
                                                    let mut dt_i = SUBFIELD_TYPES
                                                        .iter()
                                                        .position(|&dt| dt == sf.data_type)
                                                        .unwrap_or(0);
                                                    if styled_combo(
                                                        ui,
                                                        palette,
                                                        ("tpl_sf_type", i, si),
                                                        SUBFIELD_TYPES[dt_i],
                                                        "u16",
                                                        SUBFIELD_TYPES,
                                                        &mut dt_i,
                                                        68.0,
                                                        28.0,
                                                        false,
                                                    ) {
                                                        sf.data_type = SUBFIELD_TYPES[dt_i].into();
                                                        changed = true;
                                                    }
                                                    ui.label(
                                                        RichText::new("偏")
                                                            .size(11.0)
                                                            .color(palette.color32(idx::MUTED)),
                                                    );
                                                    if ui
                                                        .add(
                                                            egui::DragValue::new(&mut sf.offset)
                                                                .range(0..=4096),
                                                        )
                                                        .changed()
                                                    {
                                                        changed = true;
                                                    }
                                                    if sf.data_type == "ascii" {
                                                        ui.label(
                                                            RichText::new("长")
                                                                .size(11.0)
                                                                .color(palette.color32(idx::MUTED)),
                                                        );
                                                        if ui
                                                            .add(
                                                                egui::DragValue::new(
                                                                    &mut sf.length,
                                                                )
                                                                .range(0..=512),
                                                            )
                                                            .changed()
                                                        {
                                                            changed = true;
                                                        }
                                                    } else {
                                                        if icon_text_button(
                                                            ui,
                                                            palette,
                                                            ButtonKind::Subtle,
                                                            None,
                                                            if sf.big_endian { "BE" } else { "LE" },
                                                            vec2(34.0, CONTROL_HEIGHT),
                                                        )
                                                        .clicked()
                                                        {
                                                            sf.big_endian = !sf.big_endian;
                                                            changed = true;
                                                        }
                                                        ui.label(
                                                            RichText::new("×")
                                                                .size(11.0)
                                                                .color(palette.color32(idx::MUTED)),
                                                        );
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
                                                        .add_sized(
                                                            vec2(50.0, CONTROL_HEIGHT),
                                                            input::centered_text(&mut sf.unit)
                                                                .hint_text("单位"),
                                                        )
                                                        .changed()
                                                    {
                                                        changed = true;
                                                    }
                                                    if borderless_icon_btn(
                                                        ui,
                                                        palette,
                                                        IconId::Xmark,
                                                        20.0,
                                                        10.5,
                                                        "删除子字段",
                                                        false,
                                                        true,
                                                    )
                                                    .clicked()
                                                    {
                                                        del_sub = Some(si);
                                                    }
                                                });
                                                let rect = sub_row.response.rect;
                                                if state.focused_target == target {
                                                    ui.painter().rect_stroke(
                                                        rect.expand(2.0), 6,
                                                        Stroke::new(1.4, palette.color32(idx::ACCENT)),
                                                        egui::StrokeKind::Inside,
                                                    );
                                                }
                                                state.show_target(ui, palette, target, rect, pulse);
                                            }
                                            if let Some(di) = del_sub {
                                                f.sub_fields.remove(di);
                                                if matches!(state.focused_target, AnatomyTarget::SubField(fi, _) if fi == i) {
                                                    state.focused_target = AnatomyTarget::None;
                                                }
                                                changed = true;
                                            }
                                        });
                                }
                            });
                        state.show_target(
                            ui, palette, AnatomyTarget::Field(i), row.response.rect, pulse,
                        );
                    }
                });

            if (swap_pair.is_some() || remove_field_idx.is_some())
                && matches!(state.focused_target, AnatomyTarget::Field(_) | AnatomyTarget::SubField(_, _))
            {
                state.focused_target = AnatomyTarget::None;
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

fn draw_checksum_card(
    ui: &mut Ui,
    palette: &Palette52,
    tpl: &mut FrameTemplate,
    state: &TemplateStudioState,
) -> (bool, egui::Rect) {
    let mut changed = false;
    let is_focused = state.focused_target == AnatomyTarget::Checksum;
    let frame = if is_focused {
        palette
            .card_frame()
            .stroke(Stroke::new(1.4, palette.color32(idx::ACCENT)))
    } else {
        palette.card_frame()
    };
    let resp = frame
        .inner_margin(Margin {
            left: 14,
            right: 14,
            top: 11,
            bottom: 13,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
                paint_icon(
                    ui,
                    ir.center(),
                    14.5,
                    IconId::Check,
                    palette.color32(idx::MUTED),
                );
                ui.label(
                    RichText::new("校验规则")
                        .size(13.0)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );
                serialtool_ui::widgets::help_button(ui, palette, "校验规则", "切换校验算法时会自动匹配标准字节序。");
            });
            ui.add_space(9.0);

            let col_w = ((ui.available_width() - 20.0) / 3.0).max(120.0);
            let algo_labels: Vec<&str> = CHECKSUM_ALGOS.iter().map(|(_, l)| *l).collect();
            let scope_labels: Vec<&str> = CHECKSUM_SCOPES.iter().map(|(_, l)| *l).collect();
            let endian_labels = ["大端 (BE)", "小端 (LE)"];

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("校验算法")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                    let mut a_idx = CHECKSUM_ALGOS
                        .iter()
                        .position(|(k, _)| *k == tpl.checksum)
                        .unwrap_or(0);
                    if styled_combo(
                        ui,
                        palette,
                        "tpl_ck_algo",
                        algo_labels[a_idx],
                        "无校验",
                        &algo_labels,
                        &mut a_idx,
                        col_w,
                        30.0,
                        true,
                    ) {
                        let next_algo = CHECKSUM_ALGOS[a_idx].0;
                        tpl.checksum = next_algo.into();
                        // Match v1.8.5 auto-endian convention
                        tpl.checksum_big_endian = !matches!(next_algo, "crc16Modbus" | "crc32");
                        changed = true;
                    }
                });

                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("校验字节序")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                    let mut e_idx = if tpl.checksum_big_endian { 0 } else { 1 };
                    ui.add_enabled_ui(tpl.checksum != "none" && !tpl.checksum.is_empty(), |ui| {
                        if styled_combo(
                            ui,
                            palette,
                            "tpl_ck_endian",
                            endian_labels[e_idx],
                            "大端 (BE)",
                            &endian_labels,
                            &mut e_idx,
                            col_w,
                            30.0,
                            true,
                        ) {
                            tpl.checksum_big_endian = e_idx == 0;
                            changed = true;
                        }
                    });
                });

                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("校验覆盖范围")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                    let mut s_idx = match tpl.checksum_scope.as_str() {
                        "afterHeader" => 1,
                        "payload" | "payloadOnly" => 2,
                        _ => 0,
                    };
                    ui.add_enabled_ui(tpl.checksum != "none" && !tpl.checksum.is_empty(), |ui| {
                        if styled_combo(
                            ui,
                            palette,
                            "tpl_ck_scope",
                            scope_labels[s_idx],
                            "含帧头全部",
                            &scope_labels,
                            &mut s_idx,
                            col_w,
                            30.0,
                            true,
                        ) {
                            tpl.checksum_scope = CHECKSUM_SCOPES[s_idx].0.into();
                            changed = true;
                        }
                    });
                });
            });
        });
    (changed, resp.response.rect)
}

fn draw_test_bench_card(
    ui: &mut Ui,
    palette: &Palette52,
    tpl: &mut FrameTemplate,
    state: &mut TemplateStudioState,
) -> bool {
    let mut changed = false;
    let res: FrameTestResult = FrameTester::test(tpl, &state.test_input);

    palette
        .card_frame()
        .inner_margin(Margin {
            left: 14,
            right: 14,
            top: 11,
            bottom: 13,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Header: `IcoPlay` `实时报文测试台` + `[✓ 校验通过]` pill | right `载入示例帧`
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                paint_icon(
                    ui,
                    ir.center(),
                    14.0,
                    IconId::Play,
                    palette.color32(idx::MUTED),
                );
                ui.label(
                    RichText::new("报文测试")
                        .size(13.0)
                        .strong()
                        .color(palette.color32(idx::TEXT)),
                );
                serialtool_ui::widgets::help_button(ui, palette, "报文测试", "粘贴或编辑原始 HEX 报文，实时查看解析与校验结果。");

                // Vector-icon status badge (zero raw Unicode checkmark!)
                let (b_bg, b_fg, b_ico, b_txt) = if res.ok {
                    (
                        palette.color32(idx::OK_BG),
                        palette.ok_text_color(),
                        IconId::Check,
                        if res.checksum_ok == Some(true) {
                            format!("校验通过 ({})", res.actual_checksum_hex)
                        } else {
                            "解析通过".into()
                        },
                    )
                } else {
                    (
                        palette.color32(idx::DANGER_BG),
                        palette.color32(idx::ERR),
                        IconId::Warn,
                        res.error.clone(),
                    )
                };
                egui::Frame::new()
                    .fill(b_bg)
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(9, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let (cr, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                            paint_icon_stroke(ui, cr.center(), 11.5, b_ico, b_fg, 2.0);
                            ui.label(RichText::new(b_txt).size(11.5).strong().color(b_fg));
                        });
                    });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Tinted,
                        Some(IconId::Refresh),
                        "载入示例帧",
                        vec2(96.0, CONTROL_HEIGHT),
                    )
                    .on_hover_text("根据当前模板结构与校验算法载入规范示例帧")
                    .clicked()
                    {
                        state.test_input = if !tpl.sample_hex.trim().is_empty() {
                            tpl.sample_hex.clone()
                        } else {
                            FrameTester::build_sample_hex(tpl, None, None)
                        };
                    }
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        None,
                        "生成规范帧",
                        vec2(78.0, CONTROL_HEIGHT),
                    )
                    .clicked()
                    {
                        state.test_input = FrameTester::build_sample_hex(tpl, None, None);
                    }
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Ghost,
                        None,
                        "存为示例",
                        vec2(64.0, CONTROL_HEIGHT),
                    )
                    .clicked()
                    {
                        tpl.sample_hex = state.test_input.trim().to_owned();
                        state.status_hint = Some("已更新当前模板的规范示例帧".into());
                        changed = true;
                    }
                });
            });

            ui.add_space(8.0);
            ui.add_sized(
                vec2(ui.available_width(), 32.0),
                input::data_line(ui, &mut state.test_input)
                    .margin(Margin::symmetric(10, 6))
                    .hint_text("原始报文 HEX"),
            );

            ui.add_space(8.0);
            palette
                .subcard_frame()
                .inner_margin(Margin::symmetric(10, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if res.segments.is_empty() {
                        ui.label(
                            RichText::new(if res.ok {
                                "暂无解析结果"
                            } else {
                                &res.error
                            })
                            .size(12.0)
                            .color(palette.color32(idx::MUTED)),
                        );
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                            for seg in &res.segments {
                                let (bg, border, fg) = if seg.is_error {
                                    (
                                        palette.color32(idx::DANGER_BG),
                                        palette.color32(idx::ERR),
                                        palette.color32(idx::ERR),
                                    )
                                } else {
                                    anatomy_block_style(palette, &seg.kind)
                                };
                                egui::Frame::new()
                                    .fill(bg)
                                    .stroke(Stroke::new(0.9, border))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(9, 5))
                                    .show(ui, |ui| {
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "B{} · {}",
                                                    seg.offset, seg.label
                                                ))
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

                    if !res.sub_fields.is_empty() {
                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                            for sf in &res.sub_fields {
                                let val_disp = if sf.unit.is_empty() {
                                    sf.value_text.clone()
                                } else {
                                    format!("{} {}", sf.value_text, sf.unit)
                                };
                                egui::Frame::new()
                                    .fill(palette.color32(idx::PANEL))
                                    .stroke(Stroke::new(0.8, palette.color32(idx::SEPARATOR)))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::symmetric(9, 4))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0;
                                            ui.label(
                                                RichText::new(&sf.name)
                                                    .size(11.5)
                                                    .color(palette.color32(idx::MUTED)),
                                            );
                                            ui.label(
                                                RichText::new(val_disp)
                                                    .monospace()
                                                    .size(12.0)
                                                    .strong()
                                                    .color(palette.color32(idx::TINT_TEXT)),
                                            );
                                            ui.label(
                                                RichText::new(format!("({})", sf.raw_text))
                                                    .monospace()
                                                    .size(10.5)
                                                    .color(palette.color32(idx::MUTED)),
                                            );
                                        });
                                    });
                            }
                        });
                    }
                });
        });
    changed
}

fn format_byte_range(start: usize, len: usize) -> String {
    if len <= 1 {
        format!("B{start}")
    } else {
        format!("B{start}..{}", start + len - 1)
    }
}

fn checksum_byte_len(ck: &str) -> usize {
    match ck {
        "xor" | "sum8" | "crc8" => 1,
        "crc32" => 4,
        _ => 2,
    }
}

fn framing_short_badge(tpl: &FrameTemplate) -> String {
    match tpl.framing_mode.as_str() {
        "fixed" => "定长".into(),
        "footer" => {
            let ftr = tpl.footer.trim();
            if ftr.is_empty() {
                "帧尾".into()
            } else {
                format!("帧尾 {ftr}")
            }
        }
        "timeout" => format!("超时 {}ms", tpl.timeout_ms),
        _ => "长度域".into(),
    }
}

fn checksum_label(ck: &str) -> &'static str {
    CHECKSUM_ALGOS
        .iter()
        .find(|(k, _)| *k == ck)
        .map_or("无校验", |(_, l)| *l)
}



fn field_short_title(kind: &str) -> &'static str {
    match kind {
        "addr" => "地址",
        "cmd" => "功能码",
        "fixed" => "固定域",
        "length" => "字节数",
        "data" => "载荷数据",
        _ => "字段",
    }
}

/// Exact v1.8.5 `05_template.png` pastel color blocks (adapting cleanly to light & dark presets).
fn anatomy_block_style(palette: &Palette52, kind: &str) -> (Color32, Color32, Color32) {
    let dark = palette.is_dark_theme();
    match kind {
        "head" | "footer" => (
            palette.color32(idx::FILL),
            palette.color32(idx::CONTROL_BORDER),
            palette.color32(idx::TEXT),
        ),
        "cmd" => {
            if dark {
                (
                    Color32::from_rgb(0x2F, 0x22, 0x3D),
                    Color32::from_rgb(0x7C, 0x3A, 0xED),
                    Color32::from_rgb(0xC4, 0xB5, 0xFD),
                )
            } else {
                (
                    Color32::from_rgb(0xF5, 0xEE, 0xFF),
                    Color32::from_rgb(0xD8, 0xB4, 0xFE),
                    Color32::from_rgb(0x7E, 0x22, 0xCE),
                )
            }
        }
        "length" => (
            palette.color32(idx::TINT_BG),
            palette.color32(idx::ACCENT).linear_multiply(if dark { 0.8 } else { 0.45 }),
            palette.color32(idx::TINT_TEXT),
        ),
        "addr" | "fixed" => {
            if dark {
                (
                    Color32::from_rgb(0x1E, 0x30, 0x2C),
                    Color32::from_rgb(0x14, 0xB8, 0xA6),
                    Color32::from_rgb(0x5E, 0xEA, 0xD4),
                )
            } else {
                (
                    Color32::from_rgb(0xEC, 0xFD, 0xF5),
                    Color32::from_rgb(0x99, 0xF6, 0xE4),
                    Color32::from_rgb(0x0F, 0x76, 0x6E),
                )
            }
        }
        "data" => (
            palette.color32(idx::SUB_CARD),
            palette.color32(idx::CONTROL_BORDER),
            palette.color32(idx::TEXT),
        ),
        "checksum" => {
            if dark {
                (
                    Color32::from_rgb(0x3B, 0x2C, 0x1A),
                    Color32::from_rgb(0xD9, 0x77, 0x06),
                    Color32::from_rgb(0xFD, 0xBA, 0x74),
                )
            } else {
                (
                    Color32::from_rgb(0xFE, 0xF3, 0xE2),
                    Color32::from_rgb(0xF3, 0xC6, 0x8F),
                    Color32::from_rgb(0x9A, 0x4E, 0x0E),
                )
            }
        }
        _ => (
            palette.color32(idx::FILL),
            palette.color32(idx::SEPARATOR),
            palette.color32(idx::MUTED),
        ),
    }
}
