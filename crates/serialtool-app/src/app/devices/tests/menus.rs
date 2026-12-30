use super::*;

fn push(d: &mut DeviceSession, text: &'static [u8]) {
    d.debug
        .rx_model
        .push_record(RxLineKind::Rx, Bytes::from_static(text), None, None, 500);
}

fn cursor(out: &egui::FullOutput, text: &str, index: usize) -> Pos2 {
    out.shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == text => {
                let caret = t.galley.pos_from_cursor(egui::text::CCursor::new(index));
                Some(t.pos + caret.center().to_vec2())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {text}"))
}

fn primary(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Default::default(),
    }
}

fn drag_text(app: &mut SerialToolApp, ctx: &Context, from: Pos2, to: Pos2) {
    render_frame(
        app,
        ctx,
        vec![Event::PointerMoved(from), primary(from, true)],
    );
    render_frame(app, ctx, vec![Event::PointerMoved(to)]);
    render_frame(app, ctx, vec![primary(to, false)]);
}

fn assert_copied(out: egui::FullOutput, expected: &str) {
    let copied: Vec<_> = out
        .platform_output
        .commands
        .iter()
        .filter_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(copied, [expected]);
}

#[test]
fn debug_hex_drag_copies_only_the_selected_bytes_by_keyboard_and_menu() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.rx_model.set_show_hex(true);
    push(&mut app.device, &[0x41, 0x54, 0x2B, 0x4E, 0x41]);
    render_frame(&mut app, &ctx, vec![]);
    let frame = render_frame(&mut app, &ctx, vec![]);
    let row = &app.device.debug.rx_model.visible_rows[0];
    let start = cursor(&frame, &row.full_text, row.prefix_len + 3);
    let end = cursor(&frame, &row.full_text, row.prefix_len + 11);
    drag_text(&mut app, &ctx, start, end);
    push(&mut app.device, b"NEXT");
    assert_copied(render_frame(&mut app, &ctx, vec![Event::Copy]), "54 2B 4E");
    click_at(&mut app, &ctx, start, PointerButton::Secondary);
    let copy = ui_frame(&mut app, &ctx, vec![], "复制").unwrap();
    assert_copied(
        click_at(&mut app, &ctx, copy, PointerButton::Primary),
        "54 2B 4E",
    );
}

#[test]
fn debug_wrap_hex_reflows_and_copies_across_soft_breaks() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.show_right_drawer = true;
    app.device.debug.rx_model.set_show_hex(true);
    push(&mut app.device, &[0xEA; 100]);
    push(&mut app.device, &[0x86, 0xED]);
    render_frame(&mut app, &ctx, vec![]);
    let out = render_frame(&mut app, &ctx, vec![]);
    let rows = &app.device.debug.rx_model.visible_rows;
    let text = rows[0].full_text.clone();
    let prefix = rows[0].prefix_len;
    let start = cursor(&out, &text, prefix + 3);
    let end = cursor(&out, &text, prefix + 200);
    let next = cursor(&out, &rows[1].full_text, rows[1].prefix_len);
    assert!(
        end.y > start.y,
        "long HEX must wrap inside the receive card"
    );
    assert!(
        next.y > end.y,
        "next record must start below all visual rows"
    );
    assert!(end.x < app.device.debug.last_right_drawer_rect.left());
    let body_x = cursor(&out, &text, prefix).x;
    let galley = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == text => Some(t),
            _ => None,
        })
        .unwrap();
    for line in galley.galley.rows.iter().skip(1) {
        assert!((galley.pos.x + line.pos.x - body_x).abs() < 1.5);
        let bytes: String = line.glyphs.iter().map(|g| g.chr).collect();
        assert!(bytes.split_whitespace().all(|b| b == "EA"), "{bytes}");
    }
    drag_text(&mut app, &ctx, start, end);
    let expected = text.chars().skip(prefix + 3).take(197).collect::<String>();
    assert_copied(render_frame(&mut app, &ctx, vec![Event::Copy]), &expected);

    app.device.debug.show_right_drawer = false;
    render_frame(&mut app, &ctx, vec![]);
    let wider = render_frame(&mut app, &ctx, vec![Event::Copy]);
    assert!(cursor(&wider, &text, prefix + 200).y < end.y);
    assert_copied(wider, &expected);
}

