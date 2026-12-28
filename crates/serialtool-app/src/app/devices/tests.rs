use super::*;
use eframe::App;
use egui::{Event, PointerButton, Pos2, RawInput, Rect, Shape, vec2};

fn label_rect(shape: &Shape, label: &str) -> Option<Rect> {
    match shape {
        Shape::Text(t)
            if t.galley
                .text()
                .trim_start_matches(['＋', ' '])
                .starts_with(label) =>
        {
            Some(t.visual_bounding_rect())
        }
        Shape::Vec(children) => children.iter().find_map(|s| label_rect(s, label)),
        _ => None,
    }
}

fn render_frame(app: &mut SerialToolApp, ctx: &Context, events: Vec<Event>) -> egui::FullOutput {
    let input = RawInput {
        events,
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360., 820.))),
        ..Default::default()
    };
    let mut frame = eframe::Frame::_new_kittest();
    let mut out = ctx.run_ui(input, |ui| app.ui(ui, &mut frame));
    out.textures_delta.clear();
    out
}

fn ui_frame(
    app: &mut SerialToolApp,
    ctx: &Context,
    events: Vec<Event>,
    find: &str,
) -> Option<Pos2> {
    render_frame(app, ctx, events)
        .shapes
        .iter()
        .find_map(|s| label_rect(&s.shape, find))
        .map(|r| r.center())
}

#[test]
fn device_name_hint_text_and_caret_stay_centered() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    click(&mut app, &ctx, "调试");
    click(&mut app, &ctx, "自定义名称");
    for label in ["自定义名称", "温度节点 01"] {
        if label != "自定义名称" {
            render_frame(&mut app, &ctx, vec![Event::Text(label.into())]);
            assert_eq!(app.device.alias, label);
        }
        let out = render_frame(&mut app, &ctx, vec![]);
        let id = ctx.memory(|m| m.focused()).expect("name field has focus");
        let field = ctx.read_response(id).unwrap().rect;
        let text = out
            .shapes
            .iter()
            .filter_map(|s| label_rect(&s.shape, label))
            .find(|r| field.contains(r.center()))
            .expect("label inside name field");
        let caret = out.platform_output.ime.expect("caret location").cursor_rect;
        for rect in [text, caret] {
            assert!(
                (rect.center().y - field.center().y).abs() <= 1.0,
                "{label}: {rect:?} should be centered in {field:?}"
            );
        }
    }
}

fn click(app: &mut SerialToolApp, ctx: &Context, name: &str) {
    ui_frame(app, ctx, vec![], name);
    let pos = ui_frame(app, ctx, vec![], name).unwrap_or_else(|| panic!("missing {name}"));
    for pressed in [true, false] {
        ui_frame(
            app,
            ctx,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Default::default(),
                },
            ],
            name,
        );
    }
}

fn test_app(roots: StorageRoots) -> (SerialToolApp, Context) {
    assert!(!roots.fell_back_to_local_appdata);
    let ctx = Context::default();
    let crash_dir = roots.logs_dir.join("crashes");
    let opts = AppLaunchOptions {
        roots,
        startup_args: Default::default(),
        migration_guard: None,
        qa_screenshots_dir: None,
        qa_m3_mode: false,
        qa_anim_mode: false,
        qa_connect_abort_mode: false,
        app_log: None,
        crash_dir,
        ui_heartbeat: UiHeartbeat::new(),
    };
    let app = SerialToolApp::new(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        Instant::now(),
        opts,
    );
    (app, ctx)
}

#[test]
fn ultra_uses_one_window_and_edits_only_the_requested_device() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.set_active_view(&ctx, AppView::Tools);
    app.device.debug.tx_input = "MAIN".into();
    click(&mut app, &ctx, "Ultra Mode");
    assert!(app.ultra.open);
    assert_eq!(app.sessions().count(), 1);
    click(&mut app, &ctx, "添加设备");
    assert_eq!(app.ultra.configuring, Some(1));
    assert_eq!(app.sessions().count(), 2);
    assert_eq!(app.device.slot, 0);
    click(&mut app, &ctx, "TCP");
    assert_eq!(app.device.debug.conn_type_index, 0);
    assert_eq!(app.parked[0].session.debug.conn_type_index, 1);
    assert_eq!(
        render_frame(&mut app, &ctx, vec![]).viewport_output.len(),
        1
    );
    click(&mut app, &ctx, "收起");
    assert!(app.ultra.configuring.is_none());
    click(&mut app, &ctx, "配置连接");
    assert_eq!(app.ultra.configuring, Some(0));
    assert!(app.ultra.open);
    click(&mut app, &ctx, "退出 Ultra Mode");
    assert!(!app.ultra.open && app.ultra.configuring.is_none());
    assert_eq!(app.active_view, AppView::Tools);
    assert_eq!(app.device.debug.tx_input, "MAIN");
    assert_eq!(app.parked[0].session.debug.conn_type_index, 1);
}

