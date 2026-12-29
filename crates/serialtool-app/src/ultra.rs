//! In-window multi-device monitor. The UI borrows slot state, and emits commands with
//! stable slot indices. Moving a tile never moves a transport or an editor.
mod layout;
#[cfg(test)]
mod tests;
use crate::app::DeviceSession;
use crate::debug_view::{RxLineKind, RxRecord};
use egui::{
    Align, Align2, Button, CursorIcon, FontId, Id, Key, Layout, Margin, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2,
};
pub(crate) use layout::WorkspaceLayout;
use layout::{GAP, Tree, Zone, presets, target, zones};
use serialtool_core::{TxLineEnding, build_tx_payload};
use serialtool_ui::{IconId, Palette52, idx, paint_icon};
use std::time::Instant;

pub(crate) const MAX_DEVICES: usize = 4;

pub(crate) enum UltraAction {
    Add,
    None,
    Configure(usize),
    Remove(usize),
    Send(usize),
}

impl DeviceSession {
    fn address(&self) -> String {
        let d = &self.debug;
        if d.is_connected || d.is_connecting {
            return self.endpoint.clone();
        }
        match d.conn_type_index {
            0 if d.selected_port_name.is_empty() => "未选择串口".into(),
            0 => d.selected_port_name.clone(),
            1 => format!("TCP {}:{}", d.tcp_host, d.tcp_port),
            _ => format!("SSH {}:{}", d.ssh_host, d.ssh_port),
        }
    }
    fn display_name(&self) -> String {
        match self.alias.trim() {
            "" => format!("设备 {}", self.slot + 1),
            alias => alias.to_owned(),
        }
    }
    pub fn title(&self) -> String {
        format!("{} · {}", self.display_name(), self.address())
    }
    pub fn description(&self) -> String {
        let state = if self.debug.is_connected {
            "已连接"
        } else if self.debug.is_connecting {
            "连接中"
        } else {
            "未连接"
        };
        format!(
            "{}  ·  {state}\n接收 {} B    发送 {} B",
            self.title(),
            self.debug.total_rx_bytes,
            self.debug.total_tx_bytes
        )
    }
}

#[derive(Clone, Copy)]
struct Anchor {
    device: usize,
    seq: u64,
    time: Instant,
}
struct Snapshot {
    anchor: Anchor,
    records: [Vec<RxRecord>; 4],
}
#[derive(Default)]
struct LogClicks {
    pin: Option<Anchor>,
    record: Option<(usize, RxRecord)>,
}
#[derive(Default)]
pub(crate) struct Ultra {
    pub open: bool,
    pub configuring: Option<usize>,
    pub dirty: bool,
    pub layout: WorkspaceLayout,
    undo: [Vec<Tree>; 3],
    drag: Option<(usize, Pos2)>,
    picked: Option<usize>,
    beside: usize,
    merged: bool,
    frozen: Option<Snapshot>,
    menu_record: Option<(usize, RxRecord)>,
    locate: bool,
}
fn pane_action(
    ui: &mut Ui,
    rect: Rect,
    p: &Palette52,
    text: &str,
    icon: Option<IconId>,
    fg: usize,
    bg: usize,
) -> egui::Response {
    let label = if icon.is_some() { "" } else { text };
    let response = ui.place(
        rect,
        Button::new(RichText::new(label).size(12.).color(p.color32(fg)))
            .fill(p.color32(bg))
            .stroke(Stroke::NONE)
            .corner_radius(7),
    );
    if let Some(icon) = icon {
        paint_icon(ui, rect.center(), 16., icon, p.color32(fg));
    }
    response
}

fn log_rows(d: &DeviceSession) -> impl Iterator<Item = &RxRecord> {
    let records = &d.debug.rx_model.records;
    records.iter().skip(records.len().saturating_sub(4096))
}
impl Ultra {
    pub fn from_layout(mut layout: WorkspaceLayout) -> Self {
        // Retain the split ratios for each preset but never use them to activate devices.
        layout.count = 2;
        Self {
            layout,
            ..Self::default()
        }
    }

