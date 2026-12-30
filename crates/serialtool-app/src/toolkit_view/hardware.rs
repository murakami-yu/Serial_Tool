use super::layout::{field, pair, results};
use super::*;

pub(super) fn adc(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut bits = state.settings.adc_resolution_bits.unwrap_or(12);
    let mut vref = state.settings.adc_vref.unwrap_or(3.3);
    let mut div_on = state.settings.adc_divider_enabled.unwrap_or(false);
    let mut r1 = state.settings.adc_r1_kohm.unwrap_or(10.0);
    let mut r2 = state.settings.adc_r2_kohm.unwrap_or(10.0);
    pair(ui, 390., |ui, i| {
        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.;
            if i == 0 {
                ui.horizontal(|ui| {
                    layout::heading(ui, "采样参数");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ios_switch_xs(ui, palette, &mut div_on).changed() {
                            state.settings.adc_divider_enabled = Some(div_on);
                            out.settings_changed = true;
                        }
                        ui.label("启用分压");
                    });
                });
                ui.columns(2, |cols| {
                    field(&mut cols[0], "分辨率 (bit)", 74., |ui, w| {
                        if ui
                            .add_sized(
                                vec2(w, CONTROL_HEIGHT),
                                egui::DragValue::new(&mut bits).range(8..=24),
                            )
                            .changed()
                        {
                            state.settings.adc_resolution_bits = Some(bits);
                            out.settings_changed = true;
                        }
                    });
                    field(&mut cols[1], "Vref (V)", 62., |ui, w| {
                        if ui
                            .add_sized(
                                vec2(w, CONTROL_HEIGHT),
                                egui::DragValue::new(&mut vref)
                                    .range(0.1..=100.)
                                    .speed(0.05),
                            )
                            .changed()
                        {
                            state.settings.adc_vref = Some(vref);
                            out.settings_changed = true;
                        }
                    });
                });
                if div_on {
                    ui.columns(2, |cols| {
                        for (col, label, value, setting) in [
                            (0, "R1 上拉 (kΩ)", &mut r1, &mut state.settings.adc_r1_kohm),
                            (1, "R2 下拉 (kΩ)", &mut r2, &mut state.settings.adc_r2_kohm),
                        ] {
                            field(&mut cols[col], label, 82., |ui, w| {
                                if ui
                                    .add_sized(
                                        vec2(w, CONTROL_HEIGHT),
                                        egui::DragValue::new(value).range(0.01..=10000.).speed(0.5),
                                    )
                                    .changed()
                                {
                                    *setting = Some(*value);
                                    out.settings_changed = true;
                                }
                            });
                        }
                    });
                }
                ui.separator();
                segmented_control(
                    ui,
                    palette,
                    "tk_adc_mode",
                    &["码值 → 电压", "引脚电压 → 码值", "Vin → 码值"],
                    &mut state.adc_mode,
                    CONTROL_HEIGHT,
                    ((ui.available_width() - 11.) / 3.).floor(),
                );
                let (label, buf) = match state.adc_mode {
                    0 => ("ADC 原始码值", &mut state.adc_raw_buf),
                    1 => ("引脚电压 (V)", &mut state.adc_pin_v_buf),
                    _ => ("分压前 Vin (V)", &mut state.adc_vin_buf),
                };
                field(ui, label, 94., |ui, w| {
                    ui.add_sized(vec2(w, CONTROL_HEIGHT), input::centered_value(ui, buf));
                });
                return;
            }
            layout::heading(ui, "换算结果");
            let (r1_opt, r2_opt) = if div_on {
                (Some(r1 * 1000.0), Some(r2 * 1000.0))
            } else {
                (None, None)
            };
            let adc_res = match state.adc_mode {
                0 => state
                    .adc_raw_buf
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| "请输入非负整数 ADC 码值".to_owned())
                    .and_then(|raw| {
                        HardwareNetworkConverter::try_adc_from_raw(bits, vref, raw, r1_opt, r2_opt)
                    }),
                1 => state
                    .adc_pin_v_buf
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| "请输入合法引脚电压数值".to_owned())
                    .and_then(|v| {
                        HardwareNetworkConverter::try_adc_from_pin_voltage(
                            bits, vref, v, r1_opt, r2_opt,
                        )
                    }),
                _ => {
                    if !div_on {
                        Err("按输入电压反推请先打开「启用分压」开关".into())
                    } else {
                        state
                            .adc_vin_buf
                            .trim()
                            .parse::<f64>()
                            .map_err(|_| "请输入合法输入电压数值".to_owned())
                            .and_then(|v| {
                                HardwareNetworkConverter::try_adc_from_input_voltage(
                                    bits,
                                    vref,
                                    v,
                                    r1 * 1000.0,
                                    r2 * 1000.0,
                                )
                            })
                    }
                }
            };
            match adc_res {
                Ok(r) => {
                    ui.horizontal_wrapped(|ui| {
                        pill_badge(
                            ui,
                            &format!("引脚电压  {:.4} V", r.pin_voltage_v),
                            palette.color32(idx::TINT_BG),
                            palette.color32(idx::TINT_TEXT),
                        );
                        ui.label(layout::mono(format!("{:.2} mV", r.pin_voltage_mv)));
                    });
                    results(
                        ui,
                        palette,
                        state,
                        [
                            ("原始码值", format!("{} ({})", r.raw_dec, r.raw_hex)),
                            ("满量程占比", format!("{:.2}% FS", r.full_scale_percent)),
                            (
                                "1 LSB 步进",
                                format!("{:.4} mV ({:.1} µV)", r.lsb_mv, r.lsb_uv),
                            ),
                        ],
                    );
                    if let Some(vin) = r.input_voltage_v {
                        results(
                            ui,
                            palette,
                            state,
                            [
                                ("分压前输入 Vin", format!("{vin:.4} V")),
                                (
                                    "量程上限",
                                    format!("{:.3} V", r.max_input_voltage_v.unwrap_or_default()),
                                ),
                            ],
                        );
                    }
                }
                Err(e) => {
                    ui.colored_label(palette.color32(idx::ERR), e);
                }
            }
        });
    });
}