#[test]
fn window_pin_is_opt_in_and_can_be_released_in_ultra() {
    use egui::{ViewportCommand, ViewportId, WindowLevel};
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    assert!(!app.is_pinned);
    let pin = Pos2::new(1360. - 133., 22.);
    for expected in [WindowLevel::AlwaysOnTop, WindowLevel::Normal] {
        let idle = render_frame(&mut app, &ctx, vec![]);
        assert!(
            !idle.viewport_output[&ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, ViewportCommand::WindowLevel(_)))
        );
        let mut levels = vec![];
        for pressed in [true, false] {
            let frame = render_frame(
                &mut app,
                &ctx,
                vec![
                    Event::PointerMoved(pin),
                    Event::PointerButton {
                        pos: pin,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
            for cmd in &frame.viewport_output[&ViewportId::ROOT].commands {
                match cmd {
                    ViewportCommand::WindowLevel(level) => levels.push(*level),
                    ViewportCommand::StartDrag => panic!("the pin is not a drag region"),
                    _ => {}
                }
            }
        }
        assert_eq!(levels, [expected]);
        let pinned = expected == WindowLevel::AlwaysOnTop;
        assert_eq!(app.is_pinned, pinned);
        click(
            &mut app,
            &ctx,
            if pinned {
                "Ultra Mode"
            } else {
                "退出 Ultra Mode"
            },
        );
        assert_eq!(app.ultra.open, pinned);
        assert_eq!(app.is_pinned, pinned);
    }
}

#[test]
fn ultra_controls_slide_independently_and_exit_is_centered() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::Standard);
    let position = |out: &egui::FullOutput, label| {
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => {
                    Some(s.transform_after_tessellation * t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {label}"))
    };
    let mut samples = Vec::new();
    for effect in serialtool_ui::UltraEffect::ALL {
        app.palette_flyout_state.ultra_effect = effect;
        let normal = render_frame(&mut app, &ctx, vec![]);
        let logo = position(&normal, "Serial Tool");
        let enter = position(&normal, "Ultra Mode");
        assert!(enter.x < 480. && enter.y < 44.);
        click(&mut app, &ctx, "Ultra Mode");
        let mut sample = vec![];
        for entering in [true, false] {
            if !entering {
                click(&mut app, &ctx, "退出 Ultra Mode");
            }
            for _ in 0..5 {
                render_frame(&mut app, &ctx, vec![]);
            }
            let mid = render_frame(&mut app, &ctx, vec![]);
            assert!(
                app.mode_transition.is_some(),
                "{effect:?} entering={entering}"
            );
            assert_eq!(position(&mid, "Serial Tool"), logo);
            let exit = position(&mid, "退出 Ultra Mode");
            let devices = position(&mid, "＋ 添加设备");
            assert!((exit.x - 680.).abs() < 2. && exit.y > enter.y);
            sample.push((exit, devices));
            for _ in 0..25 {
                render_frame(&mut app, &ctx, vec![]);
            }
            let end = render_frame(&mut app, &ctx, vec![]);
            assert!(app.mode_transition.is_none());
            assert_eq!(app.ultra.open, entering);
            if entering {
                let settled = position(&end, "退出 Ultra Mode");
                assert!((settled.x - 680.).abs() < 2. && (settled.y - 22.).abs() < 2.);
                let toolbar = position(&end, "＋ 添加设备");
                assert!(
                    toolbar.y > devices.y,
                    "{effect:?} mid={devices:?} end={toolbar:?} exit={exit:?}"
                );
            } else {
                assert_eq!(position(&end, "Ultra Mode"), enter);
            }
        }
        samples.push(sample);
    }
    assert!(samples.windows(2).all(|w| w[0] == w[1]));
}

#[test]
fn animated_ultra_returns_to_a_usable_narrow_debug_view() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::Standard);
    app.device.debug.show_right_drawer = true;
    click(&mut app, &ctx, "Ultra Mode");
    assert!(app.ultra.open && app.mode_transition.is_some());
    for _ in 0..30 {
        render_frame(&mut app, &ctx, vec![]);
    }
    assert!(app.mode_transition.is_none());
    click(&mut app, &ctx, "退出 Ultra Mode");
    assert!(!app.ultra.open && app.mode_transition.is_some());

    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 620.))),
        ..Default::default()
    };
    let mut frame = eframe::Frame::_new_kittest();
    let mut out = ctx.run_ui(input, |ui| app.ui(ui, &mut frame));
    out.textures_delta.clear();
    assert!(
        app.mode_transition.is_none(),
        "resizing ends the transition"
    );
    // There is another 文本 switch in the send card and a 文本编码 label in the sidebar.
    let top_text = |label: &str| {
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect()),
                _ => None,
            })
            .min_by(|a, b| a.top().total_cmp(&b.top()))
            .unwrap()
    };
    assert!(top_text("过滤 HEX / 文本…").top() > top_text("文本").bottom());
}

