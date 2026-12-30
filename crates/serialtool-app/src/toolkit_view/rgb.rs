//! RGB565 conversion is local to the toolkit. The theme and trace colours have their own drafts.
use super::{ToolkitViewState, copy_text_with_toast, layout};
use egui::{Align, Color32, FontId, Layout, Sense, Stroke, StrokeKind, Ui, vec2};
use serialtool_core::toolkit::{HardwareNetworkConverter, Rgb565Result};
use serialtool_ui::{
    ARGBColor, IconId, Palette52, borderless_icon_btn, hsv_to_argb, idx, input, pill_badge,
    rgb_to_hsv,
    widgets::{CONTROL_HEIGHT, control_text, hsv_picker},
};

#[derive(Debug, Clone)]
pub(super) struct Picker {
    input: String,
    hsv: (f64, f64, f64),
    invalid: bool,
}

impl Default for Picker {
    fn default() -> Self {
        let color = ARGBColor::rgb(0, 122, 255);
        Self {
            input: color.to_hex(),
            hsv: rgb_to_hsv(color),
            invalid: false,
        }
    }
}

impl Picker {
    fn color(&self) -> ARGBColor {
        let (h, s, v) = self.hsv;
        hsv_to_argb(h, s, v, 255)
    }

    fn parse_draft(&mut self) {
        // Preserve both the original input notation and the previous preview while typing.
        match HardwareNetworkConverter::try_parse_color_auto(Some(&self.input)) {
            Ok(result) => {
                self.hsv = rgb_to_hsv(ARGBColor::rgb(
                    result.input_r,
                    result.input_g,
                    result.input_b,
                ));
                self.invalid = false;
            }
            Err(_) => self.invalid = true,
        }
    }

    fn pick(&mut self, hsv: (f64, f64, f64)) {
        self.hsv = hsv;
        self.input = self.color().to_hex();
        self.invalid = false;
    }
}

fn controls(ui: &mut Ui, palette: &Palette52, state: &mut ToolkitViewState) {
    ui.set_width(ui.available_width());
    ui.spacing_mut().item_spacing = vec2(8., 8.);
    ui.horizontal(|ui| {
        layout::heading(ui, "颜色输入");
        serialtool_ui::widgets::help_button(
            ui,
            palette,
            "颜色输入",
            "支持 #RRGGBB、R,G,B、0xFFFF 或两个 HEX 字节。",
        );
        let w = ui.available_width() - CONTROL_HEIGHT - 8.;
        let field = ui.add_sized(
            vec2(w, CONTROL_HEIGHT),
            input::centered_value(ui, &mut state.rgb.input).hint_text("#RRGGBB"),
        );
        if field.changed() {
            state.rgb.parse_draft();
        }
        if borderless_icon_btn(
            ui,
            palette,
            IconId::Copy,
            CONTROL_HEIGHT,
            14.,
            "复制输入值",
            false,
            false,
        )
        .clicked()
        {
            let text = state.rgb.input.clone();
            copy_text_with_toast(ui, state, "颜色输入", &text);
        }
    });
    let picker = &mut state.rgb;
    if picker.invalid {
        ui.label(
            egui::RichText::new("颜色格式无效，暂时显示上次有效颜色")
                .size(11.5)
                .color(palette.color32(idx::ERR)),
        );
    }

    if let Some(hsv) = hsv_picker(ui, palette, picker.hsv, 172.) {
        picker.pick(hsv);
    }

    ui.horizontal(|ui| {
        let color = picker.color();
        let mut channels = [color.r, color.g, color.b];
        let mut changed = false;
        let w = (ui.available_width() - 16.) / 3.;
        for (label, v) in ["R", "G", "B"].into_iter().zip(&mut channels) {
            ui.allocate_ui_with_layout(
                vec2(w, CONTROL_HEIGHT),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(
                        egui::RichText::new(label)
                            .monospace()
                            .color(palette.color32(idx::MUTED)),
                    );
                    changed |= ui
                        .add_sized(
                            vec2(ui.available_width(), CONTROL_HEIGHT),
                            egui::DragValue::new(v).range(0..=255),
                        )
                        .on_hover_text("左右拖动或点击输入 0–255")
                        .changed();
                },
            );
        }
        if changed {
            let [r, g, b] = channels;
            picker.pick(rgb_to_hsv(ARGBColor::rgb(r, g, b)));
        }
    });

    // Include the display primaries and black/white for testing RGB565 endpoints.
    const SWATCHES: [u32; 10] = [
        0xff0000, 0xff9500, 0xffff00, 0x00ff00, 0x00ffff, 0x007aff, 0x0000ff, 0xff00ff, 0x000000,
        0xffffff,
    ];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        let w = (ui.available_width() - 6. * (SWATCHES.len() - 1) as f32) / SWATCHES.len() as f32;
        for hex in SWATCHES {
            let c = ARGBColor::rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
            let (rect, resp) = ui.allocate_exact_size(vec2(w, 24.), Sense::click());
            let resp = resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(c.to_hex());
            if resp.clicked() {
                picker.pick(rgb_to_hsv(c));
            }
            ui.painter().rect(
                rect,
                6.,
                c.to_color32(),
                Stroke::new(1., palette.color32(idx::CONTROL_BORDER)),
                StrokeKind::Inside,
            );
            if resp.hovered() || picker.color() == c {
                ui.painter().rect_stroke(
                    rect.expand(2.),
                    8.,
                    Stroke::new(1.5, palette.color32(idx::ACCENT)),
                    StrokeKind::Outside,
                );
            }
        }
    });
}

