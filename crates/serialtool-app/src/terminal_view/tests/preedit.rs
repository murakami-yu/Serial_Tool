use super::*;

fn composing(text: &str, range: Option<std::ops::Range<usize>>) -> Event {
    Event::Ime(ImeEvent::Preedit {
        text: text.into(),
        active_range_chars: range,
    })
}

fn focused() -> Workspace {
    let mut ws = Workspace::new();
    ws.add_ssh(110);
    ws.state.tabs[2].is_connected = true;
    ws.state.tabs[2].focus_requested = true;
    ws.frame(vec![]);
    ws
}

#[test]
fn composition_uses_prompt_baseline_and_one_caret_without_sending_text() {
    let mut ws = focused();
    for scale in [1., 1.25, 1.5, 2.] {
        ws.ctx.set_pixels_per_point(scale);
        ws.frame(vec![]);
        ws.frame(vec![]);
        ws.state.tabs[2].clear_screen();
        ws.state.tabs[2].advance(b"shell % ");
        let cursor = ws.frame(vec![]).platform_output.ime.unwrap().cursor_rect;
        let frame = ws.frame(vec![composing("c'd", Some(1..1))]);
        let anchor = frame.platform_output.ime.unwrap().cursor_rect;
        assert!((cursor.min - anchor.min).length() < 0.01);
        let text = |name: &str| {
            frame
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == name => Some(t),
                    _ => None,
                })
                .unwrap()
        };
        let preview = text("c'd");
        assert!((preview.pos.x - cursor.left()).abs() * scale <= 1.);
        assert_eq!(preview.pos.y, text("shell %").pos.y);
        let expected_x = preview.pos.x + preview.galley.rows[0].x_offset(1.into());
        let carets: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Rect(r)
                    if r.rect.width() <= 3.
                        && r.rect.height() > cursor.height() * 0.6
                        && r.rect.intersects(cursor.expand(1.)) =>
                {
                    Some(r.rect.left())
                }
                _ => None,
            })
            .collect();
        assert_eq!(carets.len(), 1);
        assert!((carets[0] - expected_x).abs() * scale <= 1.);
        assert_eq!(ws.state.tabs[2].dump_scrollback_text(), "shell %\n");
        ws.state.tabs[2].advance(b"x");
        let next = ws.frame(vec![composing("c'de", None)]);
        assert_eq!(next.platform_output.ime.unwrap().cursor_rect, anchor);
        let done = ws.frame(vec![composing("", None)]);
        assert!(ws.state.tabs[2].preedit.is_none());
        assert!(done.platform_output.ime.unwrap().cursor_rect.left() > cursor.left());
    }
}

#[test]
fn preedit_stays_inside_grid_at_right_edge_and_clears_when_leaving_tab() {
    let mut ws = focused();
    let rows = ws.state.tabs[2].rows;
    let cols = ws.state.tabs[2].cols;
    for row in [1, rows] {
        ws.state.tabs[2].advance(format!("\x1b[{row};{cols}H").as_bytes());
        let cursor = ws.frame(vec![]).platform_output.ime.unwrap().cursor_rect;
        for input in ["chang'pin'yin".to_owned(), "ni'hao".repeat(100)] {
            let frame = ws.frame(vec![composing(&input, None)]);
            let ime = frame.platform_output.ime.unwrap();
            let clip = frame
                .shapes
                .iter()
                .find(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == input))
                .unwrap()
                .clip_rect;
            assert!(ime.rect.contains_rect(clip));
            assert!((clip.top() - ime.cursor_rect.top()).abs() < 0.01);
            assert!(((clip.top() - cursor.top()).abs() - cursor.height()).abs() < 0.01);
        }
        ws.frame(vec![Event::Ime(ImeEvent::Commit("长拼音".into()))]);
        assert!(ws.state.tabs[2].preedit.is_none());
    }
    ws.frame(vec![composing("你hao", Some(1..1))]);
    ws.frame(vec![Event::Ime(ImeEvent::DeleteSurrounding {
        before_chars: 1,
        after_chars: 1,
    })]);
    assert_eq!(ws.state.tabs[2].preedit.as_ref().unwrap().text, "ao");
    ws.click_tab(1, false);
    assert!(ws.state.tabs[2].preedit.is_none());
}
