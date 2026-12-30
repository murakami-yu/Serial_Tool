use super::*;

fn sidebar_label(app: &mut SerialToolApp, ctx: &Context, label: &str) -> Option<Pos2> {
    render_frame(app, ctx, vec![])
        .shapes
        .iter()
        .filter_map(|s| label_rect(&s.shape, label))
        .map(|r| r.center())
        .find(|p| p.x < ctx.content_rect().left() + 276.)
}

#[test]
fn device_selector_expands_from_the_top_and_restarts_on_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::Standard);
    let anchor = sidebar_label(&mut app, &ctx, "设备 1").unwrap();
    let menu_rect = |app: &mut SerialToolApp| {
        render_frame(app, &ctx, vec![]);
        let layer = ctx.layer_id_at(anchor + vec2(0., 26.)).unwrap();
        assert_eq!(layer.order, egui::Order::Foreground);
        ctx.memory(|m| m.area_rect(layer.id)).unwrap()
    };
    click_at(&mut app, &ctx, anchor, PointerButton::Primary);
    let start = menu_rect(&mut app);
    let middle = menu_rect(&mut app);
    for _ in 0..10 {
        render_frame(&mut app, &ctx, vec![]);
    }
    let end = menu_rect(&mut app);
    assert_eq!(start.left_top(), end.left_top());
    assert_eq!(start.width(), end.width());
    assert!(start.height() < middle.height() && middle.height() < end.height());
    assert_eq!(menu_rect(&mut app), end);

    fn panel(shape: &Shape, full: Rect) -> Option<Rect> {
        match shape {
            Shape::Vec(v) => v.iter().find_map(|s| panel(s, full)),
            Shape::Rect(r)
                if r.rect.left_top().distance(full.left_top()) < 1.
                    && (r.rect.width() - full.width()).abs() < 1.
                    && r.stroke.width > 0. =>
            {
                Some(r.rect)
            }
            _ => None,
        }
    }
    let painted = |app: &mut SerialToolApp| {
        render_frame(app, &ctx, vec![])
            .shapes
            .iter()
            .find_map(|s| panel(&s.shape, end))
    };
    click_at(&mut app, &ctx, anchor, PointerButton::Primary);
    assert!(!egui::Popup::is_any_open(&ctx));
    let closing = painted(&mut app).unwrap();
    assert!(closing.height() < end.height());
    assert!(painted(&mut app).unwrap().height() < closing.height());
    click_at(&mut app, &ctx, anchor, PointerButton::Primary);
    assert!(menu_rect(&mut app).height() < end.height());
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    assert_eq!(menu_rect(&mut app), end);
    click_at(&mut app, &ctx, anchor, PointerButton::Primary);
    assert!(painted(&mut app).is_none());
}

#[test]
fn device_selector_sits_in_the_sidebar_and_the_title_tab_only_navigates() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.alias = "BLE-RX".into();
    click(&mut app, &ctx, "终端");
    click(&mut app, &ctx, "调试");
    assert_eq!(app.active_view, AppView::Debug);
    assert!(!egui::Popup::is_any_open(&ctx));

    let title = sidebar_label(&mut app, &ctx, "会话配置").unwrap();
    let name = sidebar_label(&mut app, &ctx, "BLE-RX").unwrap();
    assert!(name.x > title.x && name.x < 240.);
    assert!((name.y - title.y).abs() < 2.);
    click_at(&mut app, &ctx, name, PointerButton::Primary);
    let row = sidebar_label(&mut app, &ctx, "添加设备").unwrap();
    assert!(row.y > name.y);
    let remove = sidebar_label(&mut app, &ctx, "删除").unwrap();
    assert!(remove.x < app.device.debug.last_left_sidebar_rect.right());

    click(&mut app, &ctx, "调试");
    assert!(sidebar_label(&mut app, &ctx, "添加设备").is_none());
    assert_eq!(app.sessions().count(), 1);
}

