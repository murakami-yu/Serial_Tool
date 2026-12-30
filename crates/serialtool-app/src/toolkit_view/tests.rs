use super::*;
use egui::{Context, FullOutput, RawInput, Shape};

fn render(width: f32, mut draw: impl FnMut(&mut Ui, &Palette52)) -> FullOutput {
    let ctx = Context::default();
    serialtool_ui::load_system_fonts_with_terminal_cjk(&ctx, "");
    let palette = Palette52::default();
    palette.apply_to_ctx(&ctx);
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1200.))),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        draw(ui, &palette);
        assert!(
            ui.min_rect().right() <= width + 1.,
            "overflow at {width}: {:?}",
            ui.min_rect()
        );
    });
    output.textures_delta.clear();
    output
}

fn label(output: &FullOutput, name: &str) -> Rect {
    output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == name && !t.galley.elided => {
                Some(t.visual_bounding_rect())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {name}"))
}

#[test]
fn tool_layouts_fit_small_and_large_workspaces() {
    for width in [420., 710., 1100.] {
        let mut state = ToolkitViewState::from_settings(ToolsSettingsDto::default());
        for (page, sub, key) in [
            (1, 0, "CRC-32/MPEG-2"),
            (3, 0, "Float32"),
            (4, 0, "时间输入"),
            (4, 1, "C 转义"),
            (5, 0, "Modbus 报文解析"),
            (5, 1, "STM32 BRR"),
            (6, 1, "1 LSB 步进"),
            (6, 2, "Cisco 点分"),
        ] {
            let output = render(width, |ui, p| {
                let out = &mut ToolkitViewOutput::default();
                match page {
                    1 => draw_tool_checksum(ui, p, &mut state, out),
                    3 => endian::draw(ui, p, &mut state, out),
                    4 => {
                        state.settings.time_ascii_sub_tab = Some(sub);
                        draw_tool_time_ascii(ui, p, &mut state, out);
                    }
                    5 => {
                        state.settings.protocol_uart_sub_tab = Some(sub);
                        draw_tool_modbus_uart(ui, p, &mut state, out);
                    }
                    _ => {
                        state.settings.hardware_net_sub_tab = Some(sub);
                        draw_tool_hardware_net(ui, p, &mut state, out);
                    }
                }
            });
            let cell = label(&output, key);
            assert!(cell.right() <= width, "{key}: {cell:?}");
            if page == 1 {
                let count = output
                    .shapes
                    .iter()
                    .filter(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()=="整帧"))
                    .count();
                assert_eq!(count, 16);
                let first = label(&output, "XOR-8 (BCC)");
                assert_eq!(cell.left() > first.left() + width / 3., width > 1000.);
            }
            if page == 3 {
                let bits = label(&output, "10000011");
                assert!(bits.height() < 22., "{bits:?}");
            }
        }
    }
}

#[test]
fn extended_fields_keep_their_values_when_stacked() {
    let mut state = ToolkitViewState::from_settings(ToolsSettingsDto {
        adc_divider_enabled: Some(true),
        modbus_transport_index: Some(1),
        float_byte_width_index: Some(2),
        checksum_input_is_hex: Some(false),
        ..Default::default()
    });
    state.flt_hex_input = "40 39 00 00 00 00 00 00".into();
    state.mb_fc_idx = 7;
    state.mb_tx_id = 65535;
    state.adc_mode = 2;
    state.adc_vin_buf = "2.00".into();
    for width in [420., 1080.] {
        let mut out = ToolkitViewOutput::default();
        let adc = render(width, |ui, p| hardware::adc(ui, p, &mut state, &mut out));
        assert!(label(&adc, "2.00").right() <= width);
        let mb = render(width, |ui, p| protocol::modbus(ui, p, &mut state, &mut out));
        assert!(label(&mb, "65535").right() <= width);
        let float = render(width, |ui, p| endian::draw(ui, p, &mut state, &mut out));
        assert!(label(&float, "Float64").right() <= width);
        assert!(label(&float, "40 39 00 00 00 00 00 00").right() <= width);
        let crc = render(width, |ui, p| {
            draw_tool_checksum(ui, p, &mut state, &mut out)
        });
        assert!(label(&crc, "UTF-8").right() <= width);
    }
}

