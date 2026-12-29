use super::*;
use crate::terminal_view::tests::loopback::echo_server;
use serialtool_backends::HostKeyDecision;

fn connect(app: &mut SerialToolApp, ctx: &Context, port: u16) {
    let d = &mut app.device.debug;
    d.conn_type_index = 2;
    d.ssh_host = "127.0.0.1".into();
    d.ssh_port = port.to_string();
    d.ssh_user = "tester".into();
    d.ssh_password = "test".into();
    d.rx_timeout_ms = 5000;
    app.connect_main(ctx);
    assert!(app.device.debug.is_connecting);
    let challenge = app
        .terminal
        .host_key_rx
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!(challenge.port, port);
    challenge
        .responder
        .send(HostKeyDecision::AcceptOnce)
        .unwrap();
}

fn wait_for(app: &mut SerialToolApp, ctx: &Context, ready: impl Fn(&SerialToolApp) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        app.service_devices(ctx);
        if ready(app) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out: {:?}, {:?}",
            app.device.debug.hot_hint,
            app.terminal.tabs[0].dump_scrollback_text()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn debug_ssh_enters_the_same_interactive_pty_on_first_terminal_visit() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    let (port, sizes, server) = echo_server();
    render_frame(&mut app, &ctx, vec![]);
    connect(&mut app, &ctx, port);
    assert_eq!(app.active_view, AppView::Debug);
    wait_for(&mut app, &ctx, |app| app.device.debug.is_connected);
    assert_eq!(app.active_view, AppView::Terminal);
    render_frame(&mut app, &ctx, vec![]);
    let frame = render_frame(&mut app, &ctx, vec![]);
    assert_eq!(app.terminal.active_tab_idx, 0);
    assert!(app.terminal.tabs[1].is_pending_start);
    assert!(frame.platform_output.ime.is_some());
    wait_for(&mut app, &ctx, |app| {
        app.terminal.tabs[0].dump_scrollback_text() == "READY>\n"
    });
    let main = &app.terminal.tabs[0];
    let expected = (u32::from(main.cols), u32::from(main.rows));
    wait_for(&mut app, &ctx, |_| {
        sizes.try_iter().any(|size| size == expected)
    });
    // The Debug assembler is still waiting for the 5 s timeout. The PTY
    // must already have the prompt and accept input without an extra click.
    render_frame(&mut app, &ctx, vec![Event::Text("ls".into())]);
    wait_for(&mut app, &ctx, |app| {
        app.terminal.tabs[0].dump_scrollback_text() == "READY> ls\n"
    });
    assert_eq!(app.device.debug.total_rx_bytes, 0);
    render_frame(
        &mut app,
        &ctx,
        vec![Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    wait_for(&mut app, &ctx, |app| !app.device.debug.is_connected);
    let tab = &app.terminal.tabs[0];
    assert!(!tab.is_connected);
    assert_eq!(tab.dump_scrollback_text(), "READY> ls\n");
    assert_eq!(app.device.debug.total_rx_bytes, 9);
    assert!(
        render_frame(&mut app, &ctx, vec![])
            .platform_output
            .ime
            .is_none()
    );
    server.abort();
}

#[test]
fn background_or_failed_ssh_never_takes_over_the_foreground() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    let (port, _, server) = echo_server();
    connect(&mut app, &ctx, port);
    app.add_device(&ctx);
    wait_for(&mut app, &ctx, |app| {
        app.parked[0].session.debug.is_connected
    });
    assert_eq!(app.active_view, AppView::Debug);
    assert_eq!(app.device.slot, 1);
    app.device.debug.conn_type_index = 2;
    app.device.debug.ssh_host.clear();
    app.connect_main(&ctx);
    app.service_devices(&ctx);
    assert!(!app.device.debug.is_connected);
    assert_eq!(app.active_view, AppView::Debug);
    app.shutdown_devices();
    server.abort();
}