#[test]
fn device_selector_remains_available_in_the_collapsed_debug_rail() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.alias = "BLE-RX".into();
    app.device.debug.sidebar_collapsed = true;
    app.add_device(&ctx);
    app.device.alias = "BLE-TX".into();
    app.device.debug.sidebar_collapsed = true;
    render_frame(&mut app, &ctx, vec![]);
    let rail = app.device.debug.last_left_sidebar_rect;
    let switch = rail.left_top() + vec2(29., 70.);
    click_at(&mut app, &ctx, switch, PointerButton::Primary);
    assert!(sidebar_label(&mut app, &ctx, "添加设备").is_some());
    click(&mut app, &ctx, "BLE-RX");
    assert_eq!(app.device.slot, 0);
    assert!(app.device.debug.sidebar_collapsed);
    assert!(sidebar_label(&mut app, &ctx, "会话配置").is_none());
}

#[test]
fn baud_hover_previews_the_whole_row_without_changing_the_current_rate() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    let hover = app.palette.color32(serialtool_ui::idx::HOVER);
    let current = app.palette.color32(serialtool_ui::idx::TINT_BG);
    let painted = |out: &egui::FullOutput, pos: Pos2, fill| {
        out.shapes.iter().any(|s| {
            matches!(&s.shape,
                Shape::Rect(r) if r.rect.contains(pos) && r.rect.width() > 160.0
                    && r.rect.height() < 40.0 && r.fill == fill
                    && (fill != hover || r.stroke.width > 0.0)
            )
        })
    };
    for ultra in [false, true] {
        if ultra {
            click(&mut app, &ctx, "Ultra Mode");
        }
        app.device.debug.baud_combo.sync_external(19_200);
        click(&mut app, &ctx, "19200");
        render_frame(&mut app, &ctx, vec![]);
        let label = sidebar_label(&mut app, &ctx, "9600").unwrap();
        // Probe both blank edges of the row, not just the centered text.
        let left = label - vec2(90., 0.);
        let preview = render_frame(&mut app, &ctx, vec![Event::PointerMoved(left)]);
        assert!(painted(&preview, left, hover));
        let row = label + vec2(90., 0.);
        let next = sidebar_label(&mut app, &ctx, "38400").unwrap();
        let current_row = label.lerp(next, 0.5);
        let hovered = render_frame(&mut app, &ctx, vec![Event::PointerMoved(row)]);
        assert!(
            painted(&hovered, row, hover),
            "missing preview, ultra={ultra}"
        );
        assert!(painted(&hovered, current_row, current));
        let away = render_frame(&mut app, &ctx, vec![Event::PointerMoved(next)]);
        assert!(!painted(&away, row, hover));
        assert!(painted(&away, next, hover));
        let outside = render_frame(&mut app, &ctx, vec![Event::PointerMoved(Pos2::ZERO)]);
        assert!(!painted(&outside, next, hover));
        assert!(painted(&outside, current_row, current));
        assert_eq!(app.device.debug.baud_combo.baud_value, 19_200);
        assert_eq!(app.device.debug.baud_combo.custom_input, "19200");
        click_at(&mut app, &ctx, row, PointerButton::Primary);
        assert_eq!(app.device.debug.baud_combo.baud_value, 9_600);
        assert!(!app.device.debug.baud_combo.is_open);
    }
}

#[test]
fn ultra_opens_settings_on_entry_and_respects_manual_hide_when_switching_panes() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    click(&mut app, &ctx, "Ultra Mode");
    assert!(sidebar_label(&mut app, &ctx, "会话配置").is_some());
    app.escape_ultra_editor(&ctx);
    click(&mut app, &ctx, "添加设备");
    app.device.debug.rx_model.push_record(
        RxLineKind::Rx,
        Bytes::from_static(b"LEFT-DATA"),
        None,
        None,
        100,
    );
    app.parked[0].session.debug.tx_input = "RIGHT-DRAFT".into();
    render_frame(&mut app, &ctx, vec![]);
    let original = app.device.debug.last_composer_rect;
    click(&mut app, &ctx, "LEFT-DATA");
    assert_eq!(app.ultra.selected, 0);
    click(&mut app, &ctx, "RIGHT-DRAFT");
    assert_eq!(app.ultra.selected, 1);
    render_frame(&mut app, &ctx, vec![Event::Text("!".into())]);
    assert!(app.parked[0].session.debug.tx_input.contains('!'));
    click_pane_control(&mut app, &ctx, 0, "HEX", false);
    assert_eq!(app.ultra.selected, 0);
    assert_eq!(app.ultra.sidebar, Sidebar::Hidden);
    assert!(sidebar_label(&mut app, &ctx, "会话配置").is_none());
    assert_eq!(app.device.debug.last_composer_rect, original);
    click_pane_control(&mut app, &ctx, 1, "配置连接", false);
    assert_eq!(app.ultra.selected, 1);
    assert_eq!(app.ultra.sidebar, Sidebar::Expanded);
    click(&mut app, &ctx, "退出 Ultra Mode");
    click(&mut app, &ctx, "Ultra Mode");
    assert_eq!(app.ultra.sidebar, Sidebar::Expanded);
    assert!(sidebar_label(&mut app, &ctx, "会话配置").is_some());
    assert!(app.device.debug.last_composer_rect.left() > original.left());
}

