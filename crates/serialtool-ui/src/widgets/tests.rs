use super::*;

fn menu_panel(output: &egui::FullOutput) -> Option<Rect> {
    fn panel(shape: &Shape) -> Option<Rect> {
        match shape {
            Shape::Vec(items) => items.iter().find_map(panel),
            Shape::Rect(r) if r.stroke.width == 1. && r.corner_radius.nw == 10 => Some(r.rect),
            _ => None,
        }
    }
    output.shapes.iter().find_map(|s| panel(&s.shape))
}

#[test]
fn dropdown_list_and_baud_reveal_and_retract_on_the_trigger_side() {
    for baud in [false, true] {
        for above in [false, true] {
            let ctx = egui::Context::default();
            let palette = Palette52::default();
            palette.apply_to_ctx(&ctx);
            let mut state = BaudComboBoxState::default();
            let mut selected = 0;
            let mut frame = |time, open| {
                let input = egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(520., 540.))),
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    ui.add_space(if above { 480. } else { 10. });
                    if baud {
                        if open {
                            state.open();
                        } else {
                            state.close();
                        }
                        inline_baud_combo(ui, &palette, "rate", &mut state, 230.);
                    } else {
                        let id = ui.make_persistent_id("list").with("styled_combo_open");
                        ui.data_mut(|d| d.insert_temp(id, open));
                        styled_combo(
                            ui,
                            &palette,
                            "list",
                            "A",
                            "",
                            &["A", "B", "C"],
                            &mut selected,
                            230.,
                            28.,
                            false,
                        );
                    }
                });
                output.textures_delta.clear();
                menu_panel(&output)
            };
            assert_eq!(frame(0., false), None);
            frame(1., true);
            let opening = frame(1.035, true).unwrap();
            let full = frame(1.18, true).unwrap();
            let closing = frame(2., false).unwrap();
            let partial = frame(2.035, false).unwrap();
            let reversed = frame(2.04, true).unwrap();
            let resumed = frame(2.08, true).unwrap();
            assert!(opening.height() < full.height() && opening.height() > 0.);
            assert_eq!(closing, full);
            assert!(0. < reversed.height() && reversed.height() <= partial.height());
            assert!(partial.height() < full.height() && reversed.height() < resumed.height());
            let edge = |r: Rect| if above { r.bottom() } else { r.top() };
            for r in [opening, partial, reversed, resumed] {
                assert!((edge(r) - edge(full)).abs() < 1., "{r:?} vs {full:?}");
                assert_eq!(r.width(), full.width());
            }
            frame(3., false);
            assert_eq!(frame(3.16, false), None);
            crate::set_animations_enabled(&ctx, false);
            assert_eq!(frame(4., true), Some(full));
            assert_eq!(frame(4.01, false), None);
        }
    }
}

#[test]
fn dismissed_combo_retracts_without_accepting_more_selections() {
    use egui::{Event, PointerButton, RawInput};
    let ctx = egui::Context::default();
    let palette = Palette52::default();
    let mut selected = 0;
    let mut draw = |time, events| {
        let mut changed = false;
        let input = RawInput {
            time: Some(time),
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(480., 400.))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            changed |= styled_combo(
                ui,
                &palette,
                "menu",
                "Value",
                "",
                &["A", "B"],
                &mut selected,
                180.,
                30.,
                false,
            );
        });
        out.textures_delta.clear();
        (out, selected, changed)
    };
    let click = |pos| {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        vec![Event::PointerMoved(pos), button(true), button(false)]
    };
    let anchor = visible_labels(&draw(0., vec![]).0, "Value")[0].center();
    for method in 0..3 {
        let t = method as f64 + 1.;
        draw(t, click(anchor));
        let list = draw(t + 0.2, vec![]).0;
        let full = menu_panel(&list).unwrap();
        let option = visible_labels(&list, "B")[0].center();
        let dismiss = match method {
            0 => vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            1 => click(Pos2::new(440., 200.)),
            _ => click(option),
        };
        let (_, value, changed) = draw(t + 0.3, dismiss);
        assert_eq!(changed, method == 2);
        assert_eq!(value, usize::from(changed));
        draw(t + 0.31, vec![]);
        let (out, after, changed_again) =
            draw(t + 0.34, click(visible_labels(&list, "A")[0].center()));
        assert!(menu_panel(&out).unwrap().height() < full.height());
        assert!(!changed_again && value == after);
        assert!(menu_panel(&draw(t + 0.5, vec![]).0).is_none());
    }
}

