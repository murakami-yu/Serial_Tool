//! Reusable v1.8.5 iOS/macOS-style widgets for `egui 0.38`:
//! segmented controls, iOS toggle switches, pill badges, primary/danger/tinted/subtle buttons,
//! `InlineBaudComboBox` (with full keyboard navigation & validation), and crisp painter vector icons.

use egui::{
    Align2, Color32, CornerRadius, FontFamily, FontId, Id, Key, Margin, Order, Pos2, Rect,
    Response, RichText, Sense, Stroke, Ui, Vec2, vec2,
};

use crate::palette::{Palette52, idx};

/// Standard baud rate presets matching v1.8.5 `InlineBaudComboBox`.
pub const BAUD_PRESETS: &[u32] = &[
    1200, 2400, 4800, 9600, 19200, 38400, 57600, 74880, 115200, 230400, 460800, 921600, 1500000,
    2000000, 3000000,
];

pub const MIN_BAUD_INPUT: u32 = 50;
pub const MAX_BAUD_INPUT: u32 = 12_000_000;

/// iOS-style pill segmented control (`SegBg` trough + `SegActive` elevated thumb).
/// Returns `true` if `selected` changed.
pub fn segmented_control(
    ui: &mut Ui,
    palette: &Palette52,
    id_salt: impl egui::AsIdSalt,
    labels: &[&str],
    selected: &mut usize,
    height: f32,
    item_min_width: f32,
) -> bool {
    let mut changed = false;
    let trough_fill = palette.color32(idx::SEG_BG);
    let active_fill = palette.color32(idx::SEG_ACTIVE);
    let sep_stroke = Stroke::new(0.6, palette.color32(idx::SEPARATOR));
    let text_col = palette.color32(idx::TEXT);
    let muted_col = palette.color32(idx::MUTED);
    let hover_col = palette.color32(idx::FILL);

    let radius = (height * 0.32).clamp(6.0, 11.0);
    let inner_radius = (radius - 2.0).max(4.0);
    let btn_h = (height - 4.0).max(18.0);
    let font_id = FontId::new(
        (palette.effective_font_size() - 0.5).clamp(11.0, 14.0),
        FontFamily::Proportional,
    );
    let item_widths: Vec<f32> = labels
        .iter()
        .map(|&label| {
            let text_w = ui.fonts_mut(|f| {
                f.layout_no_wrap(label.to_owned(), font_id.clone(), text_col)
                    .size()
                    .x
            });
            (text_w + 18.0).max(item_min_width)
        })
        .collect();
    let spacing_x = 2.0_f32;
    let total_inner_w = item_widths.iter().sum::<f32>()
        + spacing_x * (labels.len().saturating_sub(1) as f32);

    ui.push_id(id_salt, |ui| {
        egui::Frame::new()
            .fill(trough_fill)
            .stroke(sep_stroke)
            .corner_radius(CornerRadius::same(radius as u8))
            .inner_margin(Margin::same(2))
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    vec2(total_inner_w, btn_h),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = spacing_x;
                        for (i, &label) in labels.iter().enumerate() {
                            let is_sel = *selected == i;
                            let w = item_widths[i];
                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(w, btn_h), Sense::click());
                            let fill = if is_sel {
                                active_fill
                            } else if resp.hovered() {
                                hover_col
                            } else {
                                Color32::TRANSPARENT
                            };
                            if fill != Color32::TRANSPARENT {
                                ui.painter().rect_filled(
                                    rect,
                                    CornerRadius::same(inner_radius as u8),
                                    fill,
                                );
                            }
                            if is_sel {
                                ui.painter().rect_stroke(
                                    rect,
                                    CornerRadius::same(inner_radius as u8),
                                    Stroke::new(0.6, palette.color32(idx::BORDER)),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            let fg = if is_sel { text_col } else { muted_col };
                            ui.painter().text(
                                rect.center(),
                                Align2::CENTER_CENTER,
                                label,
                                font_id.clone(),
                                fg,
                            );
                            if resp.clicked() && *selected != i {
                                *selected = i;
                                changed = true;
                            }
                        }
                    },
                );
            });
    });

    changed
}