#[test]
fn single_device_remembers_sidebar_across_mode_switches_and_restarts() {
    let tmp = tempfile::tempdir().unwrap();
    let enter = || {
        let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
        app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
        click(&mut app, &ctx, "Ultra Mode");
        (app, ctx)
    };
    let (mut app, ctx) = enter();
    assert_eq!(app.ultra.sidebar, Sidebar::Expanded);
    let title = sidebar_label(&mut app, &ctx, "会话配置").unwrap();
    click_at(
        &mut app,
        &ctx,
        Pos2::new(255., title.y),
        PointerButton::Primary,
    );
    assert_eq!(app.ultra.sidebar, Sidebar::Collapsed);
    click(&mut app, &ctx, "退出 Ultra Mode");
    click(&mut app, &ctx, "Ultra Mode");
    assert_eq!(app.ultra.sidebar, Sidebar::Collapsed);
    click(&mut app, &ctx, "退出 Ultra Mode");
    app.flush_dirty_configs(true);
    drop(app);

    let (mut app, ctx) = enter();
    assert_eq!(app.ultra.sidebar, Sidebar::Collapsed);
    assert!(!app.device.debug.sidebar_collapsed);
    app.escape_ultra_editor(&ctx);
    app.flush_dirty_configs(true);
    drop(app);

    let (mut app, ctx) = enter();
    assert_eq!(app.ultra.sidebar, Sidebar::Hidden);
    click(&mut app, &ctx, "配置连接");
    click(&mut app, &ctx, "退出 Ultra Mode");
    app.flush_dirty_configs(true);
    drop(app);
    let (app, _) = enter();
    assert_eq!(app.ultra.sidebar, Sidebar::Expanded);
}

#[test]
fn ultra_uses_debug_cards_and_keeps_the_two_sidebars_independent() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    render_frame(&mut app, &ctx, vec![]);
    render_frame(&mut app, &ctx, vec![]);
    let main_width = app.device.debug.last_sidebar_card_width;
    app.device.debug.sidebar_collapsed = true;
    click(&mut app, &ctx, "Ultra Mode");
    assert!(sidebar_label(&mut app, &ctx, "会话配置").is_some());
    click(&mut app, &ctx, "添加设备");
    assert_eq!(app.ultra.selected, 1);
    for name in [
        "会话配置",
        "串口",
        "信号线",
        "RTS",
        "CTS",
        "接收设置",
        "时间戳",
        "跟随最新",
        "文本编码",
    ] {
        assert!(
            sidebar_label(&mut app, &ctx, name).is_some(),
            "missing {name}"
        );
    }
    assert_eq!(
        app.parked[0].session.debug.last_sidebar_card_width,
        main_width
    );
    let field = sidebar_label(&mut app, &ctx, "设备 2").unwrap();
    click_at(&mut app, &ctx, field, PointerButton::Primary);
    render_frame(&mut app, &ctx, vec![Event::Text("BLE-TX".into())]);
    assert_eq!(app.parked[0].session.alias, "BLE-TX");
    let title = sidebar_label(&mut app, &ctx, "会话配置").unwrap();
    let toggle = Pos2::new(ctx.content_rect().left() + 255., title.y);
    click_at(&mut app, &ctx, toggle, PointerButton::Primary);
    assert_eq!(app.ultra.sidebar, Sidebar::Collapsed);
    assert!(!app.parked[0].session.debug.sidebar_collapsed);
    assert!(sidebar_label(&mut app, &ctx, "会话配置").is_none());
    click(&mut app, &ctx, "设备 1 ·");
    assert_eq!(app.ultra.selected, 0);
    assert_eq!(app.ultra.sidebar, Sidebar::Collapsed);
    click(&mut app, &ctx, "BLE-TX ·");
    assert_eq!(app.ultra.selected, 1);
    assert_eq!(app.ultra.sidebar, Sidebar::Collapsed);
    assert!(sidebar_label(&mut app, &ctx, "会话配置").is_none());
    click_pane_control(&mut app, &ctx, 1, "配置连接", false);
    assert_eq!(app.ultra.sidebar, Sidebar::Expanded);
    click(&mut app, &ctx, "TCP");
    assert!(sidebar_label(&mut app, &ctx, "信号线").is_none());
    click(&mut app, &ctx, "配置连接");
    assert_eq!(app.ultra.selected, 0);
    assert!(sidebar_label(&mut app, &ctx, "信号线").is_some());
    click(&mut app, &ctx, "退出 Ultra Mode");
    assert!(app.device.debug.sidebar_collapsed);
}