#[test]
fn picker_tracks_pointer_drag_and_clamps_the_preview_at_edges() {
    use egui::{Event, PointerButton, RawInput};
    let ctx = egui::Context::default();
    let palette = Palette52::default();
    let mut hsv = (180., 1., 1.);
    let mut frame = |events| {
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300., 180.))),
                events,
                ..Default::default()
            },
            |ui| {
                if let Some(pick) = hsv_picker(ui, &palette, hsv, 100.) {
                    hsv = pick;
                }
            },
        );
        output.textures_delta.clear();
        hsv
    };
    let moved = |x, y| Event::PointerMoved(Pos2::new(x, y));
    let press = |x, y, pressed| Event::PointerButton {
        pos: Pos2::new(x, y),
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(vec![]);
    frame(vec![moved(120., 40.), press(120., 40., true)]);
    assert_eq!(frame(vec![moved(150., 75.)]), (180., 0.5, 0.25));
    assert_eq!(frame(vec![moved(315., 120.)]), (180., 1., 0.));
    frame(vec![press(315., 120., false)]);
    frame(vec![moved(45., 115.), press(45., 115., true)]);
    let (h, s, v) = frame(vec![moved(100., 115.)]);
    assert!((h - 120.).abs() < 0.01 && s > 0. && v > 0.);
}

fn popup(mut draw: impl FnMut(&mut Ui, &Palette52)) -> egui::FullOutput {
    let ctx = egui::Context::default();
    crate::load_system_fonts_with_terminal_cjk(&ctx, "");
    let palette = Palette52::default();
    palette.apply_to_ctx(&ctx);
    let mut output = egui::FullOutput::default();
    for _ in 0..14 {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(520., 530.))),
            ..Default::default()
        };
        output = ctx.run_ui(input, |ui| {
            ui.add_space(8.);
            ui.horizontal(|ui| {
                ui.add_space(80.);
                draw(ui, &palette);
            });
        });
        output.textures_delta.clear();
    }
    output
}

