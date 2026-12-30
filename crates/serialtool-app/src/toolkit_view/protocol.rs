use super::layout::{Table, caption, field, mono, results};
use super::*;

pub(super) fn modbus(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut tr_idx = state
        .settings
        .modbus_transport_index
        .unwrap_or(0)
        .clamp(0, 1) as usize;
    let fcs = [
        (ModbusFunctionCode::ReadCoils, "01 读线圈"),
        (ModbusFunctionCode::ReadDiscreteInputs, "02 读离散输入"),
        (ModbusFunctionCode::ReadHoldingRegisters, "03 读保持寄存器"),
        (ModbusFunctionCode::ReadInputRegisters, "04 读输入寄存器"),
        (ModbusFunctionCode::WriteSingleCoil, "05 写单线圈"),
        (ModbusFunctionCode::WriteSingleRegister, "06 写单寄存器"),
        (ModbusFunctionCode::WriteMultipleCoils, "0F 写多线圈"),
        (ModbusFunctionCode::WriteMultipleRegisters, "10 写多寄存器"),
    ];
    let fc_labels: Vec<&str> = fcs.iter().map(|(_, l)| *l).collect();
    layout::pair(ui, 450., |ui, i| {
        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.;
            if i == 0 {
                ui.horizontal_wrapped(|ui| {
                    layout::heading(ui, "Modbus 报文构造");
                    if segmented_control(
                        ui,
                        palette,
                        "tk_mb_transport",
                        &["Modbus RTU", "Modbus TCP"],
                        &mut tr_idx,
                        CONTROL_HEIGHT,
                        92.0,
                    ) {
                        state.settings.modbus_transport_index = Some(tr_idx as i32);
                        out.settings_changed = true;
                    }
                });
            }
            let transport = if tr_idx == 1 {
                ModbusTransport::Tcp
            } else {
                ModbusTransport::Rtu
            };
            if i == 0 {
                field(ui, "功能码", 74., |ui, w| {
                    let mut cur_fc = state.mb_fc_idx.min(fcs.len() - 1);
                    if styled_combo(
                        ui,
                        palette,
                        "tk_mb_fc",
                        fc_labels[cur_fc],
                        "功能码",
                        &fc_labels,
                        &mut cur_fc,
                        w,
                        CONTROL_HEIGHT,
                        false,
                    ) {
                        state.mb_fc_idx = cur_fc;
                    }
                });
                field(ui, "从站 ID", 74., |ui, w| {
                    if transport == ModbusTransport::Tcp {
                        let editor_width = (w - 74.) / 2.;
                        ui.add_sized(
                            vec2(editor_width, CONTROL_HEIGHT),
                            egui::DragValue::new(&mut state.mb_slave_id).range(0..=247),
                        );
                        ui.label("事务 ID");
                        ui.add_sized(
                            vec2(editor_width, CONTROL_HEIGHT),
                            egui::DragValue::new(&mut state.mb_tx_id).range(0..=65535),
                        );
                    } else {
                        ui.add_sized(
                            vec2(w, CONTROL_HEIGHT),
                            egui::DragValue::new(&mut state.mb_slave_id).range(0..=247),
                        );
                    }
                });
                field(ui, "起始地址", 74., |ui, w| {
                    ui.add_sized(
                        vec2(w, CONTROL_HEIGHT),
                        input::centered_value(ui, &mut state.mb_start_addr),
                    );
                });
                let fc = fcs[state.mb_fc_idx.min(fcs.len() - 1)].0;
                if fc == ModbusFunctionCode::WriteSingleCoil {
                    field(ui, "线圈状态", 74., |ui, _| {
                        rounded_checkbox(ui, palette, &mut state.mb_single_coil_on);
                        ui.label("ON");
                    });
                } else {
                    let (title, text) = match fc {
                        ModbusFunctionCode::WriteSingleRegister => {
                            ("写入值", &mut state.mb_single_val)
                        }
                        ModbusFunctionCode::WriteMultipleCoils
                        | ModbusFunctionCode::WriteMultipleRegisters => {
                            ("写入列表", &mut state.mb_multi_vals)
                        }
                        _ => ("数量", &mut state.mb_quantity),
                    };
                    field(ui, title, 74., |ui, w| {
                        ui.add_sized(vec2(w, CONTROL_HEIGHT), input::centered_value(ui, text));
                    });
                }
                let req = ModbusBuildRequest {
                    transport,
                    slave_id: state.mb_slave_id,
                    function_code: fc,
                    start_address: ModbusHelper::try_parse_u16_token(Some(&state.mb_start_addr))
                        .unwrap_or(0),
                    quantity: ModbusHelper::try_parse_u16_token(Some(&state.mb_quantity))
                        .unwrap_or(1),
                    single_value: ModbusHelper::try_parse_u16_token(Some(&state.mb_single_val))
                        .unwrap_or(0),
                    single_coil_on: state.mb_single_coil_on,
                    coil_values: ModbusHelper::try_parse_coil_values(Some(&state.mb_multi_vals))
                        .unwrap_or_default(),
                    register_values: ModbusHelper::try_parse_register_values(Some(
                        &state.mb_multi_vals,
                    ))
                    .unwrap_or_default(),
                    transaction_id: state.mb_tx_id,
                };
                let res = ModbusHelper::build_frame(&req);
                ui.separator();
                if res.is_success {
                    ui.horizontal_wrapped(|ui| {
                        layout::heading(ui, "生成报文");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Tinted,
                                None,
                                "送入解析",
                                vec2(84.0, CONTROL_HEIGHT),
                            )
                            .clicked()
                            {
                                state.mb_decode_input = res.frame_hex.clone();
                            }
                            if icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Subtle,
                                Some(IconId::Copy),
                                "复制帧",
                                vec2(78.0, CONTROL_HEIGHT),
                            )
                            .clicked()
                            {
                                copy_text_with_toast(ui, state, "Modbus 帧", &res.frame_hex);
                            }
                        });
                    });
                    palette.subcard_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                mono(&res.frame_hex).color(palette.color32(idx::TINT_TEXT)),
                            )
                            .wrap(),
                        );
                    });
                } else if let Some(err) = res.error_message {
                    ui.label(RichText::new(err).color(palette.color32(idx::ERR)));
                }
                return;
            }
            layout::heading(ui, "Modbus 报文解析");
            ui.add_sized(
                vec2(ui.available_width(), CONTROL_HEIGHT),
                input::data_line(ui, &mut state.mb_decode_input)
                    .hint_text("Modbus HEX 帧"),
            );
            ui.add_space(7.0);
            let dec = ModbusHelper::decode_frame_hex(Some(&state.mb_decode_input), transport);
            ui.horizontal_wrapped(|ui| {
                pill_badge(
                    ui,
                    if dec.is_valid {
                        "结构有效"
                    } else {
                        "解析失败"
                    },
                    palette.color32(if dec.is_valid {
                        idx::OK_BG
                    } else {
                        idx::DANGER_BG
                    }),
                    if dec.is_valid {
                        palette.ok_text_color()
                    } else {
                        palette.color32(idx::ERR)
                    },
                );
                if let Some(crc_ok) = dec.crc_valid {
                    pill_badge(
                        ui,
                        if crc_ok {
                            "CRC16 通过"
                        } else {
                            "CRC16 错误"
                        },
                        palette.color32(if crc_ok { idx::OK_BG } else { idx::DANGER_BG }),
                        if crc_ok {
                            palette.ok_text_color()
                        } else {
                            palette.color32(idx::ERR)
                        },
                    );
                }
                if !dec.function_name_zh.is_empty() {
                    ui.label(RichText::new(&dec.function_name_zh).strong());
                }
                if !dec.direction_hint.is_empty() {
                    ui.label(
                        RichText::new(&dec.direction_hint)
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                }
            });
            if let Some(err) = dec.error_message {
                ui.label(RichText::new(err).color(palette.color32(idx::ERR)));
            }
            if !dec.fields.is_empty() {
                ui.add_space(7.0);
                ui.spacing_mut().item_spacing.y = 2.;
                let table = Table {
                    weights: [30., 23., 47.],
                    action: 0.,
                };
                table.header(ui, palette, ["字段", "原始 HEX", "含义"], "");
                for (row, f) in dec.fields.iter().enumerate() {
                    table.row(
                        ui,
                        palette,
                        Some(row),
                        [
                            caption(&f.name),
                            mono(&f.raw_hex).color(palette.color32(idx::TINT_TEXT)),
                            caption(&f.value_description),
                        ],
                        |_| {},
                    );
                }
            }
        });
    });
}

