use super::*;
use egui::{Align2, Color32, Event, FontId, Pos2, Sense, Stroke};
use serialtool_ui::{paint_icon, pill_badge};
impl Reader {
    pub fn on_switch(&mut self, enter: bool) {
        self.focus_body = enter;
        self.focus_find = false;
        if let Some(e) = &mut self.editor {
            e.preedit.clear()
        }
    }
    pub fn show_status(&mut self, ctx: &Context, p: &Palette52) {
        if self.pending.is_none() && self.message.is_none() {
            return;
        }
        egui::Area::new(egui::Id::NULL.with("document-notice"))
            .anchor(Align2::LEFT_BOTTOM, vec2(15., -40.))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| self.notice(ui, p))
            });
    }

    fn notice(&mut self, ui: &mut Ui, p: &Palette52) {
        if self.message.is_none() && self.pending.is_none() {
            return;
        }
        ui.horizontal(|ui| {
            if let Some(job) = &self.pending {
                let progress = job.progress.load(Ordering::Relaxed);
                let label = match job.status {
                    Operation::Open | Operation::View => format!("打开并建立索引  {progress}%"),
                    Operation::Search => format!("全文查找  {progress}%"),
                    Operation::Save => "正在安全保存…".into(),
                    Operation::Copy => "准备复制…".into(),
                    Operation::Paste => format!("粘贴并建立索引  {progress}%"),
                };
                ui.colored_label(p.color32(idx::ACCENT), label);
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(120));
                if !self.saving() && ui.small_button("取消").clicked() {
                    self.pending = None;
                }
            } else if let Some(msg) = self.message {
                ui.colored_label(
                    p.color32(if msg == "已保存" {
                        idx::OK
                    } else {
                        idx::ERR
                    }),
                    msg,
                );
                if ui.small_button("关闭").clicked() {
                    self.message = None
                }
            }
        });
    }
    pub fn draw(&mut self, ui: &mut Ui, p: &Palette52, enabled: bool) {
        let ctx = ui.ctx().clone();
        self.area = Rect::NOTHING;
        if self.dirty() && self.message == Some("已保存") {
            self.message = None
        }
        let ready = enabled && !egui::Popup::is_any_open(&ctx);
        let mut choose = false;
        let mut debug = false;
        egui::Frame::new()
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                egui::Frame::new()
                    .fill(p.color32(idx::PANEL))
                    .corner_radius(13.)
                    .stroke(Stroke::new(1., p.color32(idx::BORDER)))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        ui.spacing_mut().item_spacing = vec2(7., 6.);
                        if self.editor.is_none() {
                            self.area = ui.available_rect_before_wrap().intersect(ui.clip_rect());
                            ui.horizontal(|ui| {
                                ui.strong("阅读");
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    debug =
                                        tinted_button(ui, p, "返回调试", vec2(76., 26.)).clicked();
                                });
                            });
                            ui.separator();
                            self.notice(ui, p);
                            let space = ui.available_height();
                            ui.vertical_centered(|ui| {
                                ui.add_space(((space - 210.) * 0.46).max(5.));
                                let (rect, _) =
                                    ui.allocate_exact_size(vec2(68., 68.), Sense::hover());
                                ui.painter().rect_filled(rect, 18., p.color32(idx::TINT_BG));
                                paint_icon(
                                    ui,
                                    rect.center(),
                                    34.,
                                    IconId::Folder,
                                    p.color32(idx::ACCENT),
                                );
                                ui.add_space(7.);
                                ui.label(
                                    RichText::new("将日志或数据文件拖到这里").size(18.).strong(),
                                );
                                ui.label(
                                    RichText::new("TXT   ·   LOG   ·   DAT   ·   BIN   ·   HEX")
                                        .size(13.)
                                        .color(p.color32(idx::MUTED)),
                                );
                                ui.add_space(7.);
                                choose = icon_text_button(
                                    ui,
                                    p,
                                    ButtonKind::Primary,
                                    Some(IconId::Folder),
                                    "打开文件",
                                    vec2(128., 34.),
                                )
                                .clicked();
                                ui.add_space(6.);
                                ui.weak("可直接编辑文本与字节，保存后才会写入文件");
                            });
                        } else {
                            let mut save = None;
                            let mut close = false;
                            let mut change = None;
                            let mut find = None;
                            let mut undo = None;
                            let busy = self.busy();
                            if ready && !busy {
                                ctx.input_mut(|i| {
                                    if i.consume_key(
                                        egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
                                        Key::S,
                                    ) {
                                        save = Some(true)
                                    }
                                    if i.consume_key(egui::Modifiers::CTRL, Key::S) {
                                        save = Some(false)
                                    }
                                    if i.consume_key(egui::Modifiers::CTRL, Key::F) {
                                        self.find = true;
                                        self.focus_find = true;
                                    }
                                    if i.consume_key(egui::Modifiers::CTRL, Key::W) {
                                        close = true
                                    }
                                });
                            }
                            let dirty = self.dirty();
                            let ed = self.editor.as_ref().unwrap();
                            let name = ed.origin.name();
                            let doc = ed.doc();
                            let size = doc.bytes.len;
                            let hex = doc.hex;
                            let codec = doc.codec;
                            let readonly = ed.origin.readonly;
                            let checksum = ed
                                .origin
                                .path
                                .extension()
                                .is_some_and(|s| s.eq_ignore_ascii_case("hex"));
                            let can_undo = ed.can_undo();
                            let can_redo = ed.can_redo();
                            ui.horizontal(|ui| {
                                let (rect, _) =
                                    ui.allocate_exact_size(vec2(20., 25.), Sense::hover());
                                paint_icon(
                                    ui,
                                    rect.center(),
                                    18.,
                                    IconId::Edit,
                                    p.color32(idx::ACCENT),
                                );
                                let title_width = (ui.available_width() - 605.).clamp(80., 440.);
                                ui.scope(|ui| {
                                    ui.set_max_width(title_width);
                                    ui.add(
                                        egui::Label::new(RichText::new(&name).size(15.).strong())
                                            .truncate(),
                                    )
                                    .on_hover_text(&name);
                                });
                                if dirty {
                                    pill_badge(
                                        ui,
                                        "未保存",
                                        p.color32(idx::WARN_BG),
                                        p.color32(idx::WARN),
                                    );
                                } else if readonly {
                                    ui.label("只读文件 · 可另存");
                                } else {
                                    ui.weak("可编辑");
                                };
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    debug =
                                        tinted_button(ui, p, "返回调试", vec2(76., 28.)).clicked();
                                    ui.separator();
                                    ui.add_enabled_ui(!busy, |ui| {
                                        close = close
                                            || borderless_icon_btn(
                                                ui,
                                                p,
                                                IconId::Xmark,
                                                28.,
                                                14.,
                                                "关闭文件  Ctrl+W",
                                                false,
                                                false,
                                            )
                                            .clicked();
                                        choose = icon_text_button(
                                            ui,
                                            p,
                                            ButtonKind::Ghost,
                                            Some(IconId::Folder),
                                            "更换文件",
                                            vec2(88., 28.),
                                        )
                                        .clicked();
                                        if icon_text_button(
                                            ui,
                                            p,
                                            ButtonKind::Ghost,
                                            Some(IconId::Export),
                                            "另存为",
                                            vec2(78., 28.),
                                        )
                                        .on_hover_text("Ctrl+Shift+S")
                                        .clicked()
                                        {
                                            save = Some(true)
                                        }
                                        if icon_text_button(
                                            ui,
                                            p,
                                            ButtonKind::Primary,
                                            Some(IconId::Save),
                                            "保存",
                                            vec2(74., 28.),
                                        )
                                        .on_hover_text("Ctrl+S")
                                        .clicked()
                                        {
                                            save = Some(false)
                                        }
                                    });
                                });
                            });
                            ui.separator();
                            ui.add_enabled_ui(!busy, |ui| {
                                ui.horizontal(|ui| {
                                    let mut fmt = usize::from(hex);
                                    if segmented_control(
                                        ui,
                                        p,
                                        "document_format",
                                        &["文本", "HEX"],
                                        &mut fmt,
                                        26.,
                                        52.,
                                    ) {
                                        change = Some((fmt == 1, codec))
                                    }
                                    if !hex {
                                        let mut next = codec;
                                        egui::ComboBox::from_id_salt("document_encoding")
                                            .width(94.)
                                            .selected_text(CODECS[codec].name())
                                            .show_ui(ui, |ui| {
                                                for (i, enc) in CODECS.iter().enumerate() {
                                                    ui.selectable_value(&mut next, i, enc.name());
                                                }
                                            })
                                            .response
                                            .on_hover_text("按指定编码解释字节，不转码");
                                        if next != codec {
                                            change = Some((false, next))
                                        }
                                    }
                                    ui.separator();
                                    if ui
                                        .add_enabled(
                                            can_undo,
                                            egui::Button::new("撤销").frame(false),
                                        )
                                        .on_hover_text("Ctrl+Z")
                                        .clicked()
                                    {
                                        undo = Some(false)
                                    }
                                    if ui
                                        .add_enabled(
                                            can_redo,
                                            egui::Button::new("重做").frame(false),
                                        )
                                        .on_hover_text("Ctrl+Y")
                                        .clicked()
                                    {
                                        undo = Some(true)
                                    }
                                    ui.separator();
                                    if ui.button("开头").on_hover_text("Ctrl+Home").clicked() {
                                        let ed = self.editor.as_mut().unwrap();
                                        ed.move_to(ed.doc().start, false);
                                        self.focus_body = true;
                                    }
                                    if ui.button("末尾").on_hover_text("Ctrl+End").clicked() {
                                        self.editor.as_mut().unwrap().move_to(size, false);
                                        self.focus_body = true;
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if icon_text_button(
                                            ui,
                                            p,
                                            ButtonKind::Ghost,
                                            Some(IconId::Search),
                                            "查找",
                                            vec2(70., 26.),
                                        )
                                        .on_hover_text("Ctrl+F")
                                        .clicked()
                                        {
                                            self.find = !self.find;
                                            self.focus_find = self.find;
                                            self.focus_body = !self.find
                                        }
                                        ui.weak(format!("{size} B"));
                                    });
                                });
                                if self.find {
                                    ui.horizontal(|ui| {
                                        let res = ui.add(
                                            egui::TextEdit::singleline(&mut self.query)
                                                .id_salt("doc-query")
                                                .desired_width(
                                                    (ui.available_width() - 205.).max(90.),
                                                )
                                                .hint_text(if hex {
                                                    "输入 HEX 字节，例如 AA 55"
                                                } else {
                                                    "全文查找，区分大小写"
                                                }),
                                        );
                                        if self.focus_find {
                                            res.request_focus();
                                            self.focus_find = false;
                                            self.focus_body = false
                                        }
                                        if res.changed() {
                                            self.editor.as_mut().unwrap().hit = None;
                                            self.message = None;
                                        }
                                        if (res.lost_focus() || ui.memory(|m| m.has_focus(res.id)))
                                            && ui.input(|i| i.key_pressed(Key::Enter))
                                        {
                                            find = Some(ui.input(|i| i.modifiers.shift))
                                        }
                                        if ui.button("上一处").clicked() {
                                            find = Some(true)
                                        }
                                        if ui.button("下一处").clicked() {
                                            find = Some(false)
                                        }
                                        if borderless_icon_btn(
                                            ui,
                                            p,
                                            IconId::Xmark,
                                            24.,
                                            12.,
                                            "关闭查找",
                                            false,
                                            false,
                                        )
                                        .clicked()
                                        {
                                            self.find = false;
                                            self.focus_body = true;
                                        }
                                    });
                                }
                            });
                            self.notice(ui, p);
                            ui.separator();
                            if let Some(redo) = undo {
                                self.editor.as_mut().unwrap().undo(redo);
                                self.focus_body = true;
                            }
                            if let Some((hex, codec)) = change {
                                self.change_view(&ctx, hex, codec)
                            } else if let Some(back) = find {
                                self.search(&ctx, back)
                            } else if let Some(as_new) = save {
                                self.save(&ctx, as_new, None)
                            }
                            let h = (ui.available_height() - 41.).max(40.);
                            let (rect, _) = ui
                                .allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                            self.area = rect.intersect(ui.clip_rect());
                            let input = ready && !self.busy() && !egui::Popup::is_any_open(&ctx);
                            if let Err(e) = self.canvas(ui, p, rect, input) {
                                ctx.request_repaint();
                                self.message = Some(e)
                            }
                            ui.separator();
                            let ed = self.editor.as_ref().unwrap();
                            ui.horizontal(|ui| {
                                let sel = ed.selection();
                                ui.label(
                                    RichText::new(format!("偏移  {:08X}", ed.cursor()))
                                        .monospace()
                                        .size(12.),
                                );
                                if !sel.is_empty() {
                                    ui.weak(format!("已选 {} B", sel.end - sel.start));
                                }
                                if let Some(hi) = ed.high {
                                    ui.colored_label(
                                        p.color32(idx::WARN),
                                        format!("{hi:X}_  等待第二位，Esc 取消"),
                                    );
                                } else if hex {
                                    ui.weak("输入两位 HEX 覆盖字节 · Delete 删除 · ASCII 仅展示");
                                } else {
                                    ui.weak(if checksum {
                                        "原文编辑 · Intel HEX 校验和不会自动更新"
                                    } else {
                                        "直接输入编辑 · Ctrl+F 查找 · Ctrl+S 保存"
                                    });
                                }
                                if ui.available_width() > 235. {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.weak("独立文档 · 实时会话继续运行");
                                    });
                                }
                            });
                            if close {
                                self.request(&ctx, Intent::Close)
                            }
                        }
                    });
            });
        if ready && ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, Key::O)) {
            choose = true
        }
        if choose {
            self.open(&ctx, None)
        }
        if debug {
            self.action = Some(Action::Debug);
            ctx.request_repaint();
        }
    }

    fn canvas(&mut self, ui: &mut Ui, p: &Palette52, rect: Rect, input: bool) -> Result<()> {
        let ctx = ui.ctx().clone();
        let clip = rect
            .with_max_x(rect.right() - 14.)
            .with_max_y(rect.bottom() - 12.);
        let response = ui.interact(
            clip,
            ui.scope_id().with("document_input"),
            Sense::click_and_drag(),
        );
        if input && (self.focus_body || response.clicked() || response.drag_started()) {
            response.request_focus();
            self.focus_body = false;
        }
        let size = p.effective_font_size();
        let font = FontId::monospace(size);
        let line_h = size + 7.;
        let rows = (clip.height() / line_h).max(1.);
        let visible = rows.floor() as u64;
        // Match egui TextEdit: dispatch only events delivered to the focused
        // widget. A native dialog can change the viewport focus between frames.
        let focused = input && ui.memory(|m| m.has_focus(response.id));
        if focused {
            ctx.memory_mut(|m| {
                m.set_focus_lock_filter(
                    response.id,
                    egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: false,
                    },
                )
            });
            for event in ui.input(|i| i.events.clone()) {
                match event {
                    Event::Cut => self.copy(&ctx, true),
                    Event::Copy => self.copy(&ctx, false),
                    Event::Paste(text) if text.len() > 256 * 1024 => self.paste_large(&ctx, text),
                    e => {
                        self.editor.as_mut().unwrap().event(e, visible)?;
                    }
                }
                if self.busy() {
                    break;
                }
            }
        }
        let mut command = None;
        response.context_menu(|ui| {
            for (index, label) in ["复制选区", "剪切选区", "全选文档", "撤销", "重做"]
                .iter()
                .enumerate()
            {
                if ui.button(*label).clicked() {
                    command = Some(index);
                    ui.close()
                }
            }
        });
        if let Some(cmd) = command
            && !self.busy()
        {
            match cmd {
                0 | 1 => self.copy(&ctx, cmd == 1),
                2 => self.editor.as_mut().unwrap().select_all(),
                _ => self.editor.as_mut().unwrap().undo(cmd == 4),
            }
            self.focus_body = true;
        }
        let ed = self.editor.as_mut().unwrap();
        let hex = ed.doc().hex;
        let offset_width = if hex {
            format!("{:08X}", ed.doc().bytes.len).len()
        } else {
            ed.doc().rows.to_string().len().max(3)
        };
        let char_w = ui
            .painter()
            .layout_no_wrap("0".to_owned(), font.clone(), Color32::WHITE)
            .size()
            .x;
        let margin = offset_width as f32 * char_w + 28.;
        let text_area = clip.with_min_x(clip.left() + margin);
        let max_top = (ed.doc().rows as f64 - rows as f64).max(0.);
        if response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::Text);
            let delta = ui.input(|i| i.smooth_scroll_delta);
            if delta != egui::Vec2::ZERO {
                ed.top -= f64::from(delta.y / line_h);
                ed.left -= delta.x;
                ed.reveal = false;
            }
        }
        let show_cursor = ed.reveal;
        if ed.reveal {
            let row = ed.doc().row_of(ed.cursor())? as f64;
            if row < ed.top {
                ed.top = row
            } else if row + 1. > ed.top + rows as f64 {
                ed.top = (row + 1. - rows as f64).ceil()
            }
            ed.reveal = false;
        }
        ed.top = ed.top.clamp(0., max_top);
        let paint = ui.painter_at(clip);
        if max_top > 0. {
            let track = rect.with_min_x(clip.right() + 2.).with_max_y(clip.bottom());
            let thumb =
                (track.height() * rows / ed.doc().rows as f32).clamp(20., track.height().max(20.));
            let travel = (track.height() - thumb).max(1.);
            let top = track.top() + travel * (ed.top / max_top) as f32;
            let bar = ui.interact(
                track,
                ui.scope_id().with("reader-scroll"),
                Sense::click_and_drag(),
            );
            if input
                && bar.is_pointer_button_down_on()
                && let Some(pos) = bar.interact_pointer_pos()
            {
                let anchor = *ed.wheel_anchor.get_or_insert_with(|| {
                    let y = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos).y - top;
                    if (0.0..=thumb).contains(&y) {
                        y
                    } else {
                        thumb * 0.5
                    }
                });
                ed.top = (f64::from((pos.y - track.top() - anchor) / travel) * max_top)
                    .clamp(0., max_top);
                response.request_focus();
            } else {
                ed.wheel_anchor = None
            }
            let top = track.top() + travel * (ed.top / max_top) as f32;
            ui.painter().rect_filled(track, 5., p.color32(idx::FILL));
            ui.painter().rect_filled(
                Rect::from_min_size(
                    egui::pos2(track.left() + 1., top),
                    vec2(track.width() - 2., thumb),
                ),
                5.,
                p.color32(if bar.hovered() {
                    idx::ACCENT
                } else {
                    idx::MUTED
                }),
            );
        }
        if input
            && response.dragged()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let outside = pos.y - pos.y.clamp(clip.top(), clip.bottom());
            if outside != 0. {
                ed.top = (ed.top + f64::from(outside / line_h).clamp(-4., 4.)).clamp(0., max_top);
                ctx.request_repaint();
            }
        }
        let first = ed.top.floor() as u64;
        let y0 = clip.top() - ed.top.fract() as f32 * line_h;
        let count = visible as usize + 2;
        let mut width = 0f32;
        let cursor = ed.cursor();
        let mut reveal_x = None;
        let mut invalid = false;
        let mut galleys = Vec::new();
        for line in ed.visible(first, count)? {
            let g = paint.layout_no_wrap(line.text.clone(), font.clone(), p.color32(idx::TEXT));
            width = width.max(g.size().x + 10.);
            invalid |= line.invalid;
            if show_cursor && cursor >= line.start && cursor <= line.end {
                reveal_x = Some(x_at(&g, line.column(cursor), hex))
            }
            galleys.push(g)
        }
        let max_left = (width - text_area.width()).max(0.);
        if let Some(x) = reveal_x {
            if x < ed.left {
                ed.left = x
            }
            if x > ed.left + text_area.width() - 16. {
                ed.left = x - text_area.width() + 16.
            }
        }
        ed.left = ed.left.clamp(0., max_left);
        if max_left > 0. {
            let track = Rect::from_min_max(
                egui::pos2(text_area.left(), clip.bottom() + 2.),
                egui::pos2(text_area.right(), rect.bottom()),
            );
            let thumb = (track.width() * track.width() / width).max(24.);
            let travel = (track.width() - thumb).max(1.);
            let bar = ui.interact(
                track,
                ui.scope_id().with("reader-x"),
                Sense::click_and_drag(),
            );
            if input && bar.dragged() {
                ed.left = (ed.left + bar.drag_delta().x * max_left / travel).clamp(0., max_left);
            }
            if input
                && bar.clicked()
                && let Some(pos) = bar.interact_pointer_pos()
            {
                ed.left =
                    ((pos.x - track.left() - thumb * 0.5) * max_left / travel).clamp(0., max_left)
            }
            ui.painter().rect_filled(track, 4., p.color32(idx::FILL));
            ui.painter().rect_filled(
                Rect::from_min_size(
                    track.min + vec2(ed.left / max_left * travel, 1.),
                    vec2(thumb, track.height() - 2.),
                ),
                4.,
                p.color32(idx::MUTED),
            );
        }
        let x = text_area.left() - ed.left;
        if input
            && (response.clicked()
                || response.dragged()
                || response.drag_stopped()
                || response.is_pointer_button_down_on())
            && let Some(pos) = response.interact_pointer_pos()
        {
            let lines = ed.visible(first, count)?;
            let hit = |pos: Pos2| {
                let ri = (((pos.y - y0) / line_h).floor().max(0.) as usize).min(lines.len() - 1);
                let line = &lines[ri];
                let col = galleys[ri].cursor_from_pos(vec2(pos.x - x, 2.)).index.0;
                let col = if hex {
                    if col >= 49 { col - 49 } else { (col + 1) / 3 }
                } else {
                    col
                };
                line.at(col)
            };
            let origin = if response.drag_started() {
                ui.input(|i| i.pointer.press_origin()).map(hit)
            } else {
                None
            };
            let dest = hit(pos);
            let shift = ui.input(|i| i.modifiers.shift);
            if let Some(from) = origin
                && !shift
            {
                ed.move_to(from, false)
            }
            ed.move_to(dest, shift || response.dragged() || response.drag_stopped());
            ed.reveal = false;
        }
        let cursor = ed.cursor();
        let selection = ed.selection();
        let marked = ed.hit.is_some();
        let end = ed.doc().bytes.len;
        let cursor_row = if hex {
            Some((cursor / 16).min(ed.doc().rows - 1))
        } else {
            None
        };
        let painter = ui.painter_at(text_area);
        let mut caret = None;
        for (i, line) in ed.visible(first, count)?.iter().enumerate() {
            let y = y0 + i as f32 * line_h;
            let g = &galleys[i];
            let num = first + i as u64;
            let active = cursor_row.map_or_else(
                || {
                    cursor >= line.start
                        && (cursor < line.next || cursor == end && line.end == cursor)
                },
                |r| num == r,
            );
            if active && focused {
                paint.rect_filled(
                    Rect::from_min_size(egui::pos2(clip.left(), y), vec2(clip.width(), line_h)),
                    0.,
                    p.color32(idx::HOVER),
                );
            }
            paint.text(
                egui::pos2(text_area.left() - 15., y + line_h * 0.5),
                Align2::RIGHT_CENTER,
                if hex {
                    format!("{:08X}", line.start)
                } else {
                    (num + 1).to_string()
                },
                FontId::monospace(size - 1.),
                p.color32(if active { idx::ACCENT } else { idx::MUTED }),
            );
            if !selection.is_empty() && selection.start < line.next && selection.end > line.start {
                let lo = x + x_at(g, line.column(selection.start), hex);
                let hi = if !hex && selection.end > line.end {
                    x + g.size().x + char_w
                } else {
                    x + x_at(g, line.column(selection.end), hex)
                };
                painter.rect_filled(
                    Rect::from_min_max(egui::pos2(lo, y), egui::pos2(hi.max(lo + 2.), y + line_h)),
                    2.,
                    p.color32(if marked {
                        idx::FIND_CURRENT_BG
                    } else {
                        idx::SELECTED
                    }),
                );
            }
            painter.galley(
                egui::pos2(x, y + (line_h - g.size().y) * 0.5),
                g.clone(),
                p.color32(idx::TEXT),
            );
            if active && focused {
                let cx = x + x_at(g, line.column(cursor), hex);
                caret = Some(Rect::from_min_size(
                    egui::pos2(cx, y + 1.),
                    vec2(1.5, line_h - 2.),
                ));
            }
        }
        if let Some(caret) = caret {
            painter.rect_filled(caret, 0., p.color32(idx::ACCENT));
            if !hex {
                if !ed.preedit.is_empty() {
                    let g = paint.layout_no_wrap(ed.preedit.clone(), font, p.color32(idx::TEXT));
                    painter.rect_filled(
                        Rect::from_min_size(caret.min, g.size()),
                        0.,
                        p.color32(idx::TINT_BG),
                    );
                    painter.galley(caret.min, g, p.color32(idx::TEXT));
                }
                ctx.output_mut(|o| {
                    o.ime = Some(egui::output::IMEOutput {
                        rect: clip,
                        cursor_rect: caret,
                        purpose: Default::default(),
                        should_interrupt_composition: false,
                    })
                });
            }
        }
        if invalid {
            paint.text(
                clip.right_top(),
                Align2::RIGHT_TOP,
                "存在无效编码 · 原字节保留",
                FontId::proportional(12.),
                p.color32(idx::WARN),
            );
        }
        Ok(())
    }
}
fn x_at(g: &egui::Galley, col: usize, hex: bool) -> f32 {
    g.pos_from_cursor(egui::text::CCursor::new(if hex { col * 3 } else { col }))
        .left()
}
