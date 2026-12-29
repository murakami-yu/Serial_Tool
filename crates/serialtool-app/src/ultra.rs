//! In-window multi-device monitor. The UI borrows slot state, and emits commands with
//! stable slot indices. Moving a tile never moves a transport or an editor.
mod layout;
mod log;
mod selection;
use crate::debug_view::{DebugViewOutput, draw_tx_composer_card};
use log::UltraLog;
use selection::{Cells, Selection};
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
use serialtool_ui::{
    ButtonKind, IconId, Palette52, icon_text_button, idx, paint_icon, segmented_control,
    styled_combo, subtle_button,
};
use std::time::Instant;

pub(crate) const MAX_DEVICES: usize = 4;
const HISTORY_LIMIT: usize = 4096;
const FULL_TIMESTAMP_WIDTH: f32 = 340.;

pub(crate) enum UltraAction {
    Add,
    None,
    Select(usize),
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
    pub(crate) fn display_name(&self) -> String {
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
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Sidebar {
    #[default]
    Hidden,
    Collapsed,
    Expanded,
}

#[derive(Default)]
pub(crate) struct Ultra {
    pub open: bool,
    pub selected: usize,
    pub sidebar: Sidebar,
    pub dirty: bool,
    pub layout: WorkspaceLayout,
    undo: [Vec<Tree>; 3],
    drag: Option<(usize, Pos2)>,
    picked: Option<usize>,
    beside: usize,
    merged: bool,
    frozen: Option<Snapshot>,
    // Real device slots, plus a separate view for the merged timeline.
    logs: [UltraLog; MAX_DEVICES + 1],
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
    records
        .iter()
        .skip(records.len().saturating_sub(HISTORY_LIMIT))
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
        self.logs = Default::default();
        self.locate = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.sidebar = Sidebar::Hidden;
        self.merged = false;
        self.locate = true;
        self.drag = None;
        self.picked = None;
        self.frozen = None;
        self.logs = Default::default();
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
    pub(crate) fn toggle_timeline(&mut self) {
        self.clear_selection();
        self.merged = !self.merged;
        self.picked = None;
        self.locate = true;
    }
    fn toolbar(
        &mut self,
        ui: &mut Ui,
        p: &Palette52,
        devices: &[&mut DeviceSession],
        action: &mut UltraAction,
    ) {
        const HEIGHT: f32 = 28.;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 7.;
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
            if devices.len() > 2 {
                let mut index = self.layout.count - 2;
                if segmented_control(
                    ui,
                    p,
                    "ultra-count",
                    &["两台", "三台", "四台"][..devices.len() - 1],
                    &mut index,
                    HEIGHT,
                    42.,
                ) {
                    self.show_count(index + 2);
                    ui.ctx().request_repaint();
                }
            }
            if devices.len() < MAX_DEVICES
                && icon_text_button(
                    ui,
                    p,
                    ButtonKind::Tinted,
                    Some(IconId::Plus),
                    "添加设备",
                    vec2(92., HEIGHT),
                )
                .on_hover_text("添加并选中新设备")
                .clicked()
            {
                *action = UltraAction::Add;
            }
            if devices.len() == 1 {
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_text_button(
                    ui,
                    p,
                    if self.merged {
                        ButtonKind::Tinted
                    } else {
                        ButtonKind::Subtle
                    },
                    Some(IconId::Layers),
                    if self.merged {
                        "返回分屏"
                    } else {
                        "合并时间线"
                    },
                    vec2(104., HEIGHT),
                )
                .clicked()
                {
                    self.toggle_timeline();
                }
                if self.merged {
                    return;
                }
                let undo = &mut self.undo[self.layout.count - 2];
                if ui
                    .add_enabled_ui(!undo.is_empty(), |ui| {
                        subtle_button(ui, p, "撤销", vec2(52., HEIGHT))
                    })
                    .inner
                    .on_hover_text("撤销上一次排版")
                    .clicked()
                    && let Some(previous) = undo.pop()
                {
                    *self.layout.current_mut() = previous;
                    self.dirty = true;
                    self.picked = None;
                }
                let options = presets(self.layout.count);
                let labels: Vec<_> = options.iter().map(|(label, _)| *label).collect();
                let mut index = options
                    .iter()
                    .position(|(_, t)| t == self.layout.current())
                    .unwrap_or(options.len());
                let selected = labels.get(index).copied().unwrap_or("自由排版");
                if styled_combo(
                    ui,
                    p,
                    "ultra-presets",
                    selected,
                    "",
                    &labels,
                    &mut index,
                    104.,
                    HEIGHT,
                    true,
                ) {
                    self.replace(options[index].1.clone());
                }
            });
        });
        if let Some(from) = self.picked {
            ui.horizontal(|ui| {
                ui.label(format!("设备 {} →", devices[from].slot + 1));
                let targets: Vec<_> = (0..self.layout.count).filter(|&i| i != from).collect();
                let names: Vec<_> = targets
                    .iter()
                    .map(|&i| format!("设备 {}", devices[i].slot + 1))
                    .collect();
                let labels: Vec<_> = names.iter().map(String::as_str).collect();
                let mut index = targets.iter().position(|&i| i == self.beside).unwrap_or(0);
                if styled_combo(
                    ui,
                    p,
                    "ultra-target",
                    labels[index],
                    "",
                    &labels,
                    &mut index,
                    86.,
                    HEIGHT,
                    true,
                ) {
                    self.beside = targets[index];
                }
                for (z, _) in zones(Rect::ZERO) {
                    if subtle_button(ui, p, z.label(), vec2(70., HEIGHT)).clicked() {
                        self.dock(from, self.beside, z);
                    }
                }
                if subtle_button(ui, p, "取消", vec2(52., HEIGHT)).clicked() {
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
                        "点击「配置连接」打开设置 · 点击时间戳回看 · 点击 ASCII / HEX 切换格式"
                    } else {
                        "点击窗格切换设备 · 点击「配置连接」打开设置 · 拖动标题排版 · 点击时间戳同步回看"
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

    pub(super) fn clear_selection(&mut self) -> bool {
        let mut cleared = false;
        for log in &mut self.logs {
            if log.has_selection() {
                log.clear_selection();
                cleared = true;
            }
        }
        cleared
    }

    pub(super) fn close_find(&mut self) -> bool {
        let mut closed = false;
        for log in &mut self.logs {
            closed |= log.find.take().is_some();
        }
        closed
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        p: &Palette52,
        devices: &mut [&mut DeviceSession],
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
                if ui.input(|i| i.modifiers.ctrl && !i.modifiers.shift && i.key_pressed(Key::F)) {
                    let target = if self.merged {
                        MAX_DEVICES
                    } else if devices[..count].iter().any(|d| d.slot == self.selected) {
                        self.selected
                    } else {
                        devices[0].slot
                    };
                    self.logs[target].open_find();
                }
                let locate = std::mem::take(&mut self.locate);
                if self.merged {
                    for device in devices.iter_mut() {
                        device.debug.tx_history_open = false;
                    }
                    let mut inner = ui.new_child(UiBuilder::new().id_salt("timeline").max_rect(area));
                    inner.painter().rect_filled(area, 10, p.color32(idx::PANEL));
                    pin = self.logs[MAX_DEVICES].draw(
                        &mut inner,
                        area.shrink(8.),
                        p,
                        &mut devices[..count],
                        self.frozen.as_ref(),
                        locate,
                        &mut self.dirty,
                    );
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
                                // Observe child clicks without taking focus or intercepting drags.
                                let hit = pane.interact(rect, pane.scope_id().with("pane-hit"), Sense::hover());
                                if self.drag.is_none()
                                    && self.selected != slot
                                    && (hit.container_clicked() || hit.container_secondary_clicked())
                                {
                                    action = UltraAction::Select(slot);
                                }
                                let border = if slot == self.selected || self.picked == Some(tile) {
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
                                let compact = header.width() < 396.;
                                let icon_only = header.width() < 340.;
                                let remove_width = if compact { 28. } else { 46. };
                                let configure_width = if icon_only { 28. } else { 82. };
                                let remove = header.with_min_x(header.right() - remove_width);
                                let mut remove_ui = pane.new_child(UiBuilder::new().max_rect(remove));
                                if count == 1 {
                                    remove_ui.disable();
                                }
                                if pane_action(
                                    &mut remove_ui,
                                    remove,
                                    p,
                                    "删除",
                                    compact.then_some(IconId::Trash),
                                    idx::ERR,
                                    idx::DANGER_BG,
                                )
                                .on_disabled_hover_text("至少保留一台设备")
                                .on_hover_text(format!("删除{}", d.title()))
                                .clicked()
                                {
                                    action = UltraAction::Remove(slot);
                                }
                                let right = remove.left() - 6.;
                                let configure = header.with_max_x(right).with_min_x(right - configure_width);
                                let mode = header.with_max_x(configure.left() - 6.)
                                    .with_min_x(configure.left() - 118.);
                                let mut rx_ui = pane.new_child(UiBuilder::new().id_salt("rx-mode")
                                    .max_rect(mode).layout(Layout::left_to_right(Align::Center)));
                                let mut rx_hex = usize::from(d.debug.rx_model.show_hex);
                                if segmented_control(
                                    &mut rx_ui, p, "display", &["ASCII", "HEX"], &mut rx_hex, 26., 46.,
                                ) {
                                    d.debug.rx_model.set_show_hex(rx_hex == 1);
                                    self.logs[slot].format_changed();
                                    self.dirty = true;
                                }
                                let grip = header.with_max_x(mode.left() - 4.);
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
                                            "{}\n点击选中设备，拖动标题排版，点击六点手柄选择停靠位置",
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
                                    let on_dots = handle.interact_pointer_pos()
                                        .is_some_and(|pos| pos.x < grip.left() + 11.);
                                    if handle.clicked() && (self.picked.is_some() || on_dots) {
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
                                let send_h = (inner.height() * 0.39).clamp(110., 156.);
                                let input = inner.with_min_y(inner.bottom() - send_h);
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
                                pin = self.logs[slot].draw(
                                    &mut pane,
                                    body,
                                    p,
                                    &mut [d],
                                    self.frozen.as_ref(),
                                    locate,
                                    &mut self.dirty,
                                ).or(pin);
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

fn composer(ui: &mut Ui, r: Rect, d: &mut DeviceSession, p: &Palette52, dirty: &mut bool) -> bool {
    let mut child = ui.new_child(UiBuilder::new().id_salt("composer").max_rect(r));
    child.shrink_clip_rect(r);
    child.spacing_mut().item_spacing.y = 0.;
    d.debug.last_composer_rect = r;
    let mut out = DebugViewOutput::default();
    draw_tx_composer_card(&mut child, p, &mut d.debug, &mut out, true);
    *dirty |= out.settings_changed;
    out.send_composer_now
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

fn record_text(d: &DeviceSession, r: &RxRecord) -> String {
    let raw = &r.raw_bytes;
    if matches!(r.kind, RxLineKind::System | RxLineKind::ConnectionError) {
        r.meta_text.clone().unwrap_or_default()
    } else if let Some((body, _)) = r.parsed_body(raw, 0) {
        body
    } else if d.debug.rx_model.show_hex {
        serialtool_core::hex::encode(raw)
    } else {
        serialtool_core::text_decode::to_display_with(raw, d.debug.rx_model.encoding_mode, true)
    }
}

fn direction(kind: RxLineKind) -> (&'static str, usize) {
    match kind {
        RxLineKind::Tx => ("→", idx::TX),
        RxLineKind::AutoReply => ("»", idx::AUTO),
        RxLineKind::System => ("·", idx::MUTED),
        RxLineKind::ParsedErr | RxLineKind::ConnectionError => ("!", idx::ERR),
        _ => ("←", idx::RX),
    }
}

fn cell_position(line: Rect, baseline: Option<f32>, x: f32, cell: &egui::Galley) -> Pos2 {
    let top = match (baseline, first_baseline(cell)) {
        (Some(base), Some(offset)) => base - offset,
        _ => line.top() + (22. - cell.size().y) * 0.5,
    };
    pos2(x, top)
}

fn first_baseline(galley: &egui::Galley) -> Option<f32> {
    let row = galley.rows.first()?;
    Some(row.pos.y + row.glyphs.first()?.pos.y)
}

#[allow(clippy::too_many_arguments)]
fn draw_records<'a>(
    log: &mut UltraLog,
    ui: &mut Ui,
    rect: Rect,
    p: &Palette52,
    events: &[(usize, &RxRecord)],
    anchor: Option<Anchor>,
    locate: bool,
    jump: Option<usize>,
    capture_row: bool,
    was_selected: bool,
    area: &egui::Response,
    devices: impl ExactSizeIterator<Item = &'a DeviceSession>,
) -> Option<Anchor> {
    // Lay out each visible source once. Keep payloads aligned even with unequal aliases.
    let merged = devices.len() > 1;
    let mut sources: [Option<_>; MAX_DEVICES] = Default::default();
    let mut name_width = 0.0_f32;
    for d in devices {
        let label = merged.then(|| {
            let mut job = egui::text::LayoutJob::simple_singleline(
                d.display_name(),
                FontId::monospace(12.),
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
    let mut pin = None;
    let highlight = anchor.and_then(|a| nearest(events, a));
    // Measure the same wrapped body we paint. Reserve the timestamp, source and
    // review columns only once, so continuation lines start at the payload.
    let short_time = rect.width() < FULL_TIMESTAMP_WIDTH;
    let column_width = |text: &str, size| {
        ui.painter()
            .layout_no_wrap(
                text.to_owned(),
                FontId::monospace(size),
                p.color32(idx::MUTED),
            )
            .size()
            .x
            + 6.
    };
    // A hidden timestamp leaves an empty cell if another source still shows time.
    let stamp_width = if sources
        .iter()
        .flatten()
        .any(|(d, _)| d.debug.rx_model.show_timestamp)
    {
        column_width(
            if short_time {
                "00:00.000"
            } else {
                "00:00:00.000"
            },
            11.5,
        )
    } else {
        0.
    };
    let review_width = anchor.map_or(0., |a| {
        let max_ms = [events[0], events[events.len() - 1]]
            .into_iter()
            .map(|(_, r)| distance(r.captured, a.time).as_secs_f64() * 1000.)
            .fold(0., f64::max);
        column_width(&format!("+{max_ms:.1} ms"), 11.)
    });
    let arrow_width = column_width("←", 12.);
    let prefix = stamp_width + arrow_width + if merged { name_width + 6. } else { 0. };
    let width = (rect.width() - prefix - review_width - 10.).max(16.);
    for (d, _) in sources.iter().flatten() {
        log.heights[d.slot].prepare(d, width, ui.ctx().pixels_per_point());
    }
    let layout = |d: &DeviceSession, r: &RxRecord| {
        let mut text = record_text(d, r);
        text.truncate(text.trim_end_matches(['\r', '\n']).len());
        ui.painter().layout(
            text,
            FontId::monospace(12.),
            p.color32(direction(r.kind).1),
            width,
        )
    };
    let mut offsets = Vec::with_capacity(events.len() + 1);
    let mut total = 0.;
    offsets.push(total);
    for &(slot, r) in events {
        let (d, _) = sources[slot].as_ref().unwrap();
        total += log.heights[slot].get(r.id, || (layout(d, r).size().y + 6.).max(22.));
        offsets.push(total);
    }
    let primary = egui::PointerButton::Primary;
    let selecting = area.dragged_by(primary) || area.drag_stopped_by(primary);
    // Suspending follow is local to this view. Leave the device preferences
    // alone, including when just one source in a merged timeline is paused.
    let paused = selecting || was_selected;
    let follow = !paused
        && sources
            .iter()
            .flatten()
            .all(|(d, _)| d.debug.rx_model.auto_scroll);
    let resumed = follow && !log.was_following;
    log.was_following = follow;
    let live = follow && anchor.is_none() && jump.is_none();
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("history")
        .min_scrolled_height(0.)
        .auto_shrink([false, false])
        .stick_to_bottom(live);
    let bottom = (total - rect.height()).max(0.);
    if std::mem::take(&mut log.bottom)
        || (!paused && (locate || resumed) && anchor.is_none() && jump.is_none())
    {
        scroll = scroll.vertical_scroll_offset(bottom);
    } else if let Some(row) = jump.or(highlight.filter(|_| locate)) {
        let height = (offsets[row + 1] - offsets[row]).min(rect.height());
        let offset = offsets[row] + (height - rect.height()) * 0.5;
        scroll = scroll.vertical_scroll_offset(offset.clamp(0., bottom));
    }
    let shown = scroll.show_viewport(&mut body, |ui, viewport| {
        ui.set_min_height(total);
        let origin = ui.max_rect().min;
        // Use the same baselines and wrapped galleys for hit-testing and painting.
        let row_layout = |row: usize| {
            let (i, r) = events[row];
            let (d, label) = sources[i].as_ref().unwrap();
            let line = Rect::from_min_size(
                origin + vec2(0., offsets[row]),
                vec2(ui.available_width(), offsets[row + 1] - offsets[row]),
            );
            let galley = layout(d, r);
            let y = line.top() + (line.height() - galley.size().y) * 0.5;
            let baseline = first_baseline(&galley).map(|offset| y + offset);
            let cell =
                |x, g: std::sync::Arc<egui::Galley>| (cell_position(line, baseline, x, &g), g);
            let time = d.debug.rx_model.show_timestamp.then(|| {
                let stamp = ui.painter().layout_no_wrap(
                    selection::timestamp(r, short_time).to_owned(),
                    FontId::monospace(11.5),
                    p.color32(idx::MUTED),
                );
                cell(line.left(), stamp)
            });
            let name = label
                .as_ref()
                .map(|g| cell(line.left() + stamp_width, g.clone()));
            let (arrow, col) = direction(r.kind);
            let arrow = ui.painter().layout_no_wrap(
                arrow.to_owned(),
                FontId::monospace(12.),
                p.color32(col),
            );
            let x = line.left() + prefix;
            let cells = Cells {
                time,
                name,
                arrow: cell(x - arrow_width, arrow),
                body: (pos2(x, y), galley),
            };
            (line, baseline, cells)
        };
        let cursor_at = |pos: Pos2| {
            let pos = rect.clamp(pos);
            let row = offsets
                .partition_point(|&y| y <= pos.y - origin.y)
                .saturating_sub(1)
                .min(events.len() - 1);
            let (i, r) = events[row];
            let (line, _, cells) = row_layout(row);
            cells.cursor(
                (r.captured, i, r.id),
                if pos.y > line.bottom() { line.max } else { pos },
            )
        };
        if area.drag_started_by(primary)
            && let Some(pos) = ui.input(|i| i.pointer.press_origin())
        {
            let start = cursor_at(pos);
            log.selection = Some(Selection { start, end: start });
        }
        if selecting
            && let Some(selection) = &mut log.selection
            && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
        {
            selection.end = cursor_at(pos);
        }
        if area.hovered() || area.dragged_by(primary) {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
        let start = offsets
            .partition_point(|&y| y <= viewport.top())
            .saturating_sub(1);
        for row in start..events.len() {
            if offsets[row] >= viewport.bottom() {
                break;
            }
            let (i, r) = events[row];
            let (d, _) = sources[i].as_ref().unwrap();
            let (line, baseline, cells) = row_layout(row);
            if capture_row && ui.rect_contains_pointer(line) {
                log.target = Some(i);
                log.menu.row = Some(record_text(d, r));
            }
            if log.find.as_ref().and_then(|f| f.current) == Some((i, r.id)) {
                ui.painter()
                    .rect_filled(line, 3., p.color32(idx::FIND_CURRENT_BG));
            }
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
                let review = ui.painter().layout_no_wrap(
                    msg,
                    FontId::monospace(11.),
                    p.color32(if primary { idx::TINT_TEXT } else { idx::WARN }),
                );
                let at = cell_position(
                    line,
                    baseline,
                    line.right() - 10. - review.size().x,
                    &review,
                );
                ui.painter().galley(at, review, p.color32(idx::TEXT));
            }
            if let Some((pos, stamp)) = &cells.time {
                let at = Rect::from_min_size(*pos, stamp.size());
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
                    pin = Some(Anchor {
                        device: i,
                        seq: r.id,
                        time: r.captured,
                    });
                }
            }
            if let Some((pos, label)) = &cells.name {
                ui.interact(
                    Rect::from_min_size(*pos, label.size()),
                    ui.scope_id().with(("source", i, r.id)),
                    Sense::hover(),
                )
                .on_hover_ui(|ui| {
                    ui.label(d.title());
                });
            }
            cells.paint(ui, (r.captured, i, r.id), log.selection, log.menu.all, p);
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
    log.menu.can_scroll_down =
        shown.content_size.y - shown.inner_rect.height() - shown.state.clamped_offset().y > 1.;
    pin
}
