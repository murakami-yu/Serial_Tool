use std::ops::Range;

use egui::{FontId, Painter, Pos2, Rect, Vec2, vec2};
use serialtool_ui::{Palette52, idx};

/// Local composition only. Keep the insertion cell stable across remote output,
/// but recompute its pixel position after zoom or a window resize.
pub(super) struct Preedit {
    pub text: String,
    pub active: Option<Range<usize>>,
    pub cell: (usize, usize),
}

impl Preedit {
    pub fn delete_surrounding(&mut self, before: usize, after: usize) {
        let len = self.text.chars().count();
        let caret = self.active.as_ref().map_or(len, |r| r.end.min(len));
        let start = caret.saturating_sub(before);
        let end = caret.saturating_add(after).min(len);
        let byte = |i| {
            self.text
                .char_indices()
                .nth(i)
                .map_or(self.text.len(), |(n, _)| n)
        };
        self.text.replace_range(byte(start)..byte(end), "");
        self.active = Some(start..start);
    }

    /// Return the anchor for the native candidate list, not the moving caret.
    pub fn paint(
        &self,
        painter: &Painter,
        palette: &Palette52,
        font: FontId,
        grid: Rect,
        cell: Vec2,
    ) -> Rect {
        let fg = palette.color32(idx::TERM_TEXT);
        let bg = palette.color32(idx::TERM_CONTENT_BG).to_opaque();
        let accent = palette.color32(idx::ACCENT).to_opaque();
        let line = accent.lerp_to_gamma(fg.to_opaque(), 0.35);
        let galley = painter.layout_no_wrap(self.text.clone(), font, fg);
        let row = &galley.rows[0];
        let x = |i: usize| row.x_offset(i.min(row.glyphs.len()).into());
        let caret = self.active.as_ref().map_or(row.size.x, |r| x(r.end));
        let pixel = 1.0 / painter.ctx().pixels_per_point();
        let width = (row.size.x + pixel).min(grid.width());
        let mut pos = grid.min + vec2(self.cell.0 as f32 * cell.x, self.cell.1 as f32 * cell.y);
        pos.y = pos.y.min(grid.bottom() - cell.y);
        if pos.x + width > grid.right() {
            // Keep the composition together, away from the existing command.
            pos.x = grid.left();
            pos.y += if pos.y + 2.0 * cell.y <= grid.bottom() + 0.01 {
                cell.y
            } else {
                -cell.y
            };
        }

        // For compositions wider than the entire terminal, keep the editing
        // caret visible and clip the preview, leaving the PTY grid untouched.
        let area = Rect::from_min_size(pos, vec2(width, cell.y));
        let painter = painter.with_clip_rect(area);
        let origin = pos - vec2((caret + pixel - width).max(0.0), 0.0);
        painter.rect_filled(area, 0.0, bg.lerp_to_gamma(accent, 0.12));
        if let Some(range) = &self.active
            && range.start != range.end
        {
            painter.rect_filled(
                Rect::from_two_pos(
                    origin + vec2(x(range.start), 0.0),
                    origin + vec2(x(range.end), cell.y),
                ),
                0.0,
                bg.lerp_to_gamma(accent, 0.32),
            );
        }
        painter.galley(origin, galley, fg);
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(pos.x, area.bottom() - pixel), area.max),
            0.0,
            line,
        );
        painter.rect_filled(
            Rect::from_min_size(
                origin + vec2(caret, pixel),
                vec2(pixel, cell.y - 2.0 * pixel),
            ),
            0.0,
            fg,
        );
        Rect::from_min_size(pos, cell)
    }
}
