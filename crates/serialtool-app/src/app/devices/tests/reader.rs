use super::*;

fn key(key: egui::Key, modifiers: egui::Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}
fn open(app: &mut SerialToolApp, ctx: &Context, path: PathBuf) {
    app.device.debug.reader.open(ctx, Some(Ok(path)));
    let start = Instant::now();
    while app.device.debug.reader.busy() {
        render_frame(app, ctx, vec![]);
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(app.device.debug.reader.active());
    render_frame(app, ctx, vec![]);
}

#[test]
fn reader_target_uses_body_only_across_zoom_empty_filter_and_overlays() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    for scale in [1., 1.25, 1.5, 2.] {
        for size in [vec2(1360., 820.), vec2(960., 620.)] {
            for _ in 0..3 {
                let mut input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&input.viewport_id)
                    .unwrap()
                    .native_pixels_per_point = Some(scale);
                let mut frame = eframe::Frame::_new_kittest();
                ctx.run_ui(input, |ui| app.ui(ui, &mut frame))
                    .textures_delta
                    .clear();
            }
            let area = app.reader_target(&ctx).unwrap();
            let body = app.device.debug.drop_body;
            let inside = |pos: Pos2| area.contains((pos.x * scale) as i32, (pos.y * scale) as i32);
            assert!(inside(body.center()));
            assert!(!inside(app.device.debug.last_composer_rect.center()));
            assert!(!inside(body.center_top() - vec2(0., 3.)));
            assert!(!inside(app.device.debug.last_left_sidebar_rect.center()));
            assert!(!area.contains(area.pixels[2], area.pixels[3]));
        }
    }
    let model = &mut app.device.debug.rx_model;
    model.push_record(RxLineKind::Rx, Bytes::from_static(b"live"), None, None, 500);
    model.set_filter_text("unmatched".into());
    render_frame(&mut app, &ctx, vec![]);
    let body = app.reader_target(&ctx).unwrap();
    let [l, t, r, b] = body.exclude;
    assert!(l < r && t < b && !body.contains((l + r) / 2, (t + b) / 2));
    assert!(body.contains(body.pixels[0] + 4, body.pixels[1] + 3));
    app.flyout_ctrl.set_active_flyout(ActiveFlyout::Support);
    assert!(app.reader_target(&ctx).is_none());
    app.flyout_ctrl.close_all();
    app.device.debug.filter_help_open = true;
    assert!(app.reader_target(&ctx).is_none());
    app.device.debug.filter_help_open = false;
    app.ultra.open = true;
    assert!(app.reader_target(&ctx).is_none());
    app.ultra.open = false;
    for view in [
        AppView::Terminal,
        AppView::Tools,
        AppView::Chart,
        AppView::Template,
    ] {
        app.active_view = view;
        assert!(app.reader_target(&ctx).is_none());
    }
}

#[test]
fn reader_keeps_device_pipeline_and_file_clipboard_separate() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.update_flyout.startup_check_triggered = true;
    app.device.debug.tx_input = "DO NOT SEND".into();
    app.device.debug.rx_model.set_filter_text("LIVE".into());
    app.device.debug.rx_model.auto_scroll = false;
    app.device
        .debug
        .rx_model
        .set_find_query("RX".into(), false, false, false);
    let path = tmp.path().join("source.LOG");
    let log = tmp.path().join("output.log");
    app.device.debug.log_path = log.clone();
    app.toggle_session_logger();
    std::fs::write(&path, "file only\n\n温度\n").unwrap();
    render_frame(&mut app, &ctx, vec![]);
    click_main_composer(&mut app, &ctx);
    open(&mut app, &ctx, path);
    let ctrl = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    let none = egui::Modifiers::NONE;
    render_frame(&mut app, &ctx, vec![key(Key::A, ctrl)]);
    let copy = render_frame(&mut app, &ctx, vec![Event::Copy]);
    assert!(
        copy.platform_output
            .commands
            .iter()
            .any(|cmd| matches!(cmd,egui::OutputCommand::CopyText(s) if s=="file only\n\n温度\n"))
    );
    let (tx, rx) = bounded(256);
    app.device.ui_notice_rx = Some(rx);
    for seq in 1..=100 {
        tx.send(SessionFrameNotice {
            captured: Instant::now(),
            key: SessionKey {
                id: app.session_id(),
                generation: app.device.session_gen,
            },
            seq,
            is_tx: false,
            bytes: Bytes::from_static(b"LIVE"),
            label: "RX".into(),
        })
        .unwrap();
    }
    app.service_devices(&ctx);
    assert_eq!(app.device.debug.total_rx_bytes, 400);
    app.device.debug.is_connected = true;
    render_frame(&mut app, &ctx, vec![key(Key::F, ctrl)]);
    render_frame(&mut app, &ctx, vec![Event::Text("only".into())]);
    render_frame(&mut app, &ctx, vec![key(Key::Enter, none)]);
    let start = Instant::now();
    while app.device.debug.reader.busy() {
        render_frame(&mut app, &ctx, vec![]);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    assert_eq!(app.device.debug.tx_input, "DO NOT SEND");
    assert_eq!(app.device.debug.reader.matched_text(), Some("only"));
    assert_eq!(app.device.debug.total_tx_bytes, 0);
    assert_eq!(app.device.debug.rx_model.records.len(), 100);
    app.device.debug.is_connected = false;
    app.device.debug.is_connecting = true;
    for active in [true, false] {
        let input = RawInput {
            events: vec![key(Key::Escape, none)],
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360., 820.))),
            ..Default::default()
        };
        let mut frame = eframe::Frame::_new_kittest();
        ctx.run_ui(input, |ui| {
            app.logic(ui.ctx(), &mut frame);
            app.ui(ui, &mut frame);
        })
        .textures_delta
        .clear();
        assert_eq!(app.device.debug.reader.active(), active);
        assert!(app.device.debug.is_connecting);
    }
    assert_eq!(app.device.debug.rx_model.filter_text, "LIVE");
    assert_eq!(app.device.debug.rx_model.find_text, "RX");
    assert!(!app.device.debug.rx_model.auto_scroll);
    app.toggle_session_logger();
    let s = std::fs::read_to_string(log).unwrap();
    assert_eq!(s.matches("LIVE").count(), 100);
    assert!(!s.contains("only") && !s.contains("source.LOG"));
}
