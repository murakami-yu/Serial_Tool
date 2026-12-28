//! During a mode switch the device loop stays live. Reuse the two layouts for
//! the duration of the animation, without GPU readback or a second window.
use egui::{
    Color32, Context, Id, Order, Pos2, Rect, Shape, Ui, Vec2, emath::TSTransform,
    epaint::ClippedShape, layers::PaintList, vec2,
};
use serialtool_ui::{Palette52, UltraEffect, idx};
use std::ops::Range;

pub(crate) struct Body {
    rect: Rect,
    start: usize,
    toolbar: Option<(Range<usize>, Rect)>,
}

fn next_shape(ui: &Ui) -> usize {
    ui.ctx()
        .graphics(|g| g.get(ui.layer_id()).map_or(0, |l| l.next_idx().0))
}

impl Body {
    pub(super) fn begin(ui: &Ui) -> Self {
        Self {
            rect: ui.available_rect_before_wrap(),
            start: next_shape(ui),
            toolbar: None,
        }
    }

    // Record the controls separately, including any second row used for docking.
    pub(crate) fn toolbar(&mut self, ui: &mut Ui, draw: impl FnOnce(&mut Ui)) {
        let start = next_shape(ui);
        draw(ui);
        let rect = ui
            .max_rect()
            .expand(12.)
            .with_min_y(self.rect.top())
            .with_max_y(ui.available_rect_before_wrap().top() + 6.)
            .intersect(self.rect);
        self.toolbar = Some((start..next_shape(ui), rect));
    }

    fn capture(self, ui: &Ui, incoming: bool) -> Scene {
        ui.ctx().graphics_mut(|g| {
            let list = g.entry(ui.layer_id());
            let mut scene = Scene::default();
            let end = list.next_idx().0;
            scene.page.reserve(end.saturating_sub(self.start));
            for index in self.start..end {
                list.mutate_shape(egui::layers::ShapeIdx(index), |entry| {
                    // The outgoing page is still being displayed on the click frame.
                    // Move the incoming commands out so we can composite them once.
                    let shape = if incoming {
                        std::mem::replace(&mut entry.shape, Shape::Noop)
                    } else {
                        entry.shape.clone()
                    };
                    if matches!(shape, Shape::Noop | Shape::Clear(_) | Shape::Callback(_)) {
                        return;
                    }
                    let clip = entry.clip_rect.intersect(self.rect);
                    let bounds = entry
                        .transform_after_tessellation
                        .mul_rect(shape.visual_bounding_rect())
                        .intersect(clip);
                    if !bounds.is_positive() {
                        return;
                    }
                    let item = (
                        ClippedShape {
                            clip_rect: clip,
                            shape,
                            transform_after_tessellation: entry.transform_after_tessellation,
                        },
                        bounds,
                    );
                    if let Some((range, rect)) = &self.toolbar
                        && range.contains(&index)
                    {
                        scene
                            .toolbar
                            .get_or_insert_with(|| (*rect, Vec::new()))
                            .1
                            .push(item);
                    } else {
                        scene.page.push(item);
                    }
                });
            }
            scene
        })
    }
}

type Commands = Vec<(ClippedShape, Rect)>;

#[derive(Default)]
struct Scene {
    page: Commands,
    toolbar: Option<(Rect, Commands)>,
}

pub(super) struct ModeTransition {
    effect: UltraEffect,
    entering: bool,
    started: f64,
    last_frame: f64,
    elapsed: f64,
    rect: Rect,
    viewport: Rect,
    dpi: f32,
    outgoing: Scene,
    incoming: Option<Scene>,
    particles: Vec<Particle>,
}

