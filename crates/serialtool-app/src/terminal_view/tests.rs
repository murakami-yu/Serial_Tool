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