fn visible_labels(output: &egui::FullOutput, label: &str) -> Vec<Rect> {
    output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == label && !t.galley.elided => {
                let r = t.visual_bounding_rect();
                s.clip_rect.expand(1.).contains_rect(r).then_some(r)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn popup_alignment_matches_trigger_for_short_and_left_aligned_options() {
    for (options, index, width, height, left) in [
        (&["密码", "私钥"][..], 0, 84., 30., false),
        (
            &["10 s", "30 s", "60 s", "2 min", "5 min", "10 min"][..],
            2,
            80.,
            28.,
            false,
        ),
        (&["COM1", "COM2"][..], 1, 200., 28., true),
    ] {
        let mut selected = index;
        let output = popup(|ui, p| {
            let id = ui.make_persistent_id("test").with("styled_combo_open");
            ui.data_mut(|d| d.insert_temp(id, true));
            styled_combo(
                ui,
                p,
                "test",
                options[index],
                "",
                options,
                &mut selected,
                width,
                height,
                left,
            );
        });
        let x = |r: Rect| if left { r.left() } else { r.center().x };
        let labels = visible_labels(&output, options[index]);
        assert_eq!(labels.len(), 2, "{options:?} {labels:?}");
        let panel = menu_panel(&output).unwrap();
        let row = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Rect(r)
                    if r.rect.contains(labels[1].center()) && r.corner_radius.nw == 7 =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("selected row");
        assert!(
            (row.center().x - panel.center().x).abs() < 1.,
            "short list must not reserve a scrollbar"
        );
        for option in options {
            let rows = visible_labels(&output, option);
            assert!(!rows.is_empty(), "missing {option}");
            for r in rows {
                assert!(
                    (x(r) - x(labels[0])).abs() <= 1.5,
                    "{option}: {labels:?} {r:?}"
                );
            }
        }
    }
}

#[test]
fn scroll_tracks_stay_clear_of_checks_and_drag_without_committing() {
    use egui::{Event, PointerButton, RawInput};
    let values = BAUD_PRESETS.iter().map(u32::to_string).collect::<Vec<_>>();
    let options = values.iter().map(String::as_str).collect::<Vec<_>>();
    for (baud, left, width, scale) in [
        (true, false, 108., 1.5),
        (true, false, 242., 1.),
        (false, true, 190., 1.25),
        (false, false, 108., 1.5),
    ] {
        let ctx = egui::Context::default();
        crate::load_system_fonts_with_terminal_cjk(&ctx, "");
        let palette = Palette52::default();
        palette.apply_to_ctx(&ctx);
        let mut rate = BaudComboBoxState::default();
        rate.open();
        let mut index = options.iter().position(|&s| s == "115200").unwrap();
        let mut time = 0.;
        let mut frame = |events| {
            time += 0.1;
            let mut input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(520., 540.))),
                time: Some(time),
                events,
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(scale);
            let mut out = ctx.run_ui(input, |ui| {
                if baud {
                    assert_eq!(
                        inline_baud_combo(ui, &palette, "test", &mut rate, width),
                        None
                    );
                    assert!(rate.is_open);
                } else {
                    let id = ui.make_persistent_id("test").with("styled_combo_open");
                    ui.data_mut(|d| {
                        d.get_temp_mut_or_insert_with(id, || true);
                    });
                    assert!(!styled_combo(
                        ui,
                        &palette,
                        "test",
                        options[index],
                        "",
                        &options,
                        &mut index,
                        width,
                        28.,
                        left
                    ));
                    assert_eq!(ui.data(|d| d.get_temp::<bool>(id)), Some(true));
                }
            });
            out.textures_delta.clear();
            out
        };
        for _ in 0..6 {
            frame(vec![]);
        }
        let before = frame(vec![]);
        let panel = menu_panel(&before).unwrap();
        let selection = visible_labels(&before, "115200")[1];
        let pos = Pos2::new(panel.right() - 8., selection.center().y);
        for _ in 0..4 {
            frame(vec![Event::PointerMoved(pos)]);
        }
        let hovered = frame(vec![]);
        let track = hovered
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Rect(r) if r.rect.contains(pos) && r.rect.width() <= 6. => Some(r.rect),
                _ => None,
            })
            .expect("visible scrollbar under pointer");
        let highlight = hovered
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Rect(r)
                    if r.rect.contains(selection.center()) && r.corner_radius.nw == 7 =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("selected row");
        let check = hovered
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Mesh(m)
                    if (m.calc_bounds().center().y - selection.center().y).abs() < 2. =>
                {
                    Some(m.calc_bounds())
                }
                _ => None,
            })
            .expect("checkmark");
        assert!(selection.right() < check.left() && check.right() <= highlight.right() + 0.5);
        assert!(
            highlight.right() + 2. <= track.left(),
            "{highlight:?} {track:?}"
        );
        assert_eq!(visible_labels(&hovered, "115200")[1], selection);
        let mouse = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Default::default(),
        };
        let target = pos + vec2(0., 45.);
        frame(vec![mouse(pos, true)]);
        frame(vec![Event::PointerMoved(target)]);
        frame(vec![mouse(target, false)]);
        let scrolled = frame(vec![]);
        assert!(visible_labels(&before, "3000000").is_empty());
        assert!(!visible_labels(&scrolled, "3000000").is_empty());
        assert_eq!(options[index], "115200");
        assert_eq!(rate.baud_value, 115200);
    }
}

#[test]
fn baud_popup_alignment_shows_current_rate_on_open_and_fits_the_field() {
    for width in [108., 242.] {
        let mut baud = BaudComboBoxState::default();
        baud.open();
        let output = popup(|ui, p| {
            inline_baud_combo(ui, p, "test", &mut baud, width);
        });
        let labels = visible_labels(&output, "115200");
        assert_eq!(labels.len(), 3, "trigger, selected and custom: {labels:?}");
        let x = labels[0].center().x;
        assert!((labels[1].center().x - x).abs() < 1.5);
        fn panel_rect(shape: &Shape) -> Option<Rect> {
            match shape {
                Shape::Vec(items) => items.iter().find_map(panel_rect),
                Shape::Rect(r)
                    if r.rect.height() > 250. && r.rect.height() < 400. && r.stroke.width == 1. =>
                {
                    Some(r.rect)
                }
                _ => None,
            }
        }
        let panel = output
            .shapes
            .iter()
            .find_map(|s| panel_rect(&s.shape))
            .expect("popup frame");
        assert!(
            (panel.width() - width).abs() <= 1. && (panel.center().x - x).abs() < 1.5,
            "{panel:?} {x}"
        );
        let apply = visible_labels(&output, "应用")[0];
        if width == 108. {
            assert!((labels[2].center().x - x).abs() < 1.5);
            assert!((apply.center().x - x).abs() < 1.5 && apply.top() > labels[2].bottom());
        } else {
            assert!(apply.left() > labels[2].right());
        }
    }
}