impl ModeTransition {
    pub fn capture(ui: &Ui, body: Body, entering: bool, effect: UltraEffect) -> Option<Self> {
        let ctx = ui.ctx();
        let rect = body.rect;
        let outgoing = body.capture(ui, false);
        if outgoing.page.is_empty() {
            return None;
        }
        let particles = if effect == UltraEffect::Particles {
            Particle::seed(&outgoing.page, rect, entering)
        } else {
            Vec::new()
        };
        ctx.request_repaint();
        let started = ctx.input(|i| i.time);
        Some(Self {
            effect,
            entering,
            started,
            last_frame: started,
            elapsed: 0.,
            rect,
            viewport: ctx.viewport_rect(),
            dpi: ctx.pixels_per_point(),
            outgoing,
            incoming: None,
            particles,
        })
    }

    fn duration(&self) -> f64 {
        match self.effect {
            UltraEffect::Particles => 0.46,
            UltraEffect::Slide => 0.27,
            UltraEffect::Fade => 0.20,
            UltraEffect::Zoom => 0.24,
            UltraEffect::Blinds => 0.31,
        }
    }

    // A cold layout can take several refresh intervals. Limit the visible jump
    // on that frame, but never extend a transition by more than 40 ms overall.
    pub fn advance(&mut self, ctx: &Context) -> bool {
        let now = ctx.input(|i| i.time);
        let dt = (now - self.last_frame).clamp(0., 1. / 60.);
        self.elapsed = (self.elapsed + dt).max(now - self.started - 0.040);
        self.last_frame = now;
        self.dpi == ctx.pixels_per_point()
            && self.viewport == ctx.viewport_rect()
            && self.elapsed < self.duration()
    }

    pub fn can_replay(&self, ui: &Ui) -> bool {
        self.incoming.is_some() && ui.available_rect_before_wrap() == self.rect
    }

    // Fixed timing shared by the title bar and the device controls for all presets.
    pub fn control_slide(&self) -> f32 {
        let p = smooth((self.elapsed / 0.19) as f32);
        if self.entering { p } else { 1. - p }
    }

