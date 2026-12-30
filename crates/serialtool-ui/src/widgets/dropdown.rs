//! Shared dropdown geometry and reveal. The caller owns selection,
//! dismissal, keyboard focus and the lifetime of the interactive popup.
use std::sync::Arc;

use egui::{
    Context, Frame, Id, LayerId, Rect, Shape, Ui, UiBuilder, cache::FramePublisher,
    epaint::ClippedShape,
};

use crate::anim::{animate_bool_cubic, animations_enabled};

pub(super) fn progress(ctx: &Context, id: Id, open: bool) -> f32 {
    animate_bool_cubic(ctx, id.with("dropdown_reveal"), open, 0.15, 0.15)
}

fn reveal(rect: Rect, amount: f32, above: bool) -> Rect {
    let height = rect.height() * amount;
    if above {
        rect.with_min_y(rect.bottom() - height)
    } else {
        rect.with_max_y(rect.top() + height)
    }
}

// Keep the same inset at the moving edge as at the stationary edge. Once
// only the padding remains, fade out the last sliver of border and shadow.
fn background(frame: Frame, rect: Rect) -> Shape {
    let margin = frame.total_margin();
    let opacity = (rect.height() / (margin.top + margin.bottom).max(10.)).clamp(0., 1.);
    frame.multiply_with_opacity(opacity).paint(rect - margin)
}

fn row_clip(frame: Frame, rect: Rect, above: bool) -> Rect {
    let inner = rect - frame.total_margin();
    if above {
        rect.with_min_y(inner.top())
    } else {
        rect.with_max_y(inner.bottom())
    }
}

// Closing must not run the menu again: selecting a row may already have changed
// the device, replaced the list or opened a dialog. Keep just the last paint
// commands, automatically evicted when the anchor stops being drawn.
type Surfaces = FramePublisher<Id, Arc<Surface>>;

struct Surface {
    layer: LayerId,
    frame: Frame,
    clip: Rect,
    rect: Rect,
    above: bool,
    rows: Vec<ClippedShape>,
}

impl Surface {
    fn paint(&self, ctx: &Context, amount: f32) {
        let rect = reveal(self.rect, amount, self.above);
        let rows = row_clip(self.frame, rect, self.above);
        ctx.graphics_mut(|g| {
            let list = g.entry(self.layer);
            list.add(self.clip, background(self.frame, rect));
            for row in &self.rows {
                let clip = row.clip_rect.intersect(rows);
                if clip.is_positive() {
                    list.add(clip, row.shape.clone());
                }
            }
        });
    }
}

/// Start once per anchor, including closed frames. Only call the popup's own
/// show function while it is logically open.
pub struct Dropdown {
    id: Id,
    pub(super) amount: f32,
}

impl Dropdown {
    /// Leave the full hover/drag width clear from the first frame, even while the
    /// floating scrollbar is transparent. Short menus keep their entire width.
    pub fn scroll_gutter(ui: &Ui, content_height: f32, max_height: f32) -> f32 {
        if content_height <= max_height {
            return 0.;
        }
        let bar = ui.spacing().scroll;
        let track = bar.bar_width.max(bar.floating_width) + bar.bar_outer_margin;
        bar.allocated_width().max(track + 3.)
    }

    /// Inline lists move the following controls as they open. Keep them in their
    /// parent's scrolling layout, with no separate window or cached screen position.
    pub(crate) fn inline(ui: &mut Ui, id: Id, open: bool, body: impl FnOnce(&mut Ui)) {
        let amount = progress(ui.ctx(), id, open);
        if !open && amount == 0. {
            return;
        }
        let mut child = ui.new_child(UiBuilder::new().id_salt(id));
        if !open {
            child.disable();
            child.set_opacity(ui.opacity());
        }
        if amount < 1. {
            let height = child.response().rect.height().max(0.) * amount;
            child.shrink_clip_rect(Rect::EVERYTHING.with_max_y(child.max_rect().top() + height));
        }
        body(&mut child);
        ui.advance_cursor_after_rect(reveal(child.min_rect(), amount, false));
    }

    pub(super) fn menu_open(anchor: &egui::Response) -> bool {
        // Popup::menu processes the click after its anchor has been painted.
        let id = egui::Popup::default_response_id(anchor);
        egui::Popup::is_id_open(&anchor.ctx, id) ^ anchor.clicked()
    }

