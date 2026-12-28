use super::*;
use egui::{Context, Event, PointerButton, RawInput};

struct Harness {
    ctx: Context,
    palette: Palette52,
    monitor: Ultra,
    slots: [Box<DeviceSession>; 4],
}

impl Harness {
    fn new(count: usize) -> Self {
        let mut app = Self {
            ctx: Context::default(),
            palette: Palette52::from_ui_settings(&Default::default()),
            monitor: Ultra::default(),
            slots: std::array::from_fn(DeviceSession::test_slot),
        };
        app.monitor.layout.count = count;
        app.frame(vec![]);
        app.frame(vec![]);
        app
    }

    fn frame(&mut self, events: Vec<Event>) -> UltraAction {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1150., 800.))),
            events,
            ..Default::default()
        };
        let mut action = UltraAction::None;
        let mut output = self.ctx.run_ui(input, |ui| {
            let mut devices = self.slots.each_mut().map(|slot| slot.as_mut());
            action = self.monitor.show(ui, &self.palette, &mut devices, 0);
        });
        output.textures_delta.clear();
        action
    }

    fn grip(&self, slot: usize) -> Rect {
        self.ctx
            .read_response(Id::unique(("ultra-grip", slot)))
            .unwrap()
            .rect
    }

    fn button(&mut self, pos: Pos2, pressed: bool) -> UltraAction {
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ])
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.button(from, true);
        self.frame(vec![Event::PointerMoved(from + vec2(20., 0.))]);
        self.frame(vec![Event::PointerMoved(to)]);
        self.button(to, false);
        self.frame(vec![]);
        self.frame(vec![]);
    }
}

#[test]
fn drag_to_top_then_right_corner_restores_original_grid() {
    for n in [2, 4] {
        let mut app = Harness::new(n);
        let original = app.monitor.layout.current().clone();
        app.slots[1].debug.tx_input = "TEMP?".to_owned();
        app.slots[0].debug.tx_input = "POLL 02".to_owned();
        app.drag(app.grip(1).center(), app.grip(0).center());
        assert_eq!(app.monitor.layout.current().neighbor(1), Some((0, false)));
        let upper_right = app.grip(0).right_top() - vec2(10., 0.);
        app.drag(app.grip(1).center(), upper_right);
        assert_eq!(app.monitor.layout.current(), &original);
        assert_eq!(app.monitor.undo[n - 2].len(), 2);
        assert_eq!(app.slots[1].debug.tx_input, "TEMP?");
        assert_eq!(app.slots[0].debug.tx_input, "POLL 02");
    }
}

#[test]
fn divider_drag_is_one_undo_step_and_does_not_change_other_layouts() {
    let mut app = Harness::new(2);
    let before = app.monitor.layout.clone();
    let handle = app.grip(1).left_center() + vec2(-9. - GAP / 2., 130.);
    app.drag(handle, handle + vec2(90., 0.));
    assert_ne!(app.monitor.layout.current(), before.current());
    assert_eq!(app.monitor.undo[0], vec![before.current().clone()]);
    assert_eq!(app.monitor.layout.trees[1..], before.trees[1..]);
    let text = serde_json::to_string(&app.monitor.layout).unwrap();
    let mut saved: WorkspaceLayout = serde_json::from_str(&text).unwrap();
    saved.validate();
    assert_eq!(saved.current(), app.monitor.layout.current());
}

#[test]
fn swapped_pane_routes_debug_and_quick_send_to_its_own_slot() {
    let mut app = Harness::new(4);
    app.slots[1].debug.is_connected = true;
    app.slots[1].debug.tx_input = "TEMP?".to_owned();
    app.drag(app.grip(1).center(), app.grip(0).center() + vec2(0., 140.));
    assert!(app.grip(1).left() < app.grip(0).left());
    let debug = app.grip(1).right_center() + vec2(45., 0.);
    app.button(debug, true);
    assert!(matches!(app.button(debug, false), UltraAction::Debug(1)));
    let send = pos2(debug.x, app.grip(2).top() - 40.);
    app.button(send, true);
    assert!(matches!(app.button(send, false), UltraAction::Send(1)));
}

#[test]
fn review_freezes_data_and_uses_closest_record_within_100_ms() {
    let mut app = Harness::new(2);
    let base = Instant::now();
    let push = |d: &mut DeviceSession, age| {
        d.debug.rx_model.push_at(
            base - std::time::Duration::from_millis(age),
            RxLineKind::Rx,
            bytes::Bytes::from_static(b"ACK"),
            None,
            None,
            200,
        )
    };
    push(&mut app.slots[0], 101);
    push(&mut app.slots[1], 300);
    push(&mut app.slots[1], 104);
    app.frame(vec![]);
    let stamp = app.grip(0).left_bottom() + vec2(17., 17.);
    app.button(stamp, true);
    app.button(stamp, false);
    push(&mut app.slots[1], 0);
    let frozen = app.monitor.frozen.as_ref().unwrap();
    let mut other: Vec<_> = frozen.records[1].iter().map(|r| (1, r)).collect();
    assert_eq!(other.len(), 2);
    assert_eq!(nearest(&other, frozen.anchor), Some(1));
    other.pop();
    assert_eq!(nearest(&other, frozen.anchor), None);
    app.monitor.close();
    assert!(app.monitor.frozen.is_none());
    assert_eq!(app.slots[1].debug.rx_model.records.len(), 3);
}
