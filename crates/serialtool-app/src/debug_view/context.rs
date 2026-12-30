//! Shared context menus for the debugger and Ultra's virtualized logs.
use egui::{Atom, Button, Key, Response, TextEdit, Ui, ViewportCommand, vec2};
use serialtool_ui::{IconId, Palette52, idx, paint_icon};

fn item(
    ui: &mut Ui,
    p: &Palette52,
    icon: IconId,
    title: &str,
    shortcut: &str,
    enabled: bool,
) -> bool {
    let glyph = Atom::paint(vec2(18., 16.), move |ui, args| {
        paint_icon(ui, args.rect.center(), 15., icon, p.color32(idx::TEXT));
    });
    let button = Button::new((glyph, title))
        .shortcut_text(shortcut)
        .min_size(vec2(184., 27.));
    if ui.add_enabled(enabled, button).clicked() {
        ui.close();
        return true;
    }
    false
}

pub(crate) enum LogAction {
    CopyAll,
    Find,
    ToggleHex,
    Bottom,
    Clear,
}

#[derive(Default)]
pub(crate) struct LogMenu {
    pub all: bool,
    pub selected: Option<String>,
    pub row: Option<String>,
    pub can_scroll_down: bool,
}

impl LogMenu {
    // Snapshot the record on click so incoming traffic cannot change what gets copied.
    pub fn begin(&mut self, area: &Response) -> bool {
        let clicked = area.container_clicked();
        if clicked {
            area.request_focus();
            self.all = false;
            self.selected = None;
        }
        let capture = clicked || area.container_secondary_clicked();
        if capture {
            self.row = None;
        }
        capture
    }

    pub fn show(
        &mut self,
        area: &Response,
        p: &Palette52,
        has_rows: bool,
        hex: Option<bool>,
        can_clear: bool,
    ) -> Option<LogAction> {
        let mut action = None;
        if !has_rows {
            self.all = false;
            self.selected = None;
            self.row = None;
        }
        let mut copy = false;
        let mut select_all = false;
        if area.has_focus() {
            area.ctx.input(|i| {
                select_all = has_rows && i.modifiers.command && i.key_pressed(Key::A);
                copy = i.events.contains(&egui::Event::Copy)
                    || (i.modifiers.command && i.key_pressed(Key::C));
                if i.key_pressed(Key::Escape) {
                    self.all = false;
                    self.selected = None;
                    self.row = None;
                }
            });
        }
        let open = area.container_context_menu(|ui| {
            copy |= item(
                ui,
                p,
                IconId::Copy,
                "复制",
                "Ctrl+C",
                self.all || self.selected.is_some() || self.row.is_some(),
            );
            select_all |= item(ui, p, IconId::SelectAll, "全选", "Ctrl+A", has_rows);
            if item(ui, p, IconId::Search, "查找", &serialtool_ui::shortcuts::Command::RxFind.hint(ui.ctx()), true) {
                action = Some(LogAction::Find);
            }
            ui.separator();
            let title = match hex {
                Some(true) => "切换为文本显示",
                Some(false) => "切换为 HEX 显示",
                None => "切换显示格式",
            };
            if item(ui, p, IconId::Swap, title, "", hex.is_some()) {
                action = Some(LogAction::ToggleHex);
            }
            if item(ui, p, IconId::Follow, "回到底部", "", self.can_scroll_down) {
                action = Some(LogAction::Bottom);
            }
            ui.separator();
            if item(ui, p, IconId::Trash, "清空接收", "", can_clear) {
                action = Some(LogAction::Clear);
            }
        });
        if select_all {
            self.all = true;
            self.selected = None;
            area.request_focus();
        }
        if copy {
            if self.selected.is_some() || self.all {
                area.request_focus();
            }
            if self.all {
                action = Some(LogAction::CopyAll);
            } else if let Some(row) = self.selected.as_ref().or(self.row.as_ref()) {
                area.ctx.copy_text(row.clone());
            }
        }
        if open.is_none() && !area.ctx.memory(|m| m.has_focus(area.id)) {
            self.row = None;
            if !area.ctx.input(|i| i.pointer.secondary_down()) {
                self.all = false;
                self.selected = None;
            }
        }
        if matches!(action, Some(LogAction::Clear | LogAction::ToggleHex)) {
            self.all = false;
            self.selected = None;
            self.row = None;
        }
        action
    }
}

pub(crate) fn send_menu(edit: &Response, p: &Palette52, text: &str, hex: &mut bool) -> bool {
    let mut changed = false;
    edit.container_context_menu(|ui| {
        for (icon, label, shortcut, command) in [
            (IconId::Edit, "剪切", "Ctrl+X", ViewportCommand::RequestCut),
            (IconId::Copy, "复制", "Ctrl+C", ViewportCommand::RequestCopy),
            (
                IconId::Paste,
                "粘贴",
                "Ctrl+V",
                ViewportCommand::RequestPaste,
            ),
        ] {
            if item(
                ui,
                p,
                icon,
                label,
                shortcut,
                matches!(command, ViewportCommand::RequestPaste) || !text.is_empty(),
            ) {
                edit.request_focus();
                ui.ctx().send_viewport_cmd(command);
            }
        }
        if item(ui, p, IconId::SelectAll, "全选", "Ctrl+A", !text.is_empty()) {
            let mut state = TextEdit::load_state(ui.ctx(), edit.id).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::select_all_str(text)));
            state.store(ui.ctx(), edit.id);
            edit.request_focus();
        }
        ui.separator();
        let title = if *hex {
            "切换为文本发送"
        } else {
            "切换为 HEX 发送"
        };
        if item(ui, p, IconId::Swap, title, "", true) {
            *hex = !*hex;
            changed = true;
            edit.request_focus();
        }
    });
    changed
}
