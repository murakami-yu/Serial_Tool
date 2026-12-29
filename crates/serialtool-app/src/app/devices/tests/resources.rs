use super::*;

fn feed(app: &mut SerialToolApp, ctx: &Context, bytes: &'static [u8]) {
    let (tx, rx) = bounded(1);
    app.device.ui_notice_rx = Some(rx);
    tx.send(SessionFrameNotice {
        captured: Instant::now(),
        key: SessionKey {
            id: app.session_id(),
            generation: app.device.session_gen,
        },
        seq: 1,
        is_tx: false,
        bytes: Bytes::from_static(bytes),
        label: "RX".into(),
    })
    .unwrap();
    app.service_devices(ctx);
    app.device.ui_notice_rx = None;
}

#[test]
fn resource_controls_persist_without_touching_unopened_views() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = StorageRoots::resolve_for_exe_dir(tmp.path());
    let tools_path = roots.config_dir.join("tools_settings.json");
    let original = r#"{"SelectedToolIndex":3,"FutureSetting":42}"#;
    std::fs::write(&tools_path, original).unwrap();
    let (mut app, ctx) = test_app(roots.clone());
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    assert!(app.toolkit.is_none() && app.template_studio.is_none());
    assert_eq!(app.resource_usage().monitors, 0);
    assert_eq!(app.resource_usage().waves, 0);
    assert_eq!(app.resource_usage().parsers, 0);

    app.flyout_ctrl.set_active_flyout(ActiveFlyout::Palette);
    click(&mut app, &ctx, "资源管理");
    click(&mut app, &ctx, "持续处理");
    click(&mut app, &ctx, "仅在时序页采集");
    click(&mut app, &ctx, "开启解析即采集");
    click(&mut app, &ctx, "立即");
    let policy = app.palette_flyout_state.resources;
    assert!(policy.terminal_continuous && policy.wave_foreground_only && policy.field_continuous);
    assert_eq!(policy.wave_cache, WaveCacheLifetime::Immediate);
    app.flush_dirty_configs(true);
    assert_eq!(std::fs::read_to_string(&tools_path).unwrap(), original);

    let (mut app, ctx) = test_app(roots);
    assert_eq!(app.palette_flyout_state.resources, policy);
    let effect = serialtool_ui::UltraEffect::Slide;
    app.palette_flyout_state.ultra_effect = effect;
    app.flyout_ctrl.set_active_flyout(ActiveFlyout::Palette);
    app.palette_flyout_state.main_tab = 2;
    click(&mut app, &ctx, "恢复默认");
    assert_eq!(app.palette_flyout_state.resources, Default::default());
    assert_eq!(app.palette_flyout_state.ultra_effect, effect);
    app.flyout_ctrl.close_all();
    app.set_active_view(&ctx, AppView::Tools);
    render_frame(&mut app, &ctx, vec![]);
    let tools = app.toolkit.as_mut().unwrap();
    assert_eq!(tools.settings.selected_tool_index, Some(3));
    tools.enc_text_input = "draft".into();
    app.set_active_view(&ctx, AppView::Template);
    render_frame(&mut app, &ctx, vec![]);
    assert!(app.template_studio.is_some());
    app.set_active_view(&ctx, AppView::Tools);
    render_frame(&mut app, &ctx, vec![]);
    assert_eq!(app.toolkit.as_ref().unwrap().enc_text_input, "draft");
}

