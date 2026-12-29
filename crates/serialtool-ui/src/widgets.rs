//! Reusable 1:1 v1.8.5 iOS/macOS-style widgets for `egui 0.38` (`DesignSystem.xaml`):
//! - `segmented_control` & `segmented_control_icons` (with optional `IconId` + accent active icon)
//! - `ios_switch` (36×20) & `ios_switch_xs` (30×17)
//! - `rounded_checkbox` (blue-filled 17×17 rounded check matching `RoundedCheckBoxStyle`)
//! - `styled_combo` (v1.8.5 `Style A` dropdown with crisp `IconId::ChevronDown`)
//! - `borderless_icon_btn`, `circle_icon_btn` (`AgyIconButton`), `circle_send_btn` (`AgySendButton`/`Sm`)
//! - `icon_text_button` (Primary / Danger / Tinted / Subtle / Ghost / Pill)
//! - `InlineBaudComboBox` (centered readout + preset list + custom 50..12M input + keyboard nav)
//! - `QuickColorPopover` (inline HSV + 8 swatches + HEX for TX/RX colors & Field Plot curve swatches).

use egui::{
    Align2, Color32, CornerRadius, FontFamily, FontId, Id, Key, Margin, Mesh, Order, Pos2, Rect,
    Response, RichText, Sense, Shape, Stroke, Ui, Vec2, vec2,
};

use crate::anim::{
    animate_bool_cubic, animate_entrance, animate_hover, animate_segment_pill, lerp_color,
    lerp_f32, scale_alpha,
};
use crate::icons::{IconId, paint_app_logo, paint_icon, paint_icon_stroke};
use crate::palette::{
    ARGBColor, Palette52, QUICK_SWATCHES, ensure_chromatic_for_hue_pick, hsv_to_argb, idx,
    rgb_to_hsv,
};

/// Standard baud rate presets matching v1.8.5 `InlineBaudComboBox`.
pub const BAUD_PRESETS: &[u32] = &[
    1200, 2400, 4800, 9600, 19200, 38400, 57600, 74880, 115200, 230400, 460800, 921600, 1500000,
    2000000, 3000000,
];

pub const MIN_BAUD_INPUT: u32 = 50;
pub const MAX_BAUD_INPUT: u32 = 12_000_000;

/// Visual button variants matching `DesignSystem.xaml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Danger,
    Tinted,
    Subtle,
    Ghost,
    Pill,
}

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
    let items: Vec<(Option<IconId>, &str)> = labels.iter().map(|&l| (None, l)).collect();
    segmented_control_icons(
        ui,
        palette,
        id_salt,
        &items,
        selected,
        height,
        item_min_width,
        false,
    )
}

/// v1.8.5 `SegmentedControl` supporting optional exact `IconId` left of each label.
/// When `accent_active_icon` is true (e.g. `AppTitleBar`'s 5-view `WinSwitcher`),
/// the active segment's icon is tinted with `Accent` while text stays crisp `Text`.
#[allow(clippy::too_many_arguments)]
pub fn segmented_control_icons(
    ui: &mut Ui,
    palette: &Palette52,
    id_salt: impl egui::AsIdSalt,
    items: &[(Option<IconId>, &str)],
    selected: &mut usize,
    height: f32,
    item_min_width: f32,
    accent_active_icon: bool,
) -> bool {
    segmented_control_with_menu(
        ui, palette, id_salt, items, selected, height, item_min_width, accent_active_icon, None,
    )
    .0
}

/// Optionally reserve a chevron and return the corresponding button as a popup anchor.
#[allow(clippy::too_many_arguments)]
pub(crate) fn segmented_control_with_menu(
    ui: &mut Ui,
    palette: &Palette52,
    id_salt: impl egui::AsIdSalt,
    items: &[(Option<IconId>, &str)],
    selected: &mut usize,
    height: f32,
    item_min_width: f32,
    accent_active_icon: bool,
    menu: Option<usize>,
) -> (bool, Option<Response>) {
    let mut menu_response = None;
    let mut changed = false;
    let trough_fill = palette.color32(idx::SEG_BG);
    let active_fill = palette.color32(idx::SEG_ACTIVE);
    let sep_stroke = Stroke::new(0.75, palette.color32(idx::SEPARATOR));
    let text_col = palette.color32(idx::TEXT);
    let muted_col = palette.color32(idx::MUTED);
    // Exact v1.8.5 SegmentedControl.cs:448 (`HoverBrush`, NOT heavy `FillBrush`!)
    let hover_col = palette.color32(idx::HOVER);
    let accent_col = palette.color32(idx::ACCENT);

    let radius = (height * 0.31).clamp(7.0, 11.0);
    let inner_radius = (radius - 2.0).max(5.0);
    let btn_h = (height - 4.0).max(18.0);
    let font_size = if height >= 30.0 {
        12.5
    } else {
        (palette.effective_font_size() - 0.5).clamp(11.0, 13.0)
    };
    let font_id = FontId::new(font_size, FontFamily::Proportional);
    let icon_sz = if height >= 30.0 { 14.0 } else { 12.5 };
    let icon_gap = 5.0_f32;

    let item_widths: Vec<f32> = items
        .iter()
        .map(|&(ico, label)| {
            let text_w = ui.fonts_mut(|f| {
                f.layout_no_wrap(label.to_owned(), font_id.clone(), text_col)
                    .size()
                    .x
            });
            let extra = if ico.is_some() { icon_sz + icon_gap } else { 0.0 };
            (text_w + extra + 18.0).max(item_min_width)
        })
        .collect();
    let spacing_x = 2.0_f32;
    let total_inner_w =
        item_widths.iter().sum::<f32>() + spacing_x * (items.len().saturating_sub(1) as f32);

    ui.push_id(id_salt, |ui| {
        let seg_id = ui.scope_id().with("seg_pill");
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
                        let trough_rect = ui.max_rect();

                        // Pass 1: allocate all segment slots and detect clicks so the pill animates
                        // immediately on the click frame (exact v1.8.5 SegmentedControl.cs feel).
                        let mut slots: Vec<(Rect, Response)> = Vec::with_capacity(items.len());
                        for (i, _) in items.iter().enumerate() {
                            let w = item_widths[i];
                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(w, btn_h), Sense::click());
                            if resp.clicked() && *selected != i {
                                *selected = i;
                                changed = true;
                            }
                            if menu == Some(i) {
                                menu_response = Some(resp.clone());
                            }
                            slots.push((rect, resp));
                        }

                        // Pass 2: smooth hover fills under non-selected items
                        let clip_painter = ui.painter().with_clip_rect(trough_rect);
                        for (i, (rect, resp)) in slots.iter().enumerate() {
                            let is_sel = *selected == i;
                            let hov_t = animate_hover(
                                ui.ctx(),
                                seg_id.with(("seg_hov", i)),
                                !is_sel && resp.hovered(),
                            );
                            if hov_t > 0.01 {
                                clip_painter.rect_filled(
                                    *rect,
                                    CornerRadius::same(inner_radius as u8),
                                    scale_alpha(hover_col, hov_t),
                                );
                            }
                        }

                        // Pass 3: v1.8.5 220ms CubicEase EaseOut sliding elevated active pill
                        // clipped strictly inside trough bounds (`ClipToBounds`).
                        if let Some((sel_rect, _)) = slots.get(*selected) {
                            let rel_x = (sel_rect.left() - trough_rect.left()).max(0.0);
                            let (anim_x, anim_w) = animate_segment_pill(
                                ui.ctx(),
                                seg_id,
                                *selected,
                                rel_x,
                                sel_rect.width(),
                            );
                            let pill_left =
                                (trough_rect.left() + anim_x).clamp(trough_rect.left(), trough_rect.right());
                            let pill_right =
                                (pill_left + anim_w).clamp(pill_left, trough_rect.right());
                            let pill_rect = Rect::from_min_max(
                                Pos2::new(pill_left, sel_rect.top()),
                                Pos2::new(pill_right, sel_rect.bottom()),
                            );
                            let shadow_r = pill_rect.translate(vec2(0.0, 1.0));
                            // Exact v1.8.5 SegmentedControl.cs:113-114 ThumbShadowBrush (#18) & ThumbStrokeBrush (#12)
                            clip_painter.rect_filled(
                                shadow_r,
                                CornerRadius::same(inner_radius as u8),
                                Color32::from_black_alpha(if palette.is_dark_theme() {
                                    48
                                } else {
                                    0x18
                                }),
                            );
                            clip_painter.rect_filled(
                                pill_rect,
                                CornerRadius::same(inner_radius as u8),
                                active_fill,
                            );
                            clip_painter.rect_stroke(
                                pill_rect,
                                CornerRadius::same(inner_radius as u8),
                                Stroke::new(
                                    0.75,
                                    if palette.is_dark_theme() {
                                        Color32::from_white_alpha(0x18)
                                    } else {
                                        Color32::from_black_alpha(0x12)
                                    },
                                ),
                                egui::StrokeKind::Inside,
                            );
                        }

                        // Pass 4: crisp icons & labels painted on top of the sliding pill
                        for (i, (&(ico, label), (rect, resp))) in
                            items.iter().zip(slots.iter()).enumerate()
                        {
                            let is_sel = *selected == i;
                            let fg_t = animate_bool_cubic(
                                ui.ctx(),
                                seg_id.with(("seg_fg", i)),
                                is_sel || resp.hovered(),
                                0.14,
                                0.14,
                            );
                            let fg = lerp_color(muted_col, text_col, fg_t);

                            if let Some(icon_id) = ico {
                                let text_w = ui.fonts_mut(|f| {
                                    f.layout_no_wrap(label.to_owned(), font_id.clone(), fg)
                                        .size()
                                        .x
                                });
                                let arrow_w = if menu == Some(i) { 15.0 } else { 0.0 };
                                let content_w = icon_sz + icon_gap + text_w + arrow_w;
                                let start_x = rect.center().x - content_w * 0.5;
                                if menu == Some(i) {
                                    paint_icon(
                                        ui,
                                        Pos2::new(start_x + content_w - 6.0, rect.center().y),
                                        15.0,
                                        IconId::ChevronDown,
                                        fg,
                                    );
                                }
                                let icon_tint = if accent_active_icon {
                                    let sel_t = animate_bool_cubic(
                                        ui.ctx(),
                                        seg_id.with(("seg_acc", i)),
                                        is_sel,
                                        0.16,
                                        0.14,
                                    );
                                    lerp_color(fg, accent_col, sel_t)
                                } else {
                                    fg
                                };
                                paint_icon(
                                    ui,
                                    Pos2::new(start_x + icon_sz * 0.5, rect.center().y),
                                    icon_sz,
                                    icon_id,
                                    icon_tint,
                                );
                                ui.painter().text(
                                    Pos2::new(start_x + icon_sz + icon_gap, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    label,
                                    font_id.clone(),
                                    fg,
                                );
                            } else {
                                ui.painter().text(
                                    rect.center(),
                                    Align2::CENTER_CENTER,
                                    label,
                                    font_id.clone(),
                                    fg,
                                );
                            }
                        }
                    },
                );
            });
    });

    (changed, menu_response)
}

