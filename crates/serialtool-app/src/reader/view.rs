use super::*;
use egui::{Align2, Color32, Event, FontId, Pos2, Sense, Stroke};
use serialtool_ui::{paint_icon, pill_badge};
impl Reader {
    pub fn on_switch(&mut self, enter: bool) {
        self.focus_body = enter && self.jump_line.is_none();
        if enter && let Some(jump) = &mut self.jump_line {
            jump.focus = true;
        }
        self.focus_find = false;
        self.popup = false;
        self.tools.focus_filter = false;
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
                    Operation::Scan => format!("全文查找  {progress}%"),
                    Operation::Save => "正在安全保存…".into(),
                    Operation::Copy => "准备复制…".into(),
                    Operation::Paste => format!("粘贴并建立索引  {progress}%"),
                };
                ui.colored_label(p.color32(idx::ACCENT), label);
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(120));
                if !self.saving()
                    && icon_text_button(ui, p, ButtonKind::Ghost, None, "取消", vec2(42., 24.))
                        .clicked()
                {
                    self.pending = None;
                }
            } else if let Some(msg) = self.message {
                ui.colored_label(
                    p.color32(match msg {
                        "已保存" => idx::OK,
                        REVEALED_LINE => idx::TINT_TEXT,
                        _ => idx::ERR,
                    }),
                    msg,
                );
                if borderless_icon_btn(ui, p, IconId::Xmark, 24., 12., "关闭提示", false, false)
                    .clicked()
                {
                    self.message = None
                }
            }
        });
    }
    pub fn draw(&mut self, ui: &mut Ui, p: &Palette52, enabled: bool) {
        let ctx = ui.ctx().clone();
        self.area = Rect::NOTHING;
        self.find_rect = Rect::NOTHING;
        if self.dirty() && self.message == Some("已保存") {
            self.message = None
        }
        let ready = enabled && !self.popup && !egui::Popup::is_any_open(&ctx);
        self.popup = false;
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
                                .on_hover_text(Command::Open.hint(&ctx))
                                .clicked();
                                ui.add_space(6.);
                                ui.weak("默认只读 · 启用编辑后可修改文本与字节");
                            });
                        } else {
                            let mut save = None;
                            let mut close = false;
                            let mut toggle = false;
                            let mut change = None;
                            let mut find = None;
                            let mut undo = None;
                            let busy = self.pending.is_some() || !enabled;
                            let ed = self.editor.as_ref().unwrap();
                            let editing = ed.editing;
                            let can_edit = ed.editable() && !self.tools.only();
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
                            let can_undo = can_edit && ed.can_undo();
                            let can_redo = can_edit && ed.can_redo();
                            let dirty = ed.dirty();
                            if ready && !busy {
                                if editing && Command::SaveAs.take(&ctx) {
                                    save = Some(true)
                                } else if editing && Command::Save.take(&ctx) {
                                    save = Some(false)
                                }
                                if Command::GoTo.take(&ctx) {
                                    self.open_jump();
                                } else if Command::Find.take(&ctx) {
                                    self.open_find(true);
                                }
                                close = Command::Close.take(&ctx);
                                if Command::Previous.take(&ctx) {
                                    find = Some(true)
                                } else if Command::Next.take(&ctx) {
                                    find = Some(false)
                                }
                                if find.is_some() && !self.find {
                                    self.open_find(false)
                                }
                            }
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.;
                                let (rect, _) =
                                    ui.allocate_exact_size(vec2(20., 28.), Sense::hover());
                                paint_icon(
                                    ui,
                                    rect.center(),
                                    16.,
                                    if editing { IconId::Edit } else { IconId::Lock },
                                    p.color32(idx::ACCENT),
                                );
                                let title_width = (ui.available_width()
                                    - if editing { 665. } else { 485. })
                                .clamp(80., 460.);
                                ui.scope(|ui| {
                                    ui.set_max_width(title_width);
                                    ui.add(
                                        egui::Label::new(RichText::new(&name).size(14.).strong())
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
                                    )
                                } else if editing {
                                    pill_badge(
                                        ui,
                                        if self.tools.only() {
                                            "仅看匹配"
                                        } else {
                                            "编辑中"
                                        },
                                        p.color32(idx::TINT_BG),
                                        p.color32(idx::TINT_TEXT),
                                    )
                                } else {
                                    pill_badge(
                                        ui,
                                        "只读",
                                        p.color32(idx::FILL),
                                        p.color32(idx::MUTED),
                                    )
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    debug =
                                        tinted_button(ui, p, "返回调试", vec2(80., 28.)).clicked();
                                    ui.separator();
                                    ui.add_enabled_ui(!busy, |ui| {
                                        close |= borderless_icon_btn(
                                            ui,
                                            p,
                                            IconId::Xmark,
                                            28.,
                                            14.,
                                            &format!("关闭文件  {}", Command::Close.hint(&ctx)),
                                            false,
                                            true,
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
                                        .on_hover_text(Command::Open.hint(&ctx))
                                        .clicked();
                                        if editing {
                                            toggle = icon_text_button(
                                                ui,
                                                p,
                                                ButtonKind::Subtle,
                                                Some(IconId::Lock),
                                                "切回只读",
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
                                            .on_hover_text(format!("{} · 保存完整文档", Command::SaveAs.hint(&ctx)))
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
                                            .on_hover_text(format!("{} · 保存完整文档", Command::Save.hint(&ctx)))
                                            .clicked()
                                            {
                                                save = Some(false)
                                            }
                                        } else {
                                            toggle = icon_text_button(
                                                ui,
                                                p,
                                                ButtonKind::Primary,
                                                Some(IconId::Edit),
                                                "启用编辑",
                                                vec2(96., 28.),
                                            )
                                            .on_hover_text("仅允许当前文档修改")
                                            .clicked();
                                        }
                                    });
                                });
                            });
                            if toggle {
                                if editing {
                                    self.request(&ctx, Intent::Lock)
                                } else {
                                    self.editor.as_mut().unwrap().enable();
                                    if self.tools.only() {
                                        self.original()
                                    }
                                    self.focus_body = true;
                                }
                            }
                            ui.separator();
                            ui.add_enabled_ui(!busy, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.;
                                    let mut fmt = usize::from(hex);
                                    if segmented_control(
                                        ui,
                                        p,
                                        "document_format",
                                        &["文本", "HEX"],
                                        &mut fmt,
                                        28.,
                                        52.,
                                    ) {
                                        change = Some((fmt == 1, codec))
                                    }
                                    if !hex {
                                        let mut next = codec;
                                        if tools::combo(
                                            ui,
                                            p,
                                            "document_encoding",
                                            &CODECS.map(|enc| enc.name()),
                                            &mut next,
                                            109.,
                                            &mut self.popup,
                                        ) {
                                            change = Some((false, next))
                                        }
                                    }
                                    ui.separator();
                                    if editing {
                                        for (redo, allowed, label, tip) in [
                                            (false, can_undo, "撤销", "Ctrl+Z"),
                                            (true, can_redo, "重做", "Ctrl+Y"),
                                        ] {
                                            if ui
                                                .add_enabled_ui(allowed, |ui| {
                                                    icon_text_button(
                                                        ui,
                                                        p,
                                                        ButtonKind::Ghost,
                                                        None,
                                                        label,
                                                        vec2(44., 26.),
                                                    )
                                                    .on_hover_text(tip)
                                                    .clicked()
                                                })
                                                .inner
                                            {
                                                undo = Some(redo)
                                            }
                                        }
                                        ui.separator();
                                    }
                                    for (end, label, tip) in
                                        [(false, "开头", "Ctrl+Home"), (true, "末尾", "Ctrl+End")]
                                    {
                                        if icon_text_button(
                                            ui,
                                            p,
                                            ButtonKind::Subtle,
                                            None,
                                            label,
                                            vec2(46., 26.),
                                        )
                                        .on_hover_text(tip)
                                        .clicked()
                                        {
                                            if let Err(msg) =
                                                self.editor.as_mut().unwrap().move_edge(end, false)
                                            {
                                                self.message = Some(msg)
                                            }
                                            self.focus_body = true;
                                        }
                                    }
                                    let jump_kind = if self.jump_line.is_some() {
                                        ButtonKind::Tinted
                                    } else {
                                        ButtonKind::Subtle
                                    };
                                    if icon_text_button(ui, p, jump_kind, None, "跳行", vec2(46., 26.))
                                        .on_hover_text(format!("跳转到行  {}", Command::GoTo.hint(&ctx)))
                                        .clicked()
                                    {
                                        if self.jump_line.take().is_some() {
                                            self.focus_body = true;
                                        } else {
                                            self.open_jump();
                                        }
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let toggle = |ui: &mut Ui, on, icon, label| {
                                            icon_text_button(
                                                ui,
                                                p,
                                                if on {
                                                    ButtonKind::Tinted
                                                } else {
                                                    ButtonKind::Ghost
                                                },
                                                Some(icon),
                                                label,
                                                vec2(70., 28.),
                                            )
                                        };
                                        if toggle(ui, self.find, IconId::Search, "查找")
                                            .on_hover_text(format!("{} · {} / {}", Command::Find.hint(&ctx), Command::Next.hint(&ctx), Command::Previous.hint(&ctx)))
                                            .clicked()
                                        {
                                            if self.find {
                                                self.close_find();
                                            } else {
                                                self.open_find(true)
                                            }
                                        }
                                        if toggle(
                                            ui,
                                            self.tools.filter_open,
                                            IconId::Filter,
                                            "过滤",
                                        )
                                        .on_hover_text("按实际行或原始字节过滤")
                                        .clicked()
                                        {
                                            if self.tools.filter_open {
                                                self.close_filter();
                                                self.focus_body = true
                                            } else {
                                                self.tools.filter_open = true;
                                                self.tools.focus_filter = true;
                                                self.focus_body = false
                                            }
                                        }
                                        let size_label = format!("{size} 字节");
                                        ui.add(egui::Label::new(RichText::new(&size_label).weak()).truncate())
                                            .on_hover_text(size_label);
                                    });
                                });
                                self.filter_ui(ui, p, hex);
                                self.jump_ui(ui, p, ready && !busy);
                            });
                            self.notice(ui, p);
                            ui.separator();
                            if let Some(redo) = undo {
                                self.editor.as_mut().unwrap().undo(redo);
                                self.focus_body = true;
                                self.sync_scan(&ctx);
                            }
                            if let Some((hex, codec)) = change {
                                self.change_view(&ctx, hex, codec)
                            } else if let Some(as_new) = save {
                                self.save(&ctx, as_new, None)
                            }
                            let h = (ui.available_height() - 41.).max(40.);
                            let (rect, _) = ui
                                .allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                            self.area = rect.intersect(ui.clip_rect());
                            if self.find && !busy && !self.modal() && !egui::Popup::is_any_open(&ctx) {
                                self.floating_find(&ctx, p, hex, find);
                            }
                            let input = ready
                                && self.pending.is_none()
                                && !self.popup
                                && !self.modal()
                                && !egui::Popup::is_any_open(&ctx);
                            if let Err(e) = self.canvas(ui, p, rect, input) {
                                ctx.request_repaint();
                                self.message = Some(e)
                            }
                            self.sync_scan(&ctx);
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
                                    ui.weak(format!("已选 {} 字节", sel.end - sel.start));
                                }
                                let find_key = Command::Find.hint(&ctx);
                                let jump_key = Command::GoTo.hint(&ctx);
                                let next_key = Command::Next.hint(&ctx);
                                let save_key = Command::Save.hint(&ctx);
                                let hint = |ui: &mut Ui, label: String| {
                                    ui.add(egui::Label::new(RichText::new(&label).weak()).truncate())
                                        .on_hover_text(label);
                                };
                                if let Some(hi) = ed.high {
                                    ui.colored_label(
                                        p.color32(idx::WARN),
                                        format!("{hi:X}_  等待第二位，Esc 取消"),
                                    );
                                } else if self.tools.only() {
                                    hint(ui, if ed.editing {
                                        "仅看匹配 · 定位原文后可编辑 · 保存完整文档".into()
                                    } else {
                                        format!("只读 · 仅看匹配 · {find_key} 查找 · {jump_key} 跳行")
                                    });
                                } else if !ed.editing {
                                    hint(ui, if hex {
                                        format!("只读 · {find_key} 查找原始字节 · {jump_key} 跳行")
                                    } else if checksum {
                                        "只读 · Intel HEX 原文 · 不自动更新校验和".into()
                                    } else {
                                        format!("只读 · {find_key} 查找 · {next_key} 下一处 · {jump_key} 跳行")
                                    });
                                } else if readonly {
                                    ui.weak("源文件只读 · 请另存为");
                                } else if hex {
                                    ui.weak("输入两位 HEX 覆盖字节 · Delete 删除 · ASCII 仅展示");
                                } else {
                                    hint(ui, if checksum {
                                        "原文编辑 · Intel HEX 校验和不会自动更新".into()
                                    } else {
                                        format!("直接输入编辑 · {find_key} 查找 · {jump_key} 跳行 · {save_key} 保存")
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
        if ready && self.pending.is_none() && Command::Open.take(&ctx) {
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
        let over_find = ui.input(|i| {
            i.pointer
                .hover_pos()
                .is_some_and(|pos| self.find_rect.contains(pos))
        });
        let mouse = input && !over_find;
        if input && (self.focus_body || (mouse && (response.clicked() || response.drag_started())))
        {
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
                    Event::Key {
                        key: Key::A,
                        pressed: true,
                        modifiers,
                        ..
                    } if modifiers.command || modifiers.ctrl => {
                        self.editor.as_mut().unwrap().select_all();
                        if self.tools.only() && !self.editor.as_ref().unwrap().selection_safe() {
                            self.message = Some("选区跨越隐藏行，请定位原文后全选复制")
                        }
                    }
                    Event::Copy => self.copy(&ctx, false),
                    _ if self.tools.only()
                        && self.editor.as_ref().unwrap().projection.is_none() => {}
                    Event::Cut => self.copy(&ctx, true),
                    Event::Paste(text) if text.len() > 256 * 1024 => self.paste_large(&ctx, text),
                    e => {
                        self.editor.as_mut().unwrap().event(e, visible)?;
                    }
                }
                if self.pending.is_some() {
                    break;
                }
            }
        }
        if mouse && (response.clicked() || response.drag_started()) {
            self.tools.cancel_jump()
        }
        let mut command = None;
        response.context_menu(|ui| {
            for (index, label) in ["复制选区", "剪切选区", "全选文档", "撤销", "重做"]
                .iter()
                .enumerate()
            {
                let e = self.editor.as_ref().unwrap();
                let allowed = match index {
                    0 => !e.selection().is_empty() && e.selection_safe(),
                    1 => e.editable() && !self.tools.only() && !e.selection().is_empty(),
                    2 => !self.tools.only(),
                    3 => e.editable() && !self.tools.only() && e.can_undo(),
                    _ => e.editable() && !self.tools.only() && e.can_redo(),
                };
                if ui.add_enabled(allowed, egui::Button::new(*label)).clicked() {
                    command = Some(index);
                    ui.close()
                }
            }
        });
        if let Some(cmd) = command
            && self.pending.is_none()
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
        if ed.rows() == 0 {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "没有匹配的行，请调整或清空过滤",
                FontId::proportional(14.),
                p.color32(idx::MUTED),
            );
            return Ok(());
        }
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
        let max_top = (ed.rows() as f64 - rows as f64).max(0.);
        if mouse && response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::Text);
            let delta = ui.input(|i| i.smooth_scroll_delta);
            if delta != egui::Vec2::ZERO {
                ed.top -= f64::from(delta.y / line_h);
                ed.left -= delta.x;
                ed.reveal = false;
            }
        }
        let show_cursor = ed.reveal;
        let target = ed.hit.as_ref().map_or(ed.cursor(), |hit| hit.start);
        if ed.reveal {
            let row = ed.display_row(ed.doc().row_of(target)?) as f64;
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
                (track.height() * rows / ed.rows() as f32).clamp(20., track.height().max(20.));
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
        if mouse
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
        let hit_end = ed.hit.as_ref().map(|hit| hit.end);
        let mut reveal_x = None;
        let mut invalid = false;
        let mut galleys = Vec::new();
        for line in ed.visible(first, count)? {
            let g = paint.layout_no_wrap(line.text.clone(), font.clone(), p.color32(idx::TEXT));
            width = width.max(g.size().x + 10.);
            invalid |= line.invalid;
            if show_cursor && target >= line.start && target <= line.end {
                let start = x_at(&g, line.column(target), hex);
                let end = hit_end.map_or(start, |end| x_at(&g, line.column(end), hex));
                reveal_x = Some((start, end))
            }
            galleys.push(g)
        }
        let max_left = (width - text_area.width()).max(0.);
        if let Some((start, end)) = reveal_x {
            let span = (text_area.width() - 16.).max(1.);
            ed.left = ed.left.max(end - span).min(start);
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
        if mouse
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
        let mark = ed.hit.clone().or_else(|| {
            self.tools
                .current
                .and_then(|i| self.tools.hits.get(i))
                .filter(|_| ed.selection().is_empty())
        });
        let original_rows = ed.doc().rows;
        let editable = ed.editable() && !self.tools.only();
        let end = ed.doc().bytes.len;
        let cursor_row = if hex {
            Some((cursor / 16).min(ed.doc().rows - 1))
        } else {
            None
        };
        let painter = ui.painter_at(text_area);
        let mut caret = None;
        let mut hit_rect = Rect::NOTHING;
        for (i, line) in ed.visible(first, count)?.iter().enumerate() {
            let y = y0 + i as f32 * line_h;
            let g = &galleys[i];
            let num = line.row;
            if self.tools.rows.as_ref().is_some_and(|r| r.contains(num)) && !self.tools.only() {
                paint.rect_filled(
                    Rect::from_min_size(egui::pos2(clip.left(), y), vec2(clip.width(), line_h)),
                    0.,
                    p.color32(idx::FILTER_MATCH_ROW_BG),
                );
            }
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
                    line.number.to_string()
                },
                FontId::monospace(size),
                p.color32(if active { idx::ACCENT } else { idx::MUTED }),
            );
            let mut draw_range = |r: &std::ops::Range<u64>, color, outline: bool| {
                let lo = x + x_at(g, line.column(r.start), hex);
                let hi = if !hex && r.end > line.end {
                    x + g.size().x + char_w
                } else {
                    x + x_at(g, line.column(r.end), hex)
                };
                let bounds = Rect::from_min_max(
                    egui::pos2(lo, y + 0.5),
                    egui::pos2(hi.max(lo + 2.5), y + line_h - 0.5),
                );
                painter.rect_filled(bounds, 2., color);
                if outline {
                    if !hit_rect.is_positive() {
                        hit_rect = bounds.intersect(text_area);
                    }
                    painter.rect_stroke(
                        bounds,
                        2.,
                        Stroke::new(1.25, p.color32(idx::FIND_CURRENT_BORDER)),
                        egui::StrokeKind::Inside,
                    );
                }
            };
            let last = if line.next == end && num + 1 == original_rows {
                end + 1
            } else {
                line.next
            };
            for hit in self.tools.hits.visible(line.start..last) {
                if mark.as_ref() != Some(&hit) {
                    draw_range(&hit, p.color32(idx::FIND_MATCH_BG), false);
                }
            }
            if let Some(hit) = &mark
                && hit.start < last
                && (hit.end > line.start || hit.start >= line.start)
            {
                draw_range(hit, p.color32(idx::FIND_CURRENT_BG), true);
            }
            if mark.is_none()
                && !selection.is_empty()
                && selection.start < line.next
                && selection.end > line.start
            {
                draw_range(&selection, p.color32(idx::SELECTED), false);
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
        self.tools
            .avoid_hit(&ctx, self.find_rect, hit_rect, show_cursor);
        if let Some(caret) = caret {
            painter.rect_filled(caret, 0., p.color32(idx::ACCENT));
            if !hex && editable {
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