pub(super) fn network(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    pair(ui, 370., |ui, i| {
        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.;
            if i == 0 {
                let mut prefix = state.settings.ip_cidr_prefix.unwrap_or(24);
                layout::heading(ui, "IPv4 子网分析");
                field(ui, "IPv4 / CIDR", 76., |ui, w| {
                    ui.add_sized(
                        vec2(w - 86., CONTROL_HEIGHT),
                        input::centered_value(ui, &mut state.ip_input),
                    );
                    ui.label("/");
                    if ui
                        .add_sized(
                            vec2(56., CONTROL_HEIGHT),
                            egui::DragValue::new(&mut prefix).range(0..=32),
                        )
                        .changed()
                    {
                        state.settings.ip_cidr_prefix = Some(prefix);
                        out.settings_changed = true;
                    }
                });
                ui.separator();
                match HardwareNetworkConverter::try_analyze_ipv4(Some(&state.ip_input), prefix) {
                    Ok(ip) => results(
                        ui,
                        palette,
                        state,
                        [
                            ("子网掩码", ip.subnet_mask),
                            ("通配符", ip.wildcard_mask),
                            ("网络地址", ip.network_address),
                            ("广播地址", ip.broadcast_address),
                            ("首个可用地址", ip.first_host),
                            ("末个可用地址", ip.last_host),
                            ("可用主机数", ip.usable_host_count.to_string()),
                            ("UInt32 (BE)", ip.uint32_big_endian_hex),
                            ("UInt32 (LE)", ip.uint32_little_endian_hex),
                        ],
                    ),
                    Err(e) => {
                        ui.colored_label(palette.color32(idx::ERR), e);
                    }
                }
            } else {
                layout::heading(ui, "MAC 地址格式与属性");
                field(ui, "MAC 地址", 76., |ui, w| {
                    ui.add_sized(
                        vec2(w, CONTROL_HEIGHT),
                        input::centered_value(ui, &mut state.mac_input),
                    );
                });
                ui.separator();
                match HardwareNetworkConverter::try_convert_mac(Some(&state.mac_input)) {
                    Ok(mac) => {
                        results(
                            ui,
                            palette,
                            state,
                            [
                                ("冒号分隔", mac.colon_format),
                                ("短横线分隔", mac.dash_format),
                                ("Cisco 点分", mac.dot_format),
                                ("连续 HEX", mac.compact_hex),
                                ("字节序列", mac.spaced_hex),
                                ("C 数组", mac.c_array),
                            ],
                        );
                        ui.add_space(4.);
                        layout::heading(ui, "地址属性");
                        results(
                            ui,
                            palette,
                            state,
                            [
                                ("传输类型", mac.transmission_type_zh.into()),
                                ("管理类型", mac.administration_type_zh.into()),
                            ],
                        );
                    }
                    Err(e) => {
                        ui.colored_label(palette.color32(idx::ERR), e);
                    }
                }
            }
        });
    });
}
