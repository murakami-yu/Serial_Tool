use super::*;
use egui::{Key, Modifiers};

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        modifiers,
        physical_key: None,
        pressed: true,
        repeat: false,
    }
}

#[test]
fn wrapped_rows_keep_byte_pairs_and_do_not_cover_the_next_record() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.open_ultra(&ctx);
    app.add_device(&ctx);
    let data = "1234567890".repeat(14);
    for text in [&data[..], "OK"] {
        app.device.debug.rx_model.push_record(
            RxLineKind::Rx,
            Bytes::copy_from_slice(text.as_bytes()),
            None,
            None,
            200,
        );
    }
    let check = |app: &mut SerialToolApp, hex| {
        let out = render_frame(app, &ctx, vec![]);
        let body = if hex {
            serialtool_core::hex::encode(data.as_bytes())
        } else {
            data.clone()
        };
        let next = if hex { "4F 4B" } else { "OK" };
        let text = |label: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == label => Some(t),
                    _ => None,
                })
                .unwrap()
        };
        let t = text(&body);
        let rows = &t.galley.rows;
        assert!(rows.len() > 1);
        assert!(t.visual_bounding_rect().bottom() < text(next).visual_bounding_rect().top());
        if hex {
            for row in rows {
                let line: String = row.glyphs.iter().map(|g| g.chr).collect();
                assert!(line.split_whitespace().all(|b| b.len() == 2), "{line}");
            }
        }
        rows.len()
    };
    render_frame(&mut app, &ctx, vec![]);
    let ascii = check(&mut app, false);
    click_pane_control(&mut app, &ctx, 0, "HEX", false);
    let hex = check(&mut app, true);
    assert!(hex > ascii);
    click(&mut app, &ctx, "合并时间线");
    assert!(check(&mut app, true) < hex);
    click(&mut app, &ctx, "返回分屏");
    click_pane_control(&mut app, &ctx, 0, "ASCII", false);
    assert_eq!(check(&mut app, false), ascii);
}

#[test]
fn connected_serial_paste_stays_in_focused_editor_while_receiving() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.is_connected = true;
    app.device.debug.selected_port_name = "COM_TEST".into();
    app.device.debug.tx_is_hex = false;
    click_main_composer(&mut app, &ctx);
    app.device.debug.rx_model.push_record(
        RxLineKind::Rx,
        Bytes::from_static(b"INCOMING"),
        None,
        None,
        500,
    );
    render_frame(&mut app, &ctx, vec![Event::Paste("AT+名称\nNEXT".into())]);
    assert_eq!(app.device.debug.tx_input, "AT+名称\nNEXT");

    click(&mut app, &ctx, "过滤 HEX");
    render_frame(&mut app, &ctx, vec![Event::Paste("INCOMING".into())]);
    assert_eq!(app.device.debug.rx_model.filter_text, "INCOMING");
    assert_eq!(app.device.debug.tx_input, "AT+名称\nNEXT");

    let input = ui_frame(&mut app, &ctx, vec![], "AT+名称").unwrap();
    click_at(&mut app, &ctx, input, PointerButton::Secondary);
    let paste = ui_frame(&mut app, &ctx, vec![], "粘贴").unwrap();
    let response = click_at(&mut app, &ctx, paste, PointerButton::Primary);
    assert!(response.viewport_output.values().any(|view| {
        view.commands
            .iter()
            .any(|cmd| matches!(cmd, egui::ViewportCommand::RequestPaste))
    }));
    render_frame(&mut app, &ctx, vec![Event::Paste("PASTED".into())]);
    assert!(app.device.debug.tx_input.contains("PASTED"));
    assert_eq!(app.device.debug.rx_model.filter_text, "INCOMING");

    app.device.debug.tx_is_hex = true;
    app.device.debug.tx_input.clear();
    click_main_composer(&mut app, &ctx);
    render_frame(&mut app, &ctx, vec![Event::Paste("41542b".into())]);
    assert_eq!(app.device.debug.tx_input, "41 54 2b");
    assert_eq!(app.device.debug.total_tx_bytes, 0);
}