/// iOS-style rounded toggle switch (`SwOn` / `SwOff` + white thumb).
pub fn ios_switch(ui: &mut Ui, palette: &Palette52, on: &mut bool) -> Response {
    let desired = vec2(34.0, 19.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(resp.id, *on);
        let bg = if *on {
            palette.color32(idx::SW_ON)
        } else {
            palette.color32(idx::SW_OFF)
        };
        let radius = rect.height() * 0.5;
        ui.painter()
            .rect_filled(rect, CornerRadius::same(radius as u8), bg);
        let thumb_r = radius - 2.0;
        let thumb_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        ui.painter().circle_filled(
            Pos2::new(thumb_x, rect.center().y),
            thumb_r,
            Color32::WHITE,
        );
    }
    resp
}

/// Primary Accent button (`Accent` fill + `AccentFg` text).
pub fn primary_button(ui: &mut Ui, palette: &Palette52, label: &str, min_size: Vec2) -> Response {
    let btn = egui::Button::new(
        RichText::new(label)
            .color(palette.color32(idx::ACCENT_FG))
            .strong(),
    )
    .fill(palette.color32(idx::ACCENT))
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(9))
    .min_size(min_size);
    ui.add(btn)
}

/// Danger button (`Err` fill + `AccentFg` text).
pub fn danger_button(ui: &mut Ui, palette: &Palette52, label: &str, min_size: Vec2) -> Response {
    let btn = egui::Button::new(
        RichText::new(label)
            .color(palette.color32(idx::ACCENT_FG))
            .strong(),
    )
    .fill(palette.color32(idx::ERR))
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(9))
    .min_size(min_size);
    ui.add(btn)
}

/// Tinted accent button (`TintBg` fill + `TintText` text).
pub fn tinted_button(ui: &mut Ui, palette: &Palette52, label: &str, min_size: Vec2) -> Response {
    let btn = egui::Button::new(
        RichText::new(label)
            .color(palette.color32(idx::TINT_TEXT))
            .strong(),
    )
    .fill(palette.color32(idx::TINT_BG))
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(9))
    .min_size(min_size);
    ui.add(btn)
}

/// Subtle borderless rounded button (`Fill` bg + `Text` fg).
pub fn subtle_button(ui: &mut Ui, palette: &Palette52, label: &str, min_size: Vec2) -> Response {
    let btn = egui::Button::new(RichText::new(label).color(palette.color32(idx::TEXT)))
        .fill(palette.color32(idx::FILL))
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(9))
        .min_size(min_size);
    ui.add(btn)
}

/// Pill badge (`Fill` or custom bg/fg).
pub fn pill_badge(ui: &mut Ui, text: &str, bg: Color32, fg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(fg).size(11.0).strong());
        });
}

/// Small status indicator dot.
pub fn status_dot(ui: &mut Ui, color: Color32, diameter: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(diameter, diameter), Sense::hover());
    ui.painter()
        .circle_filled(rect.center(), diameter * 0.5, color);
}

// ---------- InlineBaudComboBox (1:1 port of InlineBaudComboBox.xaml/.cs) ----------

/// Persistent state for v1.8.5 `InlineBaudComboBox`:
/// supports preset list, custom baud input (50..=12,000,000), validation error without closing
/// popup, F4/Up/Down/Enter/Escape keyboard navigation, and rollback when driver rejects.
#[derive(Debug, Clone)]
pub struct BaudComboBoxState {
    pub baud_value: u32,
    pub baud_text: String,
    pub is_open: bool,
    pub custom_input: String,
    pub error_hint: Option<String>,
    pub highlight_idx: usize,
}

impl Default for BaudComboBoxState {
    fn default() -> Self {
        Self::new(115_200)
    }
}

