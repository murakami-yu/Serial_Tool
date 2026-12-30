use super::*;
use eframe::App;
use egui::{Event, PointerButton, Pos2, RawInput, Rect, Shape, vec2};

mod auto_connect;
mod composer;
mod menus;
mod reader;
mod resources;
mod sidebar;
mod ssh;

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
fn debug_field_and_counter_alignment() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.show_right_drawer = false;
    app.device.debug.conn_type_index = 1;
    app.device.debug.total_rx_bytes = 28;
    app.device.debug.frame_ok_count = 17;
    app.device.debug.frame_err_count = 3;

    for shifted in [false, true] {
        if shifted {
            // Reproduce the high digits of a fallback face even on systems without Consolas.
            let mut fonts = egui::FontDefinitions::default();
            let name = &fonts.families[&egui::FontFamily::Monospace][0];
            std::sync::Arc::make_mut(fonts.font_data.get_mut(name).unwrap())
                .tweak
                .y_offset = -2.;
            ctx.set_fonts(fonts);
        }
        for scale in [1., 1.25, 1.5, 2.] {
            let mut render = || {
                let mut input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360., 820.))),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&input.viewport_id)
                    .unwrap()
                    .native_pixels_per_point = Some(scale);
                let mut frame = eframe::Frame::_new_kittest();
                let mut out = ctx.run_ui(input, |ui| app.ui(ui, &mut frame));
                out.textures_delta.clear();
                out
            };
            render();
            let out = render();
            let ink = |text: &str| {
                out.shapes
                    .iter()
                    .filter_map(move |s| match &s.shape {
                        Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect()),
                        _ => None,
                    })
                    .max_by(|a, b| a.bottom().total_cmp(&b.bottom()))
                    .unwrap_or_else(|| panic!("missing {text}"))
            };
            let enclosing = |r: Rect| {
                out.shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        Shape::Rect(f) if f.rect.contains_rect(r) => Some(f.rect),
                        _ => None,
                    })
                    .min_by(|a, b| a.area().total_cmp(&b.area()))
                    .expect("field or status bar")
            };
            for text in ["192.168.1.100", "8899", "3000", "1000"] {
                let glyphs = ink(text);
                let offset = glyphs.center() - enclosing(glyphs).center();
                assert!(
                    offset.x.abs() <= 1.25 && offset.y.abs() <= 1.,
                    "{text} at {scale}x, shifted={shifted}: {offset:?}"
                );
            }
            let bar = enclosing(ink("28 字节"));
            for text in [
                "RX", "28 字节", "TX", "0 字节", "速率", "0 字节/s", "帧", "17", "/", "3",
            ] {
                let glyphs = ink(text);
                assert!(
                    (glyphs.center().y - bar.center().y).abs() <= 0.5,
                    "{text} at {scale}x, shifted={shifted}: {glyphs:?} in {bar:?}"
                );
            }
        }
    }
}

#[test]
fn debug_field_caret_stays_in_the_editor() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.conn_type_index = 1;
    app.device.debug.show_right_drawer = false;
    for text in ["192.168.1.100", "8899", "3000", "1000"] {
        click(&mut app, &ctx, text);
        let out = render_frame(&mut app, &ctx, vec![]);
        let id = ctx.memory(|m| m.focused()).expect("field focused");
        let field = ctx.read_response(id).unwrap().rect;
        let caret = out.platform_output.ime.expect("caret").cursor_rect;
        assert!(field.contains_rect(caret), "{text}: {caret:?} in {field:?}");
        let ink = out
            .shapes
            .iter()
            .find_map(|s| label_rect(&s.shape, text))
            .unwrap();
        assert!(field.contains_rect(ink) && (ink.center().y - field.center().y).abs() <= 1.);
    }
}