#[test]
fn scrollable_history_fits_long_previews_and_recalls_the_original() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    let debug = &mut app.device.debug;
    for i in 0..12 {
        debug.push_send_history(&format!("AT+{i}"), false);
    }
    let full = format!("AT+SET\r\n{}", "长命令".repeat(40));
    debug.push_send_history(&full, false);
    debug.tx_history_open = true;
    for _ in 0..5 {
        render_frame(&mut app, &ctx, vec![]);
    }
    let frame = render_frame(&mut app, &ctx, vec![]);
    let (ink, clip) = frame
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text().starts_with("AT+SET") && t.galley.elided => {
                assert_eq!(t.galley.rows.len(), 1);
                Some((t.visual_bounding_rect(), s.clip_rect))
            }
            _ => None,
        })
        .expect("single-line history preview");
    assert!(clip.expand(1.).contains_rect(ink));
    click_at(&mut app, &ctx, ink.center(), PointerButton::Primary);
    assert_eq!(app.device.debug.tx_input, full);
    assert!(!app.device.debug.tx_history_open);
}

#[test]
fn history_clear_period_and_multiline_draft_belong_to_their_pane() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.open_ultra(&ctx);
    app.add_device(&ctx);
    app.device.debug.tx_input = "KEEP".into();
    let d = &mut app.parked[0].session.debug;
    d.push_send_history("AB CD", true);
    d.tx_input = "x".repeat(1000);
    click_pane_control(&mut app, &ctx, 1, "定时发送", true);
    assert!(app.parked[0].session.debug.tx_cyclic);
    assert!(!app.device.debug.tx_cyclic);
    click_pane_control(&mut app, &ctx, 1, "1000", true);
    render_frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND)]);
    for c in ["2", "5", "0"] {
        render_frame(&mut app, &ctx, vec![Event::Text(c.into())]);
    }
    render_frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.parked[0].session.debug.tx_period_ms, 250);
    let corner = app.parked[0]
        .session
        .debug
        .last_composer_rect
        .right_bottom();
    click_at(
        &mut app,
        &ctx,
        corner - vec2(63., 24.),
        PointerButton::Primary,
    );
    assert!(app.parked[0].session.debug.tx_input.is_empty());
    click_at(
        &mut app,
        &ctx,
        corner - vec2(102., 24.),
        PointerButton::Primary,
    );
    assert!(app.parked[0].session.debug.tx_history_open);
    click(&mut app, &ctx, "AB CD");
    let d = &app.parked[0].session.debug;
    assert_eq!(d.tx_input, "AB CD");
    assert!(d.tx_is_hex && !d.tx_history_open);
    assert_eq!(app.device.debug.tx_input, "KEEP");
}

#[test]
fn deleting_first_pane_preserves_live_session_and_default_profile() {
    use std::io::{Read, Write};
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx, mut peer) = connected_ultra_pair(&tmp);
    let id = app.parked[0].monitor.id;
    let port = app.parked[0].session.debug.tcp_port.clone();
    app.device.alias = "OLD".into();
    let kept = &mut app.parked[0].session;
    kept.alias = "BLE-RX".into();
    kept.debug.tx_input = "PING".into();
    kept.debug.send_frames[0].content = "AA 55".into();
    app.save_devices();
    click_pane_control(&mut app, &ctx, 0, "删除", false);
    assert_eq!(app.pending_device_removal, Some(0));
    click(&mut app, &ctx, "确认删除");
    assert_eq!(app.ultra.selected, 0);
    assert_eq!(app.device.slot, 0);
    assert_eq!(app.session_id(), id);
    assert_eq!(app.device.debug.tx_input, "PING");
    assert!(app.device.debug.is_connected);
    app.add_device(&ctx);
    assert_ne!(app.parked[0].monitor.id, id);
    assert!(app.parked[0].session.alias.is_empty());
    peer.write_all(b"OK").unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.device.debug.total_rx_bytes < 2 && Instant::now() < deadline {
        app.tick_device(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.device.debug.total_rx_bytes, 2);
    click(&mut app, &ctx, "PING");
    render_frame(&mut app, &ctx, vec![key(Key::End, Modifiers::NONE)]);
    render_frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::SHIFT)]);
    assert_eq!(app.device.debug.tx_input, "PING\n");
    assert_eq!(app.device.debug.total_tx_bytes, 0);
    render_frame(
        &mut app,
        &ctx,
        vec![Event::Text("GO".into()), key(Key::Enter, Modifiers::NONE)],
    );
    let mut buf = [0; 7];
    peer.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"PING\nGO");
    app.shutdown_devices();
    app.save_devices();
    drop(app);
    let (app, _) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    assert_eq!(app.device.alias, "BLE-RX");
    assert_eq!(app.device.debug.tcp_port, port);
    assert_eq!(app.device.debug.send_frames[0].content, "AA 55");
}