#[test]
fn debug_wrap_unicode_drag_keeps_only_real_newlines() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    let model = &mut app.device.debug.rx_model;
    model.set_show_timestamp(false);
    let long = "温度状态XYZ".repeat(32);
    let data = format!("{long}\r\n旋转测试{long}");
    model.push_record(RxLineKind::Rx, Bytes::from(data), None, None, 500);
    render_frame(&mut app, &ctx, vec![]);
    let out = render_frame(&mut app, &ctx, vec![]);
    let first = format!("← {long}");
    let second = format!("旋转测试{long}");
    let from = cursor(&out, &first, 102);
    let to = cursor(&out, &second, 119);
    assert!(from.y > cursor(&out, &first, 2).y);
    assert!(to.y > cursor(&out, &second, 0).y);
    drag_text(&mut app, &ctx, to, from);
    let expected = format!(
        "{}\n{}",
        long.chars().skip(100).collect::<String>(),
        second.chars().take(119).collect::<String>()
    );
    assert_copied(render_frame(&mut app, &ctx, vec![Event::Copy]), &expected);
}

#[test]
fn debug_wrap_find_scrolls_to_highlight_inside_tall_record() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    let model = &mut app.device.debug.rx_model;
    model.set_show_timestamp(false);
    let data = format!("{}MATCH {}", "word ".repeat(900), "word ".repeat(900));
    model.push_record(RxLineKind::Rx, Bytes::from(data.clone()), None, None, 500);
    model.set_find_query("MATCH".into(), false, false, false);
    model.set_filter_text("MATCH".into());
    render_frame(&mut app, &ctx, vec![]);
    render_frame(&mut app, &ctx, vec![]);
    app.device.debug.scroll_to_row = app.device.debug.rx_model.next_find_match();
    let out = render_frame(&mut app, &ctx, vec![]);
    let mid = cursor(&out, &format!("← {data}"), 2 + 900 * 5 + 2);
    for color in [
        serialtool_ui::idx::FILTER_MATCH_BG,
        serialtool_ui::idx::FIND_CURRENT_BG,
    ] {
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::Rect(r)
            if r.fill == app.palette.color32(color) && r.rect.contains(mid) && s.clip_rect.contains(mid)
        )), "missing filter/search highlight at {mid:?}");
    }
}

#[test]
fn debug_wrap_parsed_frame_keeps_separators_and_highlights_across_lines() {
    use serialtool_core::rx_filter::ParsedFrameByteRanges;
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.show_right_drawer = true;
    let model = &mut app.device.debug.rx_model;
    let mut bytes = vec![0xAA, 0x55, 0x81];
    bytes.extend([0xEA; 60]);
    bytes.push(0xED);
    model.push_record(
        RxLineKind::ParsedOk,
        Bytes::from(bytes),
        Some("[温度] 正常".into()),
        Some(ParsedFrameByteRanges::from_offsets(64, 2, 3, 60)),
        500,
    );
    let query = "EA ".repeat(60);
    model.set_find_query(query.trim().into(), false, false, true);
    render_frame(&mut app, &ctx, vec![]);
    let out = render_frame(&mut app, &ctx, vec![]);
    let row = &app.device.debug.rx_model.visible_rows[0];
    let text = row.full_text.clone();
    let offset = row.prefix_len;
    let payload = row.hex_segments[2].char_start;
    let start = cursor(&out, &text, offset);
    let end = cursor(&out, &text, text.chars().count());
    assert!(end.y > start.y);
    for col in [payload + 1, payload + 178] {
        let point = cursor(&out, &text, col);
        assert!(
            out.shapes.iter().any(|s| matches!(&s.shape, Shape::Rect(r)
                if r.fill == app.palette.color32(serialtool_ui::idx::FIND_CURRENT_BG)
                    && r.rect.contains(point) && s.clip_rect.contains(point)
            )),
            "missing parsed HEX highlight at {point:?}"
        );
    }
    drag_text(&mut app, &ctx, start, end);
    assert_copied(
        render_frame(&mut app, &ctx, vec![Event::Copy]),
        &format!("AA 55 │ 81 │ {query}│ ED  [温度] 正常"),
    );
}