/// iOS-style toggle switch (`ToggleSwitchStyle`: 38×22, `SwOn` / `SwOff` + white thumb with subtle shadow).
pub fn ios_switch(ui: &mut Ui, palette: &Palette52, on: &mut bool) -> Response {
    ios_switch_sized(ui, palette, on, vec2(38.0, 22.0))
}

/// Compact iOS-style toggle switch (`ToggleSwitchXsStyle`: 30×17, used in sidebar rows, Multi-Frame cyclic, Field Plot).
pub fn ios_switch_xs(ui: &mut Ui, palette: &Palette52, on: &mut bool) -> Response {
    ios_switch_sized(ui, palette, on, vec2(30.0, 17.0))
}

fn ios_switch_sized(ui: &mut Ui, palette: &Palette52, on: &mut bool, desired: Vec2) -> Response {
    let enabled = ui.is_enabled();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, mut resp) = ui.allocate_exact_size(desired, sense);
    if enabled && resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        // Exact v1.8.5 ToggleSwitchBehavior timings (CubicEase EaseOut, zero first-frame bounce):
        // Std (38x22): slide 180ms on / 160ms off, track 160ms on / 150ms off
        // Xs  (30x17): slide 160ms on / 150ms off, track 150ms on / 140ms off
        let is_compact = desired.x <= 32.0;
        let (slide_on, slide_off, track_on, track_off) = if is_compact {
            (0.16, 0.15, 0.15, 0.14)
        } else {
            (0.18, 0.16, 0.16, 0.15)
        };
        let slide_t = animate_bool_cubic(ui.ctx(), resp.id.with("sw_slide"), *on, slide_on, slide_off);
        let track_t = animate_bool_cubic(ui.ctx(), resp.id.with("sw_track"), *on, track_on, track_off);
        let press_t = animate_bool_cubic(
            ui.ctx(),
            resp.id.with("sw_press"),
            enabled && resp.is_pointer_button_down_on(),
            0.09,
            0.12,
        );
        let alpha_mul = if enabled { 1.0 } else { 0.55 };

        let bg = scale_alpha(
            lerp_color(
                palette.color32(idx::SW_OFF),
                palette.color32(idx::SW_ON),
                track_t,
            ),
            alpha_mul,
        );
        let radius = rect.height() * 0.5;
        ui.painter()
            .rect_filled(rect, CornerRadius::same(radius.round() as u8), bg);

        let thumb_r = (radius - 2.0).max(5.0);
        let thumb_d = thumb_r * 2.0;
        let extra_w = lerp_f32(0.0, if is_compact { 2.0 } else { 2.6 }, press_t);
        let left_bound = rect.left() + 2.0;
        let right_bound = rect.right() - 2.0 - (thumb_d + extra_w);
        let thumb_x = lerp_f32(left_bound, right_bound.max(left_bound), slide_t);
        let thumb_rect = Rect::from_min_size(
            Pos2::new(thumb_x, rect.center().y - thumb_r),
            vec2(thumb_d + extra_w, thumb_d),
        );
        let thumb_cr = CornerRadius::same(thumb_r.round() as u8);
        ui.painter().rect_filled(
            thumb_rect.translate(vec2(0.0, 0.85)),
            thumb_cr,
            scale_alpha(Color32::from_black_alpha(30), alpha_mul),
        );
        ui.painter()
            .rect_filled(thumb_rect, thumb_cr, scale_alpha(Color32::WHITE, alpha_mul));
        ui.painter().rect_stroke(
            thumb_rect,
            thumb_cr,
            Stroke::new(0.6, scale_alpha(Color32::from_black_alpha(22), alpha_mul)),
            egui::StrokeKind::Inside,
        );
    }
    resp
}

