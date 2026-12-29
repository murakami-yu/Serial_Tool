//! Character selection in the debugger's virtualized, horizontally scrollable receive log.

use super::RxVisualRow;
use egui::text::{CCursor, CCursorRange};
use egui::{Galley, Pos2, Visuals, text_selection::visuals::paint_text_selection};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Position {
    row: usize,
    column: usize,
}

#[derive(Default)]
pub(super) struct RxSelection {
    anchor: Option<Position>,
    end: Option<Position>,
}

impl RxSelection {
    pub fn active(&self) -> bool {
        self.anchor.is_some()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Only the two endpoints need hit testing. Let the actual glyph layout resolve
    /// tabs, wide characters, timestamps and separators between parsed HEX fields.
    pub fn update(
        &mut self,
        origin: Option<Pos2>,
        pointer: Pos2,
        top: f32,
        stride: f32,
        rows: &[RxVisualRow],
        layout: impl Fn(&RxVisualRow) -> (f32, Arc<Galley>),
    ) {
        if rows.is_empty() {
            return;
        }
        let hit = |pos: Pos2| {
            let y = (pos.y - top) / stride;
            let row = (y.floor() as usize).min(rows.len() - 1);
            let column = if y < 0.0 {
                0
            } else if y >= rows.len() as f32 {
                rows[row].full_text.chars().count()
            } else {
                let (left, galley) = layout(&rows[row]);
                galley
                    .cursor_from_pos(egui::vec2(pos.x - left, 0.))
                    .index
                    .into()
            };
            Position { row, column }
        };
        if let Some(start) = origin {
            self.anchor = Some(hit(start));
        }
        self.end = Some(hit(pointer));
    }

    fn bounds(&self) -> Option<(Position, Position)> {
        let (a, b) = (self.anchor?, self.end?);
        Some((a.min(b), a.max(b)))
    }

    pub fn text(&self, rows: &[RxVisualRow]) -> Option<String> {
        let (start, end) = self.bounds()?;
        let mut text = String::new();
        for (i, row) in rows.get(start.row..=end.row)?.iter().enumerate() {
            if i != 0 {
                text.push('\n');
            }
            let from = if i == 0 { start.column } else { 0 };
            let to = if start.row + i == end.row {
                end.column
            } else {
                usize::MAX
            };
            text.extend(row.full_text.chars().take(to).skip(from));
        }
        (!text.is_empty()).then_some(text)
    }

    pub fn paint(&self, row: usize, all: bool, galley: &mut Arc<Galley>, visuals: &Visuals) {
        let range = if all {
            CCursorRange::select_all_str(galley.text())
        } else if let Some((start, end)) = self.bounds()
            && (start.row..=end.row).contains(&row)
        {
            let left = if row == start.row { start.column } else { 0 };
            let right = if row == end.row {
                end.column
            } else {
                galley.text().chars().count()
            };
            CCursorRange::two(CCursor::new(left), CCursor::new(right))
        } else {
            return;
        };
        paint_text_selection(galley, visuals, &range, None);
    }
}