impl BaudComboBoxState {
    #[must_use]
    pub fn new(baud: u32) -> Self {
        let clamped = baud.clamp(MIN_BAUD_INPUT, MAX_BAUD_INPUT);
        let hi = BAUD_PRESETS
            .iter()
            .position(|&b| b == clamped)
            .unwrap_or(8);
        Self {
            baud_value: clamped,
            baud_text: clamped.to_string(),
            is_open: false,
            custom_input: String::new(),
            error_hint: None,
            highlight_idx: hi,
        }
    }

    pub fn sync_external(&mut self, baud: u32) {
        self.baud_value = baud;
        self.baud_text = baud.to_string();
        if let Some(pos) = BAUD_PRESETS.iter().position(|&b| b == baud) {
            self.highlight_idx = pos;
        }
    }

    pub fn open(&mut self) {
        self.is_open = true;
        self.error_hint = None;
        self.custom_input = self.baud_value.to_string();
        if let Some(pos) = BAUD_PRESETS.iter().position(|&b| b == self.baud_value) {
            self.highlight_idx = pos;
        }
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.error_hint = None;
    }

    /// Validate and attempt to commit a custom baud string.
    /// Keeps popup open with error message on invalid input; returns `Some(new_baud)` on valid commit.
    pub fn try_commit_custom(&mut self, raw: &str) -> Option<u32> {
        let trimmed = raw.trim();
        match trimmed.parse::<u32>() {
            Ok(v) if (MIN_BAUD_INPUT..=MAX_BAUD_INPUT).contains(&v) => {
                self.baud_value = v;
                self.baud_text = v.to_string();
                self.is_open = false;
                self.error_hint = None;
                if let Some(pos) = BAUD_PRESETS.iter().position(|&b| b == v) {
                    self.highlight_idx = pos;
                }
                Some(v)
            }
            _ => {
                self.error_hint = Some(format!(
                    "请输入 {MIN_BAUD_INPUT}–{MAX_BAUD_INPUT} 之间的整数"
                ));
                None
            }
        }
    }

    /// Commit a preset baud rate and close dropdown.
    pub fn commit_preset(&mut self, baud: u32) -> u32 {
        self.baud_value = baud;
        self.baud_text = baud.to_string();
        self.is_open = false;
        self.error_hint = None;
        if let Some(pos) = BAUD_PRESETS.iter().position(|&b| b == baud) {
            self.highlight_idx = pos;
        }
        baud
    }

    /// Keyboard navigation handler matching `BaudComboBoxAndLiveReconfigTests`:
    /// F4 opens/toggles, Up/Down navigates presets, Enter commits, Escape cancels.
    pub fn handle_key(&mut self, key: Key) -> Option<u32> {
        match key {
            Key::F4 => {
                if self.is_open {
                    self.close();
                } else {
                    self.open();
                }
                None
            }
            Key::ArrowUp if self.is_open => {
                self.highlight_idx = self.highlight_idx.saturating_sub(1);
                None
            }
            Key::ArrowDown if self.is_open => {
                self.highlight_idx = (self.highlight_idx + 1).min(BAUD_PRESETS.len() - 1);
                None
            }
            Key::Enter if self.is_open => {
                let b = BAUD_PRESETS[self.highlight_idx];
                Some(self.commit_preset(b))
            }
            Key::Escape if self.is_open => {
                self.close();
                None
            }
            _ => None,
        }
    }
}

