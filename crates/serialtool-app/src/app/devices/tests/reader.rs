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
    app.reader.open(ctx, Some(Ok(path)));
    let start = Instant::now();
    while app.reader.busy() {
        render_frame(app, ctx, vec![]);
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(app.active_view, AppView::Reader);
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
    while app.reader.busy() {
        render_frame(&mut app, &ctx, vec![]);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    assert_eq!(app.device.debug.tx_input, "DO NOT SEND");
    assert_eq!(app.reader.selection_text().as_deref(), Some("only"));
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
        assert_eq!(app.active_view == AppView::Reader, active);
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

#[test]
fn reader_is_global_editable_and_narrow_navigation_is_clickable() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    let draw = |app: &mut SerialToolApp, events| {
        let input = RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 620.))),
            ..Default::default()
        };
        let mut frame = eframe::Frame::_new_kittest();
        let mut out = ctx.run_ui(input, |ui| app.ui(ui, &mut frame));
        out.textures_delta.clear();
        out
    };
    draw(&mut app, vec![]);
    let out = draw(&mut app, vec![]);
    let pos = out
        .shapes
        .iter()
        .find_map(|s| label_rect(&s.shape, "阅读"))
        .unwrap()
        .center();
    for pressed in [true, false] {
        draw(
            &mut app,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ],
        );
    }
    assert_eq!(app.active_view, AppView::Reader);
    assert!(ui_frame(&mut app, &ctx, vec![], "打开文件").is_some());
    let area = app.reader_target(&ctx).unwrap();
    assert_eq!(area.device, u64::MAX);
    let p = tmp.path().join("test.log");
    let original = "a".repeat(8191) + "跨页\r\nEND";
    std::fs::write(&p, &original).unwrap();
    open(&mut app, &ctx, p.clone());
    app.reader.allow_edits();
    let ctrl = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    render_frame(&mut app, &ctx, vec![key(Key::End, ctrl)]);
    render_frame(
        &mut app,
        &ctx,
        vec![
            Event::Ime(egui::ImeEvent::Commit("文".into())),
            key(Key::Enter, Default::default()),
            Event::Text("稿".into()),
        ],
    );
    assert!(app.reader.dirty());
    let before = app.reader.current().unwrap();
    assert!(before.1 > 0);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), original);
    app.set_active_view(&ctx, AppView::Debug);
    assert!(ui_frame(&mut app, &ctx, vec![], "暂无数据").is_some());
    assert_ne!(app.reader_target(&ctx).unwrap().device, u64::MAX);
    app.add_device(&ctx);
    app.remove_device(&ctx, 1);
    app.set_active_view(&ctx, AppView::Tools);
    app.set_active_view(&ctx, AppView::Reader);
    render_frame(&mut app, &ctx, vec![]);
    assert_eq!(app.reader.current(), Some(before));
    render_frame(&mut app, &ctx, vec![key(Key::A, ctrl)]);
    assert_eq!(
        app.reader.selection_text().unwrap(),
        original.replace("\r\n", "\n") + "文\n稿"
    );
    render_frame(&mut app, &ctx, vec![key(Key::S, ctrl)]);
    let start = Instant::now();
    while app.reader.busy() {
        render_frame(&mut app, &ctx, vec![]);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    assert!(!app.reader.dirty(), "{:?}", app.reader.message);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), original + "文\r\n稿");
    assert_eq!(app.device.debug.total_tx_bytes, 0);
}

#[test]
fn reader_ime_cut_paste_undo_redo_shortcuts_and_exit_guard() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.update_flyout.startup_check_triggered = true;
    let path = tmp.path().join("edited.txt");
    std::fs::write(&path, "原始\r\nN").unwrap();
    open(&mut app, &ctx, path.clone());
    app.reader.allow_edits();
    let ctrl = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    render_frame(&mut app, &ctx, vec![key(Key::A, ctrl)]);
    render_frame(
        &mut app,
        &ctx,
        vec![Event::Ime(egui::ImeEvent::Preedit {
            text: "wen".into(),
            active_range_chars: None,
        })],
    );
    render_frame(
        &mut app,
        &ctx,
        vec![
            Event::Ime(egui::ImeEvent::Commit("文".into())),
            Event::Paste("件\r\n编辑".into()),
        ],
    );
    render_frame(&mut app, &ctx, vec![key(Key::A, ctrl)]);
    assert_eq!(app.reader.selection_text().unwrap(), "文件\n编辑");
    let cut = render_frame(&mut app, &ctx, vec![Event::Cut]);
    assert!(
        cut.platform_output
            .commands
            .iter()
            .any(|c| matches!(c,egui::OutputCommand::CopyText(v) if v=="文件\n编辑"))
    );
    render_frame(&mut app, &ctx, vec![key(Key::Z, ctrl)]);
    assert_eq!(app.reader.selection_text().unwrap(), "文件\n编辑");
    render_frame(&mut app, &ctx, vec![key(Key::Y, ctrl)]);
    assert_eq!(app.reader.selection_text().unwrap(), "");
    render_frame(&mut app, &ctx, vec![key(Key::Z, ctrl)]);
    render_frame(&mut app, &ctx, vec![key(Key::W, ctrl)]);
    assert!(app.reader.modal());
    app.reader.escape(&ctx);
    assert!(app.reader.dirty());
    app.set_active_view(&ctx, AppView::Debug);
    assert!(app.reader.guard_close(&ctx, false));
    assert!(app.reader.modal());
    app.reader.escape(&ctx);
    assert!(app.reader.dirty());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "原始\r\nN");
    assert_eq!(app.device.debug.total_tx_bytes, 0);
}