/// Rounded macOS/iOS checkbox matching `RoundedCheckBoxStyle` (17×17, 5px corners, blue `Accent` fill + crisp white `IconId::Check`).
pub fn rounded_checkbox(ui: &mut Ui, palette: &Palette52, checked: &mut bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(17.0, 17.0), Sense::click());
    if resp.clicked() {
        *checked = !*checked;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let r = CornerRadius::same(5);
        let check_t = animate_bool_cubic(ui.ctx(), resp.id.with("cb_chk"), *checked, 0.14, 0.12);
        let hov_t = animate_hover(ui.ctx(), resp.id.with("cb_hov"), resp.hovered());

        let unchecked_bg = lerp_color(
            palette.color32(idx::INPUT_BG),
            palette.color32(idx::TINT_BG),
            hov_t,
        );
        let fill = lerp_color(unchecked_bg, palette.color32(idx::ACCENT), check_t);
        let unchecked_border = lerp_color(
            palette.color32(idx::CONTROL_BORDER),
            palette.color32(idx::ACCENT),
            hov_t,
        );
        let border = lerp_color(unchecked_border, palette.color32(idx::ACCENT), check_t);

        ui.painter().rect_filled(rect, r, fill);
        if check_t < 0.99 {
            ui.painter()
                .rect_stroke(rect, r, Stroke::new(1.1, border), egui::StrokeKind::Inside);
        }
        if check_t > 0.05 {
            let fg = scale_alpha(palette.color32(idx::ACCENT_FG), check_t);
            paint_icon_stroke(ui, rect.center(), 12.5, IconId::Check, fg, 2.2);
        }
    }
    resp
}

/// Primary Accent button (`Accent` fill + `AccentFg` text).
pub fn primary_button(ui: &mut Ui, palette: &Palette52, label: &str, min_size: Vec2) -> Response {
    icon_text_button(ui, palette, ButtonKind::Primary, None, label, min_size)
}

/// Danger button (`Err` fill + `AccentFg` text).
pub fn danger_button(ui: &mut Ui, palette: &Palette52, label: &str, min_size: Vec2) -> Response {
    icon_text_button(ui, palette, ButtonKind::Danger, None, label, min_size)
}

/// Tinted accent button (`TintBg` fill + `TintText` text).
pub fn tinted_button(ui: &mut Ui, palette: &Palette52, label: &str, min_size: Vec2) -> Response {
    icon_text_button(ui, palette, ButtonKind::Tinted, None, label, min_size)
}

/// Subtle borderless rounded button (`Fill` bg + `Text` fg).
pub fn subtle_button(ui: &mut Ui, palette: &Palette52, label: &str, min_size: Vec2) -> Response {
    icon_text_button(ui, palette, ButtonKind::Subtle, None, label, min_size)
}

/// Unified v1.8.5 button with optional crisp `IconId` + label (`Primary / Danger / Tinted / Subtle / Ghost / Pill`).
pub fn icon_text_button(
    ui: &mut Ui,
    palette: &Palette52,
    kind: ButtonKind,
    icon: Option<IconId>,
    label: &str,
    min_size: Vec2,
) -> Response {
    let font_sz = if min_size.y >= 33.0 { 13.0 } else { 12.0 };
    let font_id = FontId::new(font_sz, FontFamily::Proportional);
    let icon_sz = if min_size.y >= 33.0 { 15.0 } else { 13.0 };
    let gap = 5.5_f32;
    let text_w = if label.is_empty() {
        0.0
    } else {
        ui.fonts_mut(|f| {
            f.layout_no_wrap(label.to_owned(), font_id.clone(), Color32::WHITE)
                .size()
                .x
        })
    };
    let content_w = if icon.is_some() && !label.is_empty() {
        icon_sz + gap + text_w
    } else if icon.is_some() {
        icon_sz
    } else {
        text_w
    };
    let desired = vec2((content_w + 20.0).max(min_size.x), min_size.y.max(24.0));
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let enabled = ui.is_enabled();

    let (base_bg, hover_bg, base_fg, border_col, radius) = match kind {
        ButtonKind::Primary => (
            palette.color32(idx::ACCENT),
            palette.color32(idx::ACCENT),
            palette.color32(idx::ACCENT_FG),
            Color32::TRANSPARENT,
            if desired.y >= 33.0 { 10 } else { 9 },
        ),
        ButtonKind::Danger => (
            palette.color32(idx::ERR),
            palette.color32(idx::ERR),
            palette.color32(idx::ACCENT_FG),
            Color32::TRANSPARENT,
            if desired.y >= 33.0 { 10 } else { 9 },
        ),
        ButtonKind::Tinted => (
            palette.color32(idx::TINT_BG),
            palette.color32(idx::SELECTED),
            palette.color32(idx::TINT_TEXT),
            Color32::TRANSPARENT,
            9,
        ),
        ButtonKind::Subtle => (
            palette.color32(idx::FILL),
            palette.color32(idx::FILL2),
            palette.color32(idx::TEXT),
            Color32::TRANSPARENT,
            9,
        ),
        ButtonKind::Ghost => (
            Color32::TRANSPARENT,
            palette.color32(idx::FILL),
            palette.color32(idx::MUTED),
            Color32::TRANSPARENT,
            8,
        ),
        ButtonKind::Pill => (
            palette.color32(idx::PANEL),
            palette.color32(idx::FILL),
            palette.color32(idx::TEXT),
            palette.color32(idx::CONTROL_BORDER),
            (desired.y * 0.5).round() as u8,
        ),
    };

    let hov_t = animate_hover(ui.ctx(), resp.id.with("btn_hov"), resp.hovered() && enabled);
    let press_t = animate_bool_cubic(
        ui.ctx(),
        resp.id.with("btn_prs"),
        resp.is_pointer_button_down_on() && enabled,
        0.07,
        0.10,
    );

    let mut bg = match kind {
        ButtonKind::Primary | ButtonKind::Danger => {
            scale_alpha(base_bg, lerp_f32(1.0, 0.90, hov_t))
        }
        _ => lerp_color(base_bg, hover_bg, hov_t),
    };
    let mut fg = if kind == ButtonKind::Ghost {
        lerp_color(base_fg, palette.color32(idx::TEXT), hov_t)
    } else {
        base_fg
    };
    if !enabled {
        bg = Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), (u16::from(bg.a()) * 45 / 100) as u8);
        fg = Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), (u16::from(fg.a()) * 55 / 100) as u8);
    } else if press_t > 0.01 {
        bg = scale_alpha(bg, lerp_f32(1.0, 0.84, press_t));
    }

    if bg != Color32::TRANSPARENT {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(radius), bg);
    }
    if border_col != Color32::TRANSPARENT {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(radius),
            Stroke::new(1.0, border_col),
            egui::StrokeKind::Inside,
        );
    }

    let start_x = rect.center().x - content_w * 0.5;
    let icon_tint = if kind == ButtonKind::Subtle || kind == ButtonKind::Pill {
        if enabled {
            palette.color32(idx::MUTED)
        } else {
            fg
        }
    } else {
        fg
    };
    if let Some(ico) = icon {
        paint_icon_stroke(
            ui,
            Pos2::new(start_x + icon_sz * 0.5, rect.center().y),
            icon_sz,
            ico,
            icon_tint,
            if desired.y >= 33.0 { 1.75 } else { 1.65 },
        );
        if !label.is_empty() {
            ui.painter().text(
                Pos2::new(start_x + icon_sz + gap, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                font_id,
                fg,
            );
        }
    } else if !label.is_empty() {
        ui.painter()
            .text(rect.center(), Align2::CENTER_CENTER, label, font_id, fg);
    }

    resp
}