#[test]
fn ssh_sidebar_fields_center_text_and_keep_carets_inside() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.conn_type_index = 2;
    app.device.debug.show_right_drawer = false;
    for value in ["192.168.1.100", "22", "root"] {
        click(&mut app, &ctx, value);
        let out = render_frame(&mut app, &ctx, vec![]);
        let id = ctx.memory(|m| m.focused()).expect("focused SSH field");
        let field = ctx.read_response(id).unwrap().rect;
        let caret = out.platform_output.ime.expect("caret").cursor_rect;
        let ink = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == value => Some(t.visual_bounding_rect()),
                _ => None,
            })
            .expect("visible SSH value");
        assert!(
            field.contains_rect(caret),
            "{value}: {caret:?} in {field:?}"
        );
        let offset = ink.center() - field.center();
        assert!(
            offset.x.abs() <= 1.25 && offset.y.abs() <= 1.5,
            "{value}: {offset:?}"
        );
    }
}

#[test]
fn debug_counter_double_click_resets_statistics() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.debug.total_rx_bytes = 28;
    app.device.debug.total_tx_bytes = 19;
    render_frame(&mut app, &ctx, vec![]);
    let pos = ui_frame(&mut app, &ctx, vec![], "28 字节").unwrap();
    click_at(&mut app, &ctx, pos, PointerButton::Primary);
    assert_eq!(app.device.debug.total_rx_bytes, 28);
    click_at(&mut app, &ctx, pos, PointerButton::Primary);
    assert_eq!(app.device.debug.total_rx_bytes, 0);
    assert_eq!(app.device.debug.total_tx_bytes, 0);
}

#[test]
fn device_name_hint_text_and_caret_stay_centered() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    click(&mut app, &ctx, "设备 1");
    click_dropdown_item(&mut app, &ctx, "自定义名称");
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

// A label can already be laid out below the moving clip. Wait for a fully
// visible label and one hit-test pass, bounded by 12 simulated 60 Hz frames.
fn click_dropdown_item(app: &mut SerialToolApp, ctx: &Context, name: &str) {
    for _ in 0..12 {
        let frame = render_frame(app, ctx, vec![]);
        if let Some(rect) = frame.shapes.iter().find_map(|s| {
            label_rect(&s.shape, name).filter(|r| s.clip_rect.expand(1.).contains_rect(*r))
        }) {
            click_at(app, ctx, rect.center(), PointerButton::Primary);
            return;
        }
    }
    panic!("dropdown item never became visible: {name}");
}

fn click_main_composer(app: &mut SerialToolApp, ctx: &Context) {
    // The multi-frame drawer can contain identical text and HEX placeholders.
    render_frame(app, ctx, vec![]);
    render_frame(app, ctx, vec![]);
    let pos = app.device.debug.last_composer_rect.center();
    click_at(app, ctx, pos, PointerButton::Primary);
}

fn click(app: &mut SerialToolApp, ctx: &Context, name: &str) {
    ui_frame(app, ctx, vec![], name);
    let pos = ui_frame(app, ctx, vec![], name).unwrap_or_else(|| panic!("missing {name}"));
    click_at(app, ctx, pos, PointerButton::Primary);
}

fn click_at(
    app: &mut SerialToolApp,
    ctx: &Context,
    pos: Pos2,
    button: PointerButton,
) -> egui::FullOutput {
    let mut frame = |pressed| {
        render_frame(
            app,
            ctx,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button,
                    modifiers: Default::default(),
                },
            ],
        )
    };
    frame(true);
    frame(false)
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
    let mut app = SerialToolApp::new(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        Instant::now(),
        opts,
    );
    // UI tests must never open a physical port just by switching modes.
    app.device.debug.ports.clear();
    app.device.debug.selected_port_name.clear();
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
    assert_eq!(app.ultra.selected, 1);
    assert_eq!(app.sessions().count(), 2);
    assert_eq!(app.device.slot, 0);
    assert_eq!(app.ultra.sidebar, Sidebar::Expanded);
    click(&mut app, &ctx, "TCP");
    assert_eq!(app.device.debug.conn_type_index, 0);
    assert_eq!(app.parked[0].session.debug.conn_type_index, 1);
    assert_eq!(
        render_frame(&mut app, &ctx, vec![]).viewport_output.len(),
        1
    );
    app.escape_ultra_editor(&ctx);
    assert_eq!(app.ultra.sidebar, Sidebar::Hidden);
    click(&mut app, &ctx, "配置连接");
    assert_eq!(app.ultra.selected, 0);
    assert_eq!(app.ultra.sidebar, Sidebar::Expanded);
    assert!(app.ultra.open);
    click(&mut app, &ctx, "退出 Ultra Mode");
    assert!(!app.ultra.open && app.ultra.sidebar == Sidebar::Hidden);
    assert_eq!(app.active_view, AppView::Tools);
    assert_eq!(app.device.debug.tx_input, "MAIN");
    assert_eq!(app.parked[0].session.debug.conn_type_index, 1);
}

