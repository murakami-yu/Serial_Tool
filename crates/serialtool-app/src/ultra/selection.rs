//! Selection in the virtualized log. Positions count characters in a logical
//! record (one space between columns), independent of visual line breaks.
use super::*;
use std::{ops::Range, sync::Arc};

type RecordKey = (Instant, usize, u64);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Cursor {
    key: RecordKey,
    offset: usize,
}

#[derive(Clone, Copy)]
pub(super) struct Selection {
    pub start: Cursor,
    pub end: Cursor,
}

impl Selection {
    fn range(self, key: RecordKey) -> Option<Range<usize>> {
        let (a, b) = (self.start.min(self.end), self.start.max(self.end));
        if key < a.key || key > b.key || a == b {
            return None;
        }
        let start = if a.key == key { a.offset } else { 0 };
        let end = if b.key == key { b.offset } else { usize::MAX };
        Some(start..end)
    }
}

type Cell = (Pos2, Arc<egui::Galley>);

pub(super) struct Cells {
    pub time: Option<Cell>,
    pub name: Option<Cell>,
    pub arrow: Cell,
    pub body: Cell,
}

impl Cells {
    pub fn cursor(&self, key: RecordKey, pos: Pos2) -> Cursor {
        let mut offset = 0;
        let (body, galley) = &self.body;
        let continuation = galley
            .rows
            .get(1)
            .is_some_and(|row| pos.y >= body.y + row.min_y());
        for (at, cell) in self.time.iter().chain(&self.name).chain([&self.arrow]) {
            if !continuation && pos.x < at.x + cell.size().x + 3. {
                offset += cell.cursor_from_pos(pos - *at).index.0;
                return Cursor { key, offset };
            }
            offset += cell.text().chars().count() + 1;
        }
        offset += galley.cursor_from_pos(pos - *body).index.0;
        Cursor { key, offset }
    }

    // The prefix columns have different font metrics. Use only their x
    // coordinates and paint one continuous band on the payload's first row.
    fn highlight(&self, ui: &Ui, range: Range<usize>, color: egui::Color32) {
        let mut base = 0;
        let (mut left, mut right) = (None, None);
        for (pos, cell) in self.time.iter().chain(&self.name).chain([&self.arrow]) {
            let end = base + cell.text().chars().count();
            let x = |i: usize| pos.x + cell.rows[0].x_offset((i - base).into());
            if (base..=end).contains(&range.start) {
                left = Some(x(range.start));
            }
            if (base..=end).contains(&range.end) {
                right = Some(x(range.end));
            }
            base = end + 1;
        }
        let (pos, body) = &self.body;
        for (i, row) in body.rows.iter().enumerate() {
            let rect = row.rect().translate(pos.to_vec2());
            let x = |at: usize| rect.left() + row.x_offset(at.saturating_sub(base).into());
            let x0 = left.take().unwrap_or_else(|| x(range.start));
            let mut x1 = right.take().unwrap_or_else(|| x(range.end));
            let end = base + row.char_count_including_newline().0;
            if row.ends_with_newline && range.start < end && range.end >= end {
                x1 += row.height() * 0.4;
            }
            if x1 > x0 {
                let top = rect.top() - if i == 0 { 1.5 } else { 0. };
                let bottom = rect.bottom() + if i + 1 == body.rows.len() { 1.5 } else { 0. };
                let band = Rect::from_min_max(pos2(x0 - 1., top), pos2(x1 + 1., bottom));
                ui.painter().rect_filled(band, 2., color);
            }
            if range.end <= end {
                break;
            }
            base = end;
        }
    }

    pub fn paint(
        self,
        ui: &Ui,
        key: RecordKey,
        selection: Option<Selection>,
        all: bool,
        p: &Palette52,
    ) {
        let range = if all {
            Some(0..usize::MAX)
        } else {
            selection.and_then(|s| s.range(key))
        };
        if let Some(range) = range {
            self.highlight(ui, range, p.color32(idx::SELECTED));
        }
        for (at, cell) in self
            .time
            .into_iter()
            .chain(self.name)
            .chain([self.arrow, self.body])
        {
            ui.painter().galley(at, cell, p.color32(idx::TEXT));
        }
    }
}

pub(super) fn timestamp(r: &RxRecord, short: bool) -> &str {
    if short && let Some(t) = r.timestamp_str.get(3..) {
        t
    } else {
        &r.timestamp_str
    }
}

pub(super) fn copy_text<'a>(
    events: &[(usize, &RxRecord)],
    source: impl Fn(usize) -> &'a DeviceSession,
    merged: bool,
    short_time: bool,
    selection: Option<Selection>,
) -> String {
    let mut text = String::new();
    let mut line = String::new();
    let mut first = true;
    for &(slot, r) in events {
        let range = if let Some(s) = selection {
            let Some(range) = s.range((r.captured, slot, r.id)) else {
                continue;
            };
            range
        } else {
            0..usize::MAX
        };
        let d = source(slot);
        if !first {
            text.push('\n');
        }
        first = false;
        line.clear();
        if d.debug.rx_model.show_timestamp {
            line.push_str(timestamp(r, short_time));
            line.push(' ');
        }
        if merged {
            line.push_str(&d.display_name());
            line.push(' ');
        }
        line.push_str(direction(r.kind).0);
        line.push(' ');
        line.push_str(record_text(d, r).trim_end_matches(['\r', '\n']));
        if range == (0..usize::MAX) {
            text.push_str(&line);
        } else {
            text.extend(line.chars().take(range.end).skip(range.start));
        }
    }
    text
}