    pub fn show_count(&mut self, count: usize) {
        self.layout.count = count.clamp(2, MAX_DEVICES);
        self.picked = None;
        self.drag = None;
        self.dirty = true;
        self.merged = false;
        self.frozen = None;
        self.menu_record = None;
        self.locate = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.configuring = None;
        self.merged = false;
        self.locate = true;
        self.drag = None;
        self.picked = None;
        self.frozen = None;
        self.menu_record = None;
    }
    fn checkpoint(&mut self, tree: Tree) {
        let undo = &mut self.undo[self.layout.count - 2];
        if undo.len() >= 32 {
            undo.remove(0);
        }
        undo.push(tree);
        self.dirty = true;
    }
    fn replace(&mut self, next: Tree) {
        if &next != self.layout.current() {
            let old = std::mem::replace(self.layout.current_mut(), next);
            self.checkpoint(old);
        }
        self.picked = None;
    }
    fn dock(&mut self, from: usize, to: usize, z: Zone) {
        self.replace(self.layout.current().dock(from, to, z));
    }
    fn toolbar(
        &mut self,
        ui: &mut Ui,
        p: &Palette52,
        devices: &[&mut DeviceSession],
        action: &mut UltraAction,
    ) {
        ui.horizontal(|ui| {
            if ui.available_width() >= 760. {
                ui.label(
                    RichText::new("Ultra Mode")
                        .strong()
                        .size(17.)
                        .color(p.color32(idx::TEXT)),
                );
            }
            let online = devices.iter().filter(|d| d.debug.is_connected).count();
            ui.label(
                RichText::new(format!("{online} 台在线"))
                    .size(12.)
                    .color(p.color32(idx::MUTED)),
            );
            ui.add_space(6.);
            if devices.len() > 2 {
                for (n, label) in [(2, "两台"), (3, "三台"), (4, "四台")] {
                    if n <= devices.len()
                        && ui.selectable_label(self.layout.count == n, label).clicked()
                    {
                        self.show_count(n);
                        ui.ctx().request_repaint();
                    }
                }
            }
            if devices.len() < MAX_DEVICES
                && ui
                    .button("＋ 添加设备")
                    .on_hover_text("添加一台设备并在右侧配置连接")
                    .clicked()
            {
                *action = UltraAction::Add;
            }
            if devices.len() == 1 {
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .selectable_label(
                        self.merged,
                        if self.merged {
                            "返回分屏"
                        } else {
                            "合并时间线"
                        },
                    )
                    .clicked()
                {
                    self.merged = !self.merged;
                    self.picked = None;
                    self.locate = true;
                }
                if self.merged {
                    return;
                }
                let undo = &mut self.undo[self.layout.count - 2];
                if ui
                    .add_enabled(!undo.is_empty(), Button::new("撤销"))
                    .clicked()
                {
                    *self.layout.current_mut() = undo.pop().unwrap();
                    self.dirty = true;
                    self.picked = None;
                }
                let options = presets(self.layout.count);
                let selected = options
                    .iter()
                    .find(|(_, t)| t == self.layout.current())
                    .map_or("自由排版", |x| x.0);
                egui::ComboBox::from_id_salt("ultra-presets")
                    .width(100.)
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for (label, t) in options {
                            if ui.selectable_label(label == selected, label).clicked() {
                                self.replace(t);
                            }
                        }
                    });
            });
        });
        if let Some(from) = self.picked {
            ui.horizontal(|ui| {
                ui.label(format!("设备 {} →", devices[from].slot + 1));
                egui::ComboBox::from_id_salt("ultra-target")
                    .width(80.)
                    .selected_text(format!("设备 {}", devices[self.beside].slot + 1))
                    .show_ui(ui, |ui| {
                        for (id, device) in devices.iter().take(self.layout.count).enumerate() {
                            if id != from {
                                ui.selectable_value(
                                    &mut self.beside,
                                    id,
                                    format!("设备 {}", device.slot + 1),
                                );
                            }
                        }
                    });
                for (z, _) in zones(Rect::ZERO) {
                    if ui.small_button(z.label()).clicked() {
                        self.dock(from, self.beside, z);
                    }
                }
                if ui.small_button("取消").clicked() {
                    self.picked = None
                }
            });
        }
    }

    fn footer(&mut self, ui: &mut Ui, p: &Palette52, devices: &[&mut DeviceSession]) {
        ui.horizontal_centered(|ui| {
            if let Some(frozen) = &self.frozen {
                let added: u64 = devices
                    .iter()
                    .take(self.layout.count)
                    .map(|d| {
                        let latest = d.debug.rx_model.records.back().map_or(0, |r| r.id);
                        latest.saturating_sub(frozen.records[d.slot].last().map_or(0, |r| r.id))
                    })
                    .sum();
                let name = devices
                    .iter()
                    .find(|d| d.slot == frozen.anchor.device)
                    .expect("anchor belongs to a visible device")
                    .display_name();
                ui.colored_label(p.color32(idx::WARN), format!("同步回看 · {name} 为基准"));
                if ui.button(format!("回到实时  +{added} 条")).clicked() {
                    self.frozen = None;
                    self.locate = true;
                }
            } else {
                ui.colored_label(p.color32(idx::OK), "● 实时");
                ui.label(
                    RichText::new(if self.merged {
                        "右键记录切换显示格式 · 点击时间戳同步回看"
                    } else if devices.len() == 1 {
                        "添加设备后可分屏对照 · 点击时间戳回看 · 右键切换收发格式"
                    } else {
                        "拖动标题排版 · 点击时间戳同步回看 · 右键切换收发格式"
                    })
                    .color(p.color32(idx::MUTED))
                    .size(12.),
                );
            }
            let hidden = devices
                .iter()
                .skip(self.layout.count)
                .filter(|d| d.debug.is_connected || d.debug.is_connecting)
                .count();
            if hidden > 0 {
                ui.colored_label(p.color32(idx::WARN), format!("另有 {hidden} 台在后台"));
            }
        });
    }

    fn log_menu(
        &mut self,
        ui: &Ui,
        rect: Rect,
        record: Option<(usize, RxRecord)>,
        devices: &mut [&mut DeviceSession],
    ) {
        let area = ui.interact(rect, ui.scope_id().with("log-menu"), Sense::hover());
        if area.container_secondary_clicked() {
            // Keep the source and bytes stable while live rows scroll under the menu.
            self.menu_record = record;
        }
        area.container_context_menu(|ui| {
            let mut first = true;
            for d in devices {
                if let Some((slot, _)) = &self.menu_record
                    && *slot != d.slot
                {
                    continue;
                }
                if !first {
                    ui.separator();
                }
                first = false;
                ui.strong(d.display_name());
                let mut hex = d.debug.rx_model.show_hex;
                if format_row(ui, "接收显示", &mut hex) {
                    d.debug.rx_model.set_show_hex(hex);
                    self.dirty = true;
                }
                if !self.merged {
                    self.dirty |= format_row(ui, "发送格式", &mut d.debug.tx_is_hex);
                }
                if let Some((_, row)) = &self.menu_record {
                    ui.separator();
                    if ui.button("复制本条内容").clicked() {
                        ui.ctx().copy_text(record_text(d, row, &row.raw_bytes));
                        ui.close();
                    }
                }
            }
        });
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        p: &Palette52,
        devices: &mut [&mut DeviceSession],
        active: usize,
        body: Option<&mut crate::app::transition::Body>,
    ) -> UltraAction {
        let mut action = UltraAction::None;
        let mut pin = None;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(p.color32(idx::MAIN_BG))
                    .inner_margin(Margin::symmetric(12, 9)),
            )
            .show(ui, |ui| {
                if let Some(body) = body {
                    body.toolbar(ui, |ui| self.toolbar(ui, p, devices, &mut action));
                } else {
                    self.toolbar(ui, p, devices, &mut action);
                }
                ui.add_space(7.);
                let mut area = ui.available_rect_before_wrap();
                let footer = area.with_min_y(area.bottom() - 29.);
                area.max.y -= 34.;
                let mut bar = ui.new_child(UiBuilder::new().max_rect(footer));
                self.footer(&mut bar, p, devices);
                let count = self.layout.count.min(devices.len());
                let anchor = self.frozen.as_ref().map(|s| s.anchor);
                let locate = std::mem::take(&mut self.locate);
                if self.merged {
                    let mut events = Vec::new();
                    for d in devices.iter().take(count) {
                        let slot = d.slot;
                        let iter = self.frozen.as_ref().map(|s| s.records[slot].as_slice());
                        if let Some(entries) = iter {
                            events.extend(entries.iter().map(|r| (slot, r)));
                        } else {
                            events.extend(log_rows(d).map(|r| (slot, r)));
                        }
                    }
                    events.sort_unstable_by_key(|(i, r)| (r.captured, *i, r.id));
                    let mut inner =
                        ui.new_child(UiBuilder::new().id_salt("timeline").max_rect(area));
                    inner.painter().rect_filled(area, 10, p.color32(idx::PANEL));
                    let clicks = draw_records(
                        &mut inner,
                        area.shrink(8.),
                        p,
                        &events,
                        anchor,
                        locate,
                        devices[..count].iter().map(|d| &**d),
                    );
                    pin = clicks.pin;
                    self.log_menu(&inner, area, clicks.record, &mut devices[..count]);
                } else {
                    let mut tiles = vec![];
                    let mut start_resize = false;
                    let before = if count == 1 {
                        Tree::Leaf(0)
                    } else {
                        self.layout.current().clone()
                    };
                    let min = before.min_size();
                    let mut host = ui.new_child(UiBuilder::new().id_salt("tiles").max_rect(area));
                    host.set_clip_rect(area);
                    // Preserve the requested axis even in nested layouts on narrow displays.
                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .show(&mut host, |ui| {
                            let size = area.size().max(min);
                            let (r, _) = ui.allocate_exact_size(size, Sense::empty());
                            if count == 1 {
                                tiles.push((0, r));
                            } else {
                                split(
                                    ui,
                                    p,
                                    self.layout.current_mut(),
                                    r,
                                    1,
                                    &mut tiles,
                                    &mut start_resize,
                                );
                                if start_resize {
                                    self.checkpoint(before.clone());
                                }
                                if self.layout.current() != &before {
                                    self.dirty = true
                                }
                            }
                            // The layout has consecutive tile indices. Device slots can have gaps.
                            for &(tile, rect) in &tiles {
                                let d = &mut *devices[tile];
                                let slot = d.slot;
                                let mut pane = ui.new_child(
                                    UiBuilder::new().id_salt(("device", slot)).max_rect(rect),
                                );
                                pane.shrink_clip_rect(rect);
                                let border = if slot == active || self.picked == Some(tile) {
                                    idx::ACCENT
                                } else {
                                    idx::BORDER
                                };
                                pane.painter().rect(
                                    rect,
                                    10,
                                    p.color32(idx::PANEL),
                                    Stroke::new(1., p.color32(border)),
                                    StrokeKind::Inside,
                                );
                                let inner = rect.shrink2(vec2(9., 7.));
                                let header = inner.with_max_y(inner.top() + 28.);
                                let compact = header.width() < 268.;
                                let icon_only = header.width() < 184.;
                                let remove_width = if compact { 28. } else { 46. };
                                let configure_width = if icon_only {
                                    28.
                                } else if compact {
                                    66.
                                } else {
                                    82.
                                };
                                let mut right = header.right();
                                if slot != 0 {
                                    let remove = header.with_min_x(right - remove_width);
                                    right = remove.left() - 6.;
                                    if pane_action(
                                        &mut pane,
                                        remove,
                                        p,
                                        "删除",
                                        compact.then_some(IconId::Trash),
                                        idx::ERR,
                                        idx::DANGER_BG,
                                    )
                                    .on_hover_text(format!("删除{}", d.title()))
                                    .clicked()
                                    {
                                        action = UltraAction::Remove(slot);
                                    }
                                }
                                let configure =
                                    header.with_max_x(right).with_min_x(right - configure_width);
                                let grip = Rect::from_min_max(
                                    header.min,
                                    pos2(configure.left() - 4., header.bottom()),
                                );
                                let color = if d.debug.is_connected {
                                    idx::OK
                                } else if d.debug.is_connecting {
                                    idx::WARN
                                } else {
                                    idx::MUTED
                                };
                                pane.painter().circle_filled(
                                    grip.left_center() + vec2(15., 0.),
                                    3.5,
                                    p.color32(color),
                                );
                                if count > 1 {
                                    for x in [1., 5.] {
                                        for y in [-5., 0., 5.] {
                                            pane.painter().circle_filled(
                                                grip.left_center() + vec2(x, y),
                                                1.15,
                                                p.color32(idx::MUTED),
                                            );
                                        }
                                    }
                                }
                                let text = Rect::from_min_max(grip.min + vec2(24., 0.), grip.max);
                                pane.painter()
                                    .with_clip_rect(text.intersect(pane.clip_rect()))
                                    .text(
                                        text.left_center(),
                                        Align2::LEFT_CENTER,
                                        d.title(),
                                        FontId::proportional(13.),
                                        p.color32(idx::TEXT),
                                    );
                                if count > 1 {
                                    let handle = pane
                                        .interact(
                                            grip,
                                            Id::unique(("ultra-grip", slot)),
                                            Sense::click_and_drag(),
                                        )
                                        .on_hover_cursor(CursorIcon::Grab)
                                        .on_hover_text(format!(
                                            "{}\n拖动标题或单击选择停靠位置",
                                            d.description()
                                        ));
                                    if handle.drag_started() {
                                        self.drag = Some((
                                            tile,
                                            ui.input(|i| i.pointer.press_origin())
                                                .unwrap_or(grip.center()),
                                        ));
                                        self.picked = None;
                                    }
                                    if handle.clicked() {
                                        if let Some(prev) = self.picked.take() {
                                            if prev != tile {
                                                self.dock(prev, tile, Zone::Swap);
                                            }
                                        } else {
                                            self.picked = Some(tile);
                                            self.beside = if tile == 0 { 1 } else { 0 };
                                        }
                                    }
                                }
                                if pane_action(
                                    &mut pane,
                                    configure,
                                    p,
                                    "配置连接",
                                    icon_only.then_some(IconId::Sliders),
                                    idx::TINT_TEXT,
                                    idx::TINT_BG,
                                )
                                .on_hover_text(format!("配置设备 {} 的连接", slot + 1))
                                .clicked()
                                {
                                    action = UltraAction::Configure(slot);
                                }
                                let input = inner.with_min_y(inner.bottom() - 32.);
                                let body = Rect::from_min_max(
                                    pos2(inner.left(), header.bottom() + 6.),
                                    pos2(inner.right(), input.top() - 6.),
                                );
                                for y in [body.top() - 2., body.bottom() + 2.] {
                                    pane.painter().hline(
                                        inner.x_range(),
                                        y,
                                        Stroke::new(1., p.color32(idx::SEPARATOR)),
                                    );
                                }
                                let events: Vec<_> = if let Some(frozen) = &self.frozen {
                                    frozen.records[slot].iter().map(|r| (slot, r)).collect()
                                } else {
                                    log_rows(d).map(|r| (slot, r)).collect()
                                };
                                let clicks = if events.is_empty() {
                                    pane.painter().text(
                                        body.center(),
                                        Align2::CENTER_CENTER,
                                        if d.debug.is_connecting {
                                            "正在连接…"
                                        } else if d.debug.is_connected {
                                            "等待数据"
                                        } else {
                                            "点击「配置连接」选择端口或网络地址"
                                        },
                                        FontId::proportional(12.),
                                        p.color32(idx::MUTED),
                                    );
                                    LogClicks::default()
                                } else {
                                    draw_records(
                                        &mut pane,
                                        body,
                                        p,
                                        &events,
                                        anchor,
                                        locate,
                                        std::iter::once(&*d),
                                    )
                                };
                                pin = clicks.pin.or(pin);
                                self.log_menu(
                                    &pane,
                                    rect.with_max_y(input.top()),
                                    clicks.record,
                                    &mut [d],
                                );
                                if composer(&mut pane, input, d, p, &mut self.dirty) {
                                    action = UltraAction::Send(slot);
                                }
                            }
                            if let Some((from, start)) = self.drag {
                                let (pos, up, down, escape) = ui.input(|i| {
                                    (
                                        i.pointer.interact_pos(),
                                        i.pointer.primary_released(),
                                        i.pointer.primary_down(),
                                        i.key_pressed(Key::Escape),
                                    )
                                });
                                if escape || (!down && !up) {
                                    self.drag = None;
                                    return;
                                }
                                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                                if let Some(pos) = pos.filter(|pos| area.contains(*pos))
                                    && let Some((to, z, tile, same)) =
                                        target(&tiles, self.layout.current(), from, start, pos)
                                {
                                    paint_zones(ui, p, tile, z, same);
                                    if up {
                                        self.dock(from, to, z);
                                    }
                                }
                                if up {
                                    self.drag = None;
                                    ui.ctx().request_repaint();
                                }
                            }
                        });
                }
            });
        if !egui::Popup::is_any_open(ui.ctx()) {
            self.menu_record = None;
        }
        if let Some(anchor) = pin {
            if let Some(snapshot) = self.frozen.as_mut() {
                snapshot.anchor = anchor
            } else {
                self.frozen = Some(Snapshot {
                    anchor,
                    records: std::array::from_fn(|i| {
                        devices
                            .iter()
                            .find(|d| d.slot == i)
                            .map(|d| log_rows(d).cloned().collect())
                            .unwrap_or_default()
                    }),
                });
            }
            self.locate = true;
            ui.ctx().request_repaint();
        }
        action
    }
}
fn split(
    ui: &mut Ui,
    p: &Palette52,
    t: &mut Tree,
    r: Rect,
    id: u32,
    tiles: &mut Vec<(usize, Rect)>,
    checkpoint: &mut bool,
) {
    match t {
        Tree::Leaf(slot) => tiles.push((*slot, r)),
        Tree::Split {
            horizontal,
            ratio,
            first,
            second,
        } => {
            let axis = usize::from(!*horizontal);
            let length = r.size()[axis] - GAP;
            let lo = first.min_size()[axis];
            let hi = (length - second.min_size()[axis]).max(lo);
            let cut = r.min[axis] + (*ratio * length).clamp(lo, hi);
            let (a, b) = if *horizontal {
                (r.with_max_x(cut), r.with_min_x(cut + GAP))
            } else {
                (r.with_max_y(cut), r.with_min_y(cut + GAP))
            };
            let grip = if *horizontal {
                r.with_min_x(cut).with_max_x(cut + GAP)
            } else {
                r.with_min_y(cut).with_max_y(cut + GAP)
            };
            let response = ui
                .interact(
                    grip,
                    ui.scope_id().with(("divider", id)),
                    Sense::click_and_drag(),
                )
                .on_hover_cursor(if *horizontal {
                    CursorIcon::ResizeHorizontal
                } else {
                    CursorIcon::ResizeVertical
                });
            if response.drag_started() || response.double_clicked() {
                *checkpoint = true;
            }
            if response.double_clicked() {
                *ratio = 0.5
            } else if response.dragged()
                && let Some(pos) = response.interact_pointer_pos()
            {
                *ratio = (pos[axis] - r.min[axis] - GAP * 0.5).clamp(lo, hi) / length;
            }
            let size = if *horizontal {
                vec2(3., 30.)
            } else {
                vec2(30., 3.)
            };
            let col = if response.hovered() || response.dragged() {
                idx::ACCENT
            } else {
                idx::CONTROL_BORDER
            };
            ui.painter().rect_filled(
                Rect::from_center_size(grip.center(), size),
                2,
                p.color32(col),
            );
            split(ui, p, first, a, id * 2, tiles, checkpoint);
            split(ui, p, second, b, id * 2 + 1, tiles, checkpoint)
        }
    }
}

