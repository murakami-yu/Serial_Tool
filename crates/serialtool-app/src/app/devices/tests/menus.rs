use super::*;

fn push(d: &mut DeviceSession, text: &'static [u8]) {
    d.debug
        .rx_model
        .push_record(RxLineKind::Rx, Bytes::from_static(text), None, None, 500);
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