fn results(ui: &mut Ui, palette: &Palette52, state: &mut ToolkitViewState, result: &Rgb565Result) {
    ui.set_width(ui.available_width());
    ui.spacing_mut().item_spacing = vec2(8., 6.);
    ui.horizontal(|ui| {
        layout::heading(ui, "RGB565 转换结果");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let status = if result.has_quantization_loss {
                "存在量化色差"
            } else {
                "颜色一致"
            };
            pill_badge(
                ui,
                status,
                palette.color32(idx::TINT_BG),
                palette.color32(idx::TINT_TEXT),
            );
        });
    });
    ui.columns(2, |cols| {
        let colors = [
            (
                "原始 RGB888",
                state.rgb.color().to_color32(),
                result.input_rgb888_hex.as_str(),
            ),
            (
                "RGB565 还原",
                Color32::from_rgb(result.expanded_r, result.expanded_g, result.expanded_b),
                result.expanded_rgb888_hex.as_str(),
            ),
        ];
        for (col, (title, color, hex)) in cols.iter_mut().zip(colors) {
            let (swatch, resp) =
                col.allocate_exact_size(vec2(col.available_width(), 78.), Sense::click());
            col.painter().rect(
                swatch,
                9.,
                color,
                Stroke::new(1., palette.color32(idx::CONTROL_BORDER)),
                StrokeKind::Inside,
            );
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("复制 {hex}"))
                .clicked()
            {
                copy_text_with_toast(col, state, title, hex);
            }
            col.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 1.;
                ui.label(
                    egui::RichText::new(title)
                        .size(11.5)
                        .color(palette.color32(idx::MUTED)),
                );
                ui.monospace(hex);
            });
        }
    });
    ui.separator();
    for (label, value) in [
        ("RGB565 值", &result.hex565),
        ("大端字节 BE", &result.big_endian_bytes_hex),
        ("小端字节 LE", &result.little_endian_bytes_hex),
        ("C 宏定义", &result.c_macro),
        ("还原 RGB888", &result.expanded_rgb888_hex),
    ] {
        ui.horizontal(|ui| {
            let (name, _) = ui.allocate_exact_size(vec2(88., CONTROL_HEIGHT), Sense::hover());
            control_text(
                ui,
                name,
                Align::LEFT,
                label,
                FontId::proportional(12.),
                palette.color32(idx::MUTED),
            );
            let w = ui.available_width() - CONTROL_HEIGHT - 8.;
            let (slot, resp) = ui.allocate_exact_size(vec2(w, CONTROL_HEIGHT), Sense::click());
            control_text(
                ui,
                slot,
                Align::LEFT,
                value,
                FontId::monospace(13.),
                palette.color32(idx::TEXT),
            );
            let copy = borderless_icon_btn(
                ui,
                palette,
                IconId::Copy,
                CONTROL_HEIGHT,
                14.,
                &format!("复制 {label}"),
                false,
                false,
            );
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("复制 {value}"))
                .clicked()
                || copy.clicked()
            {
                copy_text_with_toast(ui, state, label, value);
            }
        });
    }
}

pub(super) fn draw(ui: &mut Ui, palette: &Palette52, state: &mut ToolkitViewState) {
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let output = |ui: &mut Ui, state: &mut ToolkitViewState| {
            let c = state.rgb.color();
            let result = HardwareNetworkConverter::from_rgb888(c.r, c.g, c.b);
            results(ui, palette, state, &result);
        };
        if ui.available_width() >= 700. {
            ui.spacing_mut().item_spacing.x = 32.;
            ui.columns(2, |cols| {
                controls(&mut cols[0], palette, state);
                output(&mut cols[1], state);
                let x = cols[0].max_rect().right() + 16.;
                let top = cols[0].min_rect().top();
                let bottom = cols[0].min_rect().bottom().max(cols[1].min_rect().bottom());
                cols[0].painter().vline(
                    x,
                    top..=bottom,
                    Stroke::new(1., palette.color32(idx::SEPARATOR)),
                );
            });
        } else {
            controls(ui, palette, state);
            ui.separator();
            output(ui, state);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_drafts_preserve_notation_and_incomplete_input_keeps_the_last_preview() {
        let mut p = Picker::default();
        for (text, color) in [
            ("#123456", "#123456"),
            ("0, 122, 255", "#007AFF"),
            ("0xF800", "#FF0000"),
            ("07 E0", "#00FF00"),
        ] {
            p.input = text.into();
            p.parse_draft();
            assert_eq!(p.input, text);
            assert_eq!(p.color().to_hex(), color);
            assert!(!p.invalid);
        }
        p.input = "#123".into();
        p.parse_draft();
        assert!(p.invalid);
        assert_eq!(p.input, "#123");
        assert_eq!(p.color().to_hex(), "#00FF00");
        let pick = (240.01, 1., 1.);
        p.pick(pick);
        assert_eq!(p.hsv, pick);
        assert_eq!(p.input, "#0000FF");
        assert!(!p.invalid);
    }
}
