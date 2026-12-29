//! Shared typography for text fields, including the editor inside DragValue.

use egui::{
    Align2, Context, FontFamily, FontId, Margin, Style, TextBuffer, TextEdit, TextStyle,
    class::HasClasses as _,
    theme::{DefaultStyle, StyleProvider},
    widget_style::{StyleArgs, TextEditStyle, WidgetState},
};

const MONO: &str = "serialtool::input::mono";

/// Data fields retain fixed-width digits and byte columns.
pub fn mono(text: &mut dyn TextBuffer) -> TextEdit<'_> {
    TextEdit::singleline(text).with_class(MONO)
}

/// Leave room for digits in narrow columns without shrinking their type.
pub fn centered(text: &mut dyn TextBuffer) -> TextEdit<'_> {
    mono(text)
        .align(Align2::CENTER_CENTER)
        .margin(Margin::symmetric(4, 3))
}

pub fn mono_multiline(text: &mut dyn TextBuffer) -> TextEdit<'_> {
    TextEdit::multiline(text).with_class(MONO)
}

struct InputTheme {
    size: f32,
}

impl StyleProvider<TextEditStyle> for InputTheme {
    fn style(&mut self, args: &StyleArgs<'_>) -> TextEditStyle {
        let mut edit: TextEditStyle = DefaultStyle.style(args);
        let layout = &mut edit.atom_layout;
        // Defer to TextEdit: single lines center vertically, multi-line text starts at the top.
        layout.align2 = None;
        layout.text_style.font_id.size = self.size;
        // Focus changes color only. Keep the content box and baseline stable.
        layout.frame.outer_margin = Margin::ZERO;
        layout.frame.inner_margin =
            Margin::symmetric(6, 4) - Margin::from(layout.frame.stroke.width);
        if args.classes.has_class(MONO) {
            layout.text_style.font_id.family = FontFamily::Monospace;
        }
        // egui otherwise reuses the selected glyph color for the focus ring.
        if args.state == WidgetState::Active && !args.classes.has_class(&TextEdit::CLASS_READ_ONLY)
        {
            layout.frame.stroke.color = args.style.visuals.widgets.active.bg_stroke.color;
        }
        edit
    }
}

pub(crate) fn install(ctx: &Context, style: &mut Style, base_size: f32) {
    let size = (base_size + 1.0).clamp(10.0, 24.0);
    let numeric = TextStyle::Name(MONO.into());
    style
        .text_styles
        .insert(numeric.clone(), FontId::monospace(size));
    style.drag_value_text_style = numeric;
    ctx.replace_widget_theme(InputTheme { size });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Palette52;

    #[test]
    fn fields_scale_together_and_keep_single_lines_centered() {
        let ctx = Context::default();
        for (size, expected) in [("", 14.0), ("16", 17.0), ("12", 13.0)] {
            let mut palette = Palette52::default();
            palette.ui_font_size = size.into();
            palette.apply_to_ctx(&ctx);
            let mut output = ctx.run_ui(Default::default(), |ui| {
                let numeric = ui.style().drag_value_text_style.resolve(ui.style());
                assert_eq!(numeric, FontId::monospace(expected));
                let mut name = "node".to_owned();
                let mut port = "65535".to_owned();
                let mut password = "private".to_owned();
                let mut data = "41 54\n00".to_owned();
                let name = TextEdit::singleline(&mut name).show(ui);
                let port = centered(&mut port).desired_width(64.).show(ui);
                let secret = TextEdit::singleline(&mut password).password(true).show(ui);
                let data = mono_multiline(&mut data).desired_rows(4).show(ui);
                assert_eq!(
                    name.galley.job.sections[0].format.font_id,
                    FontId::proportional(expected)
                );
                assert_eq!(port.galley.job.sections[0].format.font_id, numeric);
                assert_eq!(data.galley.job.sections[0].format.font_id, numeric);
                assert!(port.galley.size().x <= port.text_clip_rect.width());
                assert!(!secret.galley.text().contains("private"));
                for field in [name, port, secret] {
                    let center = field.galley_pos.y + field.galley.size().y * 0.5;
                    assert!((center - field.response.rect.center().y).abs() <= 1.);
                }
                assert!((data.galley_pos.y - data.text_clip_rect.top()).abs() <= 1.);
            });
            output.textures_delta.clear();
        }
    }
}