/// Render `InlineBaudComboBox` and return `Some(committed_baud)` when the user selects or commits a value.
pub fn inline_baud_combo(
    ui: &mut Ui,
    palette: &Palette52,
    id_salt: impl egui::AsIdSalt,
    state: &mut BaudComboBoxState,
    width: f32,
) -> Option<u32> {
    let mut committed: Option<u32> = None;
    let popup_id = ui.make_persistent_id(id_salt).with("baud_popup");

    let desired = vec2(width.max(92.0), 28.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());

    let border_col = if state.is_open || resp.hovered() {
        palette.color32(idx::ACCENT)
    } else {
        palette.color32(idx::CONTROL_BORDER)
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), palette.color32(idx::SEL_BG));
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(if state.is_open { 1.4 } else { 1.0 }, border_col),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 9.0, rect.center().y),
        Align2::LEFT_CENTER,
        &state.baud_text,
        FontId::new(12.5, FontFamily::Monospace),
        palette.color32(idx::TEXT),
    );
    // Chevron down/up
    let cx = rect.right() - 12.0;
    let cy = rect.center().y;
    let chev = if state.is_open {
        [
            Pos2::new(cx - 3.5, cy + 1.5),
            Pos2::new(cx, cy - 2.0),
            Pos2::new(cx + 3.5, cy + 1.5),
        ]
    } else {
        [
            Pos2::new(cx - 3.5, cy - 1.5),
            Pos2::new(cx, cy + 2.0),
            Pos2::new(cx + 3.5, cy - 1.5),
        ]
    };
    ui.painter().add(egui::Shape::line(
        chev.to_vec(),
        Stroke::new(1.5, palette.color32(idx::MUTED)),
    ));

    if resp.clicked() {
        if state.is_open {
            state.close();
        } else {
            state.open();
        }
    }

    if state.is_open {
        let popup_pos = Pos2::new(rect.left(), rect.bottom() + 4.0);
        let area_resp = egui::Area::new(popup_id)
            .order(Order::Foreground)
            .fade_in(false)
            .fixed_pos(popup_pos)
            .show(ui.ctx(), |ui| {
                egui::Frame::new()
                    .fill(palette.color32(idx::POP_BG))
                    .stroke(Stroke::new(1.0, palette.color32(idx::BORDER)))
                    .corner_radius(CornerRadius::same(11))
                    .inner_margin(Margin::same(6))
                    .shadow(ui.style().visuals.popup_shadow)
                    .show(ui, |ui| {
                        ui.set_min_width(width.max(164.0));
                        egui::ScrollArea::vertical()
                            .max_height(210.0)
                            .show(ui, |ui| {
                                for (i, &preset) in BAUD_PRESETS.iter().enumerate() {
                                    let is_cur = preset == state.baud_value;
                                    let is_hi = i == state.highlight_idx;
                                    let row_fill = if is_cur {
                                        palette.color32(idx::TINT_BG)
                                    } else if is_hi {
                                        palette.color32(idx::HOVER)
                                    } else {
                                        Color32::TRANSPARENT
                                    };
                                    let row_fg = if is_cur {
                                        palette.color32(idx::TINT_TEXT)
                                    } else {
                                        palette.color32(idx::TEXT)
                                    };
                                    let row_btn = egui::Button::new(
                                        RichText::new(preset.to_string())
                                            .monospace()
                                            .color(row_fg),
                                    )
                                    .fill(row_fill)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(vec2(ui.available_width(), 24.0));
                                    if ui.add(row_btn).clicked() {
                                        committed = Some(state.commit_preset(preset));
                                    }
                                }
                            });
                        ui.separator();
                        ui.label(
                            RichText::new("自定义波特率 (50–12M)")
                                .size(11.0)
                                .color(palette.color32(idx::MUTED)),
                        );
                        ui.horizontal(|ui| {
                            let ed = ui.add(
                                egui::TextEdit::singleline(&mut state.custom_input)
                                    .desired_width(98.0)
                                    .font(FontId::new(12.0, FontFamily::Monospace)),
                            );
                            let enter = ed.lost_focus()
                                && ui.input(|inp| inp.key_pressed(Key::Enter));
                            if primary_button(ui, palette, "应用", vec2(46.0, 24.0)).clicked()
                                || enter
                            {
                                let raw = state.custom_input.clone();
                                if let Some(b) = state.try_commit_custom(&raw) {
                                    committed = Some(b);
                                }
                            }
                        });
                        if let Some(ref err) = state.error_hint {
                            ui.label(
                                RichText::new(err)
                                    .size(11.0)
                                    .color(palette.color32(idx::ERR)),
                            );
                        }
                    });
            });

        // Close popup if user clicks outside both trigger and popup or hits Escape
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            state.close();
        } else if ui.input(|i| i.pointer.any_pressed())
            && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
            && !rect.contains(pos)
            && !area_resp.response.rect.contains(pos)
        {
            state.close();
        }
    }

    committed
}