#[test]
fn four_slots_only_process_requested_consumers_and_keep_histories_separate() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    for _ in 1..4 {
        app.add_device(&ctx);
    }
    for (slot, bytes) in [b"one", b"two", b"tri", b"for"].into_iter().enumerate() {
        app.select_device(&ctx, slot);
        feed(&mut app, &ctx, bytes);
    }
    assert_eq!(app.resource_usage().monitors, 0);
    assert_eq!(app.resource_usage().waves, 0);
    assert!(app.sessions().all(|d| d.debug.total_rx_bytes == 3));
    app.select_device(&ctx, 1);
    app.active_view = AppView::Terminal;
    app.service_devices(&ctx);
    assert_eq!(app.resource_usage().monitors, 1);
    assert_eq!(app.terminal.tabs[0].dump_scrollback_text().trim(), "two");
    app.open_ultra(&ctx);
    feed(&mut app, &ctx, b"in ultra");
    app.service_devices(&ctx);
    assert!(
        !app.terminal.tabs[0]
            .dump_scrollback_text()
            .contains("in ultra")
    );
    app.change_mode(&ctx, false);
    app.service_devices(&ctx);
    assert!(
        app.terminal.tabs[0]
            .dump_scrollback_text()
            .contains("in ultra")
    );
    app.palette_flyout_state.resources.terminal_continuous = true;
    app.service_devices(&ctx);
    assert_eq!(app.resource_usage().monitors, 4);
    app.select_device(&ctx, 3);
    assert_eq!(app.terminal.tabs[0].dump_scrollback_text().trim(), "for");

    app.active_view = AppView::Chart;
    app.service_devices(&ctx);
    assert_eq!(app.sessions().filter(|d| d.wave_visible).count(), 1);
    render_frame(&mut app, &ctx, vec![]);
    assert_eq!(app.resource_usage().waves, 1);
    let original = app.device.chart.rx_edges.clone();
    assert!(!original.is_empty());
    app.palette_flyout_state.resources.wave_foreground_only = true;
    app.active_view = AppView::Debug;
    feed(&mut app, &ctx, b"skip me");
    assert!(app.device.chart.has_wave_cache());
    app.device.wave_hidden_since = Some(Instant::now() - Duration::from_secs(61));
    app.service_devices(&ctx);
    assert!(!app.device.chart.has_wave_cache());
    app.active_view = AppView::Chart;
    render_frame(&mut app, &ctx, vec![]);
    assert_eq!(app.device.chart.rx_edges, original);
    app.palette_flyout_state.resources.wave_cache = WaveCacheLifetime::Keep;
    app.device.chart.active_tab = 1;
    app.service_devices(&ctx);
    assert!(!app.device.wave_visible && app.device.chart.has_wave_cache());
    app.palette_flyout_state.resources.wave_cache = WaveCacheLifetime::Immediate;
    app.service_devices(&ctx);
    assert!(!app.device.chart.has_wave_cache());
}

#[test]
fn parser_lifecycle_and_field_sampling_are_independent_of_hidden_slots() {
    use serialtool_core::framing::FrameField;

    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.add_device(&ctx);
    app.templates = vec![FrameTemplate {
        framing_mode: "fixed".into(),
        checksum: "none".into(),
        fields: vec![FrameField {
            kind: "data".into(),
            data_fixed_size: 2,
            ..Default::default()
        }],
        ..Default::default()
    }];
    app.device
        .chart
        .set_field_plots(vec![FieldPlotDto::default()]);
    app.device.debug.parse_enabled = true;
    app.rebuild_parsers();
    assert_eq!(app.resource_usage().parsers, 1);
    assert!(app.parked[0].session.frame_parser.is_none());
    let frame = b"\xaa\x55\x00\x2a";
    feed(&mut app, &ctx, frame);
    assert_eq!(app.device.debug.frame_ok_count, 1);
    assert!(app.device.chart.field_series[0].is_empty());
    app.palette_flyout_state.resources.field_continuous = true;
    feed(&mut app, &ctx, frame);
    assert_eq!(app.device.chart.field_series[0][0].1, 42.0);
    app.palette_flyout_state.resources.field_continuous = false;
    app.active_view = AppView::Chart;
    app.device.chart.active_tab = 1;
    render_frame(&mut app, &ctx, vec![]);
    assert!(!app.device.chart.has_wave_cache());
    app.active_view = AppView::Debug;
    feed(&mut app, &ctx, frame);
    assert_eq!(app.device.chart.field_series[0].len(), 2);
    feed(&mut app, &ctx, b"\xaa\x55");
    app.device.debug.parse_enabled = false;
    app.handle_debug_output(
        &ctx,
        crate::debug_view::DebugViewOutput {
            parse_toggled: true,
            ..Default::default()
        },
    );
    assert!(app.device.frame_parser.is_none());
    app.handle_chart_output(serialtool_ui::ChartViewOutput {
        enable_parse_requested: true,
        ..Default::default()
    });
    feed(&mut app, &ctx, b"\x00\x2a");
    assert_eq!(app.device.debug.frame_ok_count, 3);
}

