use super::layout::{Table, caption, mono};
use super::*;

pub(super) fn draw(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut bw_idx = state
        .settings
        .float_byte_width_index
        .unwrap_or(1)
        .clamp(0, 2) as usize;
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            paint_icon(
                ui,
                ir.center(),
                15.0,
                IconId::ToolFloat,
                palette.color32(idx::TINT_TEXT),
            );
            ui.label(RichText::new("浮点与字节序").size(13.0).strong());
            help_button(
                ui,
                palette,
                "字节宽度",
                "2 字节对应 16 位整数，4 和 8 字节分别对应单、双精度浮点数和同宽的整数。",
            );
            layout::before_tabs(ui, 247.);
            if segmented_control(
                ui,
                palette,
                "tk_flt_width",
                &["2 字节", "4 字节", "8 字节"],
                &mut bw_idx,
                CONTROL_HEIGHT,
                68.0,
            ) {
                state.settings.float_byte_width_index = Some(bw_idx as i32);
                state.flt_hex_input = match bw_idx {
                    0 => "01 2C".into(),
                    2 => "40 39 00 00 00 00 00 00".into(),
                    _ => "41 C8 00 00".into(),
                };
                state.flt_error = None;
                out.settings_changed = true;
            }
        });
        ui.add_space(9.0);
        layout::pair(ui, 335., |ui, i| {
            if i == 0 {
                layout::field(ui, "HEX 字节", 64., |ui, w| {
                    if ui
                        .add_sized(
                            vec2(w, CONTROL_HEIGHT),
                            input::centered_value(ui, &mut state.flt_hex_input),
                        )
                        .changed()
                    {
                        state.flt_error = None;
                    }
                });
            } else {
                layout::field(ui, "数值", 40., |ui, w| {
                    ui.add_sized(
                        vec2(w - 102., CONTROL_HEIGHT),
                        input::centered_value(ui, &mut state.flt_num_input),
                    );
                    if icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Tinted,
                        None,
                        "数值 → HEX",
                        vec2(94.0, CONTROL_HEIGHT),
                    )
                    .clicked()
                    {
                        match bw_idx {
                            0 => match state.flt_num_input.trim().parse::<i16>() {
                                Ok(v) => {
                                    let rows = FloatEndianConverter::encode_all_16_i16(v);
                                    state.flt_hex_input = rows[0].hex_bytes.clone();
                                    state.flt_error = None;
                                }
                                Err(_) => state.flt_error = Some("请输入合法 16 位整数".into()),
                            },
                            1 => match state.flt_num_input.trim().parse::<f32>() {
                                Ok(v) => {
                                    let rows = FloatEndianConverter::encode_all_32_f32(v);
                                    state.flt_hex_input = rows[0].hex_bytes.clone();
                                    state.flt_error = None;
                                }
                                Err(_) => state.flt_error = Some("请输入合法单精度浮点数值".into()),
                            },
                            _ => match state.flt_num_input.trim().parse::<f64>() {
                                Ok(v) => {
                                    let rows = FloatEndianConverter::encode_all_64_f64(v);
                                    state.flt_hex_input = rows[0].hex_bytes.clone();
                                    state.flt_error = None;
                                }
                                Err(_) => state.flt_error = Some("请输入合法双精度浮点数值".into()),
                            },
                        }
                    }
                });
            }
        });
    });
    ui.add_space(10.0);
    let byte_len = [2, 4, 8][bw_idx];
    match FloatEndianConverter::try_parse_fixed_bytes(Some(&state.flt_hex_input), byte_len) {
        Ok(bytes) => {
            palette.card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("多字节序对比表").size(12.5).strong());
                ui.add_space(7.0);
                match bw_idx {
                    0 => {
                        let rows = FloatEndianConverter::decode_all_16(&bytes);
                        let table = Table {
                            weights: [32., 24., 22., 22.],
                            action: 0.,
                        };
                        table.header(ui, palette, ["字节序", "RAW HEX", "Int16", "UInt16"], "");
                        for (i, r) in rows.iter().enumerate() {
                            table.row(
                                ui,
                                palette,
                                Some(i),
                                [
                                    caption(r.label_zh),
                                    mono(r.raw_hex()).color(palette.color32(idx::TINT_TEXT)),
                                    mono(r.int16_value.to_string()),
                                    mono(r.uint16_value.to_string()),
                                ],
                                |_| {},
                            );
                        }
                    }
                    1 => {
                        let rows = FloatEndianConverter::decode_all_32(&bytes);
                        let table = Table {
                            weights: [27., 29., 22., 22.],
                            action: 38.,
                        };
                        table.header(
                            ui,
                            palette,
                            ["字节序", "Float32", "Int32", "UInt32"],
                            "复制",
                        );
                        for (i, r) in rows.iter().enumerate() {
                            let shown = compact(&r.float32_text, r.float32_value);
                            table.row(
                                ui,
                                palette,
                                Some(i),
                                [
                                    caption(r.label_zh),
                                    mono(shown).color(palette.color32(idx::TINT_TEXT)),
                                    mono(r.int32_value.to_string()),
                                    mono(r.uint32_value.to_string()),
                                ],
                                |ui| {
                                    if layout::copy_button(ui, palette, "完整浮点值") {
                                        copy_text_with_toast(
                                            ui,
                                            state,
                                            r.order_code,
                                            &r.float32_text,
                                        );
                                    }
                                },
                            );
                        }
                        let bd = FloatEndianConverter::analyze_float32(rows[0].float32_value);
                        ui.add_space(10.0);
                        draw_ieee754_anatomy(ui, palette, "IEEE-754 单精度", &bd);
                    }
                    _ => {
                        let rows = FloatEndianConverter::decode_all_64(&bytes);
                        let table = Table {
                            weights: [30., 37., 33.],
                            action: 38.,
                        };
                        table.header(ui, palette, ["字节序", "Float64", "Int64"], "复制");
                        for (i, r) in rows.iter().enumerate() {
                            let shown = compact(&r.double64_text, r.double64_value);
                            table.row(
                                ui,
                                palette,
                                Some(i),
                                [
                                    caption(r.label_zh),
                                    mono(shown).color(palette.color32(idx::TINT_TEXT)),
                                    mono(r.int64_value.to_string()),
                                ],
                                |ui| {
                                    if layout::copy_button(ui, palette, "完整浮点值") {
                                        copy_text_with_toast(
                                            ui,
                                            state,
                                            r.order_code,
                                            &r.double64_text,
                                        );
                                    }
                                },
                            );
                        }
                        let bd = FloatEndianConverter::analyze_double64(rows[0].double64_value);
                        ui.add_space(10.0);
                        draw_ieee754_anatomy(ui, palette, "IEEE-754 双精度", &bd);
                    }
                }
            });
        }
        Err(err) => {
            palette.card_frame().show(ui, |ui| {
                ui.label(RichText::new(err).color(palette.color32(idx::ERR)));
            });
        }
    }
    if let Some(ref err) = state.flt_error {
        ui.add_space(4.0);
        ui.label(
            RichText::new(err)
                .size(11.5)
                .color(palette.color32(idx::ERR)),
        );
    }
}