#[test]
fn register_alignment_keeps_four_values_and_copy_controls_in_view() {
    for (width, index) in [(480., 2), (650., 2), (1050., 3), (480., 3)] {
        let mut state = ToolkitViewState::from_settings(ToolsSettingsDto {
            bit_width_index: Some(index),
            ..Default::default()
        });
        let output = render(width, |ui, p| {
            draw_tool_bit_register(ui, p, &mut state, &mut ToolkitViewOutput::default());
        });
        let x = label(&output, &state.reg_hex_buf).center().x;
        for value in [&state.reg_dec_buf, &state.reg_oct_buf, &state.reg_bin_buf] {
            let rect = label(&output, value);
            if rect.width() < width - 120. {
                assert!(
                    (rect.center().x - x).abs() < 1.5,
                    "{width} {value} {rect:?} {x}"
                );
            }
        }
        let last = label(&output, "字节序翻转");
        assert!(
            last.right() < width
                && (last.center().y - label(&output, "清零").center().y).abs() < 1.5
        );
        let title = label(&output, "进制转换与寄存器位图");
        if width > 900. {
            assert!((last.center().y - title.center().y).abs() < 2.);
        } else {
            assert!(last.top() > title.bottom());
        }
    }
}

#[test]
fn picker_results_stack_or_share_a_row_without_clipping() {
    for width in [440., 740., 1050.] {
        let mut state = ToolkitViewState::from_settings(ToolsSettingsDto::default());
        let output = render(width, |ui, p| rgb::draw(ui, p, &mut state));
        let field = label(&output, "颜色输入");
        let result = label(&output, "RGB565 转换结果");
        if width >= 740. {
            assert!(
                result.left() > width * 0.5 && (field.center().y - result.center().y).abs() < 2.
            );
        } else {
            assert!(result.top() > label(&output, "B").bottom());
        }
        assert!(label(&output, "0x03DF").right() < width);
        assert!(label(&output, "RGB565(0, 122, 255)").right() < width);
    }
}

/// Drive the same hit targets as the application, at Windows 150% scaling.
fn toolkit_frame(
    ctx: &Context,
    state: &mut ToolkitViewState,
    t: f64,
    click: Option<Pos2>,
) -> FullOutput {
    let mut events = Vec::new();
    if let Some(pos) = click {
        events.push(egui::Event::PointerMoved(pos));
        for pressed in [true, false] {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        }
    }
    toolkit_input(ctx, state, t, events)
}

fn toolkit_input(
    ctx: &Context,
    state: &mut ToolkitViewState,
    t: f64,
    events: Vec<egui::Event>,
) -> FullOutput {
    let p = Palette52::default();
    let mut input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360., 720.))),
        time: Some(t),
        events,
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .native_pixels_per_point = Some(1.5);
    let mut output = ctx.run_ui(input, |ui| {
        draw_toolkit_view(ui, &p, state);
    });
    output.textures_delta.clear();
    output
}

fn toolkit_ctx() -> Context {
    let ctx = Context::default();
    serialtool_ui::load_system_fonts_with_terminal_cjk(&ctx, "");
    Palette52::default().apply_to_ctx(&ctx);
    ctx
}

#[test]
fn time_card_titles_have_matching_centers_and_unobstructed_ink() {
    let ctx = toolkit_ctx();
    let mut state = ToolkitViewState::from_settings(ToolsSettingsDto {
        selected_tool_index: Some(4),
        ..Default::default()
    });
    let output = toolkit_frame(&ctx, &mut state, 1., None);
    let left = label(&output, "时间输入");
    let right = label(&output, "转换结果");
    assert!(
        (left.center().y - right.center().y).abs() < 1.,
        "{left:?} {right:?}"
    );
    assert!(right.bottom() + 5. < label(&output, "本地时间").top());
    for name in ["时间输入", "转换结果"] {
        let shape = output
            .shapes
            .iter()
            .find(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == name))
            .unwrap();
        assert!(
            shape
                .clip_rect
                .contains_rect(label(&output, name).expand(2.))
        );
    }
}

#[test]
fn navigation_help_does_not_switch_tools() {
    let ctx = toolkit_ctx();
    let mut state = ToolkitViewState::from_settings(ToolsSettingsDto {
        selected_tool_index: Some(4),
        ..Default::default()
    });
    let start = toolkit_frame(&ctx, &mut state, 1., None);
    let row = label(&start, "串口与协议");
    let hint = TOOL_NAV_ITEMS[5].2;
    assert!(
        !start
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == hint))
    );
    toolkit_frame(
        &ctx,
        &mut state,
        1.1,
        Some(egui::pos2(214., row.center().y)),
    );
    let shown = toolkit_frame(&ctx, &mut state, 1.2, None);
    assert!(label(&shown, hint).left() > row.right());
    assert_eq!(state.settings.selected_tool_index, Some(4));
}