fn paint_zones(ui: &Ui, p: &Palette52, tile: Rect, hit: Zone, same: bool) {
    for (z, mut rect) in zones(tile) {
        if same {
            if matches!(hit, Zone::Top | Zone::Bottom) && matches!(z, Zone::Top | Zone::Bottom) {
                rect = rect.with_min_x(tile.left()).with_max_x(tile.right());
            } else if !matches!(hit, Zone::Left | Zone::Right)
                || !matches!(z, Zone::Left | Zone::Right)
            {
                continue;
            }
        }
        let (fill, text) = if hit == z {
            (idx::ACCENT, idx::ACCENT_FG)
        } else {
            (idx::TINT_BG, idx::TINT_TEXT)
        };
        ui.painter()
            .rect_filled(rect.shrink(2.), 7, p.color32(fill));
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            z.label(),
            FontId::proportional(12.),
            p.color32(text),
        );
    }
}

fn format_row(ui: &mut Ui, label: &str, hex: &mut bool) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        let ascii = ui.selectable_value(hex, false, "ASCII");
        let bytes = ui.selectable_value(hex, true, "HEX");
        if ascii.clicked() || bytes.clicked() {
            ui.close();
        }
        ascii.changed() || bytes.changed()
    })
    .inner
}

fn composer(ui: &mut Ui, r: Rect, d: &mut DeviceSession, p: &Palette52, dirty: &mut bool) -> bool {
    let debug = &mut d.debug;
    let send = r.with_min_x(r.right() - 78.);
    let input = r.with_max_x(send.left() - 6.);
    let edit = ui.place(
        input,
        egui::TextEdit::singleline(&mut debug.tx_input)
            .id(ui.scope_id().with("quick"))
            .font(egui::TextStyle::Monospace)
            .hint_text(if debug.tx_is_hex {
                "HEX 字节"
            } else {
                "输入命令"
            }),
    );
    edit.container_context_menu(|ui| {
        *dirty |= format_row(ui, "发送格式", &mut debug.tx_is_hex);
        ui.separator();
        for (label, command) in [
            ("剪切", egui::ViewportCommand::RequestCut),
            ("复制", egui::ViewportCommand::RequestCopy),
            ("粘贴", egui::ViewportCommand::RequestPaste),
        ] {
            if ui.button(label).clicked() {
                edit.request_focus();
                ui.ctx().send_viewport_cmd(command);
                ui.close();
            }
        }
    });
    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let ready = debug.is_connected
        && !debug.tx_input.trim().is_empty()
        && build_tx_payload(
            &debug.tx_input,
            debug.tx_is_hex,
            TxLineEnding::from_index(debug.tx_line_ending_idx as i64),
        )
        .is_ok_and(|v| !v.is_empty());
    let label = if debug.is_connecting {
        "连接中"
    } else if !debug.is_connected {
        "未连接"
    } else if debug.tx_is_hex {
        "发送 HEX"
    } else {
        "发送"
    };
    let label = if debug.is_connected && !debug.tx_is_hex {
        d.serial_port
            .as_deref()
            .filter(|name| name.len() <= 6)
            .map(|port| format!("发送 {port}"))
            .unwrap_or_else(|| format!("发送 · {}", d.slot + 1))
    } else {
        label.to_owned()
    };
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(send)
            .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
    );
    let clicked = child
        .add_enabled(
            ready,
            Button::new(
                RichText::new(label)
                    .size(12.)
                    .color(p.color32(idx::ACCENT_FG)),
            )
            .fill(p.color32(idx::ACCENT))
            .corner_radius(7)
            .min_size(send.size()),
        )
        .on_hover_text(format!("仅发送至 {}", d.title()))
        .clicked();
    if enter {
        edit.request_focus()
    }
    ready && (enter || clicked)
}

