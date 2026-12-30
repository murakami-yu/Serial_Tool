use super::*;
use egui::{FullOutput, PointerButton, RawInput, Shape};

pub(crate) mod loopback;
mod preedit;

struct Workspace {
    ctx: Context,
    state: TerminalWorkspaceState,
    _tmp: tempfile::TempDir,
}

impl Workspace {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = Context::default();
        serialtool_ui::load_system_fonts_with_terminal_cjk(&ctx, "");
        let state = TerminalWorkspaceState::new(
            1000,
            tmp.path().join("known_hosts.json"),
            tmp.path().to_owned(),
            vec![],
            None,
        );
        let mut ws = Self {
            ctx,
            state,
            _tmp: tmp,
        };
        ws.frame(vec![]);
        ws
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        self.state.pump_all();
        let input = RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360., 820.))),
            ..Default::default()
        };
        let perf = PerformanceProfile::for_hardware(2, 8, 16 * 1024 * 1024 * 1024);
        let mut frame = self.ctx.run_ui(input, |ui| {
            draw_terminal_view(ui, &Palette52::default(), &perf, &mut self.state);
        });
        frame.textures_delta.clear();
        frame
    }

    fn add_ssh(&mut self) -> u64 {
        // Parallel tests also create PowerShell tabs. Keep all tab hit targets unique.
        let id = NEXT_TERM_SESSION_ID.fetch_add(1, Ordering::AcqRel);
        let mut tab = TerminalSessionTab::new_base(
            id,
            TerminalTabKind::Ssh,
            format!("terminal-{id}"),
            false,
            1000,
        );
        tab.reconnect_spec = Some(ReconnectSpec::Ssh(SshConfig::with_password(
            "localhost",
            22,
            "tester",
            "",
        )));
        tab.disconnect_reason = Some("SSH 会话已关闭".into());
        self.state.tabs.push(tab);
        self.state.active_tab_idx = self.state.tabs.len() - 1;
        id
    }

    fn wait_for(&mut self, predicate: impl Fn(&TerminalSessionTab) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            self.frame(vec![]);
            let tab = &self.state.tabs[self.state.active_tab_idx];
            if predicate(tab) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {}: {:?}",
                tab.title,
                tab.disconnect_reason
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn click_tab(&mut self, index: usize, close: bool) {
        self.frame(vec![]);
        let frame = self.frame(vec![]);
        let title = &self.state.tabs[index].title;
        let rect = frame
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == title => {
                    Some(Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
            .expect("visible tab");
        let pos = if close {
            rect.right_center() + vec2(15., 0.)
        } else {
            rect.center()
        };
        self.click_at(pos);
    }

    fn click_at(&mut self, pos: Pos2) {
        for pressed in [true, false] {
            self.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
    }
}

#[test]
fn new_session_menu_keeps_names_inside_and_help_separate_at_large_sizes() {
    for size in ["13", "18"] {
        let ctx = Context::default();
        serialtool_ui::load_system_fonts_with_terminal_cjk(&ctx, "");
        let mut palette = Palette52::default();
        palette.ui_font_size = size.to_owned();
        palette.apply_to_ctx(&ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(680., 420.));
        let anchor = Rect::from_min_size(egui::pos2(610., 30.), vec2(28., 28.));
        let mut open = true;
        let mut time = 0.;
        let mut frame = |click: Option<Pos2>| {
            time += 0.1;
            let mut input = RawInput {
                time: Some(time),
                screen_rect: Some(screen),
                ..Default::default()
            };
            if let Some(pos) = click {
                input.events.push(Event::PointerMoved(pos));
                for pressed in [true, false] {
                    input.events.push(Event::PointerButton {
                        pos,
                        pressed,
                        button: PointerButton::Primary,
                        modifiers: Modifiers::NONE,
                    });
                }
            }
            let mut picked = None;
            let mut out = ctx.run_ui(input, |_| {
                picked = session_menu::show(&ctx, &palette, anchor, &mut open);
            });
            out.textures_delta.clear();
            (out, picked)
        };
        for _ in 0..6 {
            frame(None);
        }
        let (start, _) = frame(None);
        let menu = ctx
            .memory(|m| m.area_rect(Id::NULL.with("term_new_session_menu")))
            .unwrap();
        assert!(screen.contains_rect(menu));
        let labels = start
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) => {
                    let ink = t.visual_bounding_rect();
                    assert!(!t.galley.elided && menu.contains_rect(ink));
                    assert!(ink.right() < menu.right() - 30.);
                    Some((t.galley.text(), ink.center()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            labels.iter().map(|l| l.0).collect::<Vec<_>>(),
            ["SSH", "Telnet", "PowerShell", "命令提示符", "J-Link RTT"]
        );
        let help = egui::pos2(menu.right() - 21., labels[2].1.y);
        assert!(frame(Some(help)).1.is_none());
        let (shown, _) = frame(None);
        let note = shown
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text().contains("PowerShell 7") => {
                    Some(t.visual_bounding_rect())
                }
                _ => None,
            })
            .expect("help is visible after clicking the question mark");
        assert!(
            screen.contains_rect(note) && !menu.intersects(note),
            "{menu:?} {note:?}"
        );
        assert!(matches!(
            frame(Some(labels[0].1)).1,
            Some(session_menu::Session::Ssh)
        ));
        assert!(!open);
    }
}

#[test]
fn session_forms_center_short_values_and_align_compound_rows() {
    let mut ws = Workspace::new();
    Palette52::default().apply_to_ctx(&ws.ctx);
    let shows_start = |frame: &FullOutput| {
        frame.shapes.iter().any(|s| {
            matches!(&s.shape,
            Shape::Text(t) if t.galley.text() == "启动终端")
        })
    };
    assert!(shows_start(&ws.frame(vec![])));
    for (kind, fields) in [
        ("ssh", &["192.168.1.100", "22", "root", "密码"][..]),
        ("telnet", &["192.168.1.100", "23"][..]),
        ("rtt", &["STM32F407VG", "SWD", "4000", "0"][..]),
    ] {
        ws.state.ssh_dialog.open = kind == "ssh";
        ws.state.telnet_dialog.open = kind == "telnet";
        ws.state.rtt_dialog.open = kind == "rtt";
        for _ in 0..12 {
            ws.frame(vec![]);
        }
        let frame = ws.frame(vec![]);
        assert!(!shows_start(&frame));
        let control = |label: &str| {
            let ink = frame
                .shapes
                .iter()
                .rev()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect()),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {kind} {label}"));
            let rect = frame
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Rect(r)
                        if (r.rect.height() - SESSION_ROW_H).abs() <= 1.0
                            && r.rect.contains_rect(ink) =>
                    {
                        Some(r.rect)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {kind} editor for {label}"));
            let delta = ink.center() - rect.center();
            assert!(
                delta.x.abs() <= 1.5 && delta.y.abs() <= 1.5,
                "{kind} {label}: {delta:?}"
            );
            rect
        };
        let rects: Vec<_> = fields.iter().map(|s| control(s)).collect();
        assert_eq!(rects[0].center().y, rects[1].center().y);
        if let Some(last) = rects.get(3) {
            assert!((last.right() - rects[1].right()).abs() <= 1.0);
        }
    }
    ws.state.rtt_dialog.open = false;
    assert!(shows_start(&ws.frame(vec![])));
}

#[test]
fn saved_sessions_disable_empty_menu_and_allow_selecting_first_item() {
    let mut ws = Workspace::new();
    let labels = |ws: &mut Workspace, text: &str| {
        for _ in 0..10 {
            ws.frame(vec![]);
        }
        ws.frame(vec![])
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == text => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let empty = labels(&mut ws, "暂无已保存会话");
    ws.click_at(empty[0]);
    assert_eq!(labels(&mut ws, "暂无已保存会话").len(), 1);
    ws.state.saved_sessions.push(SavedSessionDto {
        name: "测试设备".into(),
        ..Default::default()
    });
    let prompt = labels(&mut ws, "选择会话");
    ws.click_at(prompt[0]);
    let item = labels(&mut ws, "测试设备");
    ws.click_at(item[0]);
    assert_eq!(ws.state.selected_saved_idx, Some(0));
}

#[test]
fn long_session_title_leaves_space_for_close_and_cmd_has_its_own_badge() {
    let mut ws = Workspace::new();
    ws.state.tabs[1].reconnect_spec = Some(ReconnectSpec::LocalShell("cmd.exe".into()));
    let id = ws.add_ssh();
    let title = "long-session".repeat(10);
    ws.state.tabs[2].title = title.clone();
    ws.frame(vec![]);
    let frame = ws.frame(vec![]);
    let close = ws
        .ctx
        .read_response(Id::unique(("term-close", id)))
        .unwrap()
        .rect;
    assert!(frame.shapes.iter().any(|s| matches!(&s.shape,
        Shape::Text(t) if t.galley.text() == "CMD")));
    assert!(frame.shapes.iter().any(|s| matches!(&s.shape,
        Shape::Text(t) if t.galley.text() == title && t.galley.elided
            && t.visual_bounding_rect().right() < close.left())));
    ws.click_at(close.center());
    assert_eq!(ws.state.tabs.len(), 2);
}

#[test]
fn tab_indicator_slides_reverses_and_respects_disabled_animations() {
    let mut ws = Workspace::new();
    let accent = Palette52::default().color32(idx::ACCENT);
    let marker = |output: FullOutput| {
        let markers: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Rect(r)
                    if r.fill == accent
                        && (r.rect.height() - 2.).abs() < 0.1
                        && r.rect.width() > 50. =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect();
        assert_eq!(markers.len(), 1, "{markers:?}");
        markers[0]
    };
    serialtool_ui::set_animations_enabled(&ws.ctx, false);
    ws.state.active_tab_idx = 0;
    let start = marker(ws.frame(vec![]));
    serialtool_ui::set_animations_enabled(&ws.ctx, true);
    ws.click_tab(1, false);
    assert_eq!(ws.state.active_tab_idx, 1);
    let first = marker(ws.frame(vec![]));
    let next = marker(ws.frame(vec![]));
    assert!(
        start.left() < first.left() && first.left() < next.left(),
        "start {start:?}, first {first:?}, next {next:?}"
    );
    ws.click_tab(0, false);
    assert_eq!(ws.state.active_tab_idx, 0);
    let reverse = marker(ws.frame(vec![]));
    assert!(marker(ws.frame(vec![])).left() < reverse.left());
    serialtool_ui::set_animations_enabled(&ws.ctx, false);
    assert_eq!(marker(ws.frame(vec![])), start);
    ws.state.active_tab_idx = 1;
    let end = marker(ws.frame(vec![]));
    assert!(next.left() < end.left());
    assert_eq!(marker(ws.frame(vec![])), end);
    assert!(ws.state.tabs[1].is_pending_start);
}

#[test]
fn close_buttons_remove_only_the_clicked_tab_and_keep_main_pinned() {
    let mut ws = Workspace::new();
    assert!(ws.state.tabs[1].is_pending_start);
    let first = ws.add_ssh();
    let second = ws.add_ssh();
    ws.click_tab(2, false);
    ws.click_tab(1, true);
    assert_eq!(ws.state.tabs.len(), 3);
    assert_eq!(ws.state.tabs[ws.state.active_tab_idx].id, first);
    ws.click_tab(1, true);
    assert_eq!(ws.state.tabs[ws.state.active_tab_idx].id, second);
    ws.click_tab(1, true);
    ws.frame(vec![]);
    assert_eq!(ws.state.tabs.len(), 1);
    assert_eq!(ws.state.active_tab_idx, 0);
    assert!(ws.state.tabs[0].is_pinned);
}

#[cfg(windows)]
#[test]
fn running_powershell_can_be_closed_from_the_tab_strip() {
    let mut ws = Workspace::new();
    let mut tab = ws.state.tabs.pop().unwrap();
    ws.state.start_backend_on_tab(
        &mut tab,
        ReconnectSpec::LocalShell("powershell.exe -NoLogo -NoProfile".into()),
        &ws.ctx,
    );
    assert!(tab.is_connected, "{:?}", tab.disconnect_reason);
    ws.state.tabs.push(tab);
    ws.wait_for(|tab| tab.total_rx_bytes > 0);
    ws.click_tab(1, true);
    assert_eq!(ws.state.tabs.len(), 1);
    assert_eq!(ws.state.active_tab_idx, 0);
}

#[test]
fn ssh_canvas_takes_focus_after_connect_and_keeps_navigation_keys() {
    let mut ws = Workspace::new();
    ws.add_ssh();
    let tab = &mut ws.state.tabs[2];
    tab.is_connecting = true;
    let (tx, rx) = bounded(1);
    tab.connect_rx = Some(rx);
    let key = tab.session_key;
    ws.frame(vec![]);
    // Simulate a slow handshake. The canvas resize must survive the debounce.
    let tab = &mut ws.state.tabs[2];
    tab.pending_resize.as_mut().unwrap().2 = Instant::now() - RESIZE_DELAY;
    tab.pump();
    assert!(tab.pending_resize.is_some());
    tx.send(TabConnectOutcome {
        key,
        result: Ok((SessionBackendHandle::None, bounded(1).1)),
    })
    .unwrap();
    ws.frame(vec![]);
    assert!(ws.frame(vec![]).platform_output.ime.is_some());
    for key in [Key::Tab, Key::ArrowUp, Key::ArrowLeft, Key::Escape] {
        let event = Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        assert!(
            ws.frame(vec![event]).platform_output.ime.is_some(),
            "{key:?}"
        );
        assert!(ws.frame(vec![]).platform_output.ime.is_some(), "{key:?}");
    }
    ws.click_tab(1, false);
    assert!(ws.frame(vec![]).platform_output.ime.is_none());
    ws.click_tab(2, false);
    assert!(ws.frame(vec![]).platform_output.ime.is_some());
}

#[test]
fn ssh_echo_fills_the_last_column_before_wrapping_at_each_scale() {
    let mut ws = Workspace::new();
    ws.add_ssh();
    ws.state.tabs[2].is_connected = true;
    ws.state.tabs[2].focus_requested = true;
    for scale in [1., 1.25, 1.5, 2.] {
        ws.ctx.set_pixels_per_point(scale);
        // egui adjusts the viewport on the zoom transition frame. Wait for the
        // fixed logical viewport before computing the exact last column.
        ws.frame(vec![]);
        ws.frame(vec![]);
        assert_eq!(ws.ctx.pixels_per_point(), scale);
        let tab = &mut ws.state.tabs[2];
        tab.clear_screen();
        let cols = usize::from(tab.cols);
        // The colored prompt consumes four cells, the two Chinese characters four more.
        tab.advance(b"\x1b[32msh$ \x1b[0m");
        tab.advance("调试".as_bytes());
        let command = "x".repeat(cols - 8);
        tab.advance(command.as_bytes());
        let full = ws.frame(vec![]);
        assert_eq!(usize::from(ws.state.tabs[2].cols), cols);
        let ime = full.platform_output.ime.unwrap();
        let cell = ime.cursor_rect;
        let tail = full
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == command => {
                    assert_eq!(t.galley.rows.len(), 1);
                    let last = t.galley.rows[0].glyphs.last().unwrap();
                    Some(t.pos.x + last.pos.x + last.advance_width)
                }
                _ => None,
            })
            .expect("all echoed characters fit in the first row");
        assert!(
            (tail - cell.right()).abs() * scale <= 1.5,
            "scale={scale}, end={tail}, cell={cell:?}"
        );
        let remaining = ime.rect.right() - 8. - tail;
        assert!(remaining >= -1.5 / scale && remaining < cell.width() + 1.5 / scale);
        ws.state.tabs[2].advance(b"Z");
        let wrapped = ws.frame(vec![]).platform_output.ime.unwrap().cursor_rect;
        assert!((wrapped.top() - cell.bottom()).abs() < 0.01);
        assert!((wrapped.left() - ime.rect.left() - 8. - cell.width()).abs() < 0.01);
        let lines = ws.state.tabs[2].dump_scrollback_text();
        assert_eq!(lines, format!("sh$ 调试{command}\nZ\n"));
    }
}

#[test]
fn cursor_tracks_long_colored_prompts_wide_characters_and_line_editing() {
    let mut ws = Workspace::new();
    ws.add_ssh();
    ws.state.tabs[2].is_connected = true;
    ws.state.tabs[2].focus_requested = true;
    for scale in [1., 1.25, 1.5, 2.] {
        ws.ctx.set_pixels_per_point(scale);
        ws.frame(vec![]);
        ws.frame(vec![]);
        let tab = &mut ws.state.tabs[2];
        tab.clear_screen();
        tab.advance(b"\x1b[32muser@machine\x1b[0m:");
        tab.advance("开发目录$ ".as_bytes());
        tab.advance(b"\x1b[36m0123456789012345678901234567890123456789\x1b[0m");
        tab.advance(b"testX\x08 \x08");
        let frame = ws.frame(vec![]);
        let cursor = frame.platform_output.ime.unwrap().cursor_rect;
        let end = frame
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text().trim_end().ends_with("test") => {
                    let row = &t.galley.rows[0];
                    let last = row.glyphs.iter().rfind(|g| g.chr != ' ').unwrap();
                    Some(t.pos.x + row.pos.x + last.pos.x + last.advance_width)
                }
                _ => None,
            })
            .expect("visible echoed input");
        assert!(
            (cursor.left() - end).abs() * scale <= 1.5,
            "scale={scale}, cursor={cursor:?} end={end}"
        );
    }
}