// ---------- Vector Icons (zero font glyph dependency -> never renders tofu!) ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VectorIcon {
    Palette,
    Feedback,
    Update,
    Minimize,
    Maximize,
    Restore,
    Close,
    Refresh,
    SidebarRight,
    Folder,
    Search,
    Filter,
    Plus,
    Trash,
    Info,
}

/// Draw SerialTool's signature S1 dual-flow "S" app logo vector.
pub fn draw_app_s1_icon(painter: &egui::Painter, rect: Rect, text_col: Color32, accent: Color32) {
    let s = rect.width().min(rect.height());
    let ox = rect.center().x - s * 0.5;
    let oy = rect.center().y - s * 0.5;
    let pt = |x: f32, y: f32| Pos2::new(ox + x * s / 24.0, oy + y * s / 24.0);
    let main_stroke = Stroke::new(1.8, text_col);
    let arrow_stroke = Stroke::new(1.8, accent);

    // S-curve stylized dual flow
    painter.add(egui::Shape::line(
        vec![
            pt(17.5, 6.5),
            pt(9.0, 6.5),
            pt(6.5, 9.0),
            pt(9.0, 12.0),
            pt(15.0, 12.0),
            pt(17.5, 15.0),
            pt(15.0, 17.5),
            pt(6.5, 17.5),
        ],
        main_stroke,
    ));
    // Upper-right arrow head
    painter.add(egui::Shape::line(
        vec![pt(15.0, 4.0), pt(18.0, 6.5), pt(15.0, 9.0)],
        arrow_stroke,
    ));
    // Lower-left arrow head
    painter.add(egui::Shape::line(
        vec![pt(9.0, 15.0), pt(6.0, 17.5), pt(9.0, 20.0)],
        arrow_stroke,
    ));
}