#[test]
fn deleting_in_ultra_keeps_the_mode_editor_and_return_view_consistent() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.tx_input = "MAIN".into();
    app.add_device(&ctx);
    app.device.alias = "温度节点".into();
    app.set_active_view(&ctx, AppView::Tools);
    click(&mut app, &ctx, "Ultra Mode");
    click(&mut app, &ctx, "添加设备");
    assert_eq!(app.ultra.configuring, Some(2));
    app.with_device(2, |app| app.device.debug.tx_input = "KEEP".into());
    click(&mut app, &ctx, "删除");
    assert_eq!(app.pending_device_removal, Some(1));
    click(&mut app, &ctx, "取消");
    assert_eq!(app.pending_device_removal, None);
    assert_eq!(app.device.alias, "温度节点");
    assert_eq!(app.ultra.configuring, Some(2));
    click(&mut app, &ctx, "删除");
    click(&mut app, &ctx, "确认删除");
    assert!(app.ultra.open);
    assert_eq!(app.ultra.configuring, Some(2));
    assert_eq!(app.active_view, AppView::Tools);
    assert_eq!(app.device.slot, 0);
    assert_eq!(app.device.debug.tx_input, "MAIN");
    assert_eq!(app.parked[0].session.debug.tx_input, "KEEP");
    assert_eq!(app.ultra.layout.count, 2);
    click(&mut app, &ctx, "删除");
    assert_eq!(app.pending_device_removal, Some(2));
    click(&mut app, &ctx, "确认删除");
    assert!(app.ultra.open && app.ultra.configuring.is_none());
    assert_eq!(app.sessions().count(), 1);
    assert!(ui_frame(&mut app, &ctx, vec![], "删除").is_none());
    click(&mut app, &ctx, "添加设备");
    assert_eq!(app.ultra.configuring, Some(1));
    assert!(app.parked[0].session.alias.is_empty());
    click(&mut app, &ctx, "退出 Ultra Mode");
    assert_eq!(app.active_view, AppView::Tools);
}

#[test]
fn connection_opened_in_ultra_survives_exit_and_reentry() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    click(&mut app, &ctx, "Ultra Mode");
    click(&mut app, &ctx, "添加设备");
    click(&mut app, &ctx, "TCP");
    let d = &mut app.parked[0].session.debug;
    d.tcp_host = "127.0.0.1".into();
    d.tcp_port = listener.local_addr().unwrap().port().to_string();
    click(&mut app, &ctx, "打开连接");
    let deadline = Instant::now() + Duration::from_secs(4);
    while !app.parked[0].session.debug.is_connected && Instant::now() < deadline {
        app.for_each_device(|a| {
            a.tick_device(&ctx);
        });
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.parked[0].session.debug.is_connected);
    let mut peer = listener.accept().unwrap().0;
    peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    click(&mut app, &ctx, "退出 Ultra Mode");
    assert!(!app.ultra.open && !app.device.debug.is_connected);
    peer.write_all(b"READY\r\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.parked[0].session.debug.total_rx_bytes == 0 && Instant::now() < deadline {
        app.for_each_device(|a| {
            a.tick_device(&ctx);
        });
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.parked[0].session.debug.total_rx_bytes, 7);
    click(&mut app, &ctx, "Ultra Mode");
    assert!(app.ultra.open);
    app.parked[0].session.debug.tx_input = "TEST".into();
    app.handle_ultra_action(&ctx, UltraAction::Send(1));
    let mut buf = [0; 4];
    peer.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"TEST");
    assert_eq!(app.device.slot, 0);
    click(&mut app, &ctx, "删除");
    assert!(ui_frame(&mut app, &ctx, vec![], "该设备的连接").is_some());
    assert!(app.parked[0].session.debug.is_connected);
    click(&mut app, &ctx, "确认删除");
    assert_eq!(peer.read(&mut [0; 1]).unwrap(), 0);
    assert!(app.ultra.open && app.parked.is_empty());
    app.shutdown_devices();
}

