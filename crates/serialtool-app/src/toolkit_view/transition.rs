//! The rail switches vertical pages. A tab strip switches only its horizontal
//! body, keeping the strip outside both the sliding clip and the scroll area.
use egui::{Rect, Ui, UiBuilder, Vec2, vec2};
use serialtool_ui::animate_dual_cross_slide;

const DURATION: f32 = 0.22;

pub(super) fn tabs(
    ui: &mut Ui,
    key: &'static str,
    selected: usize,
    mut draw: impl FnMut(&mut Ui, usize),
) {
    slide(ui, key, selected, Vec2::X, |ui, page| {
        scroll(ui, |ui| draw(ui, page));
    });
}

pub(super) fn scroll(ui: &mut Ui, draw: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            draw(ui);
        });
}

pub(super) fn slide(
    ui: &mut Ui,
    key: &'static str,
    selected: usize,
    axis: Vec2,
    mut draw: impl FnMut(&mut Ui, usize),
) {
    let id = ui.make_persistent_id(key);
    let size = ui.available_size().max(Vec2::splat(1.));
    let viewport = Rect::from_min_size(ui.available_rect_before_wrap().min, size);
    let motion = animate_dual_cross_slide(
        ui.ctx(),
        id,
        selected,
        1.,
        1.,
        DURATION,
        DURATION,
        DURATION,
        DURATION,
    );

    // Use one moving seam for both pages. Normalized travel stays valid during
    // resize and the two text layers can never be painted on top of each other.
    // Short cards travel only their own height. When navigating back to a
    // previously unseen upper page, measure it just outside the viewport on
    // the first (zero-progress) frame. Store geometry, never drafts.
    let vertical = axis == Vec2::Y;
    let height_id = |page| id.with(("height", page));
    let upper = motion.outgoing.map(|(old, _, _)| old.min(selected));
    let height = upper
        .filter(|_| vertical)
        .and_then(|page| ui.data(|d| d.get_temp::<f32>(height_id(page))))
        .unwrap_or(size.y)
        .min(size.y);
    let stride = axis * (if vertical { height + 10. } else { size.x + 10. });
    let mut used = 0_f32;
    let mut paint = |page: usize, position: f32| {
        let rect = viewport.translate(stride * position);
        let mut clip = rect.intersect(viewport).intersect(ui.clip_rect());
        if vertical && upper == Some(page) {
            clip.max.y = clip.max.y.min(rect.top() + height);
        }
        let measure = vertical && upper == Some(page) && page == selected;
        if !clip.is_positive() && !measure {
            return;
        }
        // Explicit IDs keep focus and scroll offsets independent of paint order.
        let mut child = ui.new_child(UiBuilder::new().scope_id(id.with(page)).max_rect(rect));
        if !clip.is_positive() {
            child.set_invisible();
        } else {
            child.set_clip_rect(clip);
        }
        if page != selected && child.is_visible() {
            child.disable();
            child.set_opacity(ui.opacity());
        }
        // A short upper page leaves the lower one inside the viewport even at
        // the end of its travel. Ease it in and out instead of popping it in.
        if vertical && height < size.y && upper.is_some_and(|i| page > i) {
            let opacity = (2. * (1. - position.abs())).clamp(0., 1.);
            if opacity == 0. {
                child.set_invisible();
            } else {
                child.multiply_opacity(opacity);
            }
        }
        draw(&mut child, page);
        let h = child.min_size().y.min(size.y);
        if vertical {
            ui.data_mut(|d| d.insert_temp(height_id(page), h));
        }
        used = used.max(h);
    };
    if let Some((previous, _, _)) = motion.outgoing {
        let direction = if selected > previous { 1. } else { -1. };
        paint(previous, motion.in_x - direction);
    }
    paint(selected, motion.in_x);
    ui.advance_cursor_after_rect(Rect::from_min_size(viewport.min, vec2(size.x, used)));
}