#[test]
fn global_title_actions_stay_at_the_same_positions_in_both_modes() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    for ultra in [false, true] {
        if ultra {
            click(&mut app, &ctx, "Ultra Mode");
        }
        for (offset, expected) in [
            (232., ActiveFlyout::Support),
            (199., ActiveFlyout::Update),
            (166., ActiveFlyout::Palette),
            (166., ActiveFlyout::None),
        ] {
            render_frame(&mut app, &ctx, vec![]);
            let pos = Pos2::new(1360. - offset, 22.);
            click_at(&mut app, &ctx, pos, PointerButton::Primary);
            assert_eq!(app.flyout_ctrl.active_flyout(), expected, "ultra={ultra}");
            assert_eq!(app.ultra.open, ultra);
            assert_eq!(
                app.ultra.sidebar,
                if ultra {
                    Sidebar::Expanded
                } else {
                    Sidebar::Hidden
                }
            );
        }
    }
}

#[test]
fn title_flyouts_dismiss_outside_without_clicking_through_in_both_modes() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    for ultra in [false, true] {
        if ultra {
            click(&mut app, &ctx, "Ultra Mode");
        }
        for (offset, expected, title) in [
            (232., ActiveFlyout::Support, "反馈与诊断日志"),
            (199., ActiveFlyout::Update, "版本与在线更新"),
            (166., ActiveFlyout::Palette, "设置 · 外观、资源与快捷键"),
        ] {
            let anchor = Pos2::new(1360. - offset, 22.);
            render_frame(&mut app, &ctx, vec![]);
            click_at(&mut app, &ctx, anchor, PointerButton::Primary);
            click(&mut app, &ctx, title);
            assert_eq!(app.flyout_ctrl.active_flyout(), expected);
            click_at(
                &mut app,
                &ctx,
                Pos2::new(396., 410.),
                PointerButton::Primary,
            );
            assert_eq!(
                app.flyout_ctrl.active_flyout(),
                ActiveFlyout::None,
                "{title}"
            );
            click_at(&mut app, &ctx, anchor, PointerButton::Primary);
            assert_eq!(app.flyout_ctrl.active_flyout(), expected);
            click(&mut app, &ctx, "TCP");
            assert_eq!(app.flyout_ctrl.active_flyout(), ActiveFlyout::None);
            assert_eq!(
                app.device.debug.conn_type_index, 0,
                "click reached the sidebar"
            );
        }
        click(&mut app, &ctx, "TCP");
        assert_eq!(app.device.debug.conn_type_index, 1);
        click(&mut app, &ctx, "串口");
    }
}

#[test]
fn outside_click_does_not_change_the_selected_ultra_device() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.open_ultra(&ctx);
    app.add_device(&ctx);
    app.flyout_ctrl.set_active_flyout(ActiveFlyout::Palette);
    render_frame(&mut app, &ctx, vec![]);
    render_frame(&mut app, &ctx, vec![]);
    let pos = Pos2::new(app.device.debug.last_composer_rect.center().x, 330.);
    assert_eq!(app.ultra.selected, 1);
    click_at(&mut app, &ctx, pos, PointerButton::Primary);
    assert_eq!(app.flyout_ctrl.active_flyout(), ActiveFlyout::None);
    assert_eq!(app.ultra.selected, 1);
    render_frame(&mut app, &ctx, vec![]);
    click_at(&mut app, &ctx, pos, PointerButton::Primary);
    assert_eq!(app.ultra.selected, 0);
}