/// Borderless icon button using exact `IconId` (`BorderlessIconButton` in `DesignSystem.xaml`).
pub fn borderless_icon_btn(
    ui: &mut Ui,
    palette: &Palette52,
    icon: IconId,
    btn_size: f32,
    icon_size: f32,
    tooltip: &str,
    active: bool,
    danger_hover: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(btn_size, btn_size), Sense::click());
    let enabled = ui.is_enabled();
    let hov_t = animate_hover(ui.ctx(), resp.id.with("bico_hov"), resp.hovered() && enabled);
    let act_t = animate_bool_cubic(ui.ctx(), resp.id.with("bico_act"), active && enabled, 0.14, 0.12);
    let bg = if !enabled {
        Color32::TRANSPARENT
    } else if danger_hover {
        lerp_color(Color32::TRANSPARENT, palette.color32(idx::ERR), hov_t)
    } else {
        let base_hov = lerp_color(Color32::TRANSPARENT, palette.color32(idx::FILL), hov_t);
        lerp_color(base_hov, palette.color32(idx::TINT_BG), act_t)
    };
    let fg = if !enabled {
        let m = palette.color32(idx::MUTED);
        Color32::from_rgba_unmultiplied(m.r(), m.g(), m.b(), 110)
    } else if danger_hover {
        lerp_color(palette.color32(idx::MUTED), Color32::WHITE, hov_t)
    } else {
        let base_fg = lerp_color(palette.color32(idx::MUTED), palette.color32(idx::TEXT), hov_t);
        lerp_color(base_fg, palette.color32(idx::TINT_TEXT), act_t)
    };
    if bg != Color32::TRANSPARENT {
        ui.painter()
            .rect_filled(rect, CornerRadius::same((btn_size * 0.28).round() as u8), bg);
    }
    paint_icon(ui, rect.center(), icon_size, icon, fg);
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tooltip)
    }
}

/// Circular 32×32 icon button matching `AgyIconButton` in `MainWindow.xaml` (Tx history / clear).
pub fn circle_icon_btn(
    ui: &mut Ui,
    palette: &Palette52,
    icon: IconId,
    diameter: f32,
    icon_size: f32,
    tooltip: &str,
    active: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(diameter, diameter), Sense::click());
    let hov_t = animate_hover(ui.ctx(), resp.id.with("cico_hov"), resp.hovered());
    let act_t = animate_bool_cubic(ui.ctx(), resp.id.with("cico_act"), active, 0.14, 0.12);
    let bg = lerp_color(
        lerp_color(palette.color32(idx::SUB_CARD), palette.color32(idx::FILL), hov_t),
        palette.color32(idx::TINT_BG),
        act_t,
    );
    let border = lerp_color(
        palette.color32(idx::CONTROL_BORDER),
        palette.color32(idx::ACCENT),
        act_t,
    );
    let fg = lerp_color(
        lerp_color(palette.color32(idx::MUTED), palette.color32(idx::TEXT), hov_t),
        palette.color32(idx::TINT_TEXT),
        act_t,
    );
    let r = diameter * 0.5;
    ui.painter().circle_filled(rect.center(), r, bg);
    ui.painter()
        .circle_stroke(rect.center(), r - 0.5, Stroke::new(1.0, border));
    paint_icon(ui, rect.center(), icon_size, icon, fg);
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tooltip)
    }
}

/// Circular blue paper-plane send button matching `AgySendButton` (32×32) & `AgySendButtonSm` (24×24).
pub fn circle_send_btn(
    ui: &mut Ui,
    palette: &Palette52,
    diameter: f32,
    enabled: bool,
    tooltip: &str,
) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(diameter, diameter), sense);
    let hov_t = animate_hover(ui.ctx(), resp.id.with("csnd_hov"), resp.hovered() && enabled);
    let press_t = animate_bool_cubic(
        ui.ctx(),
        resp.id.with("csnd_prs"),
        resp.is_pointer_button_down_on() && enabled,
        0.07,
        0.10,
    );
    let bg = if !enabled {
        palette.color32(idx::FILL)
    } else {
        let a = scale_alpha(palette.color32(idx::ACCENT), lerp_f32(1.0, 0.90, hov_t));
        scale_alpha(a, lerp_f32(1.0, 0.84, press_t))
    };
    let fg = if enabled {
        palette.color32(idx::ACCENT_FG)
    } else {
        palette.color32(idx::MUTED)
    };
    ui.painter().circle_filled(rect.center(), diameter * 0.5, bg);
    // Slight left/down nudge so the diagonal paper plane looks optically centered
    paint_icon_stroke(
        ui,
        Pos2::new(rect.center().x - 0.5, rect.center().y + 0.3),
        diameter * 0.52,
        IconId::PaperPlane,
        fg,
        1.75,
    );
    if tooltip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tooltip)
    }
}

/// Compute compact v1.8.5 `ComboBox` popup width: matches trigger width (`MinWidth = ActualWidth`),
/// expands cleanly only if an option label needs more space, and never stretches across the window.
#[must_use]
pub fn compute_combo_popup_width(trigger_w: f32, max_option_text_w: f32) -> f32 {
    let trig = if trigger_w.is_finite() {
        trigger_w.max(60.0)
    } else {
        80.0
    };
    let content = if max_option_text_w.is_finite() && max_option_text_w > 0.0 {
        (max_option_text_w + 26.0).min(360.0)
    } else {
        0.0
    };
    trig.max(content).min(420.0)
}

/// Draw a crisp vector chevron rotated by `angle_rad` around `center` (`0` = down, `PI` = up),
/// reproducing WPF `DesignSystem.xaml:962` & `InlineBaudComboBox.xaml.cs:21` 150ms smooth rotation.
pub fn paint_rotated_chevron(
    ui: &Ui,
    center: Pos2,
    size: f32,
    angle_rad: f32,
    color: Color32,
    stroke_w: f32,
) {
    let half_w = size * 0.30;
    let half_h = size * 0.16;
    let (sin_a, cos_a) = angle_rad.sin_cos();
    let rot = |x: f32, y: f32| -> Pos2 {
        Pos2::new(
            center.x + x * cos_a - y * sin_a,
            center.y + x * sin_a + y * cos_a,
        )
    };
    let pts = vec![
        rot(-half_w, -half_h),
        rot(0.0, half_h),
        rot(half_w, -half_h),
    ];
    ui.painter()
        .add(Shape::line(pts, Stroke::new(stroke_w, color)));
}

/// Draw a crisp rotated `Refresh` icon (`0..TAU` 420ms CubicOut spin matching `MainWindow.xaml.cs:2994`).
pub fn paint_rotated_refresh(
    ui: &Ui,
    center: Pos2,
    size: f32,
    angle_rad: f32,
    color: Color32,
    stroke_w: f32,
) {
    if angle_rad.abs() < 0.005 {
        paint_icon(ui, center, size, IconId::Refresh, color);
        return;
    }
    let r = size * 0.34;
    let steps = 16usize;
    let start_a = -std::f32::consts::FRAC_PI_4 + angle_rad;
    let end_a = start_a + std::f32::consts::TAU * 0.78;
    let mut arc = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let a = start_a + (end_a - start_a) * (i as f32 / steps as f32);
        arc.push(Pos2::new(center.x + r * a.cos(), center.y + r * a.sin()));
    }
    let stroke = Stroke::new(stroke_w, color);
    ui.painter().add(Shape::line(arc, stroke));
    // Arrowhead at end_a
    let tip = Pos2::new(center.x + r * end_a.cos(), center.y + r * end_a.sin());
    let head = size * 0.16;
    let a1 = end_a - 2.35;
    let a2 = end_a - 0.95;
    ui.painter().add(Shape::line(
        vec![
            Pos2::new(tip.x + head * a1.cos(), tip.y + head * a1.sin()),
            tip,
            Pos2::new(tip.x + head * a2.cos(), tip.y + head * a2.sin()),
        ],
        stroke,
    ));
}