#[test]
fn four_tcp_connections_route_live_data_while_views_sleep() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    let mut peers = Vec::new();
    for slot in 0..4 {
        if slot > 0 {
            app.add_device(&ctx);
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        app.device.debug.conn_type_index = 1;
        app.device.debug.tcp_host = "127.0.0.1".into();
        app.device.debug.tcp_port = listener.local_addr().unwrap().port().to_string();
        app.device.debug.tx_input = format!("tx{slot}");
        app.connect_main(&ctx);
        let deadline = Instant::now() + Duration::from_secs(4);
        while !app.device.debug.is_connected && Instant::now() < deadline {
            app.service_devices(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(app.device.debug.is_connected);
        let peer = listener.accept().unwrap().0;
        peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        peers.push(peer);
    }

    app.open_ultra(&ctx);
    for (slot, peer) in peers.iter_mut().enumerate() {
        peer.write_all(format!("rx{slot}\r\n").as_bytes()).unwrap();
        app.handle_ultra_action(&ctx, UltraAction::Send(slot));
        let mut response = [0; 3];
        peer.read_exact(&mut response).unwrap();
        assert_eq!(response.as_slice(), format!("tx{slot}").as_bytes());
    }
    let deadline = Instant::now() + Duration::from_secs(4);
    while app.sessions().any(|d| d.debug.total_rx_bytes < 5) && Instant::now() < deadline {
        app.service_devices(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.sessions().all(|d| d.debug.total_rx_bytes == 5));
    assert_eq!(app.resource_usage().monitors, 0);
    assert_eq!(app.resource_usage().waves, 0);

    app.change_mode(&ctx, false);
    for slot in 0..4 {
        app.select_device(&ctx, slot);
        app.active_view = AppView::Terminal;
        app.service_devices(&ctx);
        assert_eq!(
            app.terminal.tabs[0].dump_scrollback_text().trim(),
            format!("rx{slot}")
        );
        app.device.chart.prepare_wave(60_000);
        assert!(!app.device.chart.rx_edges.is_empty());
        assert!(!app.device.chart.tx_edges.is_empty());
        assert!(app.device.debug.is_connected);
    }
    app.shutdown_devices();
}

#[test]
fn hidden_monitor_bounds_backlog_and_keeps_live_logging() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("terminal.log");
    let mut tab = TerminalSessionTab::new_main_monitor(200);
    tab.feed_main_monitor_bytes(&vec![b' '; 80 * 1024]);
    tab.feed_main_monitor_bytes(b"tail\r\n");
    assert_eq!(tab.dropped_display_bytes, 16 * 1024 + 6);
    assert!(!tab.pump_monitor(false));
    assert!(!tab.engine_loaded());
    assert!(tab.pump_monitor(true));
    assert!(tab.dump_scrollback_text().contains("tail"));
    tab.start_live_log(path.clone()).unwrap();
    tab.feed_main_monitor_bytes(b"once-only\r\n");
    tab.pump_monitor(false);
    tab.stop_live_log();
    assert_eq!(
        std::fs::read_to_string(path)
            .unwrap()
            .matches("once-only")
            .count(),
        1
    );
    tab.inject_timestamp = true;
    tab.feed_main_monitor_bytes(b"stamped");
    assert!(tab.pump_monitor(false));
    assert!(tab.dump_scrollback_text().contains("stamped"));
}