#[test]
fn debug_drag_backwards_preserves_unicode_and_continuation_lines() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.rx_model.set_show_timestamp(false);
    push(&mut app.device, "状态正常\r\n温度 23\r\nREADY".as_bytes());
    render_frame(&mut app, &ctx, vec![]);
    let frame = render_frame(&mut app, &ctx, vec![]);
    let from = cursor(&frame, "READY", 3);
    let to = cursor(&frame, "← 状态正常", 4);
    drag_text(&mut app, &ctx, from, to);
    assert_copied(
        render_frame(&mut app, &ctx, vec![Event::Copy]),
        "正常\n温度 23\nREA",
    );
    click_at(&mut app, &ctx, from, PointerButton::Primary);
    assert_copied(render_frame(&mut app, &ctx, vec![Event::Copy]), "READY");
}

#[test]
fn reader_restores_live_selection_after_ring_rollover() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.rx_model.set_show_timestamp(false);
    push(&mut app.device, b"TARGET");
    render_frame(&mut app, &ctx, vec![]);
    let out = render_frame(&mut app, &ctx, vec![]);
    drag_text(
        &mut app,
        &ctx,
        cursor(&out, "← TARGET", 2),
        cursor(&out, "← TARGET", 8),
    );
    // A failed open always renders at least one live frame after the reader
    // releases the composer. Losing that frame's focus used to clear the selection.
    app.device.debug.reader.open(&ctx, Some(Err("invalid")));
    let start = Instant::now();
    while app.device.debug.reader.busy() {
        render_frame(&mut app, &ctx, vec![]);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    assert_copied(render_frame(&mut app, &ctx, vec![Event::Copy]), "TARGET");
    let path = tmp.path().join("data.txt");
    std::fs::write(&path, "FILE").unwrap();
    app.device.debug.reader.open(&ctx, Some(Ok(path)));
    let start = Instant::now();
    while app.device.debug.reader.busy() {
        render_frame(&mut app, &ctx, vec![]);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    assert!(app.device.debug.reader.active());
    for _ in 0..500 {
        push(&mut app.device, b"INCOMING");
    }
    push(&mut app.device, b"LATEST");
    click(&mut app, &ctx, "返回实时");
    render_frame(&mut app, &ctx, vec![]);
    assert_copied(render_frame(&mut app, &ctx, vec![Event::Copy]), "TARGET");
    let body = app.device.debug.drop_body;
    click_at(&mut app, &ctx, body.center(), PointerButton::Primary);
    assert!(ui_frame(&mut app, &ctx, vec![], "← LATEST").is_some());
}

#[test]
fn debug_selection_survives_eviction_and_deselect_resumes_follow() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.rx_model.set_show_timestamp(false);
    for _ in 0..60 {
        push(&mut app.device, b"OLD");
    }
    push(&mut app.device, b"TARGET");
    render_frame(&mut app, &ctx, vec![]);
    let frame = render_frame(&mut app, &ctx, vec![]);
    let from = cursor(&frame, "← TARGET", 2);
    let to = cursor(&frame, "← TARGET", 8);
    render_frame(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(from), primary(from, true)],
    );
    for _ in 0..500 {
        push(&mut app.device, b"INCOMING");
    }
    render_frame(&mut app, &ctx, vec![Event::PointerMoved(to)]);
    push(&mut app.device, b"LATEST");
    assert_eq!(app.device.debug.rx_model.records.len(), 500);
    let held = render_frame(&mut app, &ctx, vec![primary(to, false)]);
    assert_eq!(cursor(&held, "← TARGET", 2), from);
    assert_copied(render_frame(&mut app, &ctx, vec![Event::Copy]), "TARGET");
    click_at(&mut app, &ctx, from, PointerButton::Primary);
    assert!(ui_frame(&mut app, &ctx, vec![], "← LATEST").is_some());
    assert!(app.device.debug.rx_model.auto_scroll);
}