    pub fn menu(anchor: &egui::Response) -> Self {
        Self::begin(
            &anchor.ctx,
            egui::Popup::default_response_id(anchor),
            Self::menu_open(anchor),
        )
    }

    pub fn begin(ctx: &Context, id: Id, open: bool) -> Self {
        let amount = progress(ctx, id, open);
        if !open && amount > 0. {
            Self::replay(ctx, id, amount);
        }
        Self { id, amount }
    }

    fn replay(ctx: &Context, id: Id, amount: f32) {
        let surface = ctx.memory_mut(|m| {
            let cache = m.caches.cache::<Surfaces>();
            let last = cache.get(&id)?.clone();
            cache.set(id, last.clone());
            Some(last)
        });
        if let Some(surface) = surface {
            surface.paint(ctx, amount);
        }
    }

    pub fn show_area(
        self,
        ctx: &Context,
        pos: egui::Pos2,
        above: bool,
        frame: Frame,
        body: impl FnOnce(&mut Ui),
    ) -> egui::InnerResponse<()> {
        egui::Area::new(self.id)
            .order(egui::Order::Foreground)
            .fade_in(false)
            .pivot(if above {
                egui::Align2::LEFT_BOTTOM
            } else {
                egui::Align2::LEFT_TOP
            })
            .fixed_pos(pos)
            .show(ctx, self.frame(frame, above, body))
    }

    /// Adapt an Area or a Popup with a transparent outer frame. The full list
    /// always gets room to lay out, even when the visible area is still tiny.
    pub fn frame(
        self,
        frame: Frame,
        above: bool,
        body: impl FnOnce(&mut Ui),
    ) -> impl FnOnce(&mut Ui) {
        move |ui| {
            let sizing = ui.is_sizing_pass();
            if self.amount == 0. {
                ui.set_invisible();
            } else {
                // Replace egui's native fade so labels never show through the list.
                ui.set_opacity(1.);
            }
            let bg = ui.painter().add(Shape::Noop);
            let margin = frame.total_margin();
            let mut bounds = ui.available_rect_before_wrap() - margin;
            bounds.max.y = bounds.top() + ui.ctx().viewport_rect().height();
            let mut content =
                ui.new_child(UiBuilder::new().id_salt("dropdown_body").max_rect(bounds));
            if self.amount < 1. && !sizing {
                let previous = content.response().rect;
                // On a reversal the previous frame had paint commands but no widgets.
                let height = if previous.is_positive() {
                    previous.height() + margin.top + margin.bottom
                } else {
                    ui.memory_mut(|m| {
                        m.caches
                            .cache::<Surfaces>()
                            .get(&self.id)
                            .map_or(0., |s| s.rect.height())
                    })
                };
                let full = frame.outer_rect(bounds);
                let visible = reveal(full.with_max_y(full.top() + height), self.amount, above);
                content.shrink_clip_rect(row_clip(frame, visible, above));
            }
            body(&mut content);
            let rect = frame.outer_rect(content.min_rect());
            let visible = reveal(rect, self.amount, above);
            ui.advance_cursor_after_rect(if above { rect } else { visible });
            if sizing {
                // A quick reversal may force egui to measure the popup again.
                if self.amount > 0. {
                    Self::replay(ui.ctx(), self.id, self.amount);
                }
            } else if self.amount > 0. {
                ui.painter().set(bg, background(frame, visible));
                if animations_enabled(ui.ctx()) {
                    let rows = ui.ctx().graphics(|g| {
                        g.get(ui.layer_id())
                            .into_iter()
                            .flat_map(|list| list.all_entries().skip(bg.0 + 1))
                            .filter(|row| {
                                row.clip_rect.intersects(visible)
                                    && row.shape.visual_bounding_rect().intersects(visible)
                            })
                            .cloned()
                            .collect()
                    });
                    let surface = Surface {
                        layer: ui.layer_id(),
                        frame,
                        clip: ui.clip_rect(),
                        rect,
                        above,
                        rows,
                    };
                    ui.memory_mut(|m| m.caches.cache::<Surfaces>().set(self.id, Arc::new(surface)));
                }
            }
        }
    }
}