#[test]
fn choosing_update_source_keeps_parent_flyout_open() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.flyout_ctrl.set_active_flyout(ActiveFlyout::Update);
    render_frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, "自动选择");
    click(&mut app, &ctx, "GitHub Releases");
    assert_eq!(app.flyout_ctrl.active_flyout(), ActiveFlyout::Update);
    assert!(app.dirty_update_since.is_some());
    click_at(&mut app, &ctx, Pos2::new(410., 20.), PointerButton::Primary);
    assert_eq!(app.flyout_ctrl.active_flyout(), ActiveFlyout::None);
}

#[test]
fn ultra_layout_selector_and_undo_preserve_the_selected_device() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    click(&mut app, &ctx, "Ultra Mode");
    click(&mut app, &ctx, "添加设备");
    let panes = |app: &mut SerialToolApp| {
        render_frame(app, &ctx, vec![]);
        (
            app.device.debug.last_composer_rect,
            app.parked[0].session.debug.last_composer_rect,
        )
    };
    let original = panes(&mut app);
    assert!(original.0.right() < original.1.left());
    click(&mut app, &ctx, "左右并排");
    click(&mut app, &ctx, "上下排列");
    let stacked = panes(&mut app);
    assert!(stacked.0.bottom() < stacked.1.top());
    click(&mut app, &ctx, "撤销");
    assert_eq!(panes(&mut app), original);
    click(&mut app, &ctx, "合并时间线");
    click(&mut app, &ctx, "返回分屏");
    assert_eq!(panes(&mut app), original);
    assert_eq!(app.ultra.selected, 1);
    assert_eq!(app.ultra.sidebar, Sidebar::Expanded);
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
            let devices = position(&mid, "添加设备");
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
                let toolbar = position(&end, "添加设备");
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

fn click_pane_control(app: &mut SerialToolApp, ctx: &Context, slot: usize, label: &str, tx: bool) {
    render_frame(app, ctx, vec![]);
    let out = render_frame(app, ctx, vec![]);
    let composer = app
        .sessions()
        .find(|d| d.slot == slot)
        .unwrap()
        .debug
        .last_composer_rect;
    let header = ctx
        .read_response(egui::Id::unique(("ultra-grip", slot)))
        .unwrap()
        .rect;
    let area = if tx {
        composer
    } else {
        header.with_max_x(composer.right())
    };
    let pos = out
        .shapes
        .iter()
        .filter_map(|s| label_rect(&s.shape, label))
        .map(|r| r.center())
        .find(|&p| area.contains(p))
        .unwrap_or_else(|| panic!("missing {label} in {area:?}"));
    click_at(app, ctx, pos, PointerButton::Primary);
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
    assert_eq!(app.ultra.selected, 2);
    click_pane_control(&mut app, &ctx, 2, "配置连接", false);
    app.with_device(2, |app| app.device.debug.tx_input = "KEEP".into());
    click_pane_control(&mut app, &ctx, 1, "删除", false);
    assert_eq!(app.pending_device_removal, Some(1));
    click(&mut app, &ctx, "取消");
    assert_eq!(app.pending_device_removal, None);
    assert_eq!(app.device.alias, "温度节点");
    assert_eq!(app.ultra.selected, 2);
    click_pane_control(&mut app, &ctx, 1, "删除", false);
    click(&mut app, &ctx, "确认删除");
    assert!(app.ultra.open);
    assert_eq!(app.ultra.selected, 2);
    assert_eq!(app.active_view, AppView::Tools);
    assert_eq!(app.device.slot, 0);
    assert_eq!(app.device.debug.tx_input, "MAIN");
    assert_eq!(app.parked[0].session.debug.tx_input, "KEEP");
    assert_eq!(app.ultra.layout.count, 2);
    click_pane_control(&mut app, &ctx, 2, "删除", false);
    assert_eq!(app.pending_device_removal, Some(2));
    click(&mut app, &ctx, "确认删除");
    assert!(app.ultra.open && app.ultra.sidebar == Sidebar::Hidden);
    assert_eq!(app.sessions().count(), 1);
    click(&mut app, &ctx, "删除");
    assert!(app.pending_device_removal.is_none());
    assert_eq!(app.sessions().count(), 1);
    click(&mut app, &ctx, "添加设备");
    assert_eq!(app.ultra.selected, 1);
    assert!(app.parked[0].session.alias.is_empty());
    click(&mut app, &ctx, "退出 Ultra Mode");
    assert_eq!(app.active_view, AppView::Tools);
}