fn distance(a: Instant, b: Instant) -> std::time::Duration {
    a.max(b) - a.min(b)
}

fn nearest(events: &[(usize, &RxRecord)], anchor: Anchor) -> Option<usize> {
    events
        .iter()
        .enumerate()
        .min_by_key(|(_, (device, r))| {
            let exact = *device == anchor.device && r.id == anchor.seq;
            (!exact, distance(r.captured, anchor.time))
        })
        .and_then(|(i, (_, r))| {
            (distance(r.captured, anchor.time).as_micros() <= 100_000).then_some(i)
        })
}

fn record_text(d: &DeviceSession, r: &RxRecord, raw: &[u8]) -> String {
    if r.kind == RxLineKind::System {
        r.meta_text.clone().unwrap_or_default()
    } else if d.debug.rx_model.show_hex {
        serialtool_core::hex::encode(raw)
    } else {
        serialtool_core::text_decode::to_display_with(raw, d.debug.rx_model.encoding_mode, true)
    }
}

fn draw_records<'a>(
    ui: &mut Ui,
    rect: Rect,
    p: &Palette52,
    events: &[(usize, &RxRecord)],
    anchor: Option<Anchor>,
    locate: bool,
    devices: impl ExactSizeIterator<Item = &'a DeviceSession>,
) -> LogClicks {
    // Lay out each visible source once. Keep payloads aligned even with unequal aliases.
    let merged = devices.len() > 1;
    let mut sources: [Option<_>; MAX_DEVICES] = Default::default();
    let mut name_width = 0.0_f32;
    for d in devices {
        let label = merged.then(|| {
            let mut job = egui::text::LayoutJob::simple_singleline(
                d.display_name(),
                FontId::proportional(12.),
                p.color32(idx::TINT_TEXT),
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() / 3.);
            let label = ui.painter().layout_job(job);
            name_width = name_width.max(label.size().x);
            label
        });
        sources[d.slot] = Some((d, label));
    }
    let mut body = ui.new_child(UiBuilder::new().max_rect(rect).id_salt("records"));
    body.shrink_clip_rect(rect);
    body.spacing_mut().item_spacing.y = 0.;
    let mut clicks = LogClicks::default();
    let right_click = ui.input(|i| i.pointer.secondary_clicked());
    let highlight = anchor.and_then(|a| nearest(events, a));
    let h = 22.;
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("history")
        .auto_shrink([false, false])
        .stick_to_bottom(anchor.is_none());
    if locate {
        if let Some(row) = highlight {
            scroll = scroll
                .vertical_scroll_offset((row as f32 * h - rect.height() * 0.5 + h * 0.5).max(0.))
        } else if anchor.is_none() {
            scroll = scroll.vertical_scroll_offset(events.len() as f32 * h)
        }
    }
    scroll.show_rows(&mut body, h, events.len(), |ui, range| {
        for row in range {
            let (i, r) = events[row];
            let Some((d, label)) = &sources[i] else {
                continue;
            };
            let (line, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
            if right_click && response.container_contains_pointer() {
                clicks.record = Some((i, r.clone()));
            }
            let mut right = line.right();
            if let Some(a) = anchor
                && (merged || highlight == Some(row))
            {
                let primary = a.device == i && a.seq == r.id;
                if highlight == Some(row) {
                    ui.painter().rect_filled(
                        line,
                        3,
                        p.color32(if primary { idx::TINT_BG } else { idx::WARN_BG }),
                    );
                }
                let delta = distance(r.captured, a.time).as_secs_f64() * 1000.;
                let msg = if primary {
                    "基准".to_string()
                } else {
                    format!(
                        "{:+.1} ms",
                        if r.captured < a.time { -delta } else { delta }
                    )
                };
                let label = ui.painter().text(
                    line.right_center(),
                    Align2::RIGHT_CENTER,
                    msg,
                    FontId::monospace(11.),
                    p.color32(if primary { idx::TINT_TEXT } else { idx::WARN }),
                );
                right = label.left() - 5.;
            }
            let ts = if line.width() < 340. {
                r.timestamp_str.get(3..).unwrap_or(&r.timestamp_str)
            } else {
                &r.timestamp_str
            };
            let mut x = line.left();
            let at = ui.painter().text(
                line.left_center(),
                Align2::LEFT_CENTER,
                ts,
                FontId::monospace(11.5),
                p.color32(idx::MUTED),
            );
            let btn = ui
                .interact(at, ui.scope_id().with(("time", i, r.id)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            if btn.hovered() {
                ui.painter().hline(
                    at.x_range(),
                    at.bottom(),
                    Stroke::new(1., p.color32(idx::ACCENT)),
                );
            }
            if btn.clicked() {
                clicks.pin = Some(Anchor {
                    device: i,
                    seq: r.id,
                    time: r.captured,
                })
            }
            x += at.width() + 6.;
            if let Some(label) = label {
                let name = Align2::LEFT_CENTER.anchor_size(pos2(x, line.center().y), label.size());
                ui.painter()
                    .galley(name.min, label.clone(), p.color32(idx::TINT_TEXT));
                ui.interact(
                    name,
                    ui.scope_id().with(("source", i, r.id)),
                    Sense::hover(),
                )
                .on_hover_ui(|ui| {
                    ui.label(d.title());
                });
                x += name_width + 6.;
            }
            let (arrow, col) = match r.kind {
                RxLineKind::Tx => ("→", idx::TX),
                RxLineKind::AutoReply => ("»", idx::AUTO),
                RxLineKind::System => ("·", idx::MUTED),
                RxLineKind::ParsedErr => ("!", idx::ERR),
                _ => ("←", idx::RX),
            };
            ui.painter().text(
                pos2(x, line.center().y),
                Align2::LEFT_CENTER,
                arrow,
                FontId::proportional(13.),
                p.color32(col),
            );
            x += 17.;
            if x >= right {
                continue;
            }
            let clip = line.with_min_x(x).with_max_x(right);
            let raw = &r.raw_bytes[..r.raw_bytes.len().min(1024)];
            let mut text = record_text(d, r, raw);
            text = text
                .trim_end_matches(['\r', '\n'])
                .replace(['\r', '\n'], " ");
            if raw.len() < r.raw_bytes.len() {
                text.push('…');
            }
            let painted = ui
                .painter()
                .with_clip_rect(clip.intersect(ui.clip_rect()))
                .text(
                    clip.left_center(),
                    Align2::LEFT_CENTER,
                    &text,
                    FontId::monospace(12.),
                    p.color32(idx::TEXT),
                );
            if painted.width() > clip.width() {
                ui.interact(
                    clip,
                    ui.scope_id().with(("preview", i, r.id)),
                    Sense::hover(),
                )
                .on_hover_text(text);
            }
        }
    });
    if anchor.is_some() && highlight.is_none() && !merged {
        let hint = rect.with_max_y(rect.top() + 20.);
        body.painter().rect_filled(hint, 3, p.color32(idx::WARN_BG));
        body.painter().text(
            hint.center(),
            Align2::CENTER_CENTER,
            "±100 ms 内无记录",
            FontId::proportional(12.),
            p.color32(idx::WARN),
        );
    }
    clicks
}
