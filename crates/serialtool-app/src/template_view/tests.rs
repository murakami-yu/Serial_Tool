use super::*;
use egui::{Context, Event, FullOutput, RawInput, Rect, Shape, Vec2};

struct Studio {
    ctx: Context,
    palette: Palette52,
    templates: Vec<FrameTemplate>,
    state: TemplateStudioState,
    time: f64,
}

impl Studio {
    fn new(scale: f32) -> Self {
        let ctx = Context::default();
        serialtool_ui::load_system_fonts_with_terminal_cjk(&ctx, "");
        let palette = Palette52::default();
        palette.apply_to_ctx(&ctx);
        ctx.set_pixels_per_point(scale);
        let mut tpl = FrameTemplate {
            name: "Long".into(),
            framing_mode: "fixed".into(),
            sample_hex: "AA 55\n".repeat(80),
            footer: "0D 0A".into(),
            ..Default::default()
        };
        let fixed = |label: String| FrameField {
            kind: "fixed".into(),
            label,
            size: 1,
            ..Default::default()
        };
        tpl.fields
            .push(fixed("Long field\nwith a second line".into()));
        tpl.fields
            .extend((0..12).map(|i| fixed(format!("part{i}"))));
        tpl.fields.push(FrameField {
            label: "Data".into(),
            data_fixed_size: 24,
            sub_fields: (0..12)
                .map(|n| PayloadSubField {
                    name: format!("channel{n}"),
                    offset: n * 2,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
        tpl.fields.push(fixed("Last".into()));
        Self {
            ctx,
            palette,
            templates: vec![tpl, FrameTemplate::default_presets().remove(0)],
            state: TemplateStudioState::default(),
            time: 0.,
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        self.time += 0.05;
        let input = RawInput {
            time: Some(self.time),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 580.))),
            events,
            ..Default::default()
        };
        let mut output = self.ctx.run_ui(input, |ui| {
            draw_template_studio_view(ui, &self.palette, &mut self.templates, &mut self.state);
        });
        output.textures_delta.clear();
        output
    }

    fn settle(&mut self) -> FullOutput {
        for _ in 0..10 {
            self.frame(vec![]);
        }
        self.frame(vec![])
    }

    fn wheel(&mut self, pos: Pos2, delta: Vec2) -> FullOutput {
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Trackpad,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        self.settle()
    }

    fn gesture(&mut self, start: Pos2, end: Pos2) -> FullOutput {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        // Fast motion before the press must not be counted as dragging the preview.
        self.frame(vec![Event::PointerMoved(start), button(start, true)]);
        if end != start {
            self.frame(vec![Event::PointerMoved(end)]);
        }
        self.frame(vec![button(end, false)]);
        self.settle()
    }
}

#[track_caller]
fn label(output: &FullOutput, text: &str) -> Rect {
    output
        .shapes
        .iter()
        .find_map(|shape| {
            if let Shape::Text(t) = &shape.shape
                && t.galley.text() == text
                && !t.galley.elided
                && shape
                    .clip_rect
                    .expand(1.)
                    .contains_rect(t.visual_bounding_rect())
            {
                return Some(t.visual_bounding_rect());
            }
            None
        })
        .unwrap_or_else(|| panic!("missing or clipped {text}"))
}

#[test]
fn pinned_preview_routes_wheel_and_jump_to_the_exact_row() {
    let mut studio = Studio::new(1.5);
    let first = studio.settle();
    let header = label(&first, "帧头");
    label(&first, "帧长上限（字节）");
    let fields = label(&first, "帧字段");
    let long = label(&first, "Long field with a second line");
    assert!((long.center().y - header.center().y).abs() < 3.);
    let down = studio.wheel(fields.center(), vec2(0., -110.));
    assert_eq!(label(&down, "帧头"), header);
    let after = label(&down, "帧字段");
    assert!(after.top() < fields.top() - 80.);
    let right = studio.wheel(long.center(), vec2(-6000., 0.));
    assert_eq!(label(&right, "帧字段"), after);
    let footer = label(&right, "帧尾");
    label(&right, "尾-4 字节"); // CRC16 precedes the two-byte footer.
    label(&right, "尾-2 字节");
    assert_eq!(header.center().y, footer.center().y);
    let mut current = right;
    for (block, target, row) in [
        ("Last", AnatomyTarget::Field(14), "固定常量"),
        ("channel11", AnatomyTarget::SubField(13, 11), "#12"),
        ("CRC16-Modbus", AnatomyTarget::Checksum, "校验规则"),
        ("帧尾", AnatomyTarget::Boundary, "协议名称"),
    ] {
        let pos = label(&current, block).center();
        current = studio.gesture(pos, pos);
        assert_eq!(studio.state.focused_target, target);
        assert_eq!(studio.state.scroll_to_target, None);
        assert_eq!(label(&current, "帧尾"), footer);
        let editor_row = label(&current, row);
        assert!(editor_row.top() > label(&current, "示例帧").bottom() + 12.);
        assert!(editor_row.bottom() < label(&current, "保存并返回").top() - 25.);
    }
}

#[test]
fn drag_scrollbar_and_switch_template_without_stale_offsets() {
    let mut studio = Studio::new(1.25);
    studio.templates[1].name = "Modbus".into();
    let start = studio.settle();
    let pos = label(&start, "Long field with a second line").center();
    let dragged = studio.gesture(pos, pos - vec2(72., 0.));
    assert_eq!(studio.state.focused_target, AnatomyTarget::None);
    let moved = label(&dragged, "Long field with a second line").center();
    assert!(moved.x < pos.x - 66.);
    let handle = dragged
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Rect(r)
                if r.fill == studio.palette.color32(idx::MUTED)
                    && r.rect.width() > 50.
                    && (r.rect.height() - 6.).abs() < 1.
                    && (r.rect.center().y - pos.y - 38.).abs() < 3. =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("visible preview scrollbar");
    let end = studio.gesture(handle.center(), handle.center() + vec2(900., 0.));
    let last = label(&end, "帧尾");
    assert!(last.right() < 960.);
    assert_eq!(studio.state.focused_target, AnatomyTarget::None);
    let pos = label(&end, "Last").center();
    let end = studio.gesture(pos, pos);
    assert_eq!(studio.state.focused_target, AnatomyTarget::Field(14));
    let switch = label(&end, &studio.templates[1].name).center();
    let next = studio.gesture(switch, switch);
    assert_eq!(studio.state.selected_idx, 1);
    assert_eq!(studio.state.focused_target, AnatomyTarget::None);
    label(&next, "帧头");
    label(&next, "协议名称");
    let cmd = label(&next, "功能码").center();
    studio.gesture(cmd, cmd);
    assert_eq!(studio.state.focused_target, AnatomyTarget::Field(0));
    studio.templates.clear();
    label(&studio.settle(), "暂无协议模板");
    assert_eq!(studio.state.focused_target, AnatomyTarget::None);
}

#[test]
fn sample_and_diagram_scroll_separately_and_recover_after_removing_fields() {
    let mut studio = Studio::new(1.);
    let sample = |out: &FullOutput| {
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text().starts_with("AA 55 AA 55") => {
                    assert_eq!(t.galley.rows.len(), 1);
                    assert!(!t.galley.elided);
                    Some((t.visual_bounding_rect(), s.clip_rect))
                }
                _ => None,
            })
            .expect("single-line HEX sample")
    };
    let start = studio.settle();
    let (ink, clip) = sample(&start);
    assert!(ink.width() > clip.width() * 2.);
    let before = label(&start, "帧头");
    let tail = studio.wheel(ink.intersect(clip).center(), vec2(0., -6000.));
    assert_eq!(label(&tail, "帧头"), before);
    assert!(sample(&tail).0.right() <= clip.right() + 1.);
    let right = studio.wheel(before.center(), vec2(0., -6000.));
    assert_eq!(label(&right, "帧尾").center().y, before.center().y);
    assert_eq!(sample(&right), sample(&tail));
    assert_eq!(label(&right, "帧字段"), label(&start, "帧字段"));
    studio.templates[0].fields.clear();
    let empty = studio.settle();
    assert_eq!(label(&empty, "帧头"), before);
    let add = label(&empty, "添加段").center();
    let added = studio.gesture(add, add);
    assert_eq!(studio.templates[0].fields.len(), 1);
    assert!((label(&added, "载荷数据").center().y - before.center().y).abs() < 2.);
}