#[test]
fn ultra_format_switches_target_the_right_device_and_keep_the_draft() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    click(&mut app, &ctx, "Ultra Mode");
    click(&mut app, &ctx, "添加设备");
    app.close_ultra_editor(&ctx);
    let draft = "41 54 0D 0A";
    app.parked[0].session.debug.tx_input = draft.into();
    click_pane_control(&mut app, &ctx, 1, "HEX", false);
    assert_eq!(app.ultra.selected, 1);
    assert!(app.parked[0].session.debug.rx_model.show_hex);
    assert!(!app.parked[0].session.debug.tx_is_hex);
    click_pane_control(&mut app, &ctx, 1, "HEX", true);
    assert!(app.parked[0].session.debug.tx_is_hex);
    assert!(!app.device.debug.tx_is_hex && !app.device.debug.rx_model.show_hex);
    app.save_devices();
    let saved = SavedWorkspace::load(&app.storage);
    assert_eq!(saved.extra[0].settings.show_hex, Some(true));
    assert_eq!(saved.extra[0].settings.tx_hex_mode, Some(true));

    click_pane_control(&mut app, &ctx, 1, "ASCII", true);
    let d = &app.parked[0].session.debug;
    assert!(d.rx_model.show_hex && !d.tx_is_hex);
    assert_eq!(d.tx_input, draft);

    let input = ui_frame(&mut app, &ctx, vec![], draft).unwrap();
    click_at(&mut app, &ctx, input, PointerButton::Secondary);
    assert!(ui_frame(&mut app, &ctx, vec![], "切换为 HEX 发送").is_none());
    click_at(&mut app, &ctx, input, PointerButton::Primary);
    render_frame(&mut app, &ctx, vec![Event::Paste("XYZ".into())]);
    assert!(app.parked[0].session.debug.tx_input.contains("XYZ"));
    assert!(app.device.debug.tx_input.is_empty());
}

#[test]
fn ultra_copies_the_full_original_record_while_new_data_arrives() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    click(&mut app, &ctx, "Ultra Mode");
    let payload = "DATA".repeat(300);
    app.device.debug.rx_model.push_record(
        RxLineKind::Rx,
        Bytes::copy_from_slice(payload.as_bytes()),
        None,
        None,
        200,
    );
    let pos = ui_frame(&mut app, &ctx, vec![], "DATA").unwrap();
    click_at(&mut app, &ctx, pos, PointerButton::Secondary);
    for _ in 0..200 {
        app.device.debug.rx_model.push_record(
            RxLineKind::Rx,
            Bytes::from_static(b"NEXT"),
            None,
            None,
            200,
        );
    }
    let copy = ui_frame(&mut app, &ctx, vec![], "复制").unwrap();
    let out = click_at(&mut app, &ctx, copy, PointerButton::Primary);
    assert!(
        out.platform_output
            .commands
            .contains(&egui::OutputCommand::CopyText(payload))
    );
}

