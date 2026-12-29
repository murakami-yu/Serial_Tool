use super::*;
use crate::debug_view::context::{LogAction, LogMenu};
use serialtool_core::text_decode::TextEncodingMode;

#[derive(Default)]
pub(super) struct UltraLog {
    pub menu: LogMenu,
    pub selection: Option<Selection>,
    // Keep the selected view stable if the live receive buffer rolls over.
    retained: [Vec<RxRecord>; MAX_DEVICES],
    pub target: Option<usize>,
    pub bottom: bool,
    pub was_following: bool,
    pub find: Option<Find>,
    pub heights: [RowHeights; MAX_DEVICES],
}

// Record IDs increase within each device. A ring keeps only the heights of
// the current history window, even for an interleaved or frozen timeline.
#[derive(Default)]
pub(super) struct RowHeights {
    format: Option<(f32, f32, bool, TextEncodingMode)>,
    entries: Vec<(u64, f32)>,
}

impl RowHeights {
    pub fn prepare(&mut self, d: &DeviceSession, width: f32, scale: f32) {
        let model = &d.debug.rx_model;
        let format = (width, scale, model.show_hex, model.encoding_mode);
        if self.format != Some(format) {
            self.entries.clear();
            self.format = Some(format);
        }
    }

    pub fn get(&mut self, id: u64, measure: impl FnOnce() -> f32) -> f32 {
        let index = id as usize % HISTORY_LIMIT;
        if self.entries.len() <= index {
            self.entries.resize(index + 1, (0, 0.));
        }
        let entry = &mut self.entries[index];
        if entry.0 != id || entry.1 == 0. {
            *entry = (id, measure());
        }
        entry.1
    }
}

#[derive(Default)]
pub(super) struct Find {
    query: String,
    focus: bool,
    pub current: Option<(usize, u64)>,
}

impl UltraLog {
    pub fn has_selection(&self) -> bool {
        self.menu.all || self.menu.selected.is_some()
    }

    pub fn clear_selection(&mut self) {
        self.menu = LogMenu::default();
        self.selection = None;
        self.retained = Default::default();
    }

    pub fn format_changed(&mut self) {
        self.clear_selection();
        if let Some(find) = &mut self.find {
            find.current = None;
        }
    }

