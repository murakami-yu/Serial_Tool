use egui::{
    Frame, Margin, Popup, PopupKind, Rect, RectAlign, Response, RichText, Role, Sense, Ui,
    WidgetInfo, vec2,
};

use super::{IconId, Palette52, idx, paint_icon};

pub fn help_button(ui: &mut Ui, palette: &Palette52, name: &str, detail: &str) {
    let (rect, hint) = ui.allocate_exact_size(vec2(22., 22.), Sense::click());
    help_at(ui, palette, rect, hint, name, detail);
}

/// Custom rows pass a separate hit target so help never triggers the row's action.
pub fn help_at(ui: &Ui, palette: &Palette52, row: Rect, hint: Response, name: &str, detail: &str) {
    let hint = hint.on_hover_cursor(egui::CursorIcon::Help);
    hint.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), format!("{name} 说明")));
    if hint.clicked() {
        hint.request_focus();
    } else if hint.has_focus() && !hint.hovered() && ui.input(|i| i.pointer.is_moving()) {
        hint.surrender_focus();
    }
    let active = hint.hovered() || hint.has_focus();
    let color = palette.color32(if active { idx::ACCENT } else { idx::MUTED });
    if active {
        ui.painter()
            .circle_filled(hint.rect.center(), 11., palette.color32(idx::TINT_BG));
    }
    paint_icon(ui, hint.rect.center(), 18., IconId::Question, color);
    if active && ui.is_visible() {
        Popup::from_response(&hint)
            .kind(PopupKind::Tooltip)
            .anchor(row)
            .align(RectAlign::RIGHT)
            .gap(12.)
            .width(246.)
            .interactable(false)
            .sense(Sense::hover())
            .frame(Frame::popup(ui.style()).inner_margin(Margin::symmetric(10, 8)))
            .show(|ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(detail)
                            .size(palette.effective_font_size().clamp(12., 18.))
                            .color(palette.color32(idx::TEXT)),
                    )
                    .wrap(),
                );
            });
    }
}