#[test]
fn merged_columns_share_the_first_payload_baseline_and_keep_their_positions() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.open_ultra(&ctx);
    app.add_device(&ctx);
    app.device.alias = "BLE-RX".into();
    app.parked[0].session.alias = "BLE-TX-2".into();
    app.for_each_device(|app| {
        let d = &mut app.device;
        d.debug.rx_model.show_timestamp = d.slot == 0;
        d.debug.rx_model.push_record(
            RxLineKind::Rx,
            if d.slot == 0 {
                Bytes::from_static(b"AT+NAME=NODE")
            } else {
                Bytes::from_static(b"OK+NAME=NODE\nNEXT")
            },
            None,
            None,
            200,
        );
    });
    click(&mut app, &ctx, "合并时间线");
    let stamp = app.device.debug.rx_model.records[0].timestamp_str.clone();
    for scale in [1., 1.25, 1.5, 2.] {
        ctx.set_pixels_per_point(scale);
        let out = render_frame(&mut app, &ctx, vec![]);
        // The sidebar name editor can show the same alias as a timeline row.
        let timeline = out
            .shapes
            .iter()
            .find(|s| label_rect(&s.shape, "AT+NAME=NODE").is_some())
            .unwrap()
            .clip_rect;
        let point = |text: &str, index: usize| {
            out.shapes
                .iter()
                .filter(|s| s.clip_rect == timeline)
                .filter_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == text => {
                        let row = &t.galley.rows[0];
                        Some(Pos2::new(
                            t.pos.x,
                            t.pos.y + row.pos.y + row.glyphs[0].pos.y,
                        ))
                    }
                    _ => None,
                })
                .nth(index)
                .unwrap_or_else(|| panic!("missing {text}"))
        };
        let first = point("AT+NAME=NODE", 0);
        let second = point("OK+NAME=NODE\nNEXT", 0);
        for (column, body) in [
            (point(&stamp, 0), first),
            (point("BLE-RX", 0), first),
            (point("←", 0), first),
            (point("BLE-TX-2", 0), second),
            (point("←", 1), second),
        ] {
            assert!(
                (column.y - body.y).abs() < 0.01,
                "scale={scale} {column:?} vs {body:?}"
            );
        }
        assert_eq!(point("BLE-RX", 0).x, point("BLE-TX-2", 0).x);
        assert_eq!(point("←", 0).x, point("←", 1).x);
        assert_eq!(first.x, second.x);
    }
}

#[test]
fn ultra_merged_rows_follow_alias_and_source_during_review() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    click(&mut app, &ctx, "Ultra Mode");
    app.add_device(&ctx);
    app.add_device(&ctx);
    app.remove_device(&ctx, 1);
    app.close_ultra_editor(&ctx);
    app.device.alias = "  BLE-RX  ".into();
    app.parked[0].session.alias = "BLE-TX".into();
    app.for_each_device(|app| {
        app.device.debug.rx_model.push_record(
            RxLineKind::Rx,
            Bytes::from_static(b"OK"),
            None,
            None,
            200,
        );
    });
    click(&mut app, &ctx, "合并时间线");
    assert!(ui_frame(&mut app, &ctx, vec![], "BLE-RX").is_some());
    let source = ui_frame(&mut app, &ctx, vec![], "BLE-TX").unwrap();
    click_at(&mut app, &ctx, source, PointerButton::Secondary);
    assert!(ui_frame(&mut app, &ctx, vec![], "复制").is_some());
    click(&mut app, &ctx, "切换为 HEX 显示");
    assert!(!app.device.debug.rx_model.show_hex);
    assert!(app.parked[0].session.debug.rx_model.show_hex);
    assert!(ui_frame(&mut app, &ctx, vec![], "4F 4B").is_some());
    let stamp = Pos2::new(40., source.y);
    click_at(&mut app, &ctx, stamp, PointerButton::Primary);
    assert!(ui_frame(&mut app, &ctx, vec![], "同步回看 · BLE-TX").is_some());
    app.parked[0].session.alias = "  ".into();
    assert!(ui_frame(&mut app, &ctx, vec![], "设备 3").is_some());
    click_at(&mut app, &ctx, stamp, PointerButton::Secondary);
    click(&mut app, &ctx, "切换为文本显示");
    assert!(!app.parked[0].session.debug.rx_model.show_hex);
    assert!(ui_frame(&mut app, &ctx, vec![], "同步回看 · 设备 3").is_some());
}

fn connected_ultra_pair(tmp: &tempfile::TempDir) -> (SerialToolApp, Context, std::net::TcpStream) {
    use std::net::TcpListener;
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    click(&mut app, &ctx, "Ultra Mode");
    click(&mut app, &ctx, "添加设备");
    click_pane_control(&mut app, &ctx, 1, "配置连接", false);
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
    let peer = listener.accept().unwrap().0;
    peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    (app, ctx, peer)
}