    pub fn paint(&mut self, ui: &Ui, body: Option<Body>, palette: &Palette52) -> bool {
        let ctx = ui.ctx();
        if body.as_ref().is_some_and(|b| b.rect != self.rect) {
            return false;
        }
        if ctx.will_discard() {
            return true;
        }
        if let Some(body) = body {
            self.incoming = Some(body.capture(ui, true));
        }
        let Some(incoming) = &self.incoming else {
            return false;
        };
        let t = (self.elapsed / self.duration()) as f32;
        let r = self.rect;
        let direction = if self.entering { 1. } else { -1. };
        let eased = smooth(t);
        let slide = self.control_slide();
        let bg = palette.color32(idx::MAIN_BG);
        ctx.graphics_mut(|g| {
            let list = g.entry(ui.layer_id());
            match self.effect {
                UltraEffect::Particles => self.dissolve(list, incoming, palette, t),
                UltraEffect::Slide => {
                    // Align both pages to one shared physical pixel, and cull the hidden part.
                    let edge =
                        (r.width() * if self.entering { 1. - eased } else { eased } * self.dpi)
                            .round()
                            / self.dpi;
                    let parallax = ((edge - r.width()) * 0.22 * self.dpi).round() / self.dpi;
                    let left = (
                        TSTransform::from_translation(vec2(parallax, 0.)),
                        r.with_max_x(r.left() + edge),
                    );
                    let right = (
                        TSTransform::from_translation(vec2(edge, 0.)),
                        r.with_min_x(r.left() + edge),
                    );
                    let (old_transform, old_clip) = if self.entering { left } else { right };
                    let (new_transform, new_clip) = if self.entering { right } else { left };
                    draw_page(list, &incoming.page, new_transform, new_clip);
                    draw_page(list, &self.outgoing.page, old_transform, old_clip);
                }
                UltraEffect::Blinds => {
                    draw_page(list, &incoming.page, TSTransform::IDENTITY, r);
                    const SLATS: usize = 9;
                    for i in 0..SLATS {
                        let order = if self.entering { i } else { SLATS - 1 - i };
                        let delay = 0.29 * order as f32 / (SLATS - 1) as f32;
                        let p = smooth((t - delay) / 0.71);
                        if p >= 1. {
                            continue;
                        }
                        let h = r.height() / SLATS as f32;
                        let y = r.top() + (i as f32 + 0.5) * h;
                        let half = h * (1. - p) * 0.5;
                        let strip = r.with_min_y(y - half).with_max_y(y + half);
                        draw_page(list, &self.outgoing.page, TSTransform::IDENTITY, strip);
                    }
                }
                UltraEffect::Fade | UltraEffect::Zoom => {
                    // Skip the incoming page until the wash begins to clear.
                    if t > 0.19 {
                        draw_page(list, &incoming.page, TSTransform::IDENTITY, r);
                    }
                    let wash = bg.gamma_multiply(1. - smooth((t - 0.19) / 0.81));
                    list.add(r, Shape::rect_filled(r, 0., wash));
                    let scale = if self.effect == UltraEffect::Zoom {
                        1. + direction * 0.065 * eased
                    } else {
                        1.
                    };
                    let transform = TSTransform::new(r.center().to_vec2() * (1. - scale), scale);
                    let opacity = 1. - smooth(t / 0.84);
                    for (entry, _) in &self.outgoing.page {
                        replay(list, entry, transform, r, opacity);
                    }
                }
            }
            // The device row slides out from under the fixed title bar. It is never
            // scaled, dissolved, split into slats or swept with the content.
            let ultra = if self.entering {
                incoming
            } else {
                &self.outgoing
            };
            if let Some((bar, controls)) = &ultra.toolbar
                && slide > 0.
            {
                let y = ((slide - 1.) * bar.height() * self.dpi).round() / self.dpi;
                let shift = TSTransform::from_translation(vec2(0., y));
                let clip = shift.mul_rect(*bar).intersect(r);
                list.add(clip, Shape::rect_filled(clip, 0., bg));
                draw_page(list, controls, shift, clip);
            }
        });
        // Keep input off the moving workspaces, while native caption controls stay active.
        egui::Area::new(Id::unique("mode_transition_input"))
            .order(Order::Foreground)
            .movable(false)
            .fixed_pos(r.min)
            .show(ctx, |ui| {
                ui.allocate_exact_size(r.size(), egui::Sense::click_and_drag());
            });
        ctx.request_repaint();
        true
    }

    fn dissolve(&self, list: &mut PaintList, incoming: &Scene, palette: &Palette52, t: f32) {
        // Use one moving edge for both pages and particle birth times. The soft
        // band hides the seam without washing out the whole workspace at once.
        let r = self.rect;
        let wave = (t - Particle::START) / Particle::TRAVEL;
        let x = r.left() + r.width() * if self.entering { wave } else { 1. - wave };
        let edge = x.clamp(r.left(), r.right());
        let (left, right) = if self.entering {
            (incoming, &self.outgoing)
        } else {
            (&self.outgoing, incoming)
        };
        draw_page(list, &left.page, TSTransform::IDENTITY, r.with_max_x(edge));
        draw_page(list, &right.page, TSTransform::IDENTITY, r.with_min_x(edge));
        let bg = palette.color32(idx::MAIN_BG);
        let feather = r.width() * 0.17;
        for (start, colors) in [
            (x - feather, [Color32::TRANSPARENT, bg]),
            (x, [bg, Color32::TRANSPARENT]),
        ] {
            let band = r.with_min_x(start).with_max_x(start + feather);
            list.add(
                r,
                Shape::gradient_rect(band, egui::Direction::LeftToRight, colors),
            );
        }
        let colors = [palette.color32(idx::ACCENT), palette.color32(idx::MUTED)];
        let mut dots = Vec::with_capacity(self.particles.len() / 2);
        for dot in &self.particles {
            let p = (t - dot.delay) / Particle::LIFETIME;
            if (0.0..1.0).contains(&p) {
                let alpha = smooth(p / 0.24) * (1. - smooth((p - 0.30) / 0.70));
                dots.push(Shape::circle_filled(
                    dot.start + dot.drift * (p * (2. - p)),
                    dot.radius * (1. - 0.58 * p),
                    colors[dot.color].gamma_multiply(0.92 * alpha),
                ));
            }
        }
        list.add(self.rect, Shape::Vec(dots));
    }
}