    pub fn open_find(&mut self) {
        self.find.get_or_insert_default().focus = true;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        mut rect: Rect,
        p: &Palette52,
        devices: &mut [&mut DeviceSession],
        frozen: Option<&Snapshot>,
        locate: bool,
        dirty: &mut bool,
    ) -> Option<Anchor> {
        let merged = devices.len() > 1;
        let mut retained = std::mem::take(&mut self.retained);
        let mut events = Vec::new();
        for d in devices.iter() {
            let slot = d.slot;
            if let Some(snapshot) = frozen {
                events.extend(snapshot.records[slot].iter().map(|r| (slot, r)));
            } else if let Some(first) = log_rows(d).next() {
                // Prepend only records evicted since the selection began. New
                // data can still fill unused space and be scrolled to manually.
                let older = retained[slot].iter().take_while(|r| r.id < first.id);
                events.extend(
                    older
                        .chain(log_rows(d))
                        .take(HISTORY_LIMIT)
                        .map(|r| (slot, r)),
                );
            }
        }
        if merged {
            events.sort_unstable_by_key(|(i, r)| (r.captured, *i, r.id));
        }
        let source = |slot| &**devices.iter().find(|d| d.slot == slot).unwrap();
        let mut jump = None;
        if let Some(find) = &mut self.find {
            let top = rect.with_max_y(rect.top() + 25.);
            rect.min.y += 29.;
            let (step, close) = find.bar(ui, top, p);
            if close {
                self.find = None;
            } else if let Some(step) = step {
                jump = find.navigate(&events, source, step);
            }
        }
        let menu_rect = if self.find.is_some() {
            rect
        } else if merged {
            ui.max_rect()
        } else {
            rect.expand2(vec2(0., 4.))
        };
        let area = ui.interact(
            menu_rect,
            ui.scope_id().with("rx-menu"),
            Sense::click_and_drag(),
        );
        let was_selected = self.has_selection();
        let capture_row = self.menu.begin(&area);
        let primary = egui::PointerButton::Primary;
        let dragging = area.dragged_by(primary);
        let released = area.drag_stopped_by(primary);
        if dragging || released {
            area.request_focus();
            self.menu.all = false;
            self.menu.row = None;
            self.menu.selected = None;
        } else if self.menu.selected.is_none() {
            self.selection = None;
        }
        if capture_row {
            self.target = (!merged).then_some(devices[0].slot);
        }
        let pin = if events.is_empty() {
            self.menu.can_scroll_down = false;
            let d = &devices[0].debug;
            let hint = if merged || d.is_connected {
                "等待数据"
            } else if d.is_connecting {
                "正在连接…"
            } else {
                "点击「配置连接」选择端口或网络地址"
            };
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                hint,
                FontId::proportional(12.),
                p.color32(idx::MUTED),
            );
            None
        } else {
            draw_records(
                self,
                ui,
                rect,
                p,
                &events,
                frozen.map(|s| s.anchor),
                locate,
                jump,
                capture_row,
                was_selected,
                &area,
                devices.iter().map(|d| &**d),
            )
        };
        if released && let Some(selection) = self.selection {
            // Freeze the selected text once, before more traffic can evict a record.
            let text = selection::copy_text(
                &events,
                source,
                merged,
                rect.width() < FULL_TIMESTAMP_WIDTH,
                Some(selection),
            );
            self.menu.selected = (!text.is_empty()).then_some(text);
        }
        let hex = self.target.map(|slot| source(slot).debug.rx_model.show_hex);
        let can_clear = frozen.is_none() && !events.is_empty() && self.target.is_some();
        match self.menu.show(&area, p, !events.is_empty(), hex, can_clear) {
            Some(LogAction::CopyAll) => {
                ui.ctx()
                    .copy_text(selection::copy_text(&events, source, merged, false, None));
            }
            Some(LogAction::Find) => self.open_find(),
            Some(LogAction::Bottom) => {
                self.clear_selection();
                self.bottom = true;
            }
            Some(action @ (LogAction::ToggleHex | LogAction::Clear)) => {
                if let Some(d) = devices.iter_mut().find(|d| Some(d.slot) == self.target) {
                    let model = &mut d.debug.rx_model;
                    if matches!(action, LogAction::Clear) {
                        model.clear();
                    } else {
                        model.set_show_hex(!model.show_hex);
                        *dirty = true;
                    }
                    if let Some(find) = &mut self.find {
                        find.current = None;
                    }
                }
            }
            None => {}
        }
        if (dragging || self.has_selection()) && frozen.is_none() {
            for d in devices.iter() {
                if retained[d.slot].is_empty() {
                    retained[d.slot].extend(log_rows(d).cloned());
                }
            }
            self.retained = retained;
        }
        if was_selected != self.has_selection() || released {
            ui.ctx().request_repaint();
        }
        pin
    }
}

impl Find {
    fn bar(&mut self, ui: &mut Ui, rect: Rect, p: &Palette52) -> (Option<i32>, bool) {
        let mut bar = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        bar.spacing_mut().item_spacing.x = 3.;
        let missing = !self.query.is_empty() && self.current.is_none();
        let edit = bar.add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text("查找文本 / HEX…")
                .text_color(p.color32(if missing { idx::ERR } else { idx::TEXT }))
                .desired_width((rect.width() - 100.).max(36.)),
        );
        if std::mem::take(&mut self.focus) {
            edit.request_focus();
        }
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if enter {
            edit.request_focus();
        }
        let mut button = |icon, hint| {
            serialtool_ui::borderless_icon_btn(&mut bar, p, icon, 23., 13., hint, false, false)
                .clicked()
        };
        let prev = button(IconId::ChevronUp, "上一条");
        let next = button(IconId::ChevronDown, "下一条");
        let close = button(IconId::Xmark, "关闭查找 (Esc)");
        let step = if edit.changed() {
            Some(0)
        } else if prev || (enter && ui.input(|i| i.modifiers.shift)) {
            Some(-1)
        } else if next || enter {
            Some(1)
        } else {
            None
        };
        (step, close)
    }

    // Search on edits and navigation only. Never rescan all devices on each data frame.
    fn navigate<'a>(
        &mut self,
        events: &[(usize, &RxRecord)],
        source: impl Fn(usize) -> &'a DeviceSession,
        step: i32,
    ) -> Option<usize> {
        let last = self.current.take();
        if self.query.is_empty() {
            return None;
        }
        let needle = self.query.to_lowercase();
        let start = last
            .filter(|_| step != 0)
            .and_then(|key| events.iter().position(|(slot, r)| (*slot, r.id) == key));
        let n = events.len();
        for k in 0..n {
            let index = match start {
                Some(i) if step < 0 => (i + n - 1 - k) % n,
                Some(i) => (i + k + 1) % n,
                None => k,
            };
            let (slot, r) = events[index];
            let d = source(slot);
            if record_text(d, r).to_lowercase().contains(&needle) {
                self.current = Some((slot, r.id));
                return Some(index);
            }
        }
        None
    }
}