/// Clean v1.8.5 `Style A` ComboBox with rounded border and smooth 150ms rotating `ChevronDown`
/// (compact popup matching trigger/content width). Returns `true` if `selected` changed.
#[allow(clippy::too_many_arguments)]
pub fn styled_combo(
    ui: &mut Ui,
    palette: &Palette52,
    id_salt: impl egui::AsIdSalt,
    display_text: &str,
    placeholder: &str,
    options: &[&str],
    selected: &mut usize,
    width: f32,
    height: f32,
    align_left: bool,
) -> bool {
    let mut changed = false;
    let id = ui.make_persistent_id(id_salt);
    let popup_id = id.with("styled_combo_popup");
    let open_id = id.with("styled_combo_open");
    let mut is_open = ui.ctx().data_mut(|d| d.get_temp::<bool>(open_id).unwrap_or(false));

    let desired = vec2(width.max(48.0), height.max(24.0));
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let border_t = animate_hover(ui.ctx(), id.with("cmb_bd"), is_open || resp.hovered());
    let open_t = animate_bool_cubic(ui.ctx(), id.with("cmb_op"), is_open, 0.15, 0.15);
    let border_col = lerp_color(
        palette.color32(idx::CONTROL_BORDER),
        palette.color32(idx::ACCENT),
        border_t,
    );
    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), palette.color32(idx::INPUT_BG));
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(lerp_f32(1.0, 1.35, open_t), border_col),
        egui::StrokeKind::Inside,
    );

    let show_placeholder = display_text.is_empty();
    let shown = if show_placeholder { placeholder } else { display_text };
    let text_col = if show_placeholder {
        let m = palette.color32(idx::MUTED);
        Color32::from_rgba_unmultiplied(m.r(), m.g(), m.b(), 170)
    } else {
        palette.color32(idx::TEXT)
    };
    let font_id = FontId::new(12.0, FontFamily::Proportional);
    let text_clip = Rect::from_min_max(
        Pos2::new(rect.left() + 8.0, rect.top()),
        Pos2::new((rect.right() - 22.0).max(rect.left() + 12.0), rect.bottom()),
    );
    let painter_clip = ui.painter().with_clip_rect(text_clip);
    if align_left {
        painter_clip.text(
            Pos2::new(text_clip.left(), rect.center().y),
            Align2::LEFT_CENTER,
            shown,
            font_id.clone(),
            text_col,
        );
    } else {
        painter_clip.text(
            Pos2::new((rect.left() + rect.right() - 14.0) * 0.5, rect.center().y),
            Align2::CENTER_CENTER,
            shown,
            font_id.clone(),
            text_col,
        );
    }

    let chev_col = lerp_color(
        palette.color32(idx::MUTED),
        palette.color32(idx::ACCENT),
        open_t,
    );
    paint_rotated_chevron(
        ui,
        Pos2::new(rect.right() - 12.0, rect.center().y),
        11.5,
        open_t * std::f32::consts::PI,
        chev_col,
        1.65,
    );

    if resp.clicked() {
        is_open = !is_open;
    }

    if is_open {
        let (pop_op, pop_y) = animate_entrance(ui.ctx(), popup_id.with("ent"), true, -4.0, 0.13, 0.15);
        let max_opt_w = ui.fonts_mut(|f| {
            options
                .iter()
                .map(|&s| f.layout_no_wrap(s.to_owned(), font_id.clone(), text_col).size().x)
                .fold(0.0_f32, f32::max)
        });
        let popup_w = compute_combo_popup_width(desired.x, max_opt_w);
        let inner_w = (popup_w - 8.0).max(52.0);
        let screen_r = ui.ctx().viewport_rect();
        let clamped_x = rect
            .left()
            .min((screen_r.right() - popup_w - 6.0).max(screen_r.left() + 4.0))
            .max(screen_r.left() + 4.0);
        let popup_pos = Pos2::new(clamped_x, rect.bottom() + 4.0 + pop_y);
        let area_resp = egui::Area::new(popup_id)
            .order(Order::Foreground)
            .fade_in(false)
            .fixed_pos(popup_pos)
            .show(ui.ctx(), |ui| {
                ui.multiply_opacity(pop_op);
                egui::Frame::new()
                    .fill(palette.color32(idx::POP_BG))
                    .stroke(Stroke::new(1.0, palette.color32(idx::BORDER)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(4))
                    .shadow(ui.style().visuals.popup_shadow)
                    .show(ui, |ui| {
                        ui.set_width(inner_w);
                        ui.set_max_width(inner_w);
                        egui::ScrollArea::vertical()
                            .max_height(220.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_width(inner_w);
                                if options.is_empty() {
                                    ui.label(
                                        RichText::new(if placeholder.is_empty() {
                                            "（无选项）"
                                        } else {
                                            placeholder
                                        })
                                        .size(11.5)
                                        .color(palette.color32(idx::MUTED)),
                                    );
                                }
                                for (i, &opt) in options.iter().enumerate() {
                                    let is_cur = *selected == i;
                                    let (r, b_resp) = ui.allocate_exact_size(
                                        vec2(inner_w, 26.0),
                                        Sense::click(),
                                    );
                                    let bg = if is_cur {
                                        palette.color32(idx::TINT_BG)
                                    } else if b_resp.hovered() {
                                        palette.color32(idx::HOVER)
                                    } else {
                                        Color32::TRANSPARENT
                                    };
                                    if bg != Color32::TRANSPARENT {
                                        ui.painter()
                                            .rect_filled(r, CornerRadius::same(7), bg);
                                    }
                                    let fg = if is_cur {
                                        palette.color32(idx::TINT_TEXT)
                                    } else {
                                        palette.color32(idx::TEXT)
                                    };
                                    let row_clip = Rect::from_min_max(
                                        Pos2::new(r.left() + 8.0, r.top()),
                                        Pos2::new((r.right() - 6.0).max(r.left() + 12.0), r.bottom()),
                                    );
                                    ui.painter().with_clip_rect(row_clip).text(
                                        Pos2::new(row_clip.left(), r.center().y),
                                        Align2::LEFT_CENTER,
                                        opt,
                                        font_id.clone(),
                                        fg,
                                    );
                                    if b_resp.clicked() {
                                        if *selected != i {
                                            *selected = i;
                                            changed = true;
                                        }
                                        is_open = false;
                                    }
                                }
                            });
                    });
            });

        if ui.input(|i| i.key_pressed(Key::Escape)) {
            is_open = false;
        } else if ui.input(|i| i.pointer.any_pressed())
            && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
            && !rect.contains(pos)
            && !area_resp.response.rect.contains(pos)
        {
            is_open = false;
        }
    }

    ui.ctx().data_mut(|d| d.insert_temp(open_id, is_open));
    changed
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