#[test]
fn merged_selection_copies_hex_and_cross_device_text_in_reading_order() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.open_ultra(&ctx);
    app.add_device(&ctx);
    app.device.alias = "BLE-TX".into();
    app.device.debug.rx_model.set_show_hex(true);
    push(&mut app.device, &[1, 3, 255, 0, 0, 4]);
    let second = &mut app.parked[0].session;
    second.alias = "BLE-RX".into();
    second.debug.rx_model.show_timestamp = false;
    push(second, "温度正常".as_bytes());
    click(&mut app, &ctx, "合并时间线");
    let out = render_frame(&mut app, &ctx, vec![]);
    let bytes = "01 03 FF 00 00 04";
    let start = cursor(&out, bytes, 3);
    drag_text(&mut app, &ctx, start, cursor(&out, bytes, 11));
    assert_copied(render_frame(&mut app, &ctx, vec![Event::Copy]), "03 FF 00");
    drag_text(
        &mut app,
        &ctx,
        cursor(&out, "温度正常", 2),
        cursor(&out, "BLE-TX", 0),
    );
    push(&mut app.device, b"NEW");
    let text = "BLE-TX ← 01 03 FF 00 00 04\nBLE-RX ← 温度";
    assert_copied(render_frame(&mut app, &ctx, vec![Event::Copy]), text);
    click_at(&mut app, &ctx, start, PointerButton::Secondary);
    let copy = ui_frame(&mut app, &ctx, vec![], "复制").unwrap();
    assert_copied(click_at(&mut app, &ctx, copy, PointerButton::Primary), text);
}

#[test]
fn timeline_holds_selection_until_deselected_and_highlights_across_columns() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.open_ultra(&ctx);
    app.add_device(&ctx);
    for _ in 0..60 {
        push(&mut app.device, b"BEFORE");
    }
    push(&mut app.device, b"TARGET");
    app.device
        .debug
        .rx_model
        .records
        .back_mut()
        .unwrap()
        .timestamp_str = "15:09:36.935".into();
    click(&mut app, &ctx, "合并时间线");
    render_frame(&mut app, &ctx, vec![]);
    let out = render_frame(&mut app, &ctx, vec![]);
    let start = cursor(&out, "15:09:36.935", 3);
    let end = cursor(&out, "TARGET", 3);
    render_frame(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(start), primary(start, true)],
    );
    render_frame(&mut app, &ctx, vec![Event::PointerMoved(end)]);
    for _ in 0..60 {
        push(&mut app.device, b"AFTER");
    }
    let held = render_frame(&mut app, &ctx, vec![]);
    assert_eq!(cursor(&held, "TARGET", 3), end);
    render_frame(&mut app, &ctx, vec![primary(end, false)]);
    assert!(ui_frame(&mut app, &ctx, vec![], "同步回看 ·").is_none());
    for _ in 0..510 {
        push(&mut app.device, b"ROLLOVER");
    }
    push(&mut app.device, b"LATEST");
    let held = render_frame(&mut app, &ctx, vec![]);
    assert_eq!(cursor(&held, "TARGET", 3), end);
    let bands = held
        .shapes
        .iter()
        .filter(|s| {
            matches!(&s.shape,
                Shape::Rect(r) if r.rect.contains(start) && r.rect.contains(end)
                    && r.rect.width() <= end.x - start.x + 4. && r.rect.height() < 22.
            )
        })
        .count();
    assert_eq!(
        bands, 1,
        "one highlight across time, name, arrow and payload"
    );
    assert_copied(
        render_frame(&mut app, &ctx, vec![Event::Copy]),
        "09:36.935 设备 1 ← TAR",
    );
    assert_eq!(
        cursor(&render_frame(&mut app, &ctx, vec![]), "TARGET", 3),
        end
    );
    click_at(&mut app, &ctx, end, PointerButton::Primary);
    render_frame(&mut app, &ctx, vec![]);
    assert!(ui_frame(&mut app, &ctx, vec![], "LATEST").is_some());
}