#[test]
fn reader_keeps_find_caret_scroll_and_changes_when_device_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    let path = tmp.path().join("edited.log");
    std::fs::write(&path, "line\n".repeat(2000) + "needle").unwrap();
    open(&mut app, &ctx, path);
    app.reader.allow_edits();
    render_frame(&mut app, &ctx, vec![Event::Text("edit".into())]);
    let ctrl = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    render_frame(&mut app, &ctx, vec![key(Key::F, ctrl)]);
    render_frame(&mut app, &ctx, vec![Event::Text("needle".into())]);
    render_frame(&mut app, &ctx, vec![key(Key::Enter, Default::default())]);
    let start = Instant::now();
    while app.reader.busy() {
        render_frame(&mut app, &ctx, vec![]);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
    let state = app.reader.current().unwrap();
    assert!(state.1 > 1950);
    assert_eq!(state.2, "needle");
    assert_eq!(app.reader.selection_text().unwrap(), "needle");
    app.set_active_view(&ctx, AppView::Debug);
    app.add_device(&ctx);
    render_frame(&mut app, &ctx, vec![]);
    app.set_active_view(&ctx, AppView::Reader);
    render_frame(&mut app, &ctx, vec![]);
    assert_eq!(app.reader.current(), Some(state));
    assert!(app.reader.dirty());
    assert_eq!(app.reader.selection_text().unwrap(), "needle");
}

#[test]
fn reader_readonly_shortcuts_keep_search_input_and_clipboard_separate() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    let path = tmp.path().join("input.txt");
    let original = "word WORD word";
    std::fs::write(&path, original).unwrap();
    open(&mut app, &ctx, path.clone());
    let ctrl = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    let shift = egui::Modifiers::SHIFT;
    let drain = |app: &mut SerialToolApp| {
        let now = Instant::now();
        while app.reader.busy() {
            render_frame(app, &ctx, vec![]);
            std::thread::sleep(Duration::from_millis(1));
            assert!(now.elapsed() < Duration::from_secs(5))
        }
        render_frame(app, &ctx, vec![]);
    };
    let none = egui::Modifiers::NONE;
    render_frame(&mut app, &ctx, vec![key(Key::A, ctrl)]);
    let out = render_frame(
        &mut app,
        &ctx,
        vec![
            Event::Cut,
            Event::Paste("replace".into()),
            Event::Ime(egui::ImeEvent::Commit("编辑".into())),
            Event::Text("88".into()),
            key(Key::Delete, none),
            key(Key::Backspace, none),
            key(Key::Enter, none),
            key(Key::Z, ctrl),
            key(Key::S, ctrl),
        ],
    );
    assert!(
        !out.platform_output
            .commands
            .iter()
            .any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(_)))
    );
    assert_eq!(app.reader.selection_text().as_deref(), Some(original));
    assert!(!app.reader.dirty() && !app.reader.busy());
    render_frame(&mut app, &ctx, vec![key(Key::F, ctrl)]);
    drain(&mut app);
    assert_eq!(app.reader.current().unwrap().2, original);
    render_frame(&mut app, &ctx, vec![Event::Paste("word".into())]);
    drain(&mut app);
    assert_eq!(app.reader.current().unwrap().2, "word");
    assert_eq!(app.reader.selection_text().as_deref(), Some("word"));
    for (k, m, expected) in [
        (Key::F3, none, 9),
        (Key::F3, shift, 4),
        (Key::Enter, shift, 14),
        (Key::Enter, none, 4),
    ] {
        render_frame(&mut app, &ctx, vec![key(k, m)]);
        drain(&mut app);
        assert_eq!(app.reader.current().unwrap().0, expected, "{k:?} {m:?}");
    }
    app.reader.escape(&ctx);
    render_frame(&mut app, &ctx, vec![]);
    assert!(!app.reader.dirty());
    assert_eq!(app.device.debug.total_tx_bytes, 0);
    assert_eq!(std::fs::read_to_string(path).unwrap(), original);
}