/// Paint crisp vector icon inside `rect` with `color`.
pub fn paint_vector_icon(painter: &egui::Painter, rect: Rect, icon: VectorIcon, color: Color32) {
    let c = rect.center();
    let r = (rect.width().min(rect.height()) * 0.34).max(4.0);
    let st = Stroke::new(1.55, color);

    match icon {
        VectorIcon::Palette => {
            painter.circle_stroke(c, r, st);
            painter.circle_filled(Pos2::new(c.x - r * 0.42, c.y - r * 0.25), 1.3, color);
            painter.circle_filled(Pos2::new(c.x + r * 0.05, c.y - r * 0.48), 1.3, color);
            painter.circle_filled(Pos2::new(c.x + r * 0.45, c.y - r * 0.12), 1.3, color);
            painter.circle_filled(Pos2::new(c.x + r * 0.22, c.y + r * 0.38), 1.6, color);
        }
        VectorIcon::Feedback => {
            let b = Rect::from_center_size(Pos2::new(c.x, c.y - 1.0), vec2(r * 2.0, r * 1.45));
            painter.rect_stroke(b, CornerRadius::same(3), st, egui::StrokeKind::Middle);
            painter.line_segment(
                [Pos2::new(b.left() + 3.0, b.bottom()), Pos2::new(b.left() + 2.0, b.bottom() + 3.0)],
                st,
            );
            painter.line_segment(
                [Pos2::new(b.left() + 2.0, b.bottom() + 3.0), Pos2::new(b.left() + 6.5, b.bottom())],
                st,
            );
        }
        VectorIcon::Update => {
            // Down-arrow into tray
            painter.line_segment([Pos2::new(c.x, c.y - r), Pos2::new(c.x, c.y + r * 0.45)], st);
            painter.add(egui::Shape::line(
                vec![
                    Pos2::new(c.x - r * 0.55, c.y - r * 0.05),
                    Pos2::new(c.x, c.y + r * 0.5),
                    Pos2::new(c.x + r * 0.55, c.y - r * 0.05),
                ],
                st,
            ));
            painter.line_segment(
                [Pos2::new(c.x - r * 0.85, c.y + r * 0.9), Pos2::new(c.x + r * 0.85, c.y + r * 0.9)],
                st,
            );
        }
        VectorIcon::Minimize => {
            painter.line_segment([Pos2::new(c.x - r, c.y), Pos2::new(c.x + r, c.y)], st);
        }
        VectorIcon::Maximize => {
            let b = Rect::from_center_size(c, Vec2::splat(r * 1.8));
            painter.rect_stroke(b, CornerRadius::same(2), st, egui::StrokeKind::Middle);
        }
        VectorIcon::Restore => {
            let front = Rect::from_center_size(Pos2::new(c.x - 1.2, c.y + 1.2), Vec2::splat(r * 1.45));
            painter.rect_stroke(front, CornerRadius::same(2), st, egui::StrokeKind::Middle);
            painter.add(egui::Shape::line(
                vec![
                    Pos2::new(front.left() + 2.5, front.top() - 2.5),
                    Pos2::new(front.right() + 2.5, front.top() - 2.5),
                    Pos2::new(front.right() + 2.5, front.bottom() - 2.5),
                ],
                st,
            ));
        }
        VectorIcon::Close => {
            let d = r * 0.85;
            painter.line_segment([Pos2::new(c.x - d, c.y - d), Pos2::new(c.x + d, c.y + d)], st);
            painter.line_segment([Pos2::new(c.x + d, c.y - d), Pos2::new(c.x - d, c.y + d)], st);
        }
        VectorIcon::Refresh => {
            painter.circle_stroke(c, r * 0.85, st);
            painter.add(egui::Shape::line(
                vec![
                    Pos2::new(c.x + r * 0.35, c.y - r * 0.95),
                    Pos2::new(c.x + r * 0.9, c.y - r * 0.45),
                    Pos2::new(c.x + r * 0.3, c.y - r * 0.25),
                ],
                st,
            ));
        }
        VectorIcon::SidebarRight => {
            let b = Rect::from_center_size(c, vec2(r * 2.1, r * 1.7));
            painter.rect_stroke(b, CornerRadius::same(2), st, egui::StrokeKind::Middle);
            let split_x = b.right() - b.width() * 0.34;
            painter.line_segment([Pos2::new(split_x, b.top()), Pos2::new(split_x, b.bottom())], st);
        }
        VectorIcon::Folder => {
            let b = Rect::from_center_size(Pos2::new(c.x, c.y + 1.0), vec2(r * 2.1, r * 1.45));
            painter.rect_stroke(b, CornerRadius::same(2), st, egui::StrokeKind::Middle);
            painter.line_segment(
                [Pos2::new(b.left(), b.top()), Pos2::new(b.left() + r * 0.8, b.top() - 2.5)],
                st,
            );
        }
        VectorIcon::Search => {
            let cc = Pos2::new(c.x - 1.5, c.y - 1.5);
            painter.circle_stroke(cc, r * 0.72, st);
            painter.line_segment(
                [
                    Pos2::new(cc.x + r * 0.52, cc.y + r * 0.52),
                    Pos2::new(c.x + r * 0.95, c.y + r * 0.95),
                ],
                st,
            );
        }
        VectorIcon::Filter => {
            painter.add(egui::Shape::line(
                vec![
                    Pos2::new(c.x - r * 0.9, c.y - r * 0.65),
                    Pos2::new(c.x + r * 0.9, c.y - r * 0.65),
                    Pos2::new(c.x + r * 0.2, c.y + r * 0.1),
                    Pos2::new(c.x + r * 0.2, c.y + r * 0.85),
                    Pos2::new(c.x - r * 0.2, c.y + r * 0.6),
                    Pos2::new(c.x - r * 0.2, c.y + r * 0.1),
                    Pos2::new(c.x - r * 0.9, c.y - r * 0.65),
                ],
                st,
            ));
        }
        VectorIcon::Plus => {
            painter.line_segment([Pos2::new(c.x - r * 0.85, c.y), Pos2::new(c.x + r * 0.85, c.y)], st);
            painter.line_segment([Pos2::new(c.x, c.y - r * 0.85), Pos2::new(c.x, c.y + r * 0.85)], st);
        }
        VectorIcon::Trash => {
            let b = Rect::from_center_size(Pos2::new(c.x, c.y + 1.5), vec2(r * 1.35, r * 1.5));
            painter.rect_stroke(b, CornerRadius::same(2), st, egui::StrokeKind::Middle);
            painter.line_segment(
                [Pos2::new(b.left() - 2.0, b.top()), Pos2::new(b.right() + 2.0, b.top())],
                st,
            );
        }
        VectorIcon::Info => {
            painter.circle_stroke(c, r * 0.9, st);
            painter.circle_filled(Pos2::new(c.x, c.y - r * 0.35), 1.1, color);
            painter.line_segment([Pos2::new(c.x, c.y - r * 0.05), Pos2::new(c.x, c.y + r * 0.5)], st);
        }
    }
}