struct Particle {
    start: Pos2,
    drift: Vec2,
    delay: f32,
    radius: f32,
    color: usize,
}

impl Particle {
    const START: f32 = 0.12;
    const TRAVEL: f32 = 0.68;
    const LIFETIME: f32 = 0.25;

    fn seed(page: &Commands, rect: Rect, entering: bool) -> Vec<Self> {
        let direction = if entering { 1. } else { -1. };
        let mut seed = 0x6d2b79f5_u32;
        let mut rand = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 8) as f32 / 16777216.
        };
        // A sparse monitor may have almost no labels. Seed across the full
        // surface first, then add a bounded burst near the outgoing glyphs.
        let field = (rect.area() / 460.).clamp(900., 3600.) as usize;
        let mut budget = 480;
        let mut dots = Vec::with_capacity(field + budget);
        let mut spawn = |bounds: Rect| {
            let start = bounds.lerp_inside(vec2(rand(), rand()));
            let x = (start.x - rect.left()) / rect.width();
            let wave = if entering { x } else { 1. - x };
            let delay = Self::START + Self::TRAVEL * wave - 0.05 - 0.06 * rand();
            let drift = vec2(direction * (12. + 84. * rand()), (rand() - 0.57) * 116.);
            dots.push(Self {
                start,
                drift,
                delay,
                radius: 1.1 + 2.6 * rand(),
                color: usize::from(rand() >= 0.78),
            });
        };
        for _ in 0..field {
            spawn(rect);
        }
        for (entry, bounds) in page {
            if !matches!(entry.shape, Shape::Text(_)) {
                continue;
            }
            let count = ((bounds.width() / 9.).ceil() as usize)
                .clamp(2, 24)
                .min(budget);
            for _ in 0..count {
                spawn(*bounds);
            }
            budget -= count;
            if budget == 0 {
                break;
            }
        }
        dots
    }
}