#[test]
fn selection_pauses_only_its_pane_and_respects_disabled_follow() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.open_ultra(&ctx);
    app.add_device(&ctx);
    push(&mut app.device, b"SELECT");
    render_frame(&mut app, &ctx, vec![]);
    let out = render_frame(&mut app, &ctx, vec![]);
    let start = cursor(&out, "SELECT", 1);
    drag_text(&mut app, &ctx, start, cursor(&out, "SELECT", 4));
    for _ in 0..60 {
        push(&mut app.device, b"LEFT");
        push(&mut app.parked[0].session, b"RIGHT");
    }
    push(&mut app.parked[0].session, b"OTHER-LATEST");
    render_frame(&mut app, &ctx, vec![]);
    let held = render_frame(&mut app, &ctx, vec![]);
    assert_eq!(cursor(&held, "SELECT", 1), start);
    assert!(cursor(&held, "OTHER-LATEST", 1).x > start.x);
    assert!(app.device.debug.rx_model.auto_scroll);
    click_at(&mut app, &ctx, start, PointerButton::Secondary);
    let copy = ui_frame(&mut app, &ctx, vec![], "复制").unwrap();
    assert_copied(
        click_at(&mut app, &ctx, copy, PointerButton::Primary),
        "ELE",
    );
    render_frame(&mut app, &ctx, vec![]);
    assert_eq!(
        cursor(&render_frame(&mut app, &ctx, vec![]), "SELECT", 1),
        start
    );
    app.device.debug.rx_model.auto_scroll = false;
    click_at(&mut app, &ctx, start, PointerButton::Primary);
    render_frame(&mut app, &ctx, vec![]);
    assert_eq!(
        cursor(&render_frame(&mut app, &ctx, vec![]), "SELECT", 1),
        start
    );
    assert!(!app.device.debug.rx_model.auto_scroll);
}

#[test]
fn escape_clears_select_all_and_resumes_follow_without_closing_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.open_ultra(&ctx);
    app.add_device(&ctx);
    click_pane_control(&mut app, &ctx, 0, "配置连接", false);
    push(&mut app.device, b"FIRST");
    render_frame(&mut app, &ctx, vec![]);
    let start = ui_frame(&mut app, &ctx, vec![], "FIRST").unwrap();
    click_at(&mut app, &ctx, start, PointerButton::Secondary);
    click(&mut app, &ctx, "全选");
    for _ in 0..60 {
        push(&mut app.device, b"DATA");
    }
    push(&mut app.device, b"TAIL");
    render_frame(&mut app, &ctx, vec![]);
    assert_eq!(ui_frame(&mut app, &ctx, vec![], "FIRST"), Some(start));
    assert_eq!(app.ultra.sidebar, Sidebar::Expanded);
    app.escape_ultra_editor(&ctx);
    assert_eq!(app.ultra.sidebar, Sidebar::Expanded);
    render_frame(&mut app, &ctx, vec![]);
    assert!(ui_frame(&mut app, &ctx, vec![], "TAIL").is_some());
}

