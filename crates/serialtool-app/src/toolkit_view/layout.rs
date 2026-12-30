//! Stateless sizing and typography for toolkit cards. Conversion and editing live on their pages.
use super::*;

/// Use the glyph bounds for the baseline. A heading gets the same vertical
/// space with or without a button on the opposite side of the card.
pub(super) fn heading(ui: &mut Ui, title: &str) {
    let color = ui.visuals().strong_text_color();
    let mut font = egui::TextStyle::Body.resolve(ui.style());
    font.size = font.size.max(14.);
    let text = ui.painter().layout_no_wrap(title.to_owned(), font, color);
    let ink = text.mesh_bounds;
    let size = vec2(
        text.size().x.max(ink.width()).ceil() + 4.,
        CONTROL_HEIGHT.max(ink.height().ceil() + 8.),
    );
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let origin = rect.left_center() + vec2(2. - ink.left(), -ink.center().y);
    ui.painter().galley(origin, text, color);
}

/// Framed segmented controls are one unit, even in a wrapping horizontal layout.
pub(super) fn before_tabs(ui: &mut Ui, width: f32) {
    if ui.available_size_before_wrap().x < width {
        ui.end_row();
    } else {
        ui.separator();
    }
}

pub(super) fn can_pair(ui: &Ui, min_column: f32) -> bool {
    ui.available_width() >= min_column * 2. + 12.
}

/// Two related sections in reading order. Stack complete sections on smaller screens.
pub(super) fn pair(ui: &mut Ui, min_column: f32, mut section: impl FnMut(&mut Ui, usize)) {
    if can_pair(ui, min_column) {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 12.;
            ui.columns(2, |columns| {
                for (i, col) in columns.iter_mut().enumerate() {
                    col.spacing_mut().item_spacing.x = 8.;
                    section(col, i);
                }
            });
        });
    } else {
        section(ui, 0);
        ui.add_space(6.);
        section(ui, 1);
    }
}

pub(super) fn field<R>(
    ui: &mut Ui,
    title: &str,
    width: f32,
    edit: impl FnOnce(&mut Ui, f32) -> R,
) -> R {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.;
        let (caption, _) = ui.allocate_exact_size(vec2(width, CONTROL_HEIGHT), Sense::hover());
        ui.painter().with_clip_rect(caption).text(
            caption.left_center(),
            Align2::LEFT_CENTER,
            title,
            FontId::proportional(12.),
            ui.visuals().weak_text_color(),
        );
        edit(ui, ui.available_width())
    })
    .inner
}

pub(super) fn mono(text: impl Into<String>) -> RichText {
    RichText::new(text).monospace().size(12.)
}

pub(super) fn caption(text: impl Into<String>) -> RichText {
    RichText::new(text).size(12.)
}

/// Proportional columns, with an optional fixed-width action column. The frame
/// follows wrapped labels, so long numbers remain selectable at narrow widths.
pub(super) struct Table<const N: usize> {
    pub weights: [f32; N],
    pub action: f32,
}

impl<const N: usize> Table<N> {
    pub fn header(&self, ui: &mut Ui, p: &Palette52, titles: [&str; N], action: &str) {
        let heading = |s: &str| {
            RichText::new(s)
                .color(p.color32(idx::MUTED))
                .size(11.5)
                .strong()
        };
        self.row(ui, p, None, titles.map(heading), |ui| {
            if !action.is_empty() {
                ui.add_sized(vec2(self.action, 24.), egui::Label::new(heading(action)));
            }
        });
    }

    pub fn row(
        &self,
        ui: &mut Ui,
        p: &Palette52,
        index: Option<usize>,
        values: [RichText; N],
        actions: impl FnOnce(&mut Ui),
    ) {
        let color = match index {
            None => p.color32(idx::FILL),
            Some(i) if i % 2 == 1 => p.color32(idx::SUB_CARD),
            _ => Color32::TRANSPARENT,
        };
        egui::Frame::new()
            .fill(color)
            .inner_margin(Margin::symmetric(8, 1))
            .corner_radius(5.)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().interact_size.y = 24.;
                ui.spacing_mut().item_spacing.x = 8.;
                ui.horizontal(|ui| {
                    let gaps = N - 1 + usize::from(self.action > 0.);
                    let base = (ui.available_width() - gaps as f32 * 8. - self.action)
                        / self.weights.iter().sum::<f32>();
                    for (w, text) in self.weights.into_iter().zip(values) {
                        let w = (w * base).max(1.);
                        ui.allocate_ui_with_layout(
                            vec2(w, 24.),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_width(w);
                                ui.add(egui::Label::new(text).wrap());
                            },
                        );
                    }
                    if self.action > 0. {
                        actions(ui);
                    }
                });
            });
    }
}

pub(super) fn results<const N: usize>(
    ui: &mut Ui,
    p: &Palette52,
    state: &mut ToolkitViewState,
    rows: [(&str, String); N],
) {
    let table = Table {
        weights: [38., 62.],
        action: 24.,
    };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.;
        for (i, (label, value)) in rows.into_iter().enumerate() {
            table.row(
                ui,
                p,
                Some(i),
                [caption(label).color(p.color32(idx::MUTED)), mono(&value)],
                |ui| {
                    if copy_button(ui, p, label) {
                        copy_text_with_toast(ui, state, label, &value);
                    }
                },
            );
        }
    });
}

pub(super) fn copy_button(ui: &mut Ui, p: &Palette52, name: &str) -> bool {
    borderless_icon_btn(
        ui,
        p,
        IconId::Copy,
        24.,
        13.,
        &format!("复制{name}"),
        false,
        false,
    )
    .clicked()
}
