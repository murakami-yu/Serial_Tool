//! Geometry of the main debugger log. Soft wrapping never changes a logical row
//! or its character offsets. Selection, search and painting all use this layout.
use super::{CONTINUATION_INDENT_TEMPLATE, RxLineKind, RxVisualRow, TextSpan};
use egui::{
    Color32, FontId, Galley, Painter, Pos2, Rect, TextFormat, Ui, pos2, text::LayoutJob, vec2,
};
use serialtool_ui::{Palette52, idx};
use std::{collections::HashMap, ops::Range, sync::Arc};

const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 2.0;

/// Keep heights, not glyph meshes, for off-screen records. The receive ring can
/// roll over or be filtered without invalidating every unchanged measurement.
#[derive(Default)]
pub(super) struct HeightCache {
    metrics: [f32; 5],
    heights: HashMap<u64, f32>,
}

pub(super) struct RxLayout<'a> {
    rows: &'a [RxVisualRow],
    palette: &'a Palette52,
    painter: Painter,
    font: FontId,
    width: f32,
    indent: [f32; 2],
    gap: f32,
    // Prefix sum. The last entry is the bottom plus one trailing gap.
    tops: Vec<f32>,
}

impl<'a> RxLayout<'a> {
    pub fn new(
        ui: &Ui,
        rows: &'a [RxVisualRow],
        palette: &'a Palette52,
        cache: &mut HeightCache,
    ) -> Self {
        // Reserve the scrollbar even before it appears to avoid reflow on hover.
        let width =
            (ui.available_width() - ui.spacing().scroll.allocated_width() - 2. * PAD_X).max(1.);
        let font = FontId::monospace(palette.effective_font_size());
        let painter = ui.painter().clone();
        let indent = ["← ", CONTINUATION_INDENT_TEMPLATE].map(|prefix| {
            let w = painter
                .layout_no_wrap(prefix.to_owned(), font.clone(), Color32::WHITE)
                .size()
                .x;
            // On a very narrow card, leave the entire next line for the payload.
            if w + 4. * font.size <= width { w } else { 0. }
        });
        let metrics = [
            width,
            font.size,
            ui.ctx().pixels_per_point(),
            indent[0],
            indent[1],
        ];
        if cache.metrics != metrics || cache.heights.len() > 2 * rows.len() + 32 {
            cache.heights.clear();
            cache.metrics = metrics;
        }
        let min_height = (font.size + 7.).max(20.);
        let mut layout = Self {
            rows,
            palette,
            painter,
            font,
            width,
            indent,
            gap: ui.spacing().item_spacing.y,
            tops: Vec::with_capacity(rows.len() + 1),
        };
        let mut y = 0.;
        layout.tops.push(y);
        for row in rows {
            let key = egui::util::hash((
                &row.full_text,
                row.continuation_indent,
                row.timestamp_len,
                row.is_hex_body,
            ));
            let h = cache
                .heights
                .entry(key)
                .or_insert_with(|| (layout.galley(row).size().y + 2. * PAD_Y).max(min_height));
            y += *h + layout.gap;
            layout.tops.push(y);
        }
        layout
    }

    fn left_inset(&self, row: &RxVisualRow) -> f32 {
        row.continuation_indent.map_or(0., |s| {
            self.indent[usize::from(s == CONTINUATION_INDENT_TEMPLATE)]
        })
    }

    pub fn galley(&self, row: &RxVisualRow) -> Arc<Galley> {
        let mut job = build_rx_row_layout_job(row, self.palette, &self.font);
        job.wrap.max_width = (self.width - self.left_inset(row)).max(1.);
        // Keep words (including HEX byte pairs) together. egui can still break
        // continuous text if it is wider than the whole available line.
        if row.prefix_len > 0
            && let Some(first) = job.sections.first_mut()
        {
            first.wrap_indent = self.indent[usize::from(row.timestamp_len > 0)];
        }
        self.painter.layout_job(job)
    }

    pub fn height(&self) -> f32 {
        (self.tops[self.rows.len()] - self.gap).max(0.)
    }

    fn index_at(&self, y: f32) -> usize {
        self.tops.partition_point(|&top| top <= y).saturating_sub(1)
    }

    pub fn visible(&self, viewport: Rect) -> Range<usize> {
        self.index_at(viewport.top())..(self.index_at(viewport.bottom()) + 1).min(self.rows.len())
    }

    pub fn rect(&self, origin: Pos2, width: f32, index: usize) -> Rect {
        let height = self.tops[index + 1] - self.tops[index] - self.gap;
        Rect::from_min_size(origin + vec2(0., self.tops[index]), vec2(width, height))
    }