#[test]
fn ultra_effect_is_selectable_in_presets_and_persists() {
    use serialtool_ui::UltraEffect;
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    assert_eq!(
        app.palette_flyout_state.ultra_effect,
        UltraEffect::Particles
    );
    app.flyout_ctrl.set_active_flyout(ActiveFlyout::Palette);
    click(&mut app, &ctx, "滑入滑出");
    assert_eq!(app.palette_flyout_state.ultra_effect, UltraEffect::Slide);
    app.save_devices();
    assert_eq!(
        app.storage
            .load_ui_settings()
            .value
            .ultra_transition
            .as_deref(),
        Some("slide")
    );
    assert_eq!(
        UltraEffect::from_key(Some("unknown")),
        UltraEffect::Particles
    );
    for effect in UltraEffect::ALL {
        assert_eq!(UltraEffect::from_key(Some(effect.key())), effect);
    }
}

#[test]
fn debug_menu_enables_one_device_at_a_time_and_preserves_inactive_profiles() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = StorageRoots::resolve_for_exe_dir(tmp.path());
    assert!(!roots.fell_back_to_local_appdata);
    let path = roots.config_dir.join(ULTRA_FILE);
    let mut original = SavedWorkspace::default();
    original.layout.count = 4;
    original.aliases = vec![
        "主控".into(),
        "温度节点".into(),
        "电源板".into(),
        "网关".into(),
    ];
    original.extra.resize_with(3, Default::default);
    original.extra[2].settings.tcp_host = Some("127.0.0.9".into());
    std::fs::write(&path, serde_json::to_vec(&original).unwrap()).unwrap();
    let (mut app, ctx) = test_app(roots);
    assert_eq!(app.sessions().count(), 1);
    app.open_ultra(&ctx);
    assert_eq!(app.sessions().count(), 1);
    app.ultra.close();
    app.device.debug.ports = vec![serialtool_platform::EnumeratedPort {
        port_name: "COM91".into(),
        display_name: "COM91 · 测试串口".into(),
        friendly_desc: None,
        usb_vid: None,
        usb_pid: None,
    }];
    app.device.debug.tx_input = "POLL 02".into();
    assert!(ui_frame(&mut app, &ctx, vec![], "温度节点").is_none());
    click(&mut app, &ctx, "调试");
    assert!(ui_frame(&mut app, &ctx, vec![], "温度节点").is_none());
    click(&mut app, &ctx, "添加设备");
    assert_eq!(app.sessions().count(), 2);
    assert_eq!(app.device.alias, "温度节点");
    assert!(!app.device.debug.is_connected && !app.device.debug.is_connecting);
    assert!(app.device.debug.selected_port_name.is_empty());
    app.connect_main(&ctx);
    assert!(!app.device.debug.is_connecting);
    assert_eq!(
        app.device.debug.hot_hint,
        Some(("请先选择串口".into(), true))
    );
    click(&mut app, &ctx, "请选择串口");
    click(&mut app, &ctx, "COM91 · 测试串口");
    assert_eq!(app.device.debug.selected_port_name, "COM91");
    app.device.debug.tx_input = "TEMP?".into();
    click(&mut app, &ctx, "调试 2");
    click(&mut app, &ctx, "主控");
    assert_eq!(app.device.debug.tx_input, "POLL 02");
    app.save_devices();
    let saved: SavedWorkspace = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(saved.aliases, original.aliases);
    assert_eq!(
        saved.extra[2].settings.tcp_host,
        original.extra[2].settings.tcp_host
    );
    app.handle_ultra_action(&ctx, UltraAction::Add);
    assert_eq!(app.sessions().count(), 3);
    app.add_device(&ctx);
    app.add_device(&ctx);
    assert_eq!(app.sessions().count(), 4);
    assert_eq!(app.device.debug.tcp_host, "127.0.0.9");
    app.select_device(&ctx, 1);
    assert_eq!(app.device.debug.tx_input, "TEMP?");
}

