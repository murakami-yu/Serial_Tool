use super::layout::{Table, caption, mono};
use super::*;

pub(super) fn timestamp(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut seven_byte = state.settings.rtc_seven_byte_mode.unwrap_or(false);
    layout::pair(ui, 450., |ui, i| {
        palette.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if i == 0 {
                ui.horizontal(|ui| {
                    layout::heading(ui, "时间输入");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_text_button(
                            ui,
                            palette,
                            ButtonKind::Primary,
                            Some(IconId::Refresh),
                            "取当前时间",
                            vec2(100.0, CONTROL_HEIGHT),
                        )
                        .clicked()
                        {
                            let snap = TimestampRtcConverter::from_now(state.ts_use_utc_bcd);
                            state.sync_timestamp_buffers(snap);
                        }
                    });
                });
                ui.add_space(4.);
                ui.spacing_mut().item_spacing.y = 8.;
                if layout::field(ui, "Unix 秒 (s)", 90., |ui, w| {
                    ui.add_sized(
                        vec2(w - 84., CONTROL_HEIGHT),
                        input::centered_value(ui, &mut state.ts_unix_s_buf),
                    );
                    icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        None,
                        "转换",
                        vec2(76., CONTROL_HEIGHT),
                    )
                    .clicked()
                }) {
                    match TimestampRtcConverter::try_from_unix_seconds_str(
                        Some(&state.ts_unix_s_buf),
                        state.ts_use_utc_bcd,
                    ) {
                        Ok(s) => state.sync_timestamp_buffers(s),
                        Err(e) => state.ts_error = Some(e),
                    }
                }
                if layout::field(ui, "Unix 毫秒 (ms)", 90., |ui, w| {
                    ui.add_sized(
                        vec2(w - 84., CONTROL_HEIGHT),
                        input::centered_value(ui, &mut state.ts_unix_ms_buf),
                    );
                    icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        None,
                        "转换",
                        vec2(76., CONTROL_HEIGHT),
                    )
                    .clicked()
                }) {
                    match TimestampRtcConverter::try_from_unix_milliseconds_str(
                        Some(&state.ts_unix_ms_buf),
                        state.ts_use_utc_bcd,
                    ) {
                        Ok(s) => state.sync_timestamp_buffers(s),
                        Err(e) => state.ts_error = Some(e),
                    }
                }
                if layout::field(ui, "日期时间", 90., |ui, w| {
                    ui.add_sized(
                        vec2(w - 84., CONTROL_HEIGHT),
                        input::centered_value(ui, &mut state.ts_dt_buf),
                    );
                    icon_text_button(
                        ui,
                        palette,
                        ButtonKind::Subtle,
                        None,
                        "转换",
                        vec2(76., CONTROL_HEIGHT),
                    )
                    .clicked()
                }) {
                    match TimestampRtcConverter::try_from_datetime_text(
                        Some(&state.ts_dt_buf),
                        false,
                        state.ts_use_utc_bcd,
                    ) {
                        Ok(s) => state.sync_timestamp_buffers(s),
                        Err(e) => state.ts_error = Some(e),
                    }
                }
                if layout::field(
                    ui,
                    if seven_byte {
                        "7 字节 BCD RTC"
                    } else {
                        "6 字节 BCD RTC"
                    },
                    90.,
                    |ui, w| {
                        ui.add_sized(
                            vec2(w - 84., CONTROL_HEIGHT),
                            input::centered_value(ui, &mut state.ts_bcd_buf),
                        );
                        icon_text_button(
                            ui,
                            palette,
                            ButtonKind::Subtle,
                            None,
                            "解析 BCD",
                            vec2(76., CONTROL_HEIGHT),
                        )
                        .clicked()
                    },
                ) {
                    let layout = if seven_byte {
                        RtcBcdLayout::SevenByteYmdDowHms
                    } else {
                        RtcBcdLayout::SixByteYmdHms
                    };
                    match TimestampRtcConverter::try_from_bcd_str(
                        Some(&state.ts_bcd_buf),
                        layout,
                        state.ts_use_utc_bcd,
                    ) {
                        Ok(s) => state.sync_timestamp_buffers(s),
                        Err(e) => state.ts_error = Some(e),
                    }
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.label("BCD 含星期");
                    if ios_switch_xs(ui, palette, &mut seven_byte).changed() {
                        state.settings.rtc_seven_byte_mode = Some(seven_byte);
                        let snap = state.ts_snapshot.clone();
                        state.sync_timestamp_buffers(snap);
                        out.settings_changed = true;
                    }
                    ui.separator();
                    ui.label("使用 UTC");
                    if ios_switch_xs(ui, palette, &mut state.ts_use_utc_bcd).changed()
                        && let Ok(snap) = TimestampRtcConverter::try_from_unix_milliseconds(
                            state.ts_snapshot.unix_milliseconds,
                            state.ts_use_utc_bcd,
                        )
                    {
                        state.sync_timestamp_buffers(snap);
                    }
                });
                if let Some(ref err) = state.ts_error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).color(palette.color32(idx::ERR)));
                }
                return;
            }
            ui.horizontal(|ui| {
                layout::heading(ui, "转换结果");
                help_button(ui, palette, "BCD 格式", "6 字节按年月日、时分秒排列。7 字节在日期后加入 ISO 星期。DS1307 按秒、分、时、星期、日、月、年排列。");
            });
            ui.add_space(4.);
            let snap = state.ts_snapshot.clone();
            let rows = [
                ("本地时间", snap.local_time_with_ms_text),
                ("UTC 时间", snap.utc_time_text),
                ("ISO-8601 (UTC)", snap.iso8601_utc),
                (
                    "UInt32 秒 (BE)",
                    snap.hex32_seconds_big_endian
                        .unwrap_or_else(|| "超出 32 位范围".into()),
                ),
                (
                    "UInt32 秒 (LE)",
                    snap.hex32_seconds_little_endian
                        .unwrap_or_else(|| "超出 32 位范围".into()),
                ),
                (
                    "6 字节 BCD",
                    snap.bcd6_hex.unwrap_or_else(|| "超出 BCD 年份范围".into()),
                ),
                (
                    "7 字节 BCD",
                    snap.bcd7_hex.unwrap_or_else(|| "超出 BCD 年份范围".into()),
                ),
                (
                    "DS1307",
                    snap.bcd7_ds1307_hex
                        .unwrap_or_else(|| "超出 BCD 年份范围".into()),
                ),
            ];
            layout::results(ui, palette, state, rows);
        });
    });
}