#[test]
fn ultra_routes_reception_parser_and_log_controls_to_the_selected_session() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    click(&mut app, &ctx, "Ultra Mode");
    click(&mut app, &ctx, "添加设备");
    click_pane_control(&mut app, &ctx, 1, "配置连接", false);
    let d = &mut app.parked[0].session.debug;
    d.sidebar_card_order = ["rxcfg", "parse", "log", "conn", "pins"]
        .map(String::from)
        .into();
    d.log_path = tmp.path().join("second.log");
    d.rx_model.push_record(
        RxLineKind::Rx,
        Bytes::from_static(b"ULTRA-RX"),
        None,
        None,
        200,
    );
    render_frame(&mut app, &ctx, vec![]);
    let before = ui_frame(&mut app, &ctx, vec![], "ULTRA-RX").unwrap();
    let right = ctx.content_rect().left() + 276.;
    for (name, x) in [
        ("时间戳", right - 167.),
        ("跟随最新", right - 38.),
        ("帧解析", right - 36.),
        ("会话日志", right - 36.),
    ] {
        let pos = sidebar_label(&mut app, &ctx, name).unwrap();
        click_at(&mut app, &ctx, Pos2::new(x, pos.y), PointerButton::Primary);
        render_frame(&mut app, &ctx, vec![]);
    }
    let after = ui_frame(&mut app, &ctx, vec![], "ULTRA-RX").unwrap();
    assert!(
        after.x < before.x - 30.,
        "hidden timestamp still reserves space"
    );
    let second = &app.parked[0].session;
    assert!(!second.debug.rx_model.show_timestamp && !second.debug.rx_model.auto_scroll);
    assert!(second.debug.parse_enabled && second.frame_parser.is_some());
    assert!(second.debug.log_active && second.session_logger.is_some());
    assert!(app.device.debug.rx_model.show_timestamp && app.device.debug.rx_model.auto_scroll);
    assert!(app.device.frame_parser.is_none() && app.device.session_logger.is_none());
    assert_eq!(app.device.slot, 0);
    app.shutdown_devices();
}

#[test]
fn ultra_displays_parsed_frames_and_resumes_following_new_records() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.seed_qa_demo_content();
    click(&mut app, &ctx, "Ultra Mode");
    click(&mut app, &ctx, "配置连接");
    let parsed = render_frame(&mut app, &ctx, vec![]).shapes.iter().any(|s| {
        matches!(&s.shape, Shape::Text(t) if t.galley.text().contains(" │ ")
            && t.galley.text().contains("[AA55 传感器遥测帧]"))
    });
    assert!(parsed);
    let follow = sidebar_label(&mut app, &ctx, "跟随最新").unwrap();
    let switch = Pos2::new(ctx.content_rect().left() + 238., follow.y);
    click_at(&mut app, &ctx, switch, PointerButton::Primary);
    assert!(!app.device.debug.rx_model.auto_scroll);
    for i in 0..100 {
        app.device.debug.rx_model.push_record(
            RxLineKind::Rx,
            Bytes::from(format!("SAMPLE-{i}")),
            None,
            None,
            200,
        );
    }
    render_frame(&mut app, &ctx, vec![]);
    assert!(ui_frame(&mut app, &ctx, vec![], "SAMPLE-99").is_none());
    click_at(&mut app, &ctx, switch, PointerButton::Primary);
    assert!(app.device.debug.rx_model.auto_scroll);
    assert!(ui_frame(&mut app, &ctx, vec![], "SAMPLE-99").is_some());
}
