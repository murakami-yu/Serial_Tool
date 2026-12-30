use super::*;

fn port(name: &str) -> serialtool_platform::EnumeratedPort {
    serialtool_platform::EnumeratedPort {
        port_name: name.into(),
        display_name: name.into(),
        friendly_desc: None,
        usb_vid: None,
        usb_pid: None,
    }
}

#[test]
fn entering_ultra_connects_visible_serial_panes_once_and_allows_cancel() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.ports = vec![port("COM_TEST_A"), port("COM_TEST_B"), port("COM_TEST_C")];
    app.device.debug.selected_port_name = "COM_TEST_A".into();
    app.add_device(&ctx);
    app.add_device(&ctx);
    app.device.debug.selected_port_name = "COM_TEST_B".into();
    app.device.debug.baud_combo.sync_external(19200);
    app.add_device(&ctx);
    app.device.debug.selected_port_name = "COM_TEST_C".into();
    app.remove_device(&ctx, 1);
    app.select_device(&ctx, 2);
    app.ultra.show_count(2);
    assert!(app.sessions().all(|d| d.session_gen == 0));

    click(&mut app, &ctx, "Ultra Mode");
    assert_eq!(app.device.slot, 2);
    assert_eq!(app.ultra.selected, 2);
    assert_eq!(app.ultra.sidebar, Sidebar::Expanded);
    assert_eq!(app.device.debug.connecting_target, "COM_TEST_B · 19200");
    app.with_device(0, |a| {
        assert_eq!(a.device.debug.connecting_target, "COM_TEST_A · 115200")
    });
    app.with_device(3, |a| assert_eq!(a.device.session_gen, 0));
    assert_eq!(
        app.sessions()
            .filter(|d| d.connect_mgr.is_connecting())
            .count(),
        2
    );

    app.change_mode(&ctx, false);
    app.change_mode(&ctx, true);
    assert_eq!(app.device.session_gen, 1);
    app.escape_ultra_editor(&ctx);
    assert!(!app.device.debug.is_connecting);
    assert!(!app.device.debug.auto_reconnect);
    click(&mut app, &ctx, "合并时间线");
    click(&mut app, &ctx, "返回分屏");
    assert_eq!(app.device.session_gen, 1);
    assert!(!app.device.debug.is_connecting);
    app.shutdown_devices();
}

#[test]
fn entering_ultra_skips_unavailable_and_non_serial_devices() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.device.debug.ports = vec![port("COM_TEST")];
    app.device.debug.selected_port_name = "COM_MISSING".into();
    for kind in [0, 1, 2] {
        app.add_device(&ctx);
        app.device.debug.conn_type_index = kind;
        if kind != 0 {
            app.device.debug.selected_port_name = "COM_TEST".into();
        }
    }
    app.open_ultra(&ctx);
    assert!(
        app.sessions()
            .all(|d| d.session_gen == 0 && !d.debug.is_connecting)
    );
    app.with_device(0, |a| {
        assert_eq!(a.device.debug.selected_port_name, "COM_MISSING");
        assert!(
            a.device
                .debug
                .serial_open_error
                .as_deref()
                .unwrap()
                .contains("刷新端口")
        );
    });
    app.with_device(1, |a| {
        assert!(a.device.debug.selected_port_name.is_empty());
        assert!(a.device.debug.serial_open_error.is_none());
    });
}

#[test]
fn entering_ultra_respects_an_existing_port_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.device.debug.ports = vec![port("COM_TEST")];
    app.device.debug.selected_port_name = "COM_TEST".into();
    app.device.serial_port = Some("COM_PREVIOUS".into());
    app.add_device(&ctx);
    app.device.debug.selected_port_name = "COM_TEST".into();
    app.device.debug.is_connected = true;
    app.device.serial_port = Some("com_test".into());
    app.open_ultra(&ctx);
    assert!(app.device.debug.is_connected);
    assert!(app.sessions().all(|d| d.session_gen == 0));
    assert_eq!(app.parked[0].session.debug.selected_port_name, "COM_TEST");
    let (msg, error) = app.parked[0].session.debug.hot_hint.as_ref().unwrap();
    assert!(*error && msg.contains("设备 2"));
    let msg = msg.clone();
    app.close_ultra_editor(&ctx);
    assert!(ui_frame(&mut app, &ctx, vec![], &msg).is_some());
    assert!(app.device.debug.serial_open_error.is_none());
}