#[test]
fn split_selection_ignores_soft_wrap_and_click_returns_to_whole_record() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.open_ultra(&ctx);
    app.add_device(&ctx);
    let text = "1234567890".repeat(16);
    app.device.debug.rx_model.push_record(
        RxLineKind::Rx,
        Bytes::copy_from_slice(text.as_bytes()),
        None,
        None,
        500,
    );
    push(&mut app.parked[0].session, b"SECOND");
    render_frame(&mut app, &ctx, vec![]);
    let out = render_frame(&mut app, &ctx, vec![]);
    let from = cursor(&out, &text, 4);
    let to = cursor(&out, &text, 142);
    assert!(to.y > from.y);
    drag_text(&mut app, &ctx, from, to);
    assert_copied(
        render_frame(&mut app, &ctx, vec![Event::Copy]),
        &text[4..142],
    );
    click_at(&mut app, &ctx, from, PointerButton::Primary);
    assert_copied(render_frame(&mut app, &ctx, vec![Event::Copy]), &text);
    drag_text(
        &mut app,
        &ctx,
        cursor(&out, "SECOND", 4),
        cursor(&out, "SECOND", 1),
    );
    assert_copied(render_frame(&mut app, &ctx, vec![Event::Copy]), "ECO");
}

#[test]
fn whole_pane_switches_the_editor_without_swapping_or_stealing_input_focus() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    click(&mut app, &ctx, "Ultra Mode");
    click(&mut app, &ctx, "添加设备");
    click_pane_control(&mut app, &ctx, 1, "配置连接", false);
    app.device.alias = "BLE-RX".into();
    app.device.debug.selected_port_name = "COM15".into();
    app.parked[0].session.alias = "BLE-TX".into();
    app.parked[0].session.debug.selected_port_name = "COM9".into();
    app.parked[0].session.debug.tx_input = "DRAFT".into();
    push(&mut app.device, b"RX-LOG");
    push(&mut app.parked[0].session, b"TX-LOG");
    let pos = |app: &mut SerialToolApp, name| ui_frame(app, &ctx, vec![], name).unwrap();
    let left = pos(&mut app, "RX-LOG");
    let right = pos(&mut app, "TX-LOG");
    click_at(&mut app, &ctx, left, PointerButton::Primary);
    assert_eq!(app.ultra.selected, 0);
    let copy = render_frame(&mut app, &ctx, vec![Event::Copy]);
    assert!(
        copy.platform_output
            .commands
            .contains(&egui::OutputCommand::CopyText("RX-LOG".into()))
    );
    assert!(pos(&mut app, "会话配置").x < left.x);
    assert!(pos(&mut app, "BLE-RX").x < left.x);
    click_at(
        &mut app,
        &ctx,
        right + vec2(0., 140.),
        PointerButton::Primary,
    );
    assert_eq!(app.ultra.selected, 1);
    click(&mut app, &ctx, "BLE-RX · COM15");
    assert_eq!(app.ultra.selected, 0);
    click(&mut app, &ctx, "DRAFT");
    assert_eq!(app.ultra.selected, 1);
    render_frame(&mut app, &ctx, vec![Event::Text("!".into())]);
    assert!(app.parked[0].session.debug.tx_input.contains('!'));
    assert!(app.device.debug.tx_input.is_empty());
    assert_eq!(left, pos(&mut app, "RX-LOG"));
    click_at(&mut app, &ctx, left, PointerButton::Secondary);
    assert_eq!(app.ultra.selected, 0);
    click(&mut app, &ctx, "切换为 HEX 显示");
    assert!(app.device.debug.rx_model.show_hex);
    assert!(!app.parked[0].session.debug.rx_model.show_hex);
    assert_eq!(pos(&mut app, "TX-LOG"), right);
    app.escape_ultra_editor(&ctx);
    assert_eq!(app.ultra.sidebar, Sidebar::Hidden);
    let log = pos(&mut app, "TX-LOG");
    click_at(&mut app, &ctx, log + vec2(0., 90.), PointerButton::Primary);
    assert_eq!(app.ultra.selected, 1);
    assert_eq!(app.ultra.sidebar, Sidebar::Hidden);
    assert!(ui_frame(&mut app, &ctx, vec![], "会话配置").is_none());
    assert_eq!(app.device.slot, 0);
}