fn draw_page(list: &mut PaintList, commands: &Commands, transform: TSTransform, clip: Rect) {
    if !clip.is_positive() {
        return;
    }
    let visible = transform.inverse().mul_rect(clip);
    for (entry, bounds) in commands {
        if bounds.intersects(visible) {
            replay(list, entry, transform, clip, 1.);
        }
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn replay(
    list: &mut PaintList,
    entry: &ClippedShape,
    transform: TSTransform,
    clip: Rect,
    alpha: f32,
) {
    let rect = transform.mul_rect(entry.clip_rect).intersect(clip);
    if alpha <= 0. || !rect.is_positive() {
        return;
    }
    let mut shape = entry.shape.clone();
    // TextShape keeps the laid-out glyph mesh behind an Arc. Changing its
    // opacity directly avoids copying and recoloring each row of every label.
    if let Shape::Text(text) = &mut shape {
        text.opacity_factor *= alpha;
    } else if alpha < 1. {
        egui::epaint::shape_transform::adjust_colors(&mut shape, move |color| {
            if *color != Color32::PLACEHOLDER {
                *color = color.gamma_multiply(alpha);
            }
        });
    }
    let idx = list.add(rect, shape);
    list.mutate_shape(idx, |s| {
        s.transform_after_tessellation = transform * entry.transform_after_tessellation;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, Pos2, RawInput, ViewportCommand, ViewportId, vec2};

    fn frame(ctx: &Context, time: f64, width: f32, f: impl FnMut(&mut Ui)) -> egui::FullOutput {
        let input = RawInput {
            time: Some(time),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 320.))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, f);
        output.textures_delta.clear();
        assert!(
            !output.viewport_output[&ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, ViewportCommand::Screenshot(_)))
        );
        output
    }

    #[test]
    fn all_effects_switch_in_both_directions_without_moving_the_title_bar_or_readback() {
        let palette = Palette52::from_ui_settings(&Default::default());
        for effect in UltraEffect::ALL {
            for entering in [true, false] {
                let ctx = Context::default();
                let mut anim = None;
                let _ = frame(&ctx, 0., 480., |ui| {
                    ui.label("fixed title");
                    let body = Body::begin(ui);
                    ui.painter().rect_filled(body.rect, 0., Color32::RED);
                    // The particle wave has already cleared one edge at this point.
                    ui.painter().text(
                        egui::pos2(body.rect.center().x, body.rect.top() + 14.),
                        egui::Align2::CENTER_CENTER,
                        "outgoing",
                        egui::FontId::proportional(14.),
                        Color32::WHITE,
                    );
                    anim = ModeTransition::capture(ui, body, entering, effect);
                });
                let mut anim = anim.unwrap();
                assert_eq!(anim.outgoing.page.len(), 2);
                let output = frame(&ctx, anim.duration() * 0.4, 480., |ui| {
                    ui.label("fixed title");
                    let body = Body::begin(ui);
                    ui.label("incoming");
                    assert!(anim.advance(ui.ctx()));
                    assert!(anim.paint(ui, Some(body), &palette));
                });
                let mut title_count = 0;
                let mut outgoing_visible = false;
                for s in output.shapes {
                    if let Shape::Text(label) = &s.shape {
                        if label.galley.text() == "fixed title" {
                            title_count += 1;
                            assert_eq!(s.transform_after_tessellation, TSTransform::IDENTITY);
                        }
                        if label.galley.text() == "outgoing" {
                            assert!(anim.rect.contains_rect(s.clip_rect));
                            outgoing_visible = true;
                        }
                    }
                }
                assert_eq!(title_count, 1);
                assert!(outgoing_visible, "{effect:?} entering={entering}");
                for (time, width) in [(0.20, 500.), (0.55, 480.)] {
                    let _ = frame(&ctx, time, width, |ui| {
                        ui.label("fixed title");
                        assert!(!anim.advance(ui.ctx()));
                    });
                }
            }
        }
    }

    #[test]
    fn particles_cross_an_empty_workspace_in_both_directions() {
        let palette = Palette52::from_ui_settings(&Default::default());
        for entering in [true, false] {
            let ctx = Context::default();
            let mut anim = None;
            let _ = frame(&ctx, 0., 960., |ui| {
                let body = Body::begin(ui);
                ui.painter().rect_filled(body.rect, 0., Color32::WHITE);
                anim = ModeTransition::capture(ui, body, entering, UltraEffect::Particles);
            });
            let mut anim = anim.unwrap();
            let mut centers = vec![];
            for time in [0.16, 0.32] {
                let output = frame(&ctx, time, 960., |ui| {
                    assert!(anim.advance(ui.ctx()));
                    let body = (!anim.can_replay(ui)).then(|| {
                        let body = Body::begin(ui);
                        ui.painter().rect_filled(body.rect, 0., Color32::BLACK);
                        body
                    });
                    assert!(anim.paint(ui, body, &palette));
                });
                let mut visible = Vec::new();
                for s in output.shapes {
                    if let Shape::Vec(dots) = s.shape {
                        for dot in dots {
                            if let Shape::Circle(c) = dot
                                && c.fill.a() > 96
                                && anim.rect.contains(c.center)
                            {
                                assert!(anim.rect.contains_rect(s.clip_rect));
                                visible.push(c.center.x);
                            }
                        }
                    }
                }
                assert!(
                    visible.len() > 80,
                    "only {} visible particles",
                    visible.len()
                );
                centers.push(visible.iter().sum::<f32>() / visible.len() as f32);
            }
            let travel = centers[1] - centers[0];
            assert!(if entering {
                travel > 300.
            } else {
                travel < -300.
            });
        }
    }
}