/// Render `InlineBaudComboBox` (centered readout matching `01_debug_expanded.png` & `03_chart_wave.png`).
pub fn inline_baud_combo(
    ui: &mut Ui,
    palette: &Palette52,
    id_salt: impl egui::AsIdSalt,
    state: &mut BaudComboBoxState,
    width: f32,
) -> Option<u32> {
    let mut committed: Option<u32> = None;
    let popup_id = ui.make_persistent_id(id_salt).with("baud_popup");

    let desired = vec2(width.max(92.0), 29.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());

    let border_t = animate_hover(ui.ctx(), popup_id.with("bd"), state.is_open || resp.hovered());
    let open_t = animate_bool_cubic(ui.ctx(), popup_id.with("op"), state.is_open, 0.15, 0.15);
    let border_col = lerp_color(
        palette.color32(idx::CONTROL_BORDER),
        palette.color32(idx::ACCENT),
        border_t,
    );
    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), palette.color32(idx::INPUT_BG));
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(lerp_f32(1.0, 1.4, open_t), border_col),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        Pos2::new((rect.left() + rect.right() - 16.0) * 0.5, rect.center().y),
        Align2::CENTER_CENTER,
        &state.baud_text,
        FontId::new(12.5, FontFamily::Monospace),
        palette.color32(idx::TEXT),
    );
    let chev_col = lerp_color(
        palette.color32(idx::MUTED),
        palette.color32(idx::ACCENT),
        open_t,
    );
    paint_rotated_chevron(
        ui,
        Pos2::new(rect.right() - 12.0, rect.center().y),
        11.5,
        open_t * std::f32::consts::PI,
        chev_col,
        1.65,
    );

    if resp.clicked() {
        if state.is_open {
            state.close();
        } else {
            state.open();
        }
    }

    if state.is_open {
        let (pop_op, pop_y) = animate_entrance(ui.ctx(), popup_id.with("ent"), true, -5.0, 0.14, 0.15);
        let popup_w = desired.x.clamp(182.0, 280.0);
        let inner_w = (popup_w - 12.0).max(168.0);
        let screen_r = ui.ctx().viewport_rect();
        let clamped_x = rect
            .left()
            .min((screen_r.right() - popup_w - 6.0).max(screen_r.left() + 4.0))
            .max(screen_r.left() + 4.0);
        let popup_pos = Pos2::new(clamped_x, rect.bottom() + 4.0 + pop_y);
        let area_resp = egui::Area::new(popup_id)
            .order(Order::Foreground)
            .fade_in(false)
            .fixed_pos(popup_pos)
            .show(ui.ctx(), |ui| {
                ui.multiply_opacity(pop_op);
                egui::Frame::new()
                    .fill(palette.color32(idx::POP_BG))
                    .stroke(Stroke::new(1.0, palette.color32(idx::BORDER)))
                    .corner_radius(CornerRadius::same(11))
                    .inner_margin(Margin::same(6))
                    .shadow(ui.style().visuals.popup_shadow)
                    .show(ui, |ui| {
                        ui.set_width(inner_w);
                        ui.set_max_width(inner_w);
                        egui::ScrollArea::vertical()
                            .max_height(210.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_width(inner_w);
                                let pointer_in_list = ui.rect_contains_pointer(ui.clip_rect());
                                for (i, &preset) in BAUD_PRESETS.iter().enumerate() {
                                    let is_cur = preset == state.baud_value;
                                    let row_fg = if is_cur {
                                        palette.color32(idx::TINT_TEXT)
                                    } else {
                                        palette.color32(idx::TEXT)
                                    };
                                    let mut row_btn = egui::Button::new(
                                        RichText::new(preset.to_string())
                                            .monospace()
                                            .color(row_fg),
                                    )
                                    // Keep the theme's hover fill and outline on the whole row.
                                    .frame_when_inactive(false)
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(vec2(inner_w, 24.0));
                                    if is_cur {
                                        row_btn = row_btn.fill(palette.color32(idx::TINT_BG));
                                    } else if !pointer_in_list && i == state.highlight_idx {
                                        row_btn = row_btn.fill(palette.color32(idx::HOVER));
                                    }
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
                                    .desired_width((inner_w - 56.0).max(96.0))
                                    .align(Align2::LEFT_CENTER)
                                    .font(FontId::new(12.0, FontFamily::Monospace)),
                            );
                            let enter = ed.lost_focus()
                                && ui.input(|inp| inp.key_pressed(Key::Enter));
                            if primary_button(ui, palette, "应用", vec2(48.0, 24.0)).clicked()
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

// ---------- QuickColorPopover (1:1 for TX/RX colors & Field Plot curve swatches) ----------

#[derive(Debug, Clone)]
pub struct QuickColorPopoverState {
    pub open: bool,
    pub title: String,
    pub anchor_pos: Pos2,
    pub hsv_h: f64,
    pub hsv_s: f64,
    pub hsv_v: f64,
    pub hex_buf: String,
}

impl Default for QuickColorPopoverState {
    fn default() -> Self {
        Self {
            open: false,
            title: String::new(),
            anchor_pos: Pos2::new(280.0, 420.0),
            hsv_h: 211.0,
            hsv_s: 1.0,
            hsv_v: 1.0,
            hex_buf: "#007AFF".into(),
        }
    }
}

impl QuickColorPopoverState {
    pub fn open_at(&mut self, title: impl Into<String>, anchor_pos: Pos2, initial: ARGBColor) {
        self.open = true;
        self.title = title.into();
        self.anchor_pos = anchor_pos;
        let (h, s, v) = rgb_to_hsv(initial);
        self.hsv_h = h;
        self.hsv_s = s;
        self.hsv_v = v;
        self.hex_buf = initial.opaque().to_hex();
    }

    #[must_use]
    pub fn current_color(&self) -> ARGBColor {
        hsv_to_argb(self.hsv_h, self.hsv_s, self.hsv_v, 255)
    }
}

/// Draw inline `QuickColorPopover` and return `Some(new_color)` whenever the user picks/drags a color.
pub fn draw_quick_color_popover(
    ctx: &egui::Context,
    palette: &Palette52,
    id_salt: impl egui::AsIdSalt,
    state: &mut QuickColorPopoverState,
) -> Option<ARGBColor> {
    if !state.open {
        return None;
    }
    let mut picked: Option<ARGBColor> = None;
    let screen = ctx.content_rect();
    let pop_w = 248.0_f32;
    let pop_h = 266.0_f32;
    let x = state.anchor_pos.x.clamp(10.0, (screen.right() - pop_w - 10.0).max(10.0));
    let y = state.anchor_pos.y.clamp(48.0, (screen.bottom() - pop_h - 10.0).max(48.0));

    let area_id = Id::NULL.with(id_salt);
    let (pop_op, pop_y) = animate_entrance(ctx, area_id.with("ent"), true, -5.0, 0.14, 0.15);
    let area = egui::Area::new(area_id)
        .order(Order::Foreground)
        .fade_in(false)
        .fixed_pos(Pos2::new(x, y + pop_y))
        .show(ctx, |ui| {
            ui.multiply_opacity(pop_op);
            egui::Frame::new()
                .fill(palette.color32(idx::POP_BG))
                .stroke(Stroke::new(1.0, palette.color32(idx::CONTROL_BORDER)))
                .corner_radius(CornerRadius::same(13))
                .inner_margin(Margin::same(11))
                .shadow(ui.style().visuals.popup_shadow)
                .show(ui, |ui| {
                    ui.set_width(pop_w - 22.0);
                    let cur = state.current_color();
                    ui.horizontal(|ui| {
                        let (dr, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                        ui.painter().circle_filled(dr.center(), 6.5, cur.to_color32());
                        ui.painter().circle_stroke(
                            dr.center(),
                            6.5,
                            Stroke::new(0.8, palette.color32(idx::CONTROL_BORDER)),
                        );
                        ui.label(
                            RichText::new(&state.title)
                                .size(12.5)
                                .strong()
                                .color(palette.color32(idx::TEXT)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if borderless_icon_btn(
                                ui,
                                palette,
                                IconId::Xmark,
                                22.0,
                                11.5,
                                "关闭",
                                false,
                                false,
                            )
                            .clicked()
                            {
                                state.open = false;
                            }
                        });
                    });

                    ui.add_space(6.0);
                    // 8 quick circular swatches
                    ui.horizontal(|ui| {
                        let step = (ui.available_width() / 8.0).max(22.0);
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for &(_name, hex) in QUICK_SWATCHES {
                            let sw = ARGBColor::parse_hex(hex).unwrap_or(ARGBColor::rgb(0, 122, 255));
                            let (r, resp) = ui.allocate_exact_size(vec2(step, 22.0), Sense::click());
                            ui.painter().circle_filled(r.center(), 7.5, sw.to_color32());
                            ui.painter().circle_stroke(
                                r.center(),
                                7.5,
                                Stroke::new(0.8, palette.color32(idx::CONTROL_BORDER)),
                            );
                            if resp.clicked() {
                                let (h, s, v) = rgb_to_hsv(sw);
                                state.hsv_h = h;
                                state.hsv_s = s;
                                state.hsv_v = v;
                                state.hex_buf = sw.opaque().to_hex();
                                picked = Some(sw.opaque());
                            }
                        }
                    });

                    ui.add_space(6.0);
                    // 2D SV square
                    let sv_w = ui.available_width();
                    let (sv_rect, sv_resp) =
                        ui.allocate_exact_size(vec2(sv_w, 112.0), Sense::click_and_drag());
                    let pure = hsv_to_argb(state.hsv_h, 1.0, 1.0, 255).to_color32();
                    let mut m1 = Mesh::default();
                    m1.colored_vertex(sv_rect.left_top(), Color32::WHITE);
                    m1.colored_vertex(sv_rect.right_top(), pure);
                    m1.colored_vertex(sv_rect.right_bottom(), pure);
                    m1.colored_vertex(sv_rect.left_bottom(), Color32::WHITE);
                    m1.add_triangle(0, 1, 2);
                    m1.add_triangle(0, 2, 3);
                    ui.painter().add(Shape::mesh(m1));
                    let mut m2 = Mesh::default();
                    m2.colored_vertex(sv_rect.left_top(), Color32::TRANSPARENT);
                    m2.colored_vertex(sv_rect.right_top(), Color32::TRANSPARENT);
                    m2.colored_vertex(sv_rect.right_bottom(), Color32::BLACK);
                    m2.colored_vertex(sv_rect.left_bottom(), Color32::BLACK);
                    m2.add_triangle(0, 1, 2);
                    m2.add_triangle(0, 2, 3);
                    ui.painter().add(Shape::mesh(m2));
                    ui.painter().rect_stroke(
                        sv_rect,
                        CornerRadius::same(6),
                        Stroke::new(0.9, palette.color32(idx::CONTROL_BORDER)),
                        egui::StrokeKind::Inside,
                    );
                    if (sv_resp.clicked() || sv_resp.dragged())
                        && let Some(pos) = sv_resp.interact_pointer_pos()
                    {
                        state.hsv_s =
                            ((pos.x - sv_rect.left()) / sv_rect.width()).clamp(0.0, 1.0) as f64;
                        state.hsv_v =
                            (1.0 - (pos.y - sv_rect.top()) / sv_rect.height()).clamp(0.0, 1.0) as f64;
                        let nc = state.current_color();
                        state.hex_buf = nc.to_hex();
                        picked = Some(nc);
                    }
                    let tx = sv_rect.left() + state.hsv_s as f32 * sv_rect.width();
                    let ty = sv_rect.top() + (1.0 - state.hsv_v as f32) * sv_rect.height();
                    ui.painter()
                        .circle_filled(Pos2::new(tx, ty), 5.5, state.current_color().to_color32());
                    ui.painter()
                        .circle_stroke(Pos2::new(tx, ty), 6.0, Stroke::new(2.0, Color32::WHITE));
                    ui.painter().circle_stroke(
                        Pos2::new(tx, ty),
                        7.0,
                        Stroke::new(1.0, Color32::from_black_alpha(120)),
                    );

                    ui.add_space(6.0);
                    // Hue bar
                    let (h_rect, h_resp) =
                        ui.allocate_exact_size(vec2(sv_w, 13.0), Sense::click_and_drag());
                    let stops = [
                        Color32::from_rgb(255, 0, 0),
                        Color32::from_rgb(255, 255, 0),
                        Color32::from_rgb(0, 255, 0),
                        Color32::from_rgb(0, 255, 255),
                        Color32::from_rgb(0, 0, 255),
                        Color32::from_rgb(255, 0, 255),
                        Color32::from_rgb(255, 0, 0),
                    ];
                    let seg_w = h_rect.width() / 6.0;
                    let mut hm = Mesh::default();
                    for i in 0..6 {
                        let x0 = h_rect.left() + i as f32 * seg_w;
                        let x1 = x0 + seg_w;
                        let base = (i * 4) as u32;
                        hm.colored_vertex(Pos2::new(x0, h_rect.top()), stops[i]);
                        hm.colored_vertex(Pos2::new(x1, h_rect.top()), stops[i + 1]);
                        hm.colored_vertex(Pos2::new(x1, h_rect.bottom()), stops[i + 1]);
                        hm.colored_vertex(Pos2::new(x0, h_rect.bottom()), stops[i]);
                        hm.add_triangle(base, base + 1, base + 2);
                        hm.add_triangle(base, base + 2, base + 3);
                    }
                    ui.painter().add(Shape::mesh(hm));
                    if (h_resp.clicked() || h_resp.dragged())
                        && let Some(pos) = h_resp.interact_pointer_pos()
                    {
                        state.hsv_h = (((pos.x - h_rect.left()) / h_rect.width()).clamp(0.0, 1.0)
                            * 360.0) as f64;
                        ensure_chromatic_for_hue_pick(&mut state.hsv_s, &mut state.hsv_v);
                        let nc = state.current_color();
                        state.hex_buf = nc.to_hex();
                        picked = Some(nc);
                    }
                    let hx = h_rect.left() + (state.hsv_h as f32 / 360.0) * h_rect.width();
                    ui.painter().circle_filled(
                        Pos2::new(hx, h_rect.center().y),
                        6.0,
                        hsv_to_argb(state.hsv_h, 1.0, 1.0, 255).to_color32(),
                    );
                    ui.painter().circle_stroke(
                        Pos2::new(hx, h_rect.center().y),
                        6.5,
                        Stroke::new(2.0, Color32::WHITE),
                    );

                    ui.add_space(7.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("HEX")
                                .size(11.0)
                                .color(palette.color32(idx::MUTED)),
                        );
                        let ed = ui.add(
                            egui::TextEdit::singleline(&mut state.hex_buf)
                                .desired_width(ui.available_width())
                                .align(Align2::LEFT_CENTER)
                                .font(FontId::new(12.0, FontFamily::Monospace)),
                        );
                        if (ed.changed() || (ed.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))))
                            && let Some(c) = ARGBColor::parse_hex(&state.hex_buf)
                        {
                            let op = c.opaque();
                            let (h, s, v) = rgb_to_hsv(op);
                            state.hsv_h = h;
                            state.hsv_s = s;
                            state.hsv_v = v;
                            picked = Some(op);
                        }
                    });
                });
        });

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.open = false;
    } else if ctx.input(|i| i.pointer.any_pressed())
        && let Some(pos) = ctx.input(|i| i.pointer.interact_pos())
        && !area.response.rect.contains(pos)
    {
        state.open = false;
    }
    picked
}

// ---------- Backwards-Compatible VectorIcon Bridge (delegating to exact Icons.xaml engine!) ----------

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

impl VectorIcon {
    #[must_use]
    pub const fn to_icon_id(self) -> IconId {
        match self {
            Self::Palette => IconId::Palette,
            Self::Feedback => IconId::Feedback,
            Self::Update => IconId::Update,
            Self::Minimize => IconId::WinMin,
            Self::Maximize => IconId::WinMax,
            Self::Restore => IconId::WinRestore,
            Self::Close => IconId::Xmark,
            Self::Refresh => IconId::Refresh,
            Self::SidebarRight => IconId::SidebarRight,
            Self::Folder => IconId::Folder,
            Self::Search => IconId::Search,
            Self::Filter => IconId::Filter,
            Self::Plus => IconId::Plus,
            Self::Trash => IconId::Trash,
            Self::Info => IconId::Info,
        }
    }
}

/// Draw SerialTool's signature S1 dual-flow "S" app logo vector.
pub fn draw_app_s1_icon(painter: &egui::Painter, rect: Rect, text_col: Color32, accent: Color32) {
    let s = rect.width().min(rect.height());
    let ox = rect.center().x - s * 0.5;
    let oy = rect.center().y - s * 0.5;
    let pt = |x: f32, y: f32| Pos2::new(ox + x * s / 24.0, oy + y * s / 24.0);
    let main_stroke = Stroke::new(1.8, text_col);
    let arrow_stroke = Stroke::new(1.8, accent);
    painter.add(Shape::line(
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
    painter.add(Shape::line(
        vec![pt(15.0, 4.0), pt(18.0, 6.5), pt(15.0, 9.0)],
        arrow_stroke,
    ));
    painter.add(Shape::line(
        vec![pt(9.0, 15.0), pt(6.0, 17.5), pt(9.0, 20.0)],
        arrow_stroke,
    ));
}

/// Paint crisp vector icon (retained for compatibility; UI callers prefer `paint_icon`).
pub fn paint_vector_icon(painter: &egui::Painter, rect: Rect, icon: VectorIcon, color: Color32) {
    let c = rect.center();
    let r = (rect.width().min(rect.height()) * 0.34).max(4.0);
    let st = Stroke::new(1.55, color);
    match icon {
        VectorIcon::Close => {
            let d = r * 0.85;
            painter.line_segment([Pos2::new(c.x - d, c.y - d), Pos2::new(c.x + d, c.y + d)], st);
            painter.line_segment([Pos2::new(c.x + d, c.y - d), Pos2::new(c.x - d, c.y + d)], st);
        }
        _ => {
            painter.circle_stroke(c, r * 0.8, st);
        }
    }
}

/// Borderless icon button matching `BorderlessIconButton` in `DesignSystem.xaml` — powered by exact `Icons.xaml` paths!
pub fn icon_button(
    ui: &mut Ui,
    palette: &Palette52,
    icon: VectorIcon,
    tooltip: &str,
    active: bool,
    danger_hover: bool,
) -> Response {
    let icon_sz = match icon {
        VectorIcon::Close => 12.5,
        VectorIcon::Minimize | VectorIcon::Maximize | VectorIcon::Restore => 13.0,
        VectorIcon::Palette | VectorIcon::Update | VectorIcon::Feedback => 15.5,
        _ => 14.5,
    };
    borderless_icon_btn(
        ui,
        palette,
        icon.to_icon_id(),
        28.0,
        icon_sz,
        tooltip,
        active,
        danger_hover,
    )
}

/// Paint app logo using exact `Icons.xaml` `IcoAppS1` + `IcoAppS1Arrows`.
pub fn draw_app_logo_exact(ui: &Ui, rect: Rect, text_col: Color32, accent: Color32) {
    paint_app_logo(ui, rect.center(), rect.width().min(rect.height()), text_col, accent);
}

/// Draw checkerboard pattern inside `rect` (used behind semi-transparent ARGB previews).
pub fn paint_checkerboard(painter: &egui::Painter, rect: Rect, cell_size: f32) {
    let c1 = Color32::from_gray(242);
    let c2 = Color32::from_gray(200);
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
        painter.add(Shape::line(pts, Stroke::new(1.3, color)));
    }
}

/// Draw a crisp dashed rounded rectangle outline matching WPF `StrokeDashArray="4 3"` (used by `CardDropSlot`).
pub fn paint_dashed_rounded_rect(
    painter: &egui::Painter,
    rect: Rect,
    radius: f32,
    stroke: Stroke,
    dash_len: f32,
    gap_len: f32,
) {
    if rect.width() <= 2.0 || rect.height() <= 2.0 {
        return;
    }
    let r = radius
        .clamp(0.0, (rect.width() * 0.5).min(rect.height() * 0.5));
    let arc_steps = 6usize;
    let mut poly: Vec<Pos2> = Vec::with_capacity(arc_steps * 4 + 5);

    // 4 rounded corners clockwise starting at top-left arc
    let corners = [
        (Pos2::new(rect.left() + r, rect.top() + r), std::f32::consts::PI, std::f32::consts::FRAC_PI_2 * 3.0),
        (Pos2::new(rect.right() - r, rect.top() + r), std::f32::consts::FRAC_PI_2 * 3.0, std::f32::consts::TAU),
        (Pos2::new(rect.right() - r, rect.bottom() - r), 0.0, std::f32::consts::FRAC_PI_2),
        (Pos2::new(rect.left() + r, rect.bottom() - r), std::f32::consts::FRAC_PI_2, std::f32::consts::PI),
    ];
    for (center, a0, a1) in corners {
        for s in 0..=arc_steps {
            let t = s as f32 / arc_steps as f32;
            let a = a0 + (a1 - a0) * t;
            poly.push(Pos2::new(center.x + r * a.cos(), center.y + r * a.sin()));
        }
    }
    if let Some(&first) = poly.first() {
        poly.push(first);
    }

    let dash = dash_len.max(2.0);
    let gap = gap_len.max(1.5);
    let period = dash + gap;
    let mut dist = 0.0_f32;
    let mut cur_seg: Vec<Pos2> = Vec::new();
    let mut drawing = true;

    for pair in poly.windows(2) {
        let p0 = pair[0];
        let p1 = pair[1];
        let seg_len = p0.distance(p1);
        if seg_len < 1e-4 {
            continue;
        }
        let mut walked = 0.0_f32;
        while walked < seg_len {
            let phase = dist % period;
            let in_dash = phase < dash;
            let remain_in_phase = if in_dash { dash - phase } else { period - phase };
            let step = (seg_len - walked).min(remain_in_phase);
            let t0 = walked / seg_len;
            let t1 = (walked + step) / seg_len;
            let q0 = p0.lerp(p1, t0);
            let q1 = p0.lerp(p1, t1);

            if in_dash {
                if !drawing || cur_seg.is_empty() {
                    cur_seg.clear();
                    cur_seg.push(q0);
                }
                cur_seg.push(q1);
                drawing = true;
            } else if drawing && cur_seg.len() >= 2 {
                painter.add(Shape::line(std::mem::take(&mut cur_seg), stroke));
                drawing = false;
            } else {
                cur_seg.clear();
                drawing = false;
            }

            walked += step;
            dist += step;
        }
    }
    if cur_seg.len() >= 2 {
        painter.add(Shape::line(cur_seg, stroke));
    }
}

#[must_use]
pub fn id_with(prefix: &str, n: usize) -> Id {
    Id::NULL.with((prefix, n))
}