#[test]
fn connection_opened_in_ultra_survives_exit_and_reentry() {
    use std::io::{Read, Write};
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx, mut peer) = connected_ultra_pair(&tmp);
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
    app.parked[0].session.debug.tx_input = "41 54 0D 0A".into();
    click_pane_control(&mut app, &ctx, 1, "HEX", true);
    render_frame(&mut app, &ctx, vec![]);
    let send = app.parked[0]
        .session
        .debug
        .last_composer_rect
        .right_bottom()
        - vec2(24., 24.);
    click_at(&mut app, &ctx, send, PointerButton::Primary);
    peer.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"AT\r\n");
    assert_eq!(app.device.slot, 0);
    click_pane_control(&mut app, &ctx, 1, "删除", false);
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
    click(&mut app, &ctx, "主控");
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
    click_dropdown_item(&mut app, &ctx, "COM91 · 测试串口");
    assert_eq!(app.device.debug.selected_port_name, "COM91");
    app.device.debug.tx_input = "TEMP?".into();
    click(&mut app, &ctx, "温度节点");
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

// Device menu rows are sorted by slot, independently of the active device.
fn click_menu_delete(app: &mut SerialToolApp, ctx: &Context, row: usize) {
    render_frame(app, ctx, vec![]);
    let mut buttons: Vec<_> = render_frame(app, ctx, vec![])
        .shapes
        .iter()
        .filter_map(|s| label_rect(&s.shape, "删除"))
        .map(|r| r.center())
        .collect();
    buttons.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert_eq!(buttons.len(), app.sessions().count());
    click_at(app, ctx, buttons[row], PointerButton::Primary);
}

#[test]
fn device_menu_can_remove_first_device_and_open_ultra_for_the_current_one() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, ctx) = test_app(StorageRoots::resolve_for_exe_dir(tmp.path()));
    app.perf.set_mode(serialtool_ui::PerformanceMode::LowPower);
    app.device.alias = "BLE-RX".into();
    app.add_device(&ctx);
    app.device.alias = "BLE-TX".into();
    app.device.debug.tx_input = "KEEP".into();
    let session = app.session_id();
    click(&mut app, &ctx, "Ultra Mode");
    assert_eq!(app.ultra.selected, 1);
    let name = ui_frame(&mut app, &ctx, vec![], "BLE-TX").unwrap();
    assert!(name.x < app.parked[0].session.debug.last_composer_rect.left());
    click(&mut app, &ctx, "退出 Ultra Mode");
    click(&mut app, &ctx, "BLE-TX");
    click_menu_delete(&mut app, &ctx, 0);
    assert_eq!(app.pending_device_removal, Some(0));
    assert!(ui_frame(&mut app, &ctx, vec![], "删除设备 1？").is_some());
    click(&mut app, &ctx, "确认删除");
    assert_eq!(app.sessions().count(), 1);
    assert_eq!(app.device.slot, 0);
    assert_eq!(app.session_id(), session);
    assert_eq!(app.device.alias, "BLE-TX");
    assert_eq!(app.device.debug.tx_input, "KEEP");
    app.save_devices();
    assert_eq!(SavedWorkspace::load(&app.storage).aliases, ["BLE-TX"]);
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
    click(&mut app, &ctx, "温度节点");
    click_menu_delete(&mut app, &ctx, 1);
    assert_eq!(app.pending_device_removal, Some(1));
    click(&mut app, &ctx, "取消");
    assert_eq!(app.device.debug.tx_input, "TEMP?");
    click_menu_delete(&mut app, &ctx, 1);
    click(&mut app, &ctx, "确认删除");
    assert_eq!(app.sessions().count(), 1);
    assert_eq!(app.device.slot, 0);
    assert_eq!(app.device.debug.tx_input, "MAIN");
    assert_eq!(app.terminal.tabs[0].id, app.session_id());
    app.remove_device(&ctx, 0);
    assert_eq!(app.sessions().count(), 1);
    click(&mut app, &ctx, "设备 1");
    click_menu_delete(&mut app, &ctx, 0);
    assert!(app.pending_device_removal.is_none());
    assert!(ui_frame(&mut app, &ctx, vec![], "确认删除").is_none());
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
    click(&mut app, &ctx, "网关");
    click_menu_delete(&mut app, &ctx, 1);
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