#[test]
fn category_click_moves_both_pages_vertically_and_can_reverse() {
    let ctx = toolkit_ctx();
    let mut state = ToolkitViewState::from_settings(ToolsSettingsDto {
        selected_tool_index: Some(4),
        ..Default::default()
    });
    let start = toolkit_frame(&ctx, &mut state, 1., None);
    let first = label(&start, "本地时间");
    let dest = label(&start, "串口与协议").center();
    toolkit_frame(&ctx, &mut state, 1.1, Some(dest));
    assert_eq!(state.settings.selected_tool_index, Some(5));
    let mid = toolkit_frame(&ctx, &mut state, 1.12, None);
    let prev = label(&mid, "DS1307");
    let old = label(&start, "DS1307");
    assert!(prev.top() < old.top() - 10. && (prev.left() - old.left()).abs() < 1.);
    let next = label(&mid, "串口与协议助手");
    let gap = next.top() - prev.bottom();
    assert!((10.0..65.0).contains(&gap), "gap between pages: {gap}");
    let end = toolkit_frame(&ctx, &mut state, 1.4, None);
    let settled = label(&end, "串口与协议助手");
    assert!(next.top() > settled.top() + 10. && (next.left() - settled.left()).abs() < 1.);
    let back = label(&end, "时间与字符").center();
    toolkit_frame(&ctx, &mut state, 1.5, Some(back));
    let reverse = toolkit_frame(&ctx, &mut state, 1.62, None);
    assert!(label(&reverse, "本地时间").top() < first.top() - 10.);
    let restored = toolkit_frame(&ctx, &mut state, 1.8, None);
    assert_eq!(label(&restored, "本地时间"), first);
}

#[test]
fn hardware_tab_moves_body_only_and_keeps_drafts_on_rapid_switches() {
    let ctx = toolkit_ctx();
    let mut state = ToolkitViewState::from_settings(ToolsSettingsDto {
        selected_tool_index: Some(6),
        ..Default::default()
    });
    state.adc_raw_buf = "1234".into();
    let start = toolkit_frame(&ctx, &mut state, 1., None);
    let tab = label(&start, "ADC 分压反推");
    toolkit_frame(&ctx, &mut state, 1.1, Some(tab.center()));
    assert_eq!(state.settings.hardware_net_sub_tab, Some(1));
    let mid = toolkit_frame(&ctx, &mut state, 1.13, None);
    assert_eq!(label(&mid, "ADC 分压反推"), tab);
    let rgb = label(&start, "RGB565 转换结果");
    let outgoing = label(&mid, "RGB565 转换结果");
    let incoming = label(&mid, "采样参数");
    assert!(outgoing.left() < rgb.left() - 10. && (outgoing.top() - rgb.top()).abs() < 1.);
    assert!(incoming.left() > rgb.right() && incoming.top() > tab.bottom());
    toolkit_frame(
        &ctx,
        &mut state,
        1.15,
        Some(label(&start, "IPv4 CIDR & MAC").center()),
    );
    toolkit_frame(&ctx, &mut state, 1.2, Some(tab.center()));
    let end = toolkit_frame(&ctx, &mut state, 1.5, None);
    let adc = label(&end, "采样参数");
    assert!((adc.top() - incoming.top()).abs() < 1.);
    assert_eq!(state.adc_raw_buf, "1234");
    assert_eq!(state.settings.hardware_net_sub_tab, Some(1));
    serialtool_ui::set_animations_enabled(&ctx, false);
    let snap = toolkit_frame(
        &ctx,
        &mut state,
        1.6,
        Some(label(&end, "RGB565 取色").center()),
    );
    assert_eq!(label(&snap, "RGB565 转换结果"), rgb);
    assert!(
        !snap
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text()=="采样参数"))
    );
}

#[test]
fn ascii_scroll_does_not_move_tabs_or_timestamp_card() {
    let ctx = toolkit_ctx();
    let mut state = ToolkitViewState::from_settings(ToolsSettingsDto {
        selected_tool_index: Some(4),
        time_ascii_sub_tab: Some(1),
        ..Default::default()
    });
    let start = toolkit_frame(&ctx, &mut state, 1., None);
    let ascii = label(&start, "ASCII 速查表 (128)");
    let time = label(&start, "时间戳 / BCD RTC");
    let row = label(&start, "0x10");
    toolkit_input(
        &ctx,
        &mut state,
        1.1,
        vec![
            egui::Event::PointerMoved(row.center()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0., -200.),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Default::default(),
            },
        ],
    );
    for i in 1..=12 {
        toolkit_frame(&ctx, &mut state, 1.1 + 0.05 * i as f64, None);
    }
    let scrolled = toolkit_frame(&ctx, &mut state, 1.8, None);
    let after = label(&scrolled, "0x10");
    assert!(after.top() < row.top() - 50.);
    assert_eq!(label(&scrolled, "时间戳 / BCD RTC"), time);
    toolkit_frame(&ctx, &mut state, 2., Some(time.center()));
    let stamp = toolkit_frame(&ctx, &mut state, 2.3, None);
    assert!(label(&stamp, "时间输入").top() > time.bottom());
    toolkit_frame(&ctx, &mut state, 2.4, Some(ascii.center()));
    let back = toolkit_frame(&ctx, &mut state, 2.7, None);
    assert!((label(&back, "0x10").top() - after.top()).abs() < 1.);
}
