use super::*;
use egui::{Context, Event, PointerButton, RawInput};

struct Harness {
    ctx: Context,
    palette: Palette52,
    monitor: Ultra,
    enabled: usize,
    slots: [Box<DeviceSession>; 4],
}

impl Harness {
    fn new(count: usize) -> Self {
        let mut app = Self {
            ctx: Context::default(),
            palette: Palette52::from_ui_settings(&Default::default()),
            monitor: Ultra::default(),
            enabled: count,
            slots: std::array::from_fn(DeviceSession::test_slot),
        };
        app.monitor.layout.count = count.max(2);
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
            action = self
                .monitor
                .show(ui, &self.palette, &mut devices[..self.enabled], 0, None);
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

    fn pane(&self, slot: usize) -> Rect {
        let device = self.slots.iter().find(|s| s.slot == slot).unwrap();
        Rect::from_min_max(self.grip(slot).min, device.debug.last_composer_rect.max)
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
        app.drag(app.grip(1).center(), app.pane(0).center_top());
        assert_eq!(app.monitor.layout.current().neighbor(1), Some((0, false)));
        let upper_right = app.pane(0).right_top() - vec2(10., 0.);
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
fn swapped_pane_routes_setup_and_send_to_its_own_slot() {
    let mut app = Harness::new(4);
    app.slots[1].debug.is_connected = true;
    app.slots[1].debug.tx_input = "TEMP?".to_owned();
    app.drag(app.grip(1).center(), app.pane(0).center());
    assert!(app.grip(1).left() < app.grip(0).left());
    let blank = app.grip(1).center() + vec2(0., 130.);
    app.button(blank, true);
    assert!(matches!(
        app.button(blank, false),
        UltraAction::Configure(1)
    ));
    let debug = app.pane(1).right_top() + vec2(-93., 14.);
    app.button(debug, true);
    assert!(matches!(
        app.button(debug, false),
        UltraAction::Configure(1)
    ));
    let delete = debug + vec2(70., 0.);
    app.button(delete, true);
    assert!(matches!(app.button(delete, false), UltraAction::Remove(1)));
    let send = app.pane(1).right_bottom() - vec2(24., 24.);
    app.button(send, true);
    assert!(matches!(app.button(send, false), UltraAction::Send(1)));
}

#[test]
fn remaining_panes_keep_their_device_numbers_after_middle_removal() {
    let mut app = Harness::new(4);
    app.slots[1..].rotate_left(1);
    app.enabled = 3;
    app.monitor.show_count(3);
    let last = &mut app.slots[2];
    last.debug.is_connected = true;
    last.debug.tx_input = "TEMP?".to_owned();
    last.debug.rx_model.push_record(
        RxLineKind::Rx,
        bytes::Bytes::from_static(b"ok"),
        None,
        None,
        200,
    );
    app.frame(vec![]);
    app.frame(vec![]);
    let debug = app.pane(3).right_top() + vec2(-93., 14.);
    app.button(debug, true);
    assert!(matches!(
        app.button(debug, false),
        UltraAction::Configure(3)
    ));
    let stamp = app.grip(3).left_bottom() + vec2(17., 17.);
    app.button(stamp, true);
    app.button(stamp, false);
    let frozen = app.monitor.frozen.as_ref().unwrap();
    assert_eq!(frozen.anchor.device, 3);
    assert_eq!(frozen.records[3].len(), 1);
    assert!(frozen.records[1].is_empty());
    app.monitor.merged = true;
    app.frame(vec![]);
    app.monitor.merged = false;
    app.frame(vec![]);
    app.drag(app.grip(3).center(), app.pane(0).center_top());
    assert!(app.grip(3).top() < app.grip(0).top());
    app.drag(app.grip(3).center(), app.grip(0).left_center());
    assert!(app.grip(3).left() < app.grip(0).left());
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

#[test]
fn one_device_can_review_before_another_is_enabled() {
    let mut app = Harness::new(1);
    assert!(
        app.ctx
            .read_response(Id::unique(("ultra-grip", 1usize)))
            .is_none()
    );
    app.slots[0].debug.rx_model.push_record(
        RxLineKind::Rx,
        bytes::Bytes::from_static(b"one"),
        None,
        None,
        200,
    );
    app.frame(vec![]);
    let stamp = pos2(40., 100.);
    app.button(stamp, true);
    app.button(stamp, false);
    let snapshot = app.monitor.frozen.as_ref().unwrap();
    assert_eq!(snapshot.records[0].len(), 1);
    assert!(snapshot.records[1..].iter().all(Vec::is_empty));
    app.enabled = 2;
    app.monitor.show_count(2);
    app.frame(vec![]);
    app.frame(vec![]);
    assert!(app.monitor.frozen.is_none());
    assert!(app.grip(0).right() < app.grip(1).left());
}