/// Borderless icon button matching `BorderlessIconButton` in `DesignSystem.xaml`.
pub fn icon_button(
    ui: &mut Ui,
    palette: &Palette52,
    icon: VectorIcon,
    tooltip: &str,
    active: bool,
    danger_hover: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    let bg = if danger_hover && resp.hovered() {
        palette.color32(idx::ERR)
    } else if active {
        palette.color32(idx::TINT_BG)
    } else if resp.hovered() {
        palette.color32(idx::FILL)
    } else {
        Color32::TRANSPARENT
    };
    let fg = if danger_hover && resp.hovered() {
        Color32::WHITE
    } else if active {
        palette.color32(idx::TINT_TEXT)
    } else if resp.hovered() {
        palette.color32(idx::TEXT)
    } else {
        palette.color32(idx::MUTED)
    };
    if bg != Color32::TRANSPARENT {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), bg);
    }
    paint_vector_icon(ui.painter(), rect, icon, fg);
    resp.on_hover_text(tooltip)
}

/// Draw checkerboard pattern inside `rect` (used behind semi-transparent ARGB previews).
pub fn paint_checkerboard(painter: &egui::Painter, rect: Rect, cell_size: f32) {
    let c1 = Color32::from_gray(224);
    let c2 = Color32::from_gray(184);
    let cols = (rect.width() / cell_size).ceil() as usize;
    let rows = (rect.height() / cell_size).ceil() as usize;
    for r in 0..rows {
        for c in 0..cols {
            let x0 = rect.left() + c as f32 * cell_size;
            let y0 = rect.top() + r as f32 * cell_size;
            let x1 = (x0 + cell_size).min(rect.right());
            let y1 = (y0 + cell_size).min(rect.bottom());
            let col = if (r + c) % 2 == 0 { c1 } else { c2 };
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1)),
                0.0,
                col,
            );
        }
    }
}

/// Draw a small wavy red underline under `[x0, x1]` at `y` (for HEX syntax diagnostics).
pub fn paint_wavy_underline(painter: &egui::Painter, x0: f32, x1: f32, y: f32, color: Color32) {
    if x1 <= x0 + 1.0 {
        return;
    }
    let step = 3.0;
    let amp = 1.6;
    let mut pts = Vec::new();
    let mut x = x0;
    let mut up = true;
    while x <= x1 {
        pts.push(Pos2::new(x, if up { y - amp } else { y + amp }));
        up = !up;
        x += step;
    }
    if pts.len() >= 2 {
        painter.add(egui::Shape::line(pts, Stroke::new(1.3, color)));
    }
}

/// Helper to create a deterministic `Id` cleanly.
#[must_use]
pub fn id_with(prefix: &str, n: usize) -> Id {
    Id::NULL.with((prefix, n))
}