// Keep the original copy value. Rust's shortest exponent format round-trips without fixed precision.
fn compact(original: &str, value: impl std::fmt::LowerExp) -> String {
    if original.len() > 14 {
        let exponent = format!("{value:e}");
        if exponent.len() < original.len() {
            return exponent;
        }
    }
    original.to_owned()
}

fn draw_ieee754_anatomy(
    ui: &mut Ui,
    palette: &Palette52,
    title: &str,
    bd: &serialtool_core::toolkit::Ieee754Breakdown,
) {
    palette.subcard_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(title).size(12.0).strong());
            help_button(
                ui,
                palette,
                title,
                "按大端字节序拆分符号位、指数位和尾数位。",
            );
            pill_badge(
                ui,
                bd.classification_zh(),
                palette.color32(idx::TINT_BG),
                palette.color32(idx::TINT_TEXT),
            );
        });
        ui.add_space(7.0);
        let parts = [
            (
                "符号位 S".to_owned(),
                bd.sign_bits,
                idx::DANGER_BG,
                palette.color32(idx::ERR),
            ),
            (
                format!(
                    "指数位 E   原始 {} · 无偏 {} · 偏置 {}",
                    bd.raw_exponent,
                    bd.unbiased_exponent,
                    bd.bias()
                ),
                bd.exponent_bits.as_str(),
                idx::OK_BG,
                palette.ok_text_color(),
            ),
            (
                format!("尾数位 M   0x{:X}", bd.raw_mantissa),
                bd.mantissa_bits.as_str(),
                idx::TINT_BG,
                palette.color32(idx::TINT_TEXT),
            ),
        ];
        let width = ui.available_width();
        let draw = |ui: &mut Ui, i: usize, w: f32| {
            let (text, bits, bg, fg) = &parts[i];
            egui::Frame::new()
                .fill(palette.color32(*bg))
                .corner_radius(7.)
                .inner_margin(Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(w - 16.);
                        ui.label(RichText::new(text).size(11.5).color(*fg));
                        ui.add(egui::Label::new(mono(*bits).color(*fg)).wrap());
                    });
                });
        };
        if width
            >= if bd.mantissa_bits.len() > 32 {
                790.
            } else {
                620.
            }
        {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                draw(ui, 0, 78.);
                draw(ui, 1, 246.);
                draw(ui, 2, width - 340.);
            });
        } else {
            for i in 0..3 {
                draw(ui, i, width);
            }
        }
    });
}