pub(super) fn ascii(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut ToolkitViewState,
    out: &mut ToolkitViewOutput,
) {
    let mut filter_idx = state.settings.ascii_filter_mode.unwrap_or(0).clamp(0, 2) as usize;
    palette.card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let width = ui.available_width();
            help_button(
                ui,
                palette,
                "搜索 ASCII",
                "可按十进制、十六进制、字符或名称查找。",
            );
            let search = if width >= 580. {
                ui.available_width() - 292.
            } else {
                ui.available_width()
            };
            ui.add_sized(
                vec2(search, CONTROL_HEIGHT),
                egui::TextEdit::singleline(&mut state.ascii_query).hint_text("搜索 ASCII"),
            );
            if width < 580. {
                ui.end_row();
            }
            if segmented_control(
                ui,
                palette,
                "tk_ascii_filter",
                &["全部 (128)", "控制字符 (33)", "可打印 (95)"],
                &mut filter_idx,
                CONTROL_HEIGHT,
                88.0,
            ) {
                state.settings.ascii_filter_mode = Some(filter_idx as i32);
                out.settings_changed = true;
            }
        });
        ui.add_space(8.0);
        let mode = match filter_idx {
            1 => AsciiFilterMode::ControlOnly,
            2 => AsciiFilterMode::PrintableOnly,
            _ => AsciiFilterMode::All,
        };
        let entries = AsciiTableData::filter(Some(&state.ascii_query), mode);
        let table = Table {
            weights: [10., 12., 20., 12., 14., 32.],
            action: 0.,
        };
        ui.spacing_mut().item_spacing.y = 2.;
        table.header(
            ui,
            palette,
            ["DEC", "HEX", "BIN", "符号", "C 转义", "中文说明"],
            "",
        );
        if entries.is_empty() {
            ui.add_space(10.);
            ui.vertical_centered(|ui| {
                ui.weak("没有匹配的字符");
            });
        }
        for (i, e) in entries.into_iter().enumerate() {
            table.row(
                ui,
                palette,
                Some(i),
                [
                    mono(&e.dec),
                    mono(&e.hex).color(palette.color32(idx::TINT_TEXT)),
                    mono(&e.bin).color(palette.color32(idx::MUTED)),
                    mono(&e.symbol).strong(),
                    mono(&e.c_escape),
                    caption(&e.description_zh),
                ],
                |_| {},
            );
        }
    });
}