#[test]
fn debug_and_ultra_share_log_actions_and_copy_the_selected_view() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    for ultra in [false, true] {
        if ultra {
            click(&mut app, &ctx, "Ultra Mode");
        }
        push(&mut app.device, b"ALPHA");
        push(&mut app.device, b"OMEGA");
        render_frame(&mut app, &ctx, vec![]);
        let out = render_frame(&mut app, &ctx, vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text().contains("ALPHA") => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("visible record");
        click_at(&mut app, &ctx, pos, PointerButton::Secondary);
        let mut y = 0.;
        for name in [
            "复制",
            "全选",
            "查找",
            "切换为 HEX 显示",
            "回到底部",
            "清空接收",
        ] {
            let item =
                ui_frame(&mut app, &ctx, vec![], name).unwrap_or_else(|| panic!("missing {name}"));
            assert!(item.y > y, "order of {name}");
            y = item.y;
        }
        click(&mut app, &ctx, "全选");
        let copied = render_frame(&mut app, &ctx, vec![Event::Copy]);
        assert!(copied.platform_output.commands.iter().any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(t) if t.contains("ALPHA") && t.contains("OMEGA"))), "copy all, ultra={ultra}");
        click_at(&mut app, &ctx, pos, PointerButton::Secondary);
        click(&mut app, &ctx, "清空接收");
        assert!(app.device.debug.rx_model.records.is_empty());
        click_at(&mut app, &ctx, pos, PointerButton::Secondary);
        click(&mut app, &ctx, "查找");
        render_frame(&mut app, &ctx, vec![]);
        assert!(
            ctx.memory(|m| m.focused().is_some()),
            "focus, ultra={ultra}, open={}",
            app.device.debug.rx_model.find_open
        );
        render_frame(&mut app, &ctx, vec![Event::Text("search-me".into())]);
        assert!(
            ui_frame(&mut app, &ctx, vec![], "search-me").is_some(),
            "ultra={ultra}, query={}",
            app.device.debug.rx_model.find_text
        );
    }
}

#[test]
fn ultra_search_scrolls_to_the_hit_then_bottom_restores_live_follow() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    click(&mut app, &ctx, "Ultra Mode");
    push(&mut app.device, b"START");
    for _ in 0..110 {
        push(&mut app.device, b"DATA");
    }
    push(&mut app.device, b"LAST");
    render_frame(&mut app, &ctx, vec![]);
    let last = ui_frame(&mut app, &ctx, vec![], "LAST").unwrap();
    click_at(&mut app, &ctx, last, PointerButton::Secondary);
    click(&mut app, &ctx, "查找");
    render_frame(&mut app, &ctx, vec![]);
    render_frame(&mut app, &ctx, vec![Event::Text("start".into())]);
    let first = ui_frame(&mut app, &ctx, vec![], "START").expect("search moved away from tail");
    click_at(&mut app, &ctx, first, PointerButton::Secondary);
    click(&mut app, &ctx, "回到底部");
    render_frame(&mut app, &ctx, vec![]);
    assert!(ui_frame(&mut app, &ctx, vec![], "LAST").is_some());
    push(&mut app.device, b"NEW");
    render_frame(&mut app, &ctx, vec![]);
    assert!(ui_frame(&mut app, &ctx, vec![], "NEW").is_some());
}

#[test]
fn merged_clear_only_affects_the_right_clicked_source() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    click(&mut app, &ctx, "Ultra Mode");
    click(&mut app, &ctx, "添加设备");
    app.close_ultra_editor(&ctx);
    push(&mut app.device, b"ALPHA");
    push(&mut app.parked[0].session, b"OMEGA");
    click(&mut app, &ctx, "合并时间线");
    let pos = ui_frame(&mut app, &ctx, vec![], "OMEGA").unwrap();
    click_at(&mut app, &ctx, pos, PointerButton::Secondary);
    click(&mut app, &ctx, "清空接收");
    assert_eq!(app.device.debug.rx_model.records.len(), 1);
    assert!(app.parked[0].session.debug.rx_model.records.is_empty());
}