#[test]
fn deleting_active_device_requires_confirmation_and_clears_its_profile() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.device.debug.tx_input = "MAIN".into();
    app.add_device(&ctx);
    app.device.alias = "温度节点".into();
    app.device.debug.selected_port_name = "COM91".into();
    app.device.debug.tx_input = "TEMP?".into();
    app.save_devices();
    click(&mut app, &ctx, "调试 2");
    click(&mut app, &ctx, "删除");
    assert_eq!(app.pending_device_removal, Some(1));
    click(&mut app, &ctx, "取消");
    assert_eq!(app.device.debug.tx_input, "TEMP?");
    click(&mut app, &ctx, "删除");
    click(&mut app, &ctx, "确认删除");
    assert_eq!(app.sessions().count(), 1);
    assert_eq!(app.device.slot, 0);
    assert_eq!(app.device.debug.tx_input, "MAIN");
    assert_eq!(app.terminal.tabs[0].id, app.session_id());
    app.remove_device(&ctx, 0);
    assert_eq!(app.sessions().count(), 1);
    click(&mut app, &ctx, "调试");
    assert!(ui_frame(&mut app, &ctx, vec![], "删除").is_none());
    app.save_devices();
    let saved = SavedWorkspace::load(&app.storage);
    assert_eq!(saved.aliases.len(), 1);
    assert!(saved.extra.is_empty());
    click(&mut app, &ctx, "添加设备");
    assert!(app.device.alias.is_empty());
    assert!(app.device.debug.selected_port_name.is_empty());
    assert!(app.device.debug.tx_input.is_empty());
}

#[test]
fn removing_background_device_only_closes_its_own_connection() {
    use std::io::Read;
    use std::net::{TcpListener, TcpStream};

    fn connect(app: &mut SerialToolApp, ctx: &Context) -> TcpStream {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        app.add_device(ctx);
        app.device.debug.conn_type_index = 1;
        app.device.debug.tcp_host = "127.0.0.1".into();
        app.device.debug.tcp_port = listener.local_addr().unwrap().port().to_string();
        app.connect_main(ctx);
        let deadline = Instant::now() + Duration::from_secs(4);
        while !app.poll_pending_connect(ctx) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(app.device.debug.is_connected);
        let peer = listener.accept().unwrap().0;
        peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        peer
    }

    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    let mut removed = connect(&mut app, &ctx);
    let mut kept = connect(&mut app, &ctx);
    app.device.debug.tx_input = "TEST".into();
    app.device.alias = "网关".into();
    app.save_devices();
    click(&mut app, &ctx, "调试 3");
    click(&mut app, &ctx, "删除");
    assert!(ui_frame(&mut app, &ctx, vec![], "该设备的连接").is_some());
    click(&mut app, &ctx, "确认删除");
    assert_eq!(removed.read(&mut [0; 1]).unwrap(), 0);
    assert_eq!(app.session_id(), 3);
    assert_eq!(app.terminal.tabs[0].id, 3);
    assert!(app.device.debug.is_connected);
    assert_eq!(app.device.debug.tx_input, "TEST");
    assert_eq!(app.ultra.layout.count, 2);
    app.open_ultra(&ctx);
    assert_eq!(app.ultra.layout.count, 2);
    app.ultra.close();
    app.save_devices();
    let saved = SavedWorkspace::load(&app.storage);
    assert!(saved.extra[0].settings.tcp_host.is_none());
    assert_eq!(saved.aliases[2], "网关");
    app.add_device(&ctx);
    assert_eq!(app.session_id(), 2);
    assert_eq!(app.ultra.layout.count, 3);
    app.handle_ultra_action(&ctx, UltraAction::Send(2));
    let mut buf = [0; 4];
    kept.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"TEST");
    app.save_devices();
    let saved = SavedWorkspace::load(&app.storage);
    assert_eq!(saved.aliases[2], "网关");
    app.shutdown_devices();
}