    pub fn text_origin(&self, origin: Pos2, index: usize) -> Pos2 {
        origin
            + vec2(
                PAD_X + self.left_inset(&self.rows[index]),
                self.tops[index] + PAD_Y,
            )
    }

    pub fn hit(&self, origin: Pos2, pos: Pos2) -> Option<(usize, usize)> {
        let last = self.rows.last()?;
        let y = pos.y - origin.y;
        if y < 0. {
            return Some((0, 0));
        }
        if y >= self.height() {
            return Some((self.rows.len() - 1, last.full_text.chars().count()));
        }
        let index = self.index_at(y);
        let galley = self.galley(&self.rows[index]);
        let cursor = galley.cursor_from_pos(pos - self.text_origin(origin, index));
        Some((index, cursor.index.into()))
    }

    pub fn scroll_offset(&self, index: usize, column: usize, viewport_height: f32) -> f32 {
        let bottom = (self.height() - viewport_height).max(0.);
        let Some(row) = self.rows.get(index) else {
            return bottom;
        };
        let caret = self.galley(row).pos_from_cursor(egui::text::CCursor {
            index: column.into(),
            prefer_next_row: true,
        });
        (self.tops[index] + caret.top()).min(bottom)
    }
}

fn build_rx_row_layout_job(row: &RxVisualRow, palette: &Palette52, font_id: &FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    let base_col = match row.kind {
        RxLineKind::Tx => palette.color32(idx::TX),
        RxLineKind::AutoReply => palette.color32(idx::AUTO),
        RxLineKind::System => palette.color32(idx::MUTED),
        RxLineKind::ParsedErr | RxLineKind::ConnectionError => palette.color32(idx::ERR),
        RxLineKind::Rx | RxLineKind::ParsedOk => palette.color32(idx::RX),
    };

    // Avoid copying the entire text to a Vec<char> for a short prefix.
    let split = row
        .full_text
        .char_indices()
        .nth(row.prefix_len)
        .map_or(row.full_text.len(), |(byte, _)| byte);
    let (prefix, body) = row.full_text.split_at(split);
    let mut append = |text: &str, color| {
        if !text.is_empty() {
            job.append(text, 0., TextFormat::simple(font_id.clone(), color));
        }
    };
    let muted = palette.color32(idx::MUTED);
    append(prefix, muted);
    if let Some(ranges) = row.parsed_ranges
        && row.hex_segments.len() >= 2
    {
        // Segment offsets use characters. Only the parsed payload needs the
        // conversion because its field separators can contain wide glyphs.
        let mut rest = body;
        let mut column = row.prefix_len;
        let mut append_to = |end: usize, color| {
            let len = end.saturating_sub(column);
            let byte = rest
                .char_indices()
                .nth(len)
                .map_or(rest.len(), |(byte, _)| byte);
            let (part, tail) = rest.split_at(byte);
            append(part, color);
            rest = tail;
            column = column.max(end);
        };
        for seg in &row.hex_segments {
            append_to(seg.char_start, muted);
            let color = if seg.byte_start >= ranges.cmd_start && seg.byte_end <= ranges.cmd_end {
                palette.color32(idx::CMD)
            } else if seg.byte_start >= ranges.tail_start {
                palette.color32(idx::TAIL)
            } else {
                base_col
            };
            let len = (seg.byte_end - seg.byte_start) * 3;
            append_to(seg.char_start + len.saturating_sub(1), color);
        }
        append(
            rest,
            if row.kind == RxLineKind::ParsedErr {
                palette.color32(idx::ERR)
            } else {
                palette.ok_text_color()
            },
        );
    } else {
        append(body, base_col);
        // An unbroken command should start beside the timestamp, not below it.
        job.wrap.break_anywhere = !row.is_hex_body && !body.contains(char::is_whitespace);
    }
    job
}

/// One rectangle per visual line of a filter/search match, in glyph coordinates.
pub(super) fn span_rects(
    galley: &Galley,
    at: Pos2,
    span: TextSpan,
) -> impl Iterator<Item = Rect> + '_ {
    let mut start = 0;
    let end = span.start + span.length;
    galley.rows.iter().filter_map(move |line| {
        let base = start;
        start += usize::from(line.char_count_including_newline());
        let left = span.start.saturating_sub(base);
        let right = end.saturating_sub(base).min(line.glyphs.len());
        (left < right).then(|| {
            let x = |i: usize| at.x + line.pos.x + line.x_offset(i.into());
            Rect::from_min_max(
                pos2(x(left), at.y + line.min_y()),
                pos2(x(right), at.y + line.max_y()),
            )
        })
    })
}