#[test]
fn failed_port_open_shows_reason_by_button_and_in_hex_log_until_retried() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.rx_model.set_show_hex(true);
    app.device.debug.selected_port_name = "COM_SERIALTOOL_MISSING".into();
    for _ in 0..2 {
        click(&mut app, &ctx, "打开连接");
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.device.debug.is_connecting && Instant::now() < deadline {
            app.service_devices(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        let d = &app.device.debug;
        assert!(!d.is_connected && !d.is_connecting);
        let reason = d.serial_open_error.clone().unwrap();
        assert!(
            reason.contains("COM_SERIALTOOL_MISSING") && reason.contains("刷新端口"),
            "{reason}"
        );
        assert_eq!(
            d.rx_model.records.len(),
            1,
            "retries should not flood the log"
        );
        assert!(ui_frame(&mut app, &ctx, vec![], "打开失败").is_some());
        let output = render_frame(&mut app, &ctx, vec![]);
        let button = app.device.debug.last_conn_btn_rect;
        assert!(
            output.shapes.iter().any(|s| label_rect(&s.shape, &reason)
                .is_some_and(|r| r.top() >= button.bottom()
                    && r.top() < button.bottom() + 24.
                    && r.right() <= button.right() + 1.)),
            "error should wrap below the connect button"
        );
        assert!(
            app.device.debug.rx_model.visible_rows[0]
                .full_text
                .contains(&reason)
        );
    }
    click(&mut app, &ctx, "打开连接");
    app.cancel_pending_connect();
    assert!(app.device.debug.serial_open_error.is_none());
    assert!(ui_frame(&mut app, &ctx, vec![], "打开失败").is_none());
}

#[test]
#[ignore = "requires a physical CH340 on COM4"]
fn hardware_ultra_opens_com4_and_preserves_it_across_mode_switches() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.refresh_ports();
    assert!(app.device.debug.ports.iter().any(|p| p.port_name == "COM4"));
    app.device.debug.selected_port_name = "COM4".into();
    app.device.debug.baud_combo.sync_external(19200);
    let enter_and_wait = |app: &mut SerialToolApp| {
        click(app, &ctx, "Ultra Mode");
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.device.debug.is_connecting && Instant::now() < deadline {
            app.service_devices(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            app.device.debug.is_connected,
            "{:?}",
            app.device.debug.hot_hint
        );
        assert_eq!(app.device.last_serial_params.baud_rate, 19200);
    };
    enter_and_wait(&mut app);
    click(&mut app, &ctx, "退出 Ultra Mode");
    app.device.debug.tx_is_hex = false;
    click_main_composer(&mut app, &ctx);
    render_frame(&mut app, &ctx, vec![Event::Paste("PASTE ONLY".into())]);
    assert_eq!(app.device.debug.tx_input, "PASTE ONLY");
    assert_eq!(app.device.debug.total_tx_bytes, 0);
    // A separate client must get the actual Windows sharing error, not the
    // in-app duplicate-port guard. Never send any bytes to the physical device.
    let second = tempfile::tempdir().unwrap();
    let (mut other, other_ctx) = test_app(StorageRoots::resolve_for_exe_dir(second.path()));
    other.device.debug.selected_port_name = "COM4".into();
    other.connect_main(&other_ctx);
    let deadline = Instant::now() + Duration::from_secs(5);
    while other.device.debug.is_connecting && Instant::now() < deadline {
        other.service_devices(&other_ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    let reason = other.device.debug.serial_open_error.as_deref().unwrap();
    assert!(reason.contains("COM4") && reason.contains("占用"), "{reason}");
    assert!(ui_frame(&mut other, &other_ctx, vec![], "打开失败").is_some());
    other.shutdown_devices();
    enter_and_wait(&mut app);
    assert_eq!(app.device.session_gen, 1);
    app.disconnect_main(true);
    app.service_devices(&ctx);
    assert!(!app.device.debug.is_connecting && !app.device.debug.is_connected);
    click(&mut app, &ctx, "退出 Ultra Mode");
    enter_and_wait(&mut app);
    assert_eq!(app.device.session_gen, 2);
    app.shutdown_devices();
}