pub(super) fn uart(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut baud = state.settings.uart_baud_rate.unwrap_or(115_200.0);
    let mut data_bits = state.settings.uart_data_bits.unwrap_or(8);
    let mut parity_idx = state.settings.uart_parity_index.unwrap_or(0).clamp(0, 4) as usize;
    let mut stop_idx = state.settings.uart_stop_bits_index.unwrap_or(0).clamp(0, 2) as usize;
    let mut frame_bytes = state.settings.uart_frame_bytes.unwrap_or(16);
    let mut mcu_mhz = state.settings.mcu_clock_mhz.unwrap_or(72.0);
    let mut ovs_idx = if state.settings.mcu_oversampling == Some(8) {
        1
    } else {
        0
    };
    layout::pair(ui, 400., |ui, i| {
        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.;
            if i == 0 {
                layout::heading(ui, "UART 帧参数");
                field(ui, "波特率", 96., |ui, w| {
                    if ui
                        .add_sized(
                            vec2(w, CONTROL_HEIGHT),
                            egui::DragValue::new(&mut baud)
                                .range(50.0..=12_000_000.0)
                                .speed(100.0),
                        )
                        .changed()
                    {
                        state.settings.uart_baud_rate = Some(baud);
                        out.settings_changed = true;
                    }
                });
                field(ui, "数据位", 96., |ui, w| {
                    if ui
                        .add_sized(
                            vec2(w, CONTROL_HEIGHT),
                            egui::DragValue::new(&mut data_bits).range(5..=8),
                        )
                        .changed()
                    {
                        state.settings.uart_data_bits = Some(data_bits);
                        out.settings_changed = true;
                    }
                });
                field(ui, "校验", 96., |ui, w| {
                    if segmented_control(
                        ui,
                        palette,
                        "tk_uart_par",
                        &["N", "O", "E", "M", "S"],
                        &mut parity_idx,
                        CONTROL_HEIGHT,
                        ((w - 14.) / 5.).floor(),
                    ) {
                        state.settings.uart_parity_index = Some(parity_idx as i32);
                        out.settings_changed = true;
                    }
                });
                field(ui, "停止位", 96., |ui, w| {
                    if segmented_control(
                        ui,
                        palette,
                        "tk_uart_stp",
                        &["1", "1.5", "2"],
                        &mut stop_idx,
                        CONTROL_HEIGHT,
                        ((w - 10.) / 3.).floor(),
                    ) {
                        state.settings.uart_stop_bits_index = Some(stop_idx as i32);
                        out.settings_changed = true;
                    }
                });
                field(ui, "帧长（字节）", 96., |ui, w| {
                    if ui
                        .add_sized(
                            vec2(w, CONTROL_HEIGHT),
                            egui::DragValue::new(&mut frame_bytes).range(1..=65536),
                        )
                        .changed()
                    {
                        state.settings.uart_frame_bytes = Some(frame_bytes);
                        out.settings_changed = true;
                    }
                });
                ui.separator();
                layout::heading(ui, "MCU 时钟");
                field(ui, "外设时钟 (MHz)", 96., |ui, w| {
                    if ui
                        .add_sized(
                            vec2(w, CONTROL_HEIGHT),
                            egui::DragValue::new(&mut mcu_mhz)
                                .range(0.1..=1000.0)
                                .speed(1.0),
                        )
                        .changed()
                    {
                        state.settings.mcu_clock_mhz = Some(mcu_mhz);
                        out.settings_changed = true;
                    }
                });
                field(ui, "过采样", 96., |ui, w| {
                    if segmented_control(
                        ui,
                        palette,
                        "tk_mcu_ovs",
                        &["16x", "8x"],
                        &mut ovs_idx,
                        CONTROL_HEIGHT,
                        ((w - 8.) / 2.).floor(),
                    ) {
                        state.settings.mcu_oversampling = Some(if ovs_idx == 1 { 8 } else { 16 });
                        out.settings_changed = true;
                    }
                });
                return;
            }
            layout::heading(ui, "传输时序");
            let spec = UartFrameSpec {
                baud_rate: baud,
                data_bits,
                parity: match parity_idx {
                    1 => UartParityMode::Odd,
                    2 => UartParityMode::Even,
                    3 => UartParityMode::Mark,
                    4 => UartParityMode::Space,
                    _ => UartParityMode::None,
                },
                stop_bits: match stop_idx {
                    1 => 1.5,
                    2 => 2.0,
                    _ => 1.0,
                },
                frame_bytes,
            };
            if let Ok(t) = UartTimingCalculator::try_calculate_timing(&spec) {
                let items = [
                    ("每字节总位数", format!("{:.1} bits", t.bits_per_byte)),
                    (
                        "单比特 / 单字节耗时",
                        format!("{:.2} µs / {:.2} µs", t.bit_duration_us, t.byte_duration_us),
                    ),
                    (
                        "整帧传输耗时",
                        format!("{:.3} ms ({frame_bytes} 字节)", t.frame_duration_ms),
                    ),
                    (
                        "理论极限吞吐",
                        format!(
                            "{:.1} 字节/s ({:.2} KiB/s)",
                            t.max_bytes_per_second,
                            t.max_bytes_per_second / 1024.0
                        ),
                    ),
                    (
                        "静默 T1.5 / T3.5",
                        format!(
                            "{:.1} µs / {:.1} µs",
                            t.recommended_modbus_t15_us, t.recommended_modbus_t35_us
                        ),
                    ),
                    ("建议分帧超时", format!("{} ms", t.suggested_rx_timeout_ms)),
                ];
                results(ui, palette, state, items);
            }
            ui.separator();
            let ovs = if ovs_idx == 1 { 8 } else { 16 };
            if let Ok(m) =
                UartTimingCalculator::try_evaluate_mcu_baud(mcu_mhz * 1_000_000.0, baud, ovs)
            {
                ui.horizontal_wrapped(|ui| {
                    layout::heading(ui, "波特率误差");
                    pill_badge(
                        ui,
                        m.rating_zh,
                        palette.color32(if m.is_safe {
                            idx::OK_BG
                        } else {
                            idx::DANGER_BG
                        }),
                        if m.is_safe {
                            palette.ok_text_color()
                        } else {
                            palette.color32(idx::ERR)
                        },
                    );
                });
                results(
                    ui,
                    palette,
                    state,
                    [
                        ("实际波特率", format!("{:.1} bps", m.actual_baud_rate)),
                        ("相对误差", format!("{:+.3}%", m.error_percent)),
                        (
                            "STM32 BRR",
                            format!(
                                "{} (整数 {} / 小数 {})",
                                m.brr_register_hex(),
                                m.brr_mantissa,
                                m.brr_fraction
                            ),
                        ),
                    ],
                );
            }
        });
    });
}
