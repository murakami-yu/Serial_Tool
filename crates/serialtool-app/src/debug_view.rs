//! View 1: 1:1 v1.8.5-faithful `DebugView`:
//! - Left collapsible & reorderable 5-card sidebar (`conn`, `pins`, `rxcfg`, `parse`, `log`)
//!   with real Serial / TCP / SSH switching, `InlineBaudComboBox` live reconfig & rollback,
//!   RTS/DTR/CTS/DSR, encoding/framing, protocol parser, and full `SessionLogger` card.
//! - Center high-throughput virtualized Rx viewer (`ScrollArea::show_rows`) with filter bar
//!   (`仅看匹配 / 高亮全部`), `Ctrl+F` find bar (case/regex/smart cross-`│` HEX), dual-layer
//!   highlight rects, and single-timestamp multi-line continuation indent.
//! - Bottom Tx composer with live `hex::format_input` 2-digit grouping + wavy red underline
//!   diagnostics + `IMEAllowed(false)` in HEX mode + cyclic timer + `SendHistory`.
//! - Right collapsible drawer with Multi-Frame Send (`send_frames.json`) & Auto-Reply (`auto_reply.json`).

pub(crate) mod context;
mod rx_selection;
use context::{LogAction, LogMenu};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use chrono::Local;
use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Id, Key, Layout, Margin, Order,
    Panel, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextFormat, Ui, ViewportCommand,
    text::LayoutJob, vec2,
};
use serialtool_backends::LoggerStats;
use serialtool_core::config::{
    AutoReplyDto, DEFAULT_SIDEBAR_CARDS, MAX_SEND_HISTORY, SendFrameDto, SendHistoryEntry,
};
use serialtool_core::framing::{FrameTemplate, ParsedFrame};
use serialtool_core::hex;
use serialtool_core::rx_filter::{
    CompiledRxFilter, FilterEncoding, HexRenderSegment, ParsedFrameByteRanges, RxFilterMode,
    TextSpan,
};
use serialtool_core::rx_search::{RxLineMatch, RxSearchOptions, RxTextSearch};
use serialtool_core::text_decode::{TextEncodingMode, to_display_with};
use serialtool_platform::EnumeratedPort;
use serialtool_ui::{
    input,
    BaudComboBoxState, ButtonKind, EaseKind, IconId, Palette52, PerformanceProfile,
    QuickColorPopoverState, ScalarAnim, animate_bool_cubic, animate_dual_cross_slide,
    animate_entrance, animate_hover, animate_scalar, animate_spin_360, animations_enabled,
    borderless_icon_btn, circle_icon_btn, circle_send_btn, cubic_ease_out,
    draw_quick_color_popover, icon_text_button, idx, inline_baud_combo, ios_switch, ios_switch_xs,
    lerp_color, lerp_f32, paint_clipped_child, paint_dashed_rounded_rect, paint_icon,
    paint_icon_stroke, paint_rotated_refresh, paint_wavy_underline, pill_badge, quad_ease_in,
    rounded_checkbox, scale_alpha, segmented_control, status_dot, styled_combo, tinted_button,
};

pub const CONTINUATION_INDENT_TEMPLATE: &str = "[00:00:00.000] ← ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RxLineKind {
    Rx,
    Tx,
    AutoReply,
    System,
    ConnectionError,
    ParsedOk,
    ParsedErr,
}

/// Filter display mode matching v1.8.5 (`MatchesOnly` = 仅看匹配, `HighlightAll` = 高亮全部).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RxFilterDisplayMode {
    MatchesOnly = 0,
    HighlightAll = 1,
}

/// Single rendered visual line in the virtualized Rx log.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct RxVisualRow {
    pub line_id: u64,
    pub kind: RxLineKind,
    pub full_text: String,
    pub timestamp_len: usize,
    pub prefix_len: usize,
    pub continuation_indent: Option<&'static str>,
    pub raw_bytes: Bytes,
    pub is_hex_body: bool,
    pub hex_segments: Vec<HexRenderSegment>,
    pub parsed_ranges: Option<ParsedFrameByteRanges>,
    pub is_filter_match: bool,
    pub filter_spans: Vec<TextSpan>,
}

/// Raw stored Rx record before visual line projection (allows instant Text<->HEX & encoding switches!).
#[derive(Debug, Clone)]
pub struct RxRecord {
    pub captured: Instant,
    pub id: u64,
    pub kind: RxLineKind,
    pub timestamp_str: String,
    pub raw_bytes: Bytes,
    pub meta_text: Option<String>,
    pub parsed_ranges: Option<ParsedFrameByteRanges>,
}

impl RxRecord {
    /// Clamp segments to the supplied bytes, retaining the template and errors.
    pub(crate) fn parsed_body(
        &self,
        raw: &[u8],
        prefix_chars: usize,
    ) -> Option<(String, Vec<HexRenderSegment>)> {
        let sep = " │ ";
        let segments = self.parsed_ranges?.build_hex_segments(raw.len(), prefix_chars, sep.chars().count());
        let mut text = String::new();
        for (i, seg) in segments.iter().enumerate() {
            if i > 0 {
                text.push_str(sep);
            }
            text.push_str(&hex::encode(&raw[seg.byte_start..seg.byte_end]));
        }
        if let Some(meta) = &self.meta_text {
            text.push_str("  ");
            text.push_str(meta);
        }
        Some((text, segments))
    }
}

/// Immutable snapshot for bounded off-thread / budget-guarded full search counting.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct SearchCountSnapshot {
    pub rows: Vec<RxVisualRow>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchCountResult {
    pub count: usize,
    pub capped: bool,
    pub timed_out: bool,
}

/// Headless unit-testable state for Rx buffer, filtering, dual-layer highlighting, and `Ctrl+F` search.
pub struct DebugRxModel {
    pub records: VecDeque<RxRecord>,
    next_id: u64,
    pub show_hex: bool,
    pub encoding_mode: TextEncodingMode,
    pub show_timestamp: bool,
    pub auto_scroll: bool,
    pub paused: bool,

    // Filter state
    pub filter_text: String,
    pub filter_enabled: bool,
    pub filter_display_mode: RxFilterDisplayMode,
    compiled_filter: CompiledRxFilter,

    // Find (Ctrl+F) state
    pub find_open: bool,
    pub find_text: String,
    pub find_match_case: bool,
    pub find_use_regex: bool,
    pub find_smart_hex: bool,
    compiled_search: RxTextSearch,

    // Cached projected visible rows & search matches
    pub all_rows: Vec<RxVisualRow>,
    pub visible_rows: Vec<RxVisualRow>,
    pub matched_record_count: usize,
    pub filter_span_count: usize,
    pub find_matches: Vec<(usize, RxLineMatch)>, // (visible_row_idx, match)
    pub current_find_idx: usize,
    pub hidden_find_count: usize,
    pub total_find_count: usize,
    dirty: bool,
}

impl Default for DebugRxModel {
    fn default() -> Self {
        Self {
            records: VecDeque::with_capacity(2048),
            next_id: 1,
            show_hex: false,
            encoding_mode: TextEncodingMode::Auto,
            show_timestamp: true,
            auto_scroll: true,
            paused: false,
            filter_text: String::new(),
            filter_enabled: false,
            filter_display_mode: RxFilterDisplayMode::MatchesOnly,
            compiled_filter: CompiledRxFilter::compile(None),
            find_open: false,
            find_text: String::new(),
            find_match_case: false,
            find_use_regex: false,
            find_smart_hex: true,
            compiled_search: RxTextSearch::compile_default(None),
            all_rows: Vec::new(),
            visible_rows: Vec::new(),
            matched_record_count: 0,
            filter_span_count: 0,
            find_matches: Vec::new(),
            current_find_idx: 0,
            hidden_find_count: 0,
            total_find_count: 0,
            dirty: false,
        }
    }
}

impl DebugRxModel {
    pub fn clear(&mut self) {
        self.records.clear();
        self.all_rows.clear();
        self.visible_rows.clear();
        self.matched_record_count = 0;
        self.filter_span_count = 0;
        self.find_matches.clear();
        self.current_find_idx = 0;
        self.hidden_find_count = 0;
        self.total_find_count = 0;
        self.dirty = false;
    }

    pub fn push_record(
        &mut self,
        kind: RxLineKind,
        raw_bytes: Bytes,
        meta_text: Option<String>,
        parsed_ranges: Option<ParsedFrameByteRanges>,
        max_lines: usize,
    ) {
        self.push_at(
            Instant::now(),
            kind,
            raw_bytes,
            meta_text,
            parsed_ranges,
            max_lines,
        );
    }

    pub fn push_at(
        &mut self,
        captured: Instant,
        kind: RxLineKind,
        raw_bytes: Bytes,
        meta_text: Option<String>,
        parsed_ranges: Option<ParsedFrameByteRanges>,
        max_lines: usize,
    ) {
        let id = self.next_id;
        self.next_id += 1;
        let ts = (Local::now() - captured.elapsed())
            .format("%H:%M:%S%.3f")
            .to_string();
        self.records.push_back(RxRecord {
            captured,
            id,
            kind,
            timestamp_str: ts,
            raw_bytes,
            meta_text,
            parsed_ranges,
        });
        let cap = max_lines.max(200);
        while self.records.len() > cap {
            self.records.pop_front();
        }
        self.dirty = true;
    }

    pub fn push_parsed_frame(
        &mut self,
        frame: &ParsedFrame,
        summary: Option<&str>,
        max_lines: usize,
    ) {
        self.push_parsed_at(Instant::now(), frame, summary, max_lines);
    }

    pub fn push_parsed_at(
        &mut self,
        captured: Instant,
        frame: &ParsedFrame,
        summary: Option<&str>,
        max_lines: usize,
    ) {
        let ranges = ParsedFrameByteRanges::from_frame(frame);
        let mut meta = format!("[{}]", frame.template_name);
        if frame.ok {
            if let Some(s) = summary
                && !s.is_empty()
            {
                meta.push(' ');
                meta.push_str(s);
            }
        } else {
            meta.push(' ');
            meta.push_str(if frame.error.is_empty() {
                "校验错误"
            } else {
                &frame.error
            });
        }
        self.push_at(
            captured,
            if frame.ok {
                RxLineKind::ParsedOk
            } else {
                RxLineKind::ParsedErr
            },
            Bytes::copy_from_slice(&frame.raw),
            Some(meta),
            Some(ranges),
            max_lines,
        );
    }

    /// Empty-filter guard matching `RxFilterFindAndHighlightRegressionTests`:
    /// trying to enable filter when `filter_text` is blank immediately resets `filter_enabled = false`.
    pub fn set_filter_enabled(&mut self, enabled: bool) -> bool {
        if enabled && self.filter_text.trim().is_empty() {
            self.filter_enabled = false;
            return false;
        }
        if self.filter_enabled != enabled {
            self.filter_enabled = enabled;
            self.dirty = true;
            return true;
        }
        false
    }

    /// Update filter text: non-blank automatically enables filter; blank resets `filter_enabled = false`.
    pub fn set_filter_text(&mut self, next: String) {
        let trimmed_empty = next.trim().is_empty();
        self.filter_text = next;
        if trimmed_empty {
            self.filter_enabled = false;
            self.compiled_filter = CompiledRxFilter::compile(None);
        } else {
            self.filter_enabled = true;
            self.compiled_filter = CompiledRxFilter::compile(Some(&self.filter_text));
        }
        self.dirty = true;
    }

    pub fn clear_filter(&mut self) {
        self.filter_text.clear();
        self.filter_enabled = false;
        self.compiled_filter = CompiledRxFilter::compile(None);
        self.dirty = true;
    }

    pub fn set_filter_display_mode(&mut self, mode: RxFilterDisplayMode) {
        if self.filter_display_mode != mode {
            self.filter_display_mode = mode;
            self.dirty = true;
        }
    }

    pub fn set_show_hex(&mut self, show_hex: bool) {
        if self.show_hex != show_hex {
            self.show_hex = show_hex;
            self.dirty = true;
        }
    }

    pub fn set_encoding_mode(&mut self, mode: TextEncodingMode) {
        if self.encoding_mode != mode {
            self.encoding_mode = mode;
            self.dirty = true;
        }
    }

    pub fn set_show_timestamp(&mut self, show_ts: bool) {
        if self.show_timestamp != show_ts {
            self.show_timestamp = show_ts;
            self.dirty = true;
        }
    }

    pub fn set_find_query(&mut self, query: String, match_case: bool, use_regex: bool, smart_hex: bool) {
        self.find_text = query;
        self.find_match_case = match_case;
        self.find_use_regex = use_regex;
        self.find_smart_hex = smart_hex;
        self.compiled_search = RxTextSearch::compile(
            Some(&self.find_text),
            RxSearchOptions {
                match_case,
                use_regex,
                smart_hex_bytes: smart_hex,
            },
        );
        self.current_find_idx = 0;
        self.dirty = true;
    }

    #[must_use]
    pub fn has_filter_text(&self) -> bool {
        !self.filter_text.trim().is_empty()
    }

    #[must_use]
    pub fn is_filtering_active(&self) -> bool {
        self.filter_enabled && self.has_filter_text()
    }

    #[must_use]
    pub fn is_filter_paused(&self) -> bool {
        !self.filter_enabled && self.has_filter_text()
    }

    #[must_use]
    pub fn is_filter_no_match(&self) -> bool {
        self.is_filtering_active()
            && self.filter_display_mode == RxFilterDisplayMode::MatchesOnly
            && self.matched_record_count == 0
    }

    #[must_use]
    pub fn filter_mode_badge(&self) -> &'static str {
        match self.compiled_filter.mode() {
            RxFilterMode::HexAndText => "HEX+文本",
            RxFilterMode::TextOnly => "文本",
            RxFilterMode::None => "文本",
        }
    }

    #[must_use]
    pub fn filter_summary_text(&self) -> String {
        let total = self.records.len();
        if self.is_filter_paused() {
            return format!("筛选已暂停（共 {total} 行）");
        }
        if !self.is_filtering_active() {
            return format!("{total} 行");
        }
        format!(
            "命中 {} / {} 行 · {} 处",
            self.matched_record_count, total, self.filter_span_count
        )
    }

    #[must_use]
    pub fn line_count_text(&self) -> String {
        let total = self.records.len();
        if self.is_filtering_active() {
            format!("{} / {} 行", self.matched_record_count, total)
        } else {
            format!("{total} 行")
        }
    }

    #[must_use]
    pub fn find_error(&self) -> Option<&str> {
        self.compiled_search.error_message()
    }

    /// Rebuild projected visual rows, filter highlights, and `Ctrl+F` search matches if dirty.
    pub fn rebuild_if_dirty(&mut self) {
        if !self.dirty {
            return;
        }
        self.rebuild_now();
    }

    pub fn rebuild_now(&mut self) {
        self.dirty = false;
        self.all_rows.clear();
        self.visible_rows.clear();
        self.matched_record_count = 0;
        self.filter_span_count = 0;
        self.find_matches.clear();

        let filtering = self.is_filtering_active();

        for rec in &self.records {
            let mut rows = project_record(rec, self.show_hex, self.encoding_mode, self.show_timestamp);

            let mut rec_matched = !filtering;
            if filtering {
                let enc = FilterEncoding::resolve(&rec.raw_bytes, self.encoding_mode);
                let byte_matched = self.compiled_filter.is_match_with_mode(
                    &rec.raw_bytes,
                    self.encoding_mode,
                    None,
                );
                let meta_matched = rec
                    .meta_text
                    .as_deref()
                    .is_some_and(|m| !self.compiled_filter.find_text_spans(Some(m), 1).is_empty());
                rec_matched = byte_matched || meta_matched;

                if rec_matched {
                    self.matched_record_count += 1;
                    for row in &mut rows {
                        row.is_filter_match = true;
                        let mut spans = Vec::new();
                        if row.is_hex_body {
                            let mut bspans = self.compiled_filter.find_hex_byte_spans(&row.raw_bytes);
                            bspans.extend(self.compiled_filter.find_text_byte_spans(&row.raw_bytes, enc));
                            if !row.hex_segments.is_empty() {
                                spans.extend(
                                    serialtool_core::rx_filter::project_byte_spans_to_segmented_hex_char_spans(
                                        &bspans,
                                        row.raw_bytes.len(),
                                        &row.hex_segments,
                                        64,
                                    ),
                                );
                            } else {
                                let raw_spans =
                                    serialtool_core::rx_filter::project_byte_spans_to_hex_char_spans(
                                        &bspans,
                                        row.raw_bytes.len(),
                                        64,
                                    );
                                for sp in raw_spans {
                                    spans.push(TextSpan::new(row.prefix_len + sp.start, sp.length));
                                }
                            }
                            // Also highlight meta text matches after the HEX body
                            if let Some(ref meta) = rec.meta_text {
                                let meta_spans = self.compiled_filter.find_text_spans(Some(meta), 16);
                                if !meta_spans.is_empty()
                                    && let Some(meta_byte_idx) = row.full_text.rfind(meta.as_str())
                                {
                                    let meta_char_start =
                                        row.full_text[..meta_byte_idx].chars().count();
                                    for sp in meta_spans {
                                        spans.push(TextSpan::new(
                                            meta_char_start + sp.start,
                                            sp.length,
                                        ));
                                    }
                                }
                            }
                        } else {
                            let body_char_start = row.prefix_len;
                            let body_str: String =
                                row.full_text.chars().skip(body_char_start).collect();
                            for sp in self.compiled_filter.find_text_spans(Some(&body_str), 64) {
                                spans.push(TextSpan::new(body_char_start + sp.start, sp.length));
                            }
                        }
                        self.filter_span_count += spans.len();
                        row.filter_spans = spans;
                    }
                }
            }

            let show_row = !filtering
                || self.filter_display_mode == RxFilterDisplayMode::HighlightAll
                || rec_matched;

            for row in rows {
                if show_row {
                    self.visible_rows.push(row.clone());
                }
                self.all_rows.push(row);
            }
        }

        // Compute Ctrl+F search matches on visible rows + hidden count across all rows
        self.recompute_search_matches();
    }

    fn recompute_search_matches(&mut self) {
        self.find_matches.clear();
        self.total_find_count = 0;
        self.hidden_find_count = 0;

        if self.compiled_search.is_empty() || !self.compiled_search.is_valid() {
            self.current_find_idx = 0;
            return;
        }

        for (v_idx, row) in self.visible_rows.iter().enumerate() {
            let line_char_len = row.full_text.chars().count();
            let body_len = line_char_len.saturating_sub(row.prefix_len);
            let hits = self.compiled_search.find_matches_in_line(
                &row.full_text,
                row.prefix_len,
                body_len,
                &row.raw_bytes,
                row.is_hex_body,
                &row.hex_segments,
                128,
            );
            for m in hits {
                self.find_matches.push((v_idx, m));
            }
        }

        let visible_total = self.find_matches.len();
        let all_total = self.count_search_matches_in_all_lines(&self.compiled_search);
        self.total_find_count = all_total;
        self.hidden_find_count = all_total.saturating_sub(visible_total);
        if self.find_matches.is_empty() {
            self.current_find_idx = 0;
        } else if self.current_find_idx >= self.find_matches.len() {
            self.current_find_idx = 0;
        }
    }

    pub fn next_find_match(&mut self) -> Option<usize> {
        if self.find_matches.is_empty() {
            return None;
        }
        self.current_find_idx = (self.current_find_idx + 1) % self.find_matches.len();
        Some(self.find_matches[self.current_find_idx].0)
    }

    pub fn prev_find_match(&mut self) -> Option<usize> {
        if self.find_matches.is_empty() {
            return None;
        }
        self.current_find_idx = if self.current_find_idx == 0 {
            self.find_matches.len() - 1
        } else {
            self.current_find_idx - 1
        };
        Some(self.find_matches[self.current_find_idx].0)
    }

    #[must_use]
    pub fn count_search_matches_in_all_lines(&self, search: &RxTextSearch) -> usize {
        self.all_rows
            .iter()
            .map(|row| {
                let len = row.full_text.chars().count();
                let body_len = len.saturating_sub(row.prefix_len);
                search.count_matches_in_line(
                    &row.full_text,
                    row.prefix_len,
                    body_len,
                    &row.raw_bytes,
                    row.is_hex_body,
                    &row.hex_segments,
                )
            })
            .sum()
    }

    #[allow(dead_code)]
    #[must_use]
    pub fn count_hidden_search_matches(&self, search: &RxTextSearch) -> usize {
        let all = self.count_search_matches_in_all_lines(search);
        let vis: usize = self
            .visible_rows
            .iter()
            .map(|row| {
                let len = row.full_text.chars().count();
                let body_len = len.saturating_sub(row.prefix_len);
                search.count_matches_in_line(
                    &row.full_text,
                    row.prefix_len,
                    body_len,
                    &row.raw_bytes,
                    row.is_hex_body,
                    &row.hex_segments,
                )
            })
            .sum();
        all.saturating_sub(vis)
    }

    #[allow(dead_code)]
    #[must_use]
    pub fn capture_search_snapshot(&self) -> SearchCountSnapshot {
        SearchCountSnapshot {
            rows: self.all_rows.clone(),
        }
    }

    /// Bounded, cancellable, time-budgeted full search count matching
    /// `PerformanceAndHangRegressionTests.MainViewModel_SearchSnapshot_*`.
    #[allow(dead_code)]
    #[must_use]
    pub fn count_search_matches_in_snapshot(
        snapshot: &SearchCountSnapshot,
        search: &RxTextSearch,
        max_total_matches: usize,
        max_matches_per_line: usize,
        time_budget: Duration,
        cancel: &AtomicBool,
    ) -> SearchCountResult {
        if search.is_empty() || !search.is_valid() {
            return SearchCountResult {
                count: 0,
                capped: false,
                timed_out: false,
            };
        }
        let start = Instant::now();
        let mut total = 0usize;
        for row in &snapshot.rows {
            if cancel.load(Ordering::Acquire) {
                return SearchCountResult {
                    count: total,
                    capped: true,
                    timed_out: false,
                };
            }
            if start.elapsed() >= time_budget {
                return SearchCountResult {
                    count: total,
                    capped: true,
                    timed_out: true,
                };
            }
            let len = row.full_text.chars().count();
            let body_len = len.saturating_sub(row.prefix_len);
            let remaining = max_total_matches.saturating_sub(total);
            let line_cap = remaining.min(max_matches_per_line);
            let hits = search.find_matches_in_line(
                &row.full_text,
                row.prefix_len,
                body_len,
                &row.raw_bytes,
                row.is_hex_body,
                &row.hex_segments,
                line_cap.saturating_add(1),
            );
            if total.saturating_add(hits.len()) > max_total_matches {
                return SearchCountResult {
                    count: max_total_matches,
                    capped: true,
                    timed_out: false,
                };
            }
            total += hits.len();
        }
        SearchCountResult {
            count: total,
            capped: false,
            timed_out: false,
        }
    }
}

/// Project one `RxRecord` into 1+ `RxVisualRow`s with exact v1.8.5 single-timestamp
/// multi-line continuation indent (`[HH:mm:ss.fff] ← Line1` + indented `Line2`/`Line3`)
/// and segmented `AA 55 │ 81 │ 00 FA │ 07` parsed frame HEX layout.
#[must_use]
pub fn project_record(
    rec: &RxRecord,
    show_hex: bool,
    encoding_mode: TextEncodingMode,
    show_timestamp: bool,
) -> Vec<RxVisualRow> {
    let arrow = match rec.kind {
        RxLineKind::Tx => "→ ",
        RxLineKind::AutoReply => "» ",
        RxLineKind::System => "• ",
        RxLineKind::ConnectionError => "! ",
        RxLineKind::Rx | RxLineKind::ParsedOk | RxLineKind::ParsedErr => "← ",
    };
    let ts_part = if show_timestamp {
        format!("[{}] ", rec.timestamp_str)
    } else {
        String::new()
    };
    let ts_chars = ts_part.chars().count();
    let prefix = format!("{ts_part}{arrow}");
    let prefix_chars = prefix.chars().count();

    // System message line
    if matches!(rec.kind, RxLineKind::System | RxLineKind::ConnectionError) {
        let body = rec
            .meta_text
            .clone()
            .unwrap_or_else(|| String::from_utf8_lossy(&rec.raw_bytes).into_owned());
        return vec![RxVisualRow {
            line_id: rec.id,
            kind: rec.kind,
            full_text: format!("{prefix}{body}"),
            timestamp_len: ts_chars,
            prefix_len: prefix_chars,
            continuation_indent: None,
            raw_bytes: rec.raw_bytes.clone(),
            is_hex_body: false,
            hex_segments: Vec::new(),
            parsed_ranges: None,
            is_filter_match: false,
            filter_spans: Vec::new(),
        }];
    }

    // Parsed protocol frame: segmented HEX (`Header │ Cmd │ Payload │ Tail`) + meta summary
    if let Some((hex_body, segs)) = rec.parsed_body(&rec.raw_bytes, prefix_chars) {
        return vec![RxVisualRow {
            line_id: rec.id,
            kind: rec.kind,
            full_text: format!("{prefix}{hex_body}"),
            timestamp_len: ts_chars,
            prefix_len: prefix_chars,
            continuation_indent: None,
            raw_bytes: rec.raw_bytes.clone(),
            is_hex_body: true,
            hex_segments: segs,
            parsed_ranges: rec.parsed_ranges,
            is_filter_match: false,
            filter_spans: Vec::new(),
        }];
    }

    // Standard HEX view
    if show_hex {
        let hex_body = hex::encode(&rec.raw_bytes);
        let segs = if rec.raw_bytes.is_empty() {
            Vec::new()
        } else {
            vec![HexRenderSegment::new(0, rec.raw_bytes.len(), prefix_chars)]
        };
        return vec![RxVisualRow {
            line_id: rec.id,
            kind: rec.kind,
            full_text: format!("{prefix}{hex_body}"),
            timestamp_len: ts_chars,
            prefix_len: prefix_chars,
            continuation_indent: None,
            raw_bytes: rec.raw_bytes.clone(),
            is_hex_body: true,
            hex_segments: segs,
            parsed_ranges: None,
            is_filter_match: false,
            filter_spans: Vec::new(),
        }];
    }

    // Standard text view with v1.8.5 single-timestamp multi-line continuation indent
    let decoded = to_display_with(&rec.raw_bytes, encoding_mode, true);
    let normalized = decoded.replace("\r\n", "\n").replace('\r', "\n");
    let raw_lines: Vec<&str> = normalized
        .split('\n')
        .filter(|l| !l.is_empty())
        .collect();
    if raw_lines.is_empty() {
        return vec![RxVisualRow {
            line_id: rec.id,
            kind: rec.kind,
            full_text: prefix,
            timestamp_len: ts_chars,
            prefix_len: prefix_chars,
            continuation_indent: None,
            raw_bytes: rec.raw_bytes.clone(),
            is_hex_body: false,
            hex_segments: Vec::new(),
            parsed_ranges: None,
            is_filter_match: false,
            filter_spans: Vec::new(),
        }];
    }

    let mut out = Vec::with_capacity(raw_lines.len());
    for (i, line) in raw_lines.iter().enumerate() {
        if i == 0 {
            out.push(RxVisualRow {
                line_id: rec.id,
                kind: rec.kind,
                full_text: format!("{prefix}{line}"),
                timestamp_len: ts_chars,
                prefix_len: prefix_chars,
                continuation_indent: None,
                raw_bytes: rec.raw_bytes.clone(),
                is_hex_body: false,
                hex_segments: Vec::new(),
                parsed_ranges: None,
                is_filter_match: false,
                filter_spans: Vec::new(),
            });
        } else {
            out.push(RxVisualRow {
                line_id: rec.id,
                kind: rec.kind,
                full_text: (*line).to_owned(),
                timestamp_len: 0,
                prefix_len: 0,
                continuation_indent: Some(if show_timestamp {
                    CONTINUATION_INDENT_TEMPLATE
                } else {
                    "← "
                }),
                raw_bytes: rec.raw_bytes.clone(),
                is_hex_body: false,
                hex_segments: Vec::new(),
                parsed_ranges: None,
                is_filter_match: false,
                filter_spans: Vec::new(),
            });
        }
    }
    out
}

// ---------- Full DebugView UI State & Events ----------

pub const MULTI_FRAME_CONTENT_MIN_W: f32 = 90.0;
pub const MULTI_FRAME_NOTE_MIN_W: f32 = 54.0;
pub const MULTI_FRAME_DEFAULT_CONTENT_WEIGHT: f32 = 1.6;
pub const MULTI_FRAME_DEFAULT_NOTE_WEIGHT: f32 = 1.0;

/// Resolve outer column widths `(content_outer_w, note_outer_w)` from star weights, matching
/// WPF v1.8.5 `MainWindow.xaml` (`MinWidth="90"` / `MinWidth="54"`, default `1.6* : 1.0*`).
#[must_use]
pub fn resolve_multi_frame_flex_columns(
    total_flex_outer_w: f32,
    content_weight: f32,
    note_weight: f32,
) -> (f32, f32) {
    let total = if total_flex_outer_w.is_finite() {
        total_flex_outer_w.max(120.0)
    } else {
        190.0
    };
    let (cw, nw) = if content_weight.is_finite()
        && note_weight.is_finite()
        && content_weight >= 0.05
        && note_weight >= 0.05
    {
        (content_weight, note_weight)
    } else {
        (
            MULTI_FRAME_DEFAULT_CONTENT_WEIGHT,
            MULTI_FRAME_DEFAULT_NOTE_WEIGHT,
        )
    };
    let ratio = (cw / (cw + nw)).clamp(0.05, 0.95);
    let min_sum = MULTI_FRAME_CONTENT_MIN_W + MULTI_FRAME_NOTE_MIN_W;
    if total <= min_sum {
        let c = (total * (MULTI_FRAME_CONTENT_MIN_W / min_sum)).max(60.0);
        return (c, (total - c).max(40.0));
    }
    let content_w = (total * ratio).clamp(
        MULTI_FRAME_CONTENT_MIN_W,
        total - MULTI_FRAME_NOTE_MIN_W,
    );
    let note_w = (total - content_w).max(MULTI_FRAME_NOTE_MIN_W);
    (content_w, note_w)
}

pub struct DebugViewState {
    // Sidebar geometry & card order
    pub sidebar_collapsed: bool,
    pub sidebar_card_order: Vec<String>,
    pub show_right_drawer: bool,
    pub right_drawer_width: f32,
    pub composer_height: f32,
    pub multi_frame_content_weight: f32,
    pub multi_frame_note_weight: f32,
    pub right_drawer_tab: usize, // 0 = 多帧发送, 1 = 自动应答

    // Connection settings (ConnTypeIndex: 0 = Serial, 1 = TCP, 2 = SSH)
    pub conn_type_index: usize,
    pub ports: Vec<EnumeratedPort>,
    pub selected_port_name: String,
    pub baud_combo: BaudComboBoxState,
    pub data_bits: u8,
    pub parity_idx: usize,
    pub stop_bits_idx: usize,

    // TCP settings
    pub tcp_host: String,
    pub tcp_port: String,
    pub tcp_timeout_ms: String,

    // SSH settings (password never persisted to disk)
    pub ssh_host: String,
    pub ssh_port: String,
    pub ssh_user: String,
    pub ssh_auth_index: usize, // 0 = Password, 1 = KeyFile
    pub ssh_password: String,
    pub ssh_key_path: String,
    pub ssh_key_passphrase: String,

    pub auto_reconnect: bool,
    pub is_connected: bool,
    pub is_connecting: bool,
    pub connecting_target: String,
    pub connecting_since: Option<Instant>,
    pub hot_hint: Option<(String, bool)>, // (text, is_error)
    pub serial_open_error: Option<String>,

    // Pins
    pub rts_enabled: bool,
    pub dtr_enabled: bool,
    pub cts_state: bool,
    pub dsr_state: bool,

    // Rx / Parser / Logger settings
    pub rx_timeout_ms: u32,
    pub parse_enabled: bool,
    pub frame_ok_count: u64,
    pub frame_err_count: u64,
    pub total_rx_bytes: u64,
    pub total_tx_bytes: u64,

    // Session Logger UI state
    pub log_active: bool,
    pub log_path: PathBuf,
    pub log_stats: LoggerStats,

    // Rx model
    pub rx_model: DebugRxModel,
    pub scroll_to_row: Option<usize>,
    log_menu: LogMenu,
    rx_selection: rx_selection::RxSelection,
    focus_find: bool,

    // Tx composer
    pub tx_input: String,
    pub tx_is_hex: bool,
    pub tx_line_ending_idx: usize, // 0=None, 1=LF, 2=CR, 3=CRLF
    pub tx_cyclic: bool,
    pub tx_period_ms: u32,
    tx_period_edit: Option<String>,
    pub send_history: Vec<SendHistoryEntry>,

    // Right drawer: Multi-frame send & Auto-reply
    pub send_frames: Vec<SendFrameDto>,
    pub auto_reply_master_enabled: bool,
    pub auto_replies: Vec<AutoReplyDto>,
    pub auto_reply_hits: Vec<u64>,

    // v1.8.5 Wave 1 parity interactive popovers, drag-reorder & live telemetry rate
    pub filter_help_open: bool,
    pub tx_history_open: bool,
    pub quick_color_pop: QuickColorPopoverState,
    pub quick_color_is_tx: bool,
    pub selected_template_idx: usize,
    pub connected_since: Option<Instant>,
    pub rx_rate_bps: f64,
    pub card_drag: SidebarCardDragState,
    pub pins_natural_h: f32,
    pub parse_body_h: f32,
    pub log_body_h: f32,
    pub refresh_spin_seq: u64,
    pub conn_form_heights: [f32; 3],
    ssh_auth_heights: [f32; 2],
    pub last_sidebar_card_width: f32,
    pub last_conn_card_rect: Rect,
    pub last_conn_btn_rect: Rect,
    pub last_left_sidebar_rect: Rect,
    pub last_center_pane_rect: Rect,
    pub last_right_drawer_rect: Rect,
    pub last_composer_rect: Rect,
    pub last_multi_frame_content_col_w: f32,
    pub last_multi_frame_note_col_w: f32,
    pub last_multi_frame_col_divider_rect: Rect,
    multi_frame_col_drag_anchor: Option<(f32, f32, f32)>,
    pub view_transitioning: bool,
    pub sidebar_anim_start_sec: Option<f64>,
    pub sidebar_anim_target_collapsed: bool,
    pub sidebar_anim_initialized: bool,
    pub pending_rail_scroll_card: Option<String>,
}

impl DebugViewState {
    fn clear_serial_error(&mut self) {
        if let Some(error) = self.serial_open_error.take()
            && self.hot_hint.as_ref().is_some_and(|(msg, is_error)| *is_error && *msg == error)
        {
            self.hot_hint = None;
        }
    }

    fn refresh_rx_rows(&mut self) {
        // Hold the displayed projection while copying, even if the receive ring rolls over.
        // Ingestion and logging keep running. No second copy of the log is needed.
        if !self.rx_selection.active() && !self.log_menu.all {
            self.rx_model.rebuild_if_dirty();
        }
    }

    #[must_use]
    pub fn new(default_log_path: PathBuf) -> Self {
        Self {
            sidebar_collapsed: false,
            sidebar_card_order: DEFAULT_SIDEBAR_CARDS.iter().map(|s| (*s).to_owned()).collect(),
            show_right_drawer: true,
            right_drawer_width: 444.0,
            composer_height: 168.0,
            multi_frame_content_weight: MULTI_FRAME_DEFAULT_CONTENT_WEIGHT,
            multi_frame_note_weight: MULTI_FRAME_DEFAULT_NOTE_WEIGHT,
            right_drawer_tab: 0,
            conn_type_index: 0,
            ports: Vec::new(),
            selected_port_name: String::new(),
            baud_combo: BaudComboBoxState::new(115_200),
            data_bits: 8,
            parity_idx: 0,
            stop_bits_idx: 0,
            tcp_host: "192.168.1.100".into(),
            tcp_port: "8899".into(),
            tcp_timeout_ms: "3000".into(),
            ssh_host: "192.168.1.100".into(),
            ssh_port: "22".into(),
            ssh_user: "root".into(),
            ssh_auth_index: 0,
            ssh_password: String::new(),
            ssh_key_path: String::new(),
            ssh_key_passphrase: String::new(),
            auto_reconnect: false,
            is_connected: false,
            is_connecting: false,
            connecting_target: String::new(),
            connecting_since: None,
            hot_hint: None,
            serial_open_error: None,
            rts_enabled: false,
            dtr_enabled: false,
            cts_state: false,
            dsr_state: false,
            rx_timeout_ms: 20,
            parse_enabled: false,
            frame_ok_count: 0,
            frame_err_count: 0,
            total_rx_bytes: 0,
            total_tx_bytes: 0,
            log_active: false,
            log_path: default_log_path,
            log_stats: LoggerStats::default(),
            rx_model: DebugRxModel::default(),
            scroll_to_row: None,
            log_menu: LogMenu::default(),
            rx_selection: rx_selection::RxSelection::default(),
            focus_find: false,
            tx_input: String::new(),
            tx_is_hex: false,
            tx_line_ending_idx: 0,
            tx_cyclic: false,
            tx_period_ms: 1000,
            tx_period_edit: None,
            send_history: Vec::new(),
            send_frames: Vec::new(),
            auto_reply_master_enabled: false,
            auto_replies: Vec::new(),
            auto_reply_hits: Vec::new(),
            filter_help_open: false,
            tx_history_open: false,
            quick_color_pop: QuickColorPopoverState::default(),
            quick_color_is_tx: true,
            selected_template_idx: 0,
            connected_since: None,
            rx_rate_bps: 0.0,
            card_drag: SidebarCardDragState::default(),
            pins_natural_h: 98.0,
            parse_body_h: 186.0,
            log_body_h: 128.0,
            refresh_spin_seq: 0,
            conn_form_heights: [204.0, 168.0, 198.0],
            ssh_auth_heights: [52.0, 88.0],
            last_sidebar_card_width: 0.0,
            last_conn_card_rect: Rect::NOTHING,
            last_conn_btn_rect: Rect::NOTHING,
            last_left_sidebar_rect: Rect::NOTHING,
            last_center_pane_rect: Rect::NOTHING,
            last_right_drawer_rect: Rect::NOTHING,
            last_composer_rect: Rect::NOTHING,
            last_multi_frame_content_col_w: 0.0,
            last_multi_frame_note_col_w: 0.0,
            last_multi_frame_col_divider_rect: Rect::NOTHING,
            multi_frame_col_drag_anchor: None,
            view_transitioning: false,
            sidebar_anim_start_sec: None,
            sidebar_anim_target_collapsed: false,
            sidebar_anim_initialized: false,
            pending_rail_scroll_card: None,
        }
    }

    pub fn push_send_history(&mut self, content: &str, is_hex: bool) {
        if content.trim().is_empty() {
            return;
        }
        self.send_history
            .retain(|e| !(e.content == content && e.is_hex == is_hex));
        self.send_history.insert(
            0,
            SendHistoryEntry {
                content: content.to_owned(),
                is_hex,
            },
        );
        self.send_history.truncate(MAX_SEND_HISTORY);
    }

    #[must_use]
    pub fn main_link_badge(&self) -> String {
        if self.is_connecting {
            return self.connecting_target.clone();
        }
        if !self.is_connected {
            return String::new();
        }
        match self.conn_type_index {
            0 => format!("{} · {}", self.selected_port_name, self.baud_combo.baud_value),
            1 => format!("TCP {}:{}", self.tcp_host, self.tcp_port),
            2 => format!("SSH {}@{}", self.ssh_user, self.ssh_host),
            _ => String::new(),
        }
    }

    #[must_use]
    pub fn has_background_activity(&self) -> bool {
        self.tx_cyclic
            || self.send_frames.iter().any(|f| f.is_cyclic)
            || (self.auto_reply_master_enabled && self.auto_replies.iter().any(|r| r.enabled))
    }
}

/// Exact v1.8.5 gap between sidebar cards (`Margin="0,0,0,7"` in `MainWindow.xaml`).
pub const SIDEBAR_CARD_GAP: f32 = 7.0;

/// Baseline geometry snapshot of one visible sidebar card captured at drag start.
#[derive(Debug, Clone)]
pub struct DragCardMetric {
    pub key: String,
    pub base_top: f32,
    pub actual_h: f32,
    pub slot_h: f32,
}

/// 1:1 port of v1.8.5 `MainWindow.xaml.cs` sidebar 5-card drag-and-drop reorder state machine:
/// - 5px vertical drag threshold before lifting the floating ghost card (`1.0 → 1.015`, 120ms `CubicOut`)
/// - Real-time midpoint crossing (`drag_bottom > below_mid` / `drag_top < above_mid`)
/// - 200ms `CubicOut` smooth Y-gliding for every displaced neighbor card & dashed drop-slot
/// - 150ms `CubicOut` smooth drop-settle for the released card & any mid-flight neighbor cards
/// - Zero idle repaints once settled; instant 0ms snap in `LowPower` mode.
#[derive(Debug, Clone)]
pub struct SidebarCardDragState {
    pub active_key: Option<String>,
    pub is_dragging: bool,
    pub press_y: f32,
    pub grab_offset_y: f32,
    pub visible_cards: Vec<DragCardMetric>,
    pub other_cards: Vec<DragCardMetric>,
    pub base_origin_y: f32,
    pub orig_vis_idx: usize,
    pub target_vis_idx: usize,
    pub drag_actual_h: f32,
    pub drag_slot_h: f32,
    pub ghost_top_y: f32,
    pub card_heights: HashMap<String, f32>,
    pub card_offset_y: HashMap<String, ScalarAnim>,
    pub drop_slot_y: ScalarAnim,
    pub ghost_scale: ScalarAnim,
}

impl Default for SidebarCardDragState {
    fn default() -> Self {
        Self {
            active_key: None,
            is_dragging: false,
            press_y: 0.0,
            grab_offset_y: 0.0,
            visible_cards: Vec::new(),
            other_cards: Vec::new(),
            base_origin_y: 0.0,
            orig_vis_idx: 0,
            target_vis_idx: 0,
            drag_actual_h: 0.0,
            drag_slot_h: 0.0,
            ghost_top_y: 0.0,
            card_heights: HashMap::new(),
            card_offset_y: HashMap::new(),
            drop_slot_y: ScalarAnim::settled(0.0),
            ghost_scale: ScalarAnim::settled(1.0),
        }
    }
}

impl SidebarCardDragState {
    /// Cancel any active drag/settle immediately (e.g. sidebar collapsed mid-drag).
    pub fn reset_all(&mut self) {
        self.active_key = None;
        self.is_dragging = false;
        self.visible_cards.clear();
        self.other_cards.clear();
        self.orig_vis_idx = 0;
        self.target_vis_idx = 0;
        self.drag_actual_h = 0.0;
        self.drag_slot_h = 0.0;
        self.drop_slot_y.snap(0.0);
        self.ghost_scale.snap(1.0);
        for anim in self.card_offset_y.values_mut() {
            anim.snap(0.0);
        }
    }

    /// Record mouse press on a card header (ending any residual 150ms settle so grab offset is exact).
    pub fn begin_press(&mut self, card_key: &str, pointer_content_y: f32, card_top_y: f32) {
        self.reset_all();
        self.active_key = Some(card_key.to_owned());
        self.press_y = pointer_content_y;
        self.grab_offset_y = (pointer_content_y - card_top_y).max(0.0);
        self.ghost_top_y = card_top_y;
    }

    /// Compute the top Y of the target drop-slot in scroll-content coordinates.
    #[must_use]
    pub fn compute_target_slot_top(&self, target_vis_idx: usize) -> f32 {
        let mut y = self.base_origin_y;
        for m in self.other_cards.iter().take(target_vis_idx) {
            y += m.slot_h;
        }
        y
    }

    /// Update pointer position while dragging; activates drag after 5px threshold and glides
    /// displaced neighbor cards + dashed drop-slot smoothly (`200ms CubicOut`, 0ms in LowPower).
    pub fn update_drag(
        &mut self,
        pointer_content_y: f32,
        visible_metrics: &[DragCardMetric],
        now_sec: f64,
        anim_enabled: bool,
    ) {
        let Some(ref drag_key) = self.active_key.clone() else {
            return;
        };

        if !self.is_dragging {
            if (pointer_content_y - self.press_y).abs() < 5.0 {
                return;
            }
            let Some(orig_idx) = visible_metrics.iter().position(|m| &m.key == drag_key) else {
                self.reset_all();
                return;
            };
            self.is_dragging = true;
            self.visible_cards = visible_metrics.to_vec();
            self.other_cards = visible_metrics
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != orig_idx)
                .map(|(_, m)| m.clone())
                .collect();
            self.base_origin_y = visible_metrics[0].base_top;
            self.orig_vis_idx = orig_idx;
            self.target_vis_idx = orig_idx;
            self.drag_actual_h = visible_metrics[orig_idx].actual_h;
            self.drag_slot_h = visible_metrics[orig_idx].slot_h;
            self.drop_slot_y.snap(visible_metrics[orig_idx].base_top);
            self.ghost_scale =
                ScalarAnim::started(1.0, 1.015, now_sec, 0.12, EaseKind::CubicOut, anim_enabled);
            for m in &self.visible_cards {
                self.card_offset_y
                    .entry(m.key.clone())
                    .or_insert_with(|| ScalarAnim::settled(0.0))
                    .snap(0.0);
            }
        }

        let drag_top_y = pointer_content_y - self.grab_offset_y;
        let drag_bottom_y = drag_top_y + self.drag_actual_h;
        self.ghost_top_y = drag_top_y;

        let prev_target = self.target_vis_idx;
        let mut slot_top = self.compute_target_slot_top(self.target_vis_idx);

        while self.target_vis_idx < self.other_cards.len() {
            let below = &self.other_cards[self.target_vis_idx];
            let below_mid = slot_top + self.drag_slot_h + below.actual_h * 0.5;
            if drag_bottom_y > below_mid {
                self.target_vis_idx += 1;
                slot_top += below.slot_h;
            } else {
                break;
            }
        }

        while self.target_vis_idx > 0 {
            let above = &self.other_cards[self.target_vis_idx - 1];
            let above_mid = slot_top - above.slot_h + above.actual_h * 0.5;
            if drag_top_y < above_mid {
                self.target_vis_idx -= 1;
                slot_top -= above.slot_h;
            } else {
                break;
            }
        }

        if self.target_vis_idx != prev_target {
            self.retarget_displacements(slot_top, now_sec, anim_enabled);
        }
    }

    fn retarget_displacements(&mut self, slot_top: f32, now_sec: f64, anim_enabled: bool) {
        let dur = 0.20_f32;
        for (k, m) in self.visible_cards.iter().enumerate() {
            if k == self.orig_vis_idx {
                continue;
            }
            let desired_y = if self.target_vis_idx > self.orig_vis_idx
                && k > self.orig_vis_idx
                && k <= self.target_vis_idx
            {
                -self.drag_slot_h
            } else if self.target_vis_idx < self.orig_vis_idx
                && k >= self.target_vis_idx
                && k < self.orig_vis_idx
            {
                self.drag_slot_h
            } else {
                0.0
            };
            self.card_offset_y
                .entry(m.key.clone())
                .or_insert_with(|| ScalarAnim::settled(0.0))
                .set_target(desired_y, now_sec, dur, EaseKind::CubicOut, anim_enabled);
        }
        self.drop_slot_y
            .set_target(slot_top, now_sec, dur, EaseKind::CubicOut, anim_enabled);
    }

    /// Release drag: commits new order into `card_order` (preserving hidden cards like `pins` in TCP/SSH)
    /// and starts exact v1.8.5 150ms `CubicOut` drop-settle on the dropped card & mid-flight neighbors.
    /// Returns `true` if `card_order` changed.
    pub fn finish_drop(
        &mut self,
        card_order: &mut Vec<String>,
        now_sec: f64,
        anim_enabled: bool,
    ) -> bool {
        let Some(drag_key) = self.active_key.take() else {
            return false;
        };
        if !self.is_dragging {
            self.reset_all();
            return false;
        }
        let orig_vis_idx = self.orig_vis_idx;
        let target_vis_idx = self.target_vis_idx;
        let final_slot_top = self.compute_target_slot_top(target_vis_idx);
        let ghost_top = self.ghost_top_y;
        let anchor_key = self
            .visible_cards
            .get(target_vis_idx)
            .map(|m| m.key.clone());

        // Capture any mid-flight neighbor residual offsets BEFORE resetting drag state
        let mut mid_flight_settles: Vec<(String, f32)> = Vec::new();
        let mut cursor_y = self.base_origin_y;
        for (j, m) in self.other_cards.iter().enumerate() {
            if j == target_vis_idx {
                cursor_y += self.drag_slot_h;
            }
            let cur_off = self
                .card_offset_y
                .get_mut(&m.key)
                .map_or(0.0, |a| a.sample(now_sec, anim_enabled).0);
            let rem = (m.base_top + cur_off) - cursor_y;
            if rem.abs() > 0.5 {
                mid_flight_settles.push((m.key.clone(), rem));
            }
            cursor_y += m.slot_h;
        }

        // Clear drag mode & reset base offsets
        self.is_dragging = false;
        self.visible_cards.clear();
        self.other_cards.clear();
        self.ghost_scale.snap(1.0);
        self.drop_slot_y.snap(0.0);
        for anim in self.card_offset_y.values_mut() {
            anim.snap(0.0);
        }

        // Commit reorder by visible anchor (preserving hidden `pins` slot in TCP/SSH!)
        let mut order_changed = false;
        if target_vis_idx != orig_vis_idx
            && let Some(ref anchor) = anchor_key
            && anchor != &drag_key
            && let Some(old_pos) = card_order.iter().position(|k| k == &drag_key)
        {
            let removed = card_order.remove(old_pos);
            if let Some(anchor_pos) = card_order.iter().position(|k| k == anchor) {
                let insert_pos = if target_vis_idx > orig_vis_idx {
                    (anchor_pos + 1).min(card_order.len())
                } else {
                    anchor_pos
                };
                card_order.insert(insert_pos, removed);
            } else {
                card_order.push(removed);
            }
            order_changed = true;
        }

        // Exact v1.8.5 150ms CubicOut drop-settle (0ms snap in LowPower)
        let settle_dur = 0.15_f32;
        let settle_delta = ghost_top - final_slot_top;
        if settle_delta.abs() > 0.5 {
            self.card_offset_y.insert(
                drag_key,
                ScalarAnim::started(
                    settle_delta,
                    0.0,
                    now_sec,
                    settle_dur,
                    EaseKind::CubicOut,
                    anim_enabled,
                ),
            );
        }
        for (k, rem) in mid_flight_settles {
            self.card_offset_y.insert(
                k,
                ScalarAnim::started(rem, 0.0, now_sec, settle_dur, EaseKind::CubicOut, anim_enabled),
            );
        }

        order_changed
    }

    /// Sample one card's current Y offset `(offset_y, is_animating)`.
    pub fn sample_card_offset(&mut self, key: &str, now_sec: f64, anim_enabled: bool) -> (f32, bool) {
        if let Some(anim) = self.card_offset_y.get_mut(key) {
            anim.sample(now_sec, anim_enabled)
        } else {
            (0.0, false)
        }
    }

    /// Returns `true` if any card displacement, drop-slot, or drop-settle animation is currently in flight.
    #[allow(dead_code)]
    #[must_use]
    pub fn is_animating(&self) -> bool {
        self.drop_slot_y.is_animating()
            || self.ghost_scale.is_animating()
            || self.card_offset_y.values().any(ScalarAnim::is_animating)
    }
}

/// Actions emitted by `draw_debug_view` for the coordinator (`SerialToolApp`) to execute.
#[derive(Debug, Clone, Default)]
pub struct DebugViewOutput {
    pub toggle_connect: bool,
    pub cancel_connect: bool,
    pub refresh_ports: bool,
    pub live_reconfig_serial: bool,
    pub live_switch_port: Option<String>,
    pub live_hot_switch_endpoint: bool,
    pub rts_dtr_changed: bool,
    pub rx_timeout_changed: bool,
    pub parse_toggled: bool,
    pub template_enabled_toggled: Option<usize>,
    pub jump_to_templates: bool,
    pub toggle_session_log: bool,
    pub browse_log_path: bool,
    pub open_log_dir: bool,
    pub browse_ssh_key: bool,
    pub send_composer_now: bool,
    pub send_multi_frame_idx: Option<usize>,
    pub send_frames_changed: bool,
    pub auto_replies_changed: bool,
    pub settings_changed: bool,
    pub palette_changed: bool,
    pub close_right_drawer: bool,
}

/// Draw View 1 (`DebugView`) faithfully matching `MainWindow.xaml` (`01_debug_expanded.png` & `01_debug.png`).
pub fn draw_debug_view(
    ui: &mut Ui,
    palette: &mut Palette52,
    perf: &PerformanceProfile,
    state: &mut DebugViewState,
    templates: &[FrameTemplate],
) -> DebugViewOutput {
    let mut out = DebugViewOutput::default();
    state.refresh_rx_rows();

    // Ctrl+F toggles Find bar
    if ui.input(|i| i.modifiers.ctrl && !i.modifiers.shift && i.key_pressed(Key::F)) {
        state.rx_model.find_open = !state.rx_model.find_open;
        state.focus_find = state.rx_model.find_open;
    } else if ui.input(|i| i.key_pressed(Key::Escape)) && !egui::Popup::is_any_open(ui.ctx()) {
        state.rx_model.find_open = false;
        state.focus_find = false;
    }

    // 0. Dedicated full-width 30px bottom StatusBar (`MainWindow.xaml` lines 3425-3490)
    let status_bar_argb = palette.composited_bar_argb(idx::MAIN_BG);
    let status_sep_col = palette.composited_separator_over(status_bar_argb);
    Panel::bottom("debug_bottom_status_bar")
        .exact_size(30.0)
        .frame(
            egui::Frame::new()
                .fill(status_bar_argb.to_color32())
                .stroke(Stroke::NONE)
                .inner_margin(Margin::symmetric(12, 0)),
        )
        .show(ui, |ui| {
            let bar_r = ui.max_rect();
            ui.painter().line_segment(
                [
                    Pos2::new(bar_r.left() - 12.0, bar_r.top() + 0.5),
                    Pos2::new(bar_r.right() + 12.0, bar_r.top() + 0.5),
                ],
                Stroke::new(1.0, status_sep_col),
            );
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let dot_col = if state.is_connected {
                    palette.color32(idx::OK)
                } else if state.is_connecting {
                    let pulse = if animations_enabled(ui.ctx()) {
                        let t = ui.ctx().input(|i| i.time);
                        0.55 + 0.45 * ((t * 4.5).sin() as f32 * 0.5 + 0.5)
                    } else {
                        1.0
                    };
                    ui.ctx().request_repaint_after(Duration::from_millis(120));
                    scale_alpha(palette.color32(idx::WARN), pulse)
                } else if state.hot_hint.as_ref().is_some_and(|(_, err)| *err) {
                    palette.color32(idx::ERR)
                } else {
                    palette.color32(idx::MUTED)
                };
                status_dot(ui, dot_col, 7.0);
                let status_str = if state.is_connecting {
                    let elapsed = state
                        .connecting_since
                        .map_or(0.0, |t| t.elapsed().as_secs_f32());
                    if state.connecting_target.is_empty() {
                        format!("正在连接... ({elapsed:.1}s) · 点击「取消连接」或按 Esc 可随时打断")
                    } else {
                        format!(
                            "正在连接 {}... ({elapsed:.1}s) · 点击「取消连接」或按 Esc 可随时打断",
                            state.connecting_target
                        )
                    }
                } else if let Some((ref msg, _)) = state.hot_hint {
                    msg.clone()
                } else if state.is_connected {
                    format!("已连接 {}", state.main_link_badge())
                } else {
                    format!("发现 {} 个串口", state.ports.len())
                };
                ui.label(
                    RichText::new(status_str)
                        .size(11.5)
                        .color(palette.color32(idx::TEXT)),
                );

                // Right side counters (flat RTL emission — zero overlap, exact order `RX ... B  TX ... B  速率 ...  帧 ok ✓ / err ✗`)
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;

                    if let Some(since) = state.connected_since
                        && state.is_connected
                    {
                        let secs = since.elapsed().as_secs();
                        ui.label(
                            RichText::new(format!(
                                "{:02}:{:02}:{:02}",
                                secs / 3600,
                                (secs % 3600) / 60,
                                secs % 60
                            ))
                            .monospace()
                            .size(11.5)
                            .color(palette.color32(idx::TEXT)),
                        );
                        ui.label(
                            RichText::new("时长")
                                .size(11.5)
                                .color(palette.color32(idx::MUTED)),
                        );
                        ui.add_space(10.0);
                    }

                    // Frame: `帧 <ok> ✓ / <err> ✗` (emitted right-to-left)
                    let (xm_r, _) = ui.allocate_exact_size(vec2(10.0, 12.0), Sense::hover());
                    paint_icon_stroke(ui, xm_r.center(), 9.5, IconId::Xmark, palette.color32(idx::ERR), 2.0);
                    ui.label(
                        RichText::new(format!("{}", state.frame_err_count))
                            .monospace()
                            .size(11.5)
                            .color(palette.color32(idx::ERR)),
                    );
                    ui.label(
                        RichText::new("/")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                    let (ck_r, _) = ui.allocate_exact_size(vec2(11.0, 12.0), Sense::hover());
                    paint_icon_stroke(ui, ck_r.center(), 10.5, IconId::Check, palette.color32(idx::OK), 2.0);
                    ui.label(
                        RichText::new(format!("{}", state.frame_ok_count))
                            .monospace()
                            .size(11.5)
                            .color(palette.color32(idx::OK)),
                    );
                    ui.label(
                        RichText::new("帧")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );

                    ui.add_space(12.0);

                    // Rate: `速率 <rate>`
                    let rate_str = if state.rx_rate_bps >= 1024.0 * 1024.0 {
                        format!("{:.2} MB/s", state.rx_rate_bps / (1024.0 * 1024.0))
                    } else if state.rx_rate_bps >= 1024.0 {
                        format!("{:.1} KB/s", state.rx_rate_bps / 1024.0)
                    } else {
                        format!("{:.0} B/s", state.rx_rate_bps)
                    };
                    ui.label(
                        RichText::new(rate_str)
                            .monospace()
                            .size(11.5)
                            .color(palette.color32(idx::TEXT)),
                    );
                    ui.label(
                        RichText::new("速率")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );

                    ui.add_space(12.0);

                    // TX: `TX <n> B`
                    let tx_resp = ui
                        .label(
                            RichText::new(format!("{} B", state.total_tx_bytes))
                                .monospace()
                                .size(11.5)
                                .color(palette.color32(idx::TEXT)),
                        )
                        .interact(Sense::click())
                        .on_hover_text("双击清零收发统计计数");
                    ui.label(
                        RichText::new("TX")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );

                    ui.add_space(12.0);

                    // RX: `RX <n> B`
                    let rx_resp = ui
                        .label(
                            RichText::new(format!("{} B", state.total_rx_bytes))
                                .monospace()
                                .size(11.5)
                                .color(palette.color32(idx::TEXT)),
                        )
                        .interact(Sense::click())
                        .on_hover_text("双击清零收发统计计数");
                    ui.label(
                        RichText::new("RX")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );

                    if tx_resp.double_clicked() || rx_resp.double_clicked() {
                        state.total_rx_bytes = 0;
                        state.total_tx_bytes = 0;
                        state.frame_ok_count = 0;
                        state.frame_err_count = 0;
                    }
                });
            });
        });

    // 1. Left collapsible & reorderable 5-card sidebar (exact v1.8.5 260ms CubicOut: 276px ↔ 54px)
    let total_w = ui.available_width();
    state.last_left_sidebar_rect = draw_session_sidebar(ui, palette, state, templates, None, &mut out);
    let left_w = state.last_left_sidebar_rect.width();

    // 2. Right collapsible drawer (exact WPF v1.8.5 `ToolsColDef`: default 444px, min 404px,
    //    dynamically clamped so center pane always keeps >= 540px on normal / >= 440px on narrow
    //    windows; single-source-of-truth `state.right_drawer_width` with explicit 6px `FramesSplitter`
    //    instead of egui's opaque `PanelState`, eliminating width drift/corruption across tab switches!)
    const RIGHT_DRAWER_DEFAULT_W: f32 = 444.0;
    const RIGHT_DRAWER_MIN_W: f32 = 404.0;
    const RIGHT_DRAWER_MAX_CAP: f32 = 560.0;
    const SPLITTER_W: f32 = 6.0;

    let drawer_t = animate_scalar(
        ui.ctx(),
        Id::NULL.with("debug_right_drawer_t"),
        if state.show_right_drawer { 1.0 } else { 0.0 },
        0.26,
        EaseKind::CubicOut,
    );
    let drawer_visible = state.show_right_drawer || drawer_t > 0.005;
    if drawer_visible {
        let center_min = if total_w >= 1180.0 { 540.0 } else { 440.0 };
        let max_right_w =
            (total_w - left_w - center_min - SPLITTER_W).clamp(RIGHT_DRAWER_MIN_W, RIGHT_DRAWER_MAX_CAP);
        if !state.right_drawer_width.is_finite() {
            state.right_drawer_width = RIGHT_DRAWER_DEFAULT_W;
        }
        let target_w = state.right_drawer_width.clamp(RIGHT_DRAWER_MIN_W, max_right_w);
        let settled_open = state.show_right_drawer && drawer_t >= 0.995;
        let cur_w = if settled_open {
            target_w
        } else {
            (target_w * drawer_t).max(1.0)
        };
        let slide_x = if settled_open {
            0.0
        } else {
            (1.0 - drawer_t) * 28.0
        };
        let op = if settled_open {
            1.0
        } else if state.show_right_drawer {
            lerp_f32(0.25, 1.0, drawer_t)
        } else {
            lerp_f32(0.20, 1.0, 1.0 - quad_ease_in(1.0 - drawer_t))
        };

        Panel::right("debug_right_drawer")
            .resizable(false)
            .show_separator_line(false)
            .exact_size(cur_w)
            .frame(
                egui::Frame::new()
                    .fill(palette.color32(idx::MAIN_BG))
                    .inner_margin(Margin {
                        left: 0,
                        right: 8,
                        top: 8,
                        bottom: 8,
                    }),
            )
            .show(ui, |ui| {
                let (clip_r, _) =
                    ui.allocate_exact_size(ui.available_size().max(vec2(1.0, 1.0)), Sense::empty());
                let locked_r = Rect::from_min_size(
                    Pos2::new(clip_r.left() + slide_x, clip_r.top()),
                    vec2((target_w - 8.0).max(200.0), clip_r.height().max(0.0)),
                );
                let _ = paint_clipped_child(
                    ui,
                    "right_drawer_slide_host",
                    clip_r,
                    locked_r,
                    op,
                    false,
                    |ui| {
                        draw_right_drawer(ui, palette, state, &mut out);
                    },
                );
            });

        // Explicit 6px WPF-style `FramesSplitter` (disabled during view/drawer slide transitions!)
        Panel::right("debug_right_drawer_splitter")
            .resizable(false)
            .show_separator_line(false)
            .exact_size(SPLITTER_W)
            .frame(egui::Frame::new().fill(palette.color32(idx::MAIN_BG)))
            .show(ui, |ui| {
                let splitter_sense = if settled_open && !state.view_transitioning {
                    Sense::click_and_drag()
                } else {
                    Sense::empty()
                };
                let (sr, sresp) =
                    ui.allocate_exact_size(ui.available_size().max(vec2(SPLITTER_W, 1.0)), splitter_sense);
                if settled_open && !state.view_transitioning {
                    let active = sresp.hovered() || sresp.dragged();
                    if active {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                        let bar_h = (sr.height() * 0.24).clamp(48.0, 140.0);
                        let bar_r = Rect::from_center_size(sr.center(), vec2(2.5, bar_h));
                        ui.painter().rect_filled(
                            bar_r,
                            CornerRadius::same(2),
                            if sresp.dragged() {
                                palette.color32(idx::ACCENT)
                            } else {
                                palette.color32(idx::CONTROL_BORDER)
                            },
                        );
                    }
                    if sresp.dragged() {
                        let dx = sresp.drag_delta().x;
                        if dx.is_finite() && dx.abs() > 0.0 {
                            state.right_drawer_width =
                                (target_w - dx).clamp(RIGHT_DRAWER_MIN_W, max_right_w);
                            out.settings_changed = true;
                        }
                    }
                    if sresp.double_clicked() {
                        state.right_drawer_width =
                            RIGHT_DRAWER_DEFAULT_W.clamp(RIGHT_DRAWER_MIN_W, max_right_w);
                        out.settings_changed = true;
                    }
                    let _ = sresp.on_hover_text("左右拖动调整宽度 · 双击还原默认宽度");
                }
            });
    } else {
        state.last_right_drawer_rect = Rect::NOTHING;
    }

    // 3. Center area: Rx high-throughput viewer + 6px WPF `ComposerSplitter` + Bottom AGY Tx composer
    let center_resp = egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(palette.color32(idx::MAIN_BG))
                .inner_margin(Margin {
                    left: 4,
                    right: if drawer_visible { 0 } else { 8 },
                    top: 8,
                    bottom: 8,
                }),
        )
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            const COMPOSER_SPLITTER_H: f32 = 6.0;
            const COMPOSER_DEFAULT_H: f32 = 168.0;
            const COMPOSER_MIN_H: f32 = 136.0;
            const COMPOSER_MAX_H: f32 = 380.0;
            const RX_MIN_H: f32 = 180.0;

            let avail_h = ui.available_height();
            let max_composer_h = (avail_h - RX_MIN_H - COMPOSER_SPLITTER_H)
                .clamp(COMPOSER_MIN_H, COMPOSER_MAX_H);
            if !state.composer_height.is_finite() {
                state.composer_height = COMPOSER_DEFAULT_H;
            }
            let composer_h = state.composer_height.clamp(COMPOSER_MIN_H, max_composer_h);
            let rx_h = (avail_h - composer_h - COMPOSER_SPLITTER_H).max(RX_MIN_H);

            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), rx_h),
                Layout::top_down(Align::LEFT),
                |ui| {
                    draw_rx_card(ui, palette, perf, state, &mut out);
                },
            );

            // 6px horizontal `ComposerSplitter` matching WPF v1.8.5 `RowGridSplitter`
            let splitter_sense = if !state.view_transitioning {
                Sense::click_and_drag()
            } else {
                Sense::empty()
            };
            let (hsr, hsresp) = ui.allocate_exact_size(
                vec2(ui.available_width().max(1.0), COMPOSER_SPLITTER_H),
                splitter_sense,
            );
            if !state.view_transitioning {
                let active = hsresp.hovered() || hsresp.dragged();
                if active {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    let bar_w = (hsr.width() * 0.16).clamp(48.0, 140.0);
                    let bar_r = Rect::from_center_size(hsr.center(), vec2(bar_w, 3.0));
                    ui.painter().rect_filled(
                        bar_r,
                        CornerRadius::same(2),
                        if hsresp.dragged() {
                            palette.color32(idx::ACCENT)
                        } else {
                            palette.color32(idx::CONTROL_BORDER)
                        },
                    );
                }
                if hsresp.dragged() {
                    let dy = hsresp.drag_delta().y;
                    if dy.is_finite() && dy.abs() > 0.0 {
                        state.composer_height =
                            (composer_h - dy).clamp(COMPOSER_MIN_H, max_composer_h);
                        out.settings_changed = true;
                    }
                }
                if hsresp.double_clicked() {
                    state.composer_height =
                        COMPOSER_DEFAULT_H.clamp(COMPOSER_MIN_H, max_composer_h);
                    out.settings_changed = true;
                }
                let _ = hsresp.on_hover_text("上下拖动调整发送区高度 · 双击还原默认高度");
            }

            let composer_alloc_h = composer_h.min(ui.available_height().max(1.0));
            let comp_resp = ui.allocate_ui_with_layout(
                vec2(ui.available_width(), composer_alloc_h),
                Layout::top_down(Align::LEFT),
                |ui| {
                    draw_tx_composer_card(ui, palette, state, &mut out, false);
                },
            );
            state.last_composer_rect = comp_resp.response.rect;
        });
    state.last_center_pane_rect = center_resp.response.rect;

    out
}

pub(crate) struct UltraSidebar<'a> {
    pub slot: usize,
    pub alias: &'a mut String,
    pub collapsed: &'a mut bool,
}

/// Both views use the same left panel and card order. Ultra adds an inline
/// device name and keeps its collapse toggle independent of the main view.
pub(crate) fn draw_session_sidebar(
    ui: &mut Ui,
    palette: &mut Palette52,
    state: &mut DebugViewState,
    templates: &[FrameTemplate],
    mut ultra: Option<UltraSidebar<'_>>,
    out: &mut DebugViewOutput,
) -> Rect {
    let (panel, width_id, mut collapsed) = match &ultra {
        Some(host) => (
            Panel::left(Id::NULL.with(("ultra_sidebar", host.slot))),
            Id::NULL.with("ultra_sidebar_width"),
            *host.collapsed,
        ),
        None => (
            Panel::left("debug_left_sidebar"),
            Id::NULL.with("debug_sidebar_width"),
            state.sidebar_collapsed,
        ),
    };
    let width = animate_scalar(
        ui.ctx(), width_id, if collapsed { 54.0 } else { 276.0 }, 0.26, EaseKind::CubicOut,
    );
    let expand_t = ((width - 54.0) / (276.0 - 54.0)).clamp(0.0, 1.0);
    let panel = panel
        .resizable(false)
        .show_separator_line(false)
        .exact_size(width)
        .frame(
            egui::Frame::new()
                .fill(palette.color32(idx::MAIN_BG))
                .inner_margin(Margin { left: 8, right: 2, top: 6, bottom: 8 }),
        )
        .show(ui, |ui| {
            let name = ultra.as_mut().map(|host| (host.slot, &mut *host.alias));
            collapsed = draw_sidebar_contents(ui, palette, state, templates, expand_t, collapsed, name, out);
        });
    if let Some(host) = ultra {
        *host.collapsed = collapsed;
    } else if state.sidebar_collapsed != collapsed {
        state.sidebar_collapsed = collapsed;
        out.settings_changed = true;
    }

    // QuickColorPopover for TX / RX color buttons in Card 3 (`rxcfg`)
    if let Some(picked) =
        draw_quick_color_popover(ui.ctx(), palette, "debug_txrx_color_pop", &mut state.quick_color_pop)
    {
        let token_idx = if state.quick_color_is_tx {
            idx::TX
        } else {
            idx::RX
        };
        palette.set_token(token_idx, picked.opaque());
        out.palette_changed = true;
    }

    panel.response.rect
}

#[allow(clippy::too_many_arguments)]
fn draw_sidebar_contents(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    templates: &[FrameTemplate],
    expand_t: f32,
    mut collapsed: bool,
    name: Option<(usize, &mut String)>,
    out: &mut DebugViewOutput,
) -> bool {
    let now_sec = ui.ctx().input(|i| i.time);
    let anim_on = animations_enabled(ui.ctx());

    // Track exact v1.8.5 `AnimateSidebarCollapsed` staggered transition clock (MainWindow.xaml.cs:2422-2476):
    // Collapse (276 -> 54, 260ms CubicOut):
    //   - Expanded cards: locked 260px width sliding out left edge, opacity 1->0 in 140ms
    //   - Header title: X 0->-14 (180ms), opacity 1->0 (140ms)
    //   - Collapsed 54px rail: staggered 95ms delay, then opacity 0->1 & X -10->0 in 165ms (zero ghost overlap!)
    // Expand (54 -> 276, 260ms CubicOut):
    //   - Collapsed 54px rail: opacity 1->0 in 90ms, X 0->-10 in 120ms
    //   - Expanded cards: staggered 40ms delay, then opacity 0->1 in 200ms while sliding in from left edge
    //   - Header title: X -14->0 (260ms), opacity 0->1 (200ms)
    if !state.sidebar_anim_initialized || !anim_on {
        state.sidebar_anim_initialized = true;
        state.sidebar_anim_target_collapsed = collapsed;
        state.sidebar_anim_start_sec = None;
    } else if state.sidebar_anim_target_collapsed != collapsed {
        state.sidebar_anim_target_collapsed = collapsed;
        state.sidebar_anim_start_sec = Some(now_sec);
    }

    let (scroll_op, rail_op, rail_dx, title_op, title_dx, sidebar_stagger_active) =
        if let Some(t0) = state.sidebar_anim_start_sec {
            let elapsed = (now_sec - t0).max(0.0) as f32;
            let done = !elapsed.is_finite() || elapsed >= 0.265;
            if done {
                state.sidebar_anim_start_sec = None;
                if collapsed {
                    (0.0, 1.0, 0.0, 0.0, -14.0, false)
                } else {
                    (1.0, 0.0, -10.0, 1.0, 0.0, false)
                }
            } else if collapsed {
                let s_op = 1.0 - cubic_ease_out((elapsed / 0.14).clamp(0.0, 1.0));
                let r_t = cubic_ease_out(((elapsed - 0.095).max(0.0) / 0.165).clamp(0.0, 1.0));
                let t_op = 1.0 - cubic_ease_out((elapsed / 0.14).clamp(0.0, 1.0));
                let t_dx = lerp_f32(0.0, -14.0, cubic_ease_out((elapsed / 0.18).clamp(0.0, 1.0)));
                (s_op, r_t, lerp_f32(-10.0, 0.0, r_t), t_op, t_dx, true)
            } else {
                let r_op = 1.0 - cubic_ease_out((elapsed / 0.09).clamp(0.0, 1.0));
                let r_dx = lerp_f32(0.0, -10.0, cubic_ease_out((elapsed / 0.12).clamp(0.0, 1.0)));
                let s_op = cubic_ease_out(((elapsed - 0.04).max(0.0) / 0.20).clamp(0.0, 1.0));
                let t_op = cubic_ease_out((elapsed / 0.20).clamp(0.0, 1.0));
                let t_dx = lerp_f32(-14.0, 0.0, cubic_ease_out((elapsed / 0.26).clamp(0.0, 1.0)));
                (s_op, r_op, r_dx, t_op, t_dx, true)
            }
        } else if collapsed {
            (0.0, 1.0, 0.0, 0.0, -14.0, false)
        } else {
            (1.0, 0.0, -10.0, 1.0, 0.0, false)
        };

    if sidebar_stagger_active {
        ui.ctx().request_repaint();
    }

    // Shared 28px header bar: title glides left & fades while toggle button glides smoothly right <-> centered!
    let full_avail = ui.available_rect_before_wrap();
    let (hdr_r, _) = ui.allocate_exact_size(vec2(full_avail.width().max(32.0), 28.0), Sense::hover());
    if title_op > 0.01 {
        let title_col = scale_alpha(palette.color32(idx::TEXT), title_op);
        ui.painter().with_clip_rect(hdr_r).text(
            Pos2::new(hdr_r.left() + 4.0 + title_dx, hdr_r.center().y),
            Align2::LEFT_CENTER,
            "会话配置",
            FontId::new(12.5, FontFamily::Proportional),
            title_col,
        );
    }
    let btn_sz = 26.0_f32;
    let expanded_btn_x = (hdr_r.right() - btn_sz - 6.0).max(hdr_r.left());
    let collapsed_btn_x = hdr_r.left() + ((hdr_r.width() - btn_sz) * 0.5).max(0.0);
    let btn_x = lerp_f32(collapsed_btn_x, expanded_btn_x, expand_t);
    let btn_r = Rect::from_min_size(
        Pos2::new(btn_x, hdr_r.center().y - btn_sz * 0.5),
        vec2(btn_sz, btn_sz),
    );
    let is_ultra = name.is_some();
    if let Some((slot, alias)) = name
        && !collapsed && expand_t > 0.95
    {
        let field = hdr_r.with_min_x(hdr_r.left() + 68.).with_max_x(btn_r.left() - 6.);
        let edit = ui.place(
            field,
            egui::TextEdit::singleline(alias)
                .id_salt(("ultra-device-name", slot))
                .align(Align2::LEFT_CENTER)
                .hint_text(format!("设备 {}", slot + 1))
                .char_limit(18),
        );
        out.settings_changed |= edit.on_hover_text("编辑设备名称").changed();
    }
    let _ = paint_clipped_child(ui, "sidebar_toggle_btn_host", hdr_r, btn_r, 1.0, false, |ui| {
        if borderless_icon_btn(
            ui,
            palette,
            IconId::SidebarLeft,
            btn_sz,
            15.5,
            if collapsed { "展开左侧会话配置栏" } else { "收起左侧会话配置栏" },
            false,
            false,
        )
        .clicked()
        {
            state.card_drag.reset_all();
            collapsed = !collapsed;
        }
    });
    ui.add_space(2.0);

    let (mut body_clip_r, _) =
        ui.allocate_exact_size(ui.available_size().max(vec2(1.0, 1.0)), Sense::hover());
    if is_ultra && !collapsed && expand_t > 0.95 && state.serial_open_error.is_none()
        && let Some((message, error)) = &state.hot_hint
    {
        let status = body_clip_r.with_min_y(body_clip_r.bottom() - 24.).shrink2(vec2(4., 0.));
        body_clip_r.max.y = status.top() - 4.;
        let text = RichText::new(message).size(11.5)
            .color(palette.color32(if *error { idx::ERR } else { idx::MUTED }));
        ui.place(status, egui::Label::new(text).truncate()).on_hover_text(message);
    }

    // Layer A: Expanded 5-card scrollable column (locked to constant 266px width + permanent 6px right gutter
    // matching WPF MainWindow.xaml:1022 so enabling Parse/Log NEVER changes card width or bounces borders!)
    if scroll_op > 0.005 {
        let locked_scroll_w = 266.0_f32;
        let card_gutter_right = 6.0_f32;
        let slide_left = body_clip_r.width() - locked_scroll_w;
        let scroll_host_r = Rect::from_min_size(
            Pos2::new(body_clip_r.left() + slide_left, body_clip_r.top()),
            vec2(locked_scroll_w, body_clip_r.height().max(0.0)),
        );
        let cards_interactive = !collapsed && scroll_op >= 0.95 && expand_t >= 0.95;

        let _ = paint_clipped_child(
            ui,
            "sidebar_expanded_layer",
            body_clip_r,
            scroll_host_r,
            scroll_op,
            !cards_interactive,
            |ui| {

            let ptr_pos = ui.ctx().input(|i| i.pointer.interact_pos());
            let pointer_down = ui.ctx().input(|i| i.pointer.primary_down());

            // Smooth v1.8.5 CardPins (240ms slide-out/in) & CardParse/CardLog (220/200ms body expand/collapse)
            let pins_vis_t = animate_bool_cubic(
                ui.ctx(),
                ui.scope_id().with("sidebar_card_pins_vis"),
                state.conn_type_index == 0,
                0.24,
                0.24,
            );
            let parse_exp_t = animate_bool_cubic(
                ui.ctx(),
                ui.scope_id().with("sidebar_card_parse_expand"),
                state.parse_enabled,
                0.22,
                0.20,
            );
            let log_exp_t = animate_bool_cubic(
                ui.ctx(),
                ui.scope_id().with("sidebar_card_log_expand"),
                state.log_active,
                0.22,
                0.20,
            );

            let scroll_out = ScrollArea::vertical()
                .id_salt("debug_sidebar_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let scroll_origin = ui.cursor().min;
                    // Constant card width independent of scrollbar visibility (0.00px horizontal bounce!)
                    let avail_w = (locked_scroll_w - card_gutter_right).max(180.0);
                    state.last_sidebar_card_width = avail_w;
                    let card_order = state.sidebar_card_order.clone();

                    // Build visible card metric list for real-time drag-reorder math
                    let mut visible_metrics: Vec<DragCardMetric> = Vec::with_capacity(card_order.len());
                    {
                        let mut y = 0.0_f32;
                        for key in &card_order {
                            if key == "pins" && state.conn_type_index != 0 && pins_vis_t <= 0.005 {
                                continue;
                            }
                            let h = state
                                .card_drag
                                .card_heights
                                .get(key)
                                .copied()
                                .unwrap_or_else(|| match key.as_str() {
                                    "conn" => 256.0,
                                    "pins" => state.pins_natural_h,
                                    "rxcfg" => 176.0,
                                    "parse" => {
                                        if state.parse_enabled {
                                            38.0 + state.parse_body_h
                                        } else {
                                            38.0
                                        }
                                    }
                                    "log" => {
                                        if state.log_active {
                                            38.0 + state.log_body_h
                                        } else {
                                            38.0
                                        }
                                    }
                                    _ => 80.0,
                                });
                            visible_metrics.push(DragCardMetric {
                                key: key.clone(),
                                base_top: y,
                                actual_h: h,
                                slot_h: h + SIDEBAR_CARD_GAP,
                            });
                            y += h + SIDEBAR_CARD_GAP;
                        }
                    }

                    // Step drag state BEFORE painting cards so displacements & drop-slot are 0-frame-lag!
                    if cards_interactive && state.card_drag.active_key.is_some() {
                        if pointer_down {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                            if let Some(ptr) = ptr_pos {
                                let ptr_content_y = ptr.y - scroll_origin.y;
                                state.card_drag.update_drag(
                                    ptr_content_y,
                                    &visible_metrics,
                                    now_sec,
                                    anim_on,
                                );
                            }
                        } else if state.card_drag.finish_drop(
                            &mut state.sidebar_card_order,
                            now_sec,
                            anim_on,
                        ) {
                            out.settings_changed = true;
                        }
                    }

                    let is_dragging_any = state.card_drag.is_dragging;
                    let dragged_key = if is_dragging_any {
                        state.card_drag.active_key.clone()
                    } else {
                        None
                    };

                    // Paint exact v1.8.5 CardDropSlot BEHIND cards while dragging (200ms CubicOut Y glide)
                    if is_dragging_any {
                        let (slot_y, slot_anim) = state.card_drag.drop_slot_y.sample(now_sec, anim_on);
                        if slot_anim {
                            ui.ctx().request_repaint();
                        }
                        let slot_rect = Rect::from_min_size(
                            Pos2::new(scroll_origin.x, scroll_origin.y + slot_y),
                            vec2(avail_w, state.card_drag.drag_actual_h.max(32.0)),
                        );
                        ui.painter().rect_filled(
                            slot_rect,
                            CornerRadius::same(14),
                            scale_alpha(palette.color32(idx::TINT_BG), 0.65),
                        );
                        paint_dashed_rounded_rect(
                            ui.painter(),
                            slot_rect.shrink(0.75),
                            14.0,
                            Stroke::new(1.35, scale_alpha(palette.color32(idx::ACCENT), 0.55)),
                            5.0,
                            3.5,
                        );
                    }

                    // Render each visible card in order with smooth Y displacement & drop-settle
                    let active_order = state.sidebar_card_order.clone();
                    let mut any_card_anim = false;
                    let mut ghost_render_info: Option<(String, f32)> = None;
                    let mut pending_scroll_rect: Option<Rect> = None;

                    for card_key in &active_order {
                        if card_key == "pins" && state.conn_type_index != 0 && pins_vis_t <= 0.005 {
                            continue;
                        }

                        let is_this_dragged = dragged_key.as_deref() == Some(card_key.as_str());
                        if is_this_dragged {
                            let placeholder_h = state.card_drag.drag_actual_h.max(34.0);
                            let _ = ui.allocate_exact_size(vec2(avail_w, placeholder_h), Sense::hover());
                            ui.add_space(SIDEBAR_CARD_GAP);
                            ghost_render_info = Some((card_key.clone(), placeholder_h));
                            continue;
                        }

                        let (dy, off_anim) =
                            state.card_drag.sample_card_offset(card_key, now_sec, anim_on);
                        if off_anim {
                            any_card_anim = true;
                        }

                        // Special v1.8.5 240ms slide-out/in for `pins` when switching Serial <-> TCP/SSH
                        if card_key == "pins" && pins_vis_t < 0.995 {
                            let natural_h = state.pins_natural_h.max(88.0);
                            let cur_h = (natural_h * pins_vis_t).max(0.0);
                            let cur_gap = SIDEBAR_CARD_GAP * pins_vis_t;
                            let (slot_r, _) =
                                ui.allocate_exact_size(vec2(avail_w, cur_h), Sense::hover());
                            let slide_x = -(1.0 - pins_vis_t) * avail_w.max(180.0);
                            let op = if state.conn_type_index == 0 {
                                pins_vis_t
                            } else {
                                1.0 - quad_ease_in(1.0 - pins_vis_t)
                            };
                            let inner_r = Rect::from_min_size(
                                Pos2::new(slot_r.left() + slide_x, slot_r.top() + dy),
                                vec2(avail_w, natural_h),
                            );
                            let _ = paint_clipped_child(
                                ui,
                                "sidebar_pins_slide_child",
                                slot_r,
                                inner_r,
                                op.clamp(0.0, 1.0),
                                false,
                                |ui| {
                                    let _ = draw_single_sidebar_card(
                                        ui,
                                        palette,
                                        state,
                                        templates,
                                        out,
                                        card_key,
                                        avail_w,
                                        scroll_origin.y,
                                        parse_exp_t,
                                        log_exp_t,
                                        false,
                                    );
                                },
                            );
                            if cur_gap > 0.1 {
                                ui.add_space(cur_gap);
                            }
                            continue;
                        }

                        let card_top_before = ui.cursor().min.y;
                        let use_y_shift = is_dragging_any || dy.abs() > 0.25;
                        let card_h = if use_y_shift {
                            let cached_h = state
                                .card_drag
                                .card_heights
                                .get(card_key)
                                .copied()
                                .unwrap_or(96.0);
                            let (base_rect, _) =
                                ui.allocate_exact_size(vec2(avail_w, cached_h), Sense::hover());
                            let shifted = base_rect.translate(vec2(0.0, dy));
                            let clip_y = ui.clip_rect();
                            let _ = paint_clipped_child(
                                ui,
                                ("sidebar_card_shifted", card_key.as_str()),
                                clip_y,
                                shifted,
                                1.0,
                                false,
                                |ui| {
                                    let _ = draw_single_sidebar_card(
                                        ui,
                                        palette,
                                        state,
                                        templates,
                                        out,
                                        card_key,
                                        avail_w,
                                        scroll_origin.y,
                                        parse_exp_t,
                                        log_exp_t,
                                        false,
                                    );
                                },
                            );
                            ui.add_space(SIDEBAR_CARD_GAP);
                            cached_h
                        } else {
                            let measured_h = draw_single_sidebar_card(
                                ui,
                                palette,
                                state,
                                templates,
                                out,
                                card_key,
                                avail_w,
                                scroll_origin.y,
                                parse_exp_t,
                                log_exp_t,
                                false,
                            );
                            state
                                .card_drag
                                .card_heights
                                .insert(card_key.clone(), measured_h);
                            if card_key == "pins" && pins_vis_t >= 0.995 && measured_h > 40.0 {
                                state.pins_natural_h = measured_h;
                            }
                            ui.add_space(SIDEBAR_CARD_GAP);
                            measured_h
                        };

                        if cards_interactive
                            && state.pending_rail_scroll_card.as_deref() == Some(card_key.as_str())
                        {
                            pending_scroll_rect = Some(Rect::from_min_size(
                                Pos2::new(scroll_origin.x, card_top_before),
                                vec2(avail_w, card_h),
                            ));
                        }
                    }

                    if let Some(target_r) = pending_scroll_rect {
                        ui.scroll_to_rect(target_r, Some(Align::TOP));
                        state.pending_rail_scroll_card = None;
                    }

                    if any_card_anim {
                        ui.ctx().request_repaint();
                    }

                    // Auto-scroll smoothly when dragging within 28px of top/bottom of sidebar scroll viewport
                    if ghost_render_info.is_some() {
                        let vp = ui.clip_rect();
                        if let Some(ptr) = ptr_pos {
                            if ptr.y < vp.top() + 28.0 && scroll_origin.y < vp.top() - 0.5 {
                                ui.scroll_with_delta(vec2(0.0, 8.0));
                                ui.ctx().request_repaint();
                            } else if ptr.y > vp.bottom() - 28.0 {
                                ui.scroll_with_delta(vec2(0.0, -8.0));
                                ui.ctx().request_repaint();
                            }
                        }
                    }

                    (scroll_origin, avail_w, ghost_render_info)
                });

            let (scroll_origin, avail_w, ghost_render_info) = scroll_out.inner;
            let scroll_vp = scroll_out.inner_rect;
            if let Some((ghost_key, ghost_h)) = ghost_render_info {
                let (scale, scale_anim) = state.card_drag.ghost_scale.sample(now_sec, anim_on);
                if scale_anim {
                    ui.ctx().request_repaint();
                }
                let raw_screen_y = scroll_origin.y + state.card_drag.ghost_top_y;
                let clamped_y = raw_screen_y.clamp(
                    scroll_vp.top() - 12.0,
                    (scroll_vp.bottom() - 28.0).max(scroll_vp.top()),
                );
                let scaled_w = avail_w * scale;
                let dx_scale = (scaled_w - avail_w) * 0.5;
                let ghost_pos = Pos2::new(scroll_origin.x - dx_scale, clamped_y);
                let _ = ghost_h;

                egui::Area::new(Id::NULL.with("sidebar_card_drag_ghost_overlay"))
                    .order(Order::Foreground)
                    .interactable(false)
                    .fade_in(false)
                    .fixed_pos(ghost_pos)
                    .show(ui.ctx(), |ui| {
                        ui.multiply_opacity(0.90);
                        ui.set_width(scaled_w);
                        ui.push_id("sidebar_card_ghost_render", |ui| {
                            let _ = draw_single_sidebar_card(
                                ui,
                                palette,
                                state,
                                templates,
                                out,
                                &ghost_key,
                                scaled_w,
                                scroll_origin.y,
                                parse_exp_t,
                                log_exp_t,
                                true,
                            );
                        });
                    });
            }
        });
    }

    // Layer B: Collapsed 54px Icon Rail (exact v1.8.5 staggered entry/exit with live card order & click-to-scroll!)
    if rail_op > 0.005 {
        let rail_w = 42.0_f32;
        let rail_rect = Rect::from_min_size(
            Pos2::new(body_clip_r.left() + rail_dx, body_clip_r.top() + 2.0),
            vec2(rail_w, (body_clip_r.height() - 2.0).max(0.0)),
        );
        let rail_interactive = collapsed && rail_op >= 0.85;
        let _ = paint_clipped_child(
            ui,
            "sidebar_collapsed_rail_layer",
            body_clip_r,
            rail_rect,
            rail_op,
            !rail_interactive,
            |ui| {
            palette
                .card_frame()
                .inner_margin(Margin::symmetric(3, 10))
                .show(ui, |ui| {
                    ui.set_min_height((rail_rect.height() - 20.0).max(160.0));
                    ui.vertical_centered(|ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        let rail_order = state.sidebar_card_order.clone();
                        for key in &rail_order {
                            if key == "pins" && state.conn_type_index != 0 {
                                continue;
                            }
                            let (ico, tip, dot) = match key.as_str() {
                                "conn" => (
                                    IconId::Plug,
                                    "展开 · 连接",
                                    if state.is_connected {
                                        Some(palette.color32(idx::OK))
                                    } else if state.is_connecting {
                                        Some(palette.color32(idx::WARN))
                                    } else {
                                        None
                                    },
                                ),
                                "pins" => (IconId::Cpu, "展开 · 信号线", None),
                                "rxcfg" => (IconId::Sliders, "展开 · 接收设置", None),
                                "parse" => (
                                    IconId::Layers,
                                    "展开 · 帧解析",
                                    state.parse_enabled.then(|| palette.color32(idx::ACCENT)),
                                ),
                                "log" => (
                                    IconId::Log,
                                    "展开 · 会话日志",
                                    state.log_active.then(|| palette.color32(idx::ERR)),
                                ),
                                _ => continue,
                            };
                            let resp = borderless_icon_btn(
                                ui,
                                palette,
                                ico,
                                34.0,
                                17.0,
                                tip,
                                false,
                                false,
                            );
                            if let Some(d_col) = dot {
                                ui.painter().circle_filled(
                                    Pos2::new(resp.rect.right() - 5.0, resp.rect.top() + 5.0),
                                    3.6,
                                    d_col,
                                );
                            }
                            if resp.clicked() {
                                collapsed = false;
                                state.pending_rail_scroll_card = Some(key.clone());
                            }
                        }
                    });
                });
        });
    }
    collapsed
}

/// Render one sidebar card (`conn` / `pins` / `rxcfg` / `parse` / `log`) with exact v1.8.5
/// full-header drag grab (`CardDragHandleStyle`), elevated ghost shadow when floating, and smooth
/// collapsible body transitions (`CardParse` / `CardLog`). Returns the rendered card height.
#[allow(clippy::too_many_arguments)]
fn draw_single_sidebar_card(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    templates: &[FrameTemplate],
    out: &mut DebugViewOutput,
    card_key: &str,
    card_w: f32,
    scroll_origin_y: f32,
    parse_exp_t: f32,
    log_exp_t: f32,
    is_ghost: bool,
) -> f32 {
    let (ico, title) = match card_key {
        "conn" => (IconId::Plug, "连接"),
        "pins" => (IconId::Cpu, "信号线"),
        "rxcfg" => (IconId::Sliders, "接收设置"),
        "parse" => (IconId::Layers, "帧解析"),
        "log" => (IconId::Log, "会话日志"),
        _ => return 0.0,
    };

    let mut frame = palette.card_frame().inner_margin(Margin::same(0));
    if is_ghost {
        frame = frame
            .stroke(Stroke::new(1.15, palette.color32(idx::CONTROL_BORDER)))
            .shadow(egui::Shadow {
                offset: [0, 6],
                blur: 18,
                spread: 0,
                color: Color32::from_black_alpha(if palette.is_dark_theme() { 96 } else { 44 }),
            });
    }

    let hdr_h = if matches!(card_key, "parse" | "log") {
        38.0
    } else {
        34.0
    };

    let card_resp = frame
        .show(ui, |ui| {
            ui.set_width(card_w);
            ui.set_max_width(card_w);

            // Exact 34/38px Card Header: entire bar is drag-grab zone (excluding right interactive switch!)
            let (hdr_rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), hdr_h), Sense::hover());

            // Interactive drag zone spans full header except right switch region on parse/log
            let drag_right_reserve = match card_key {
                "parse" | "log" => 52.0,
                _ => 0.0,
            };
            let drag_zone = Rect::from_min_max(
                hdr_rect.min,
                Pos2::new(
                    (hdr_rect.right() - drag_right_reserve).max(hdr_rect.left() + 40.0),
                    hdr_rect.bottom(),
                ),
            );
            let hdr_drag_resp = if !is_ghost {
                Some(ui.interact(
                    drag_zone,
                    Id::NULL.with(("sidebar_card_hdr_drag", card_key)),
                    Sense::click_and_drag(),
                ))
            } else {
                None
            };

            // Left icon + title
            paint_icon(
                ui,
                Pos2::new(hdr_rect.left() + 17.0, hdr_rect.center().y),
                14.5,
                ico,
                palette.color32(idx::MUTED),
            );
            ui.painter().text(
                Pos2::new(hdr_rect.left() + 30.0, hdr_rect.center().y),
                Align2::LEFT_CENTER,
                title,
                FontId::new(12.5, FontFamily::Proportional),
                palette.color32(idx::TEXT),
            );

            // Exact v1.8.5 `CardDragHandleStyle`: centered 6-dot pill (CornerRadius 6, Fill hover bg, 0.52→0.95 opacity)
            let grip_pill_rect = Rect::from_center_size(hdr_rect.center(), vec2(32.0, 20.0));
            let grip_hovered = !is_ghost
                && hdr_drag_resp.as_ref().is_some_and(|r| {
                    r.hovered()
                        && ui
                            .ctx()
                            .input(|i| i.pointer.hover_pos())
                            .is_some_and(|p| grip_pill_rect.expand(4.0).contains(p))
                });
            let grip_hov_t = if is_ghost {
                1.0
            } else {
                animate_hover(
                    ui.ctx(),
                    Id::NULL.with(("card_grip_pill_hov", card_key)),
                    grip_hovered || state.card_drag.active_key.as_deref() == Some(card_key),
                )
            };
            if grip_hov_t > 0.01 {
                ui.painter().rect_filled(
                    grip_pill_rect,
                    CornerRadius::same(6),
                    scale_alpha(palette.color32(idx::FILL), grip_hov_t),
                );
            }
            let grip_alpha = lerp_f32(0.52, 0.95, grip_hov_t);
            let grip_col = scale_alpha(palette.color32(idx::MUTED), grip_alpha);
            paint_icon_stroke(ui, grip_pill_rect.center(), 15.5, IconId::GripH, grip_col, 2.1);

            if let Some(ref resp) = hdr_drag_resp {
                if resp.is_pointer_button_down_on()
                    && state.card_drag.active_key.is_none()
                    && let Some(ptr) = ui.ctx().input(|i| i.pointer.interact_pos())
                {
                    state.card_drag.begin_press(
                        card_key,
                        ptr.y - scroll_origin_y,
                        hdr_rect.top() - scroll_origin_y,
                    );
                }
                if state.card_drag.active_key.is_some() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                } else if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                }
                if grip_hovered && state.card_drag.active_key.is_none() {
                    resp.clone().on_hover_text("按住上下拖动可调整卡片顺序");
                }
            }

            // Right header accessory (ConnPillBadge / PinStatus / Parse switch / Log switch)
            let right_r = Rect::from_min_max(
                Pos2::new(hdr_rect.center().x + 20.0, hdr_rect.top()),
                Pos2::new(hdr_rect.right() - 10.0, hdr_rect.bottom()),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(right_r), |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    match card_key {
                        "conn" => {
                            let (bg, dot_c, fg, txt, pill_w) = if state.is_connected {
                                (
                                    palette.color32(idx::OK_BG),
                                    palette.color32(idx::OK),
                                    palette.ok_text_color(),
                                    "已连接",
                                    58.0,
                                )
                            } else if state.is_connecting {
                                let pulse = if animations_enabled(ui.ctx()) {
                                    let t = ui.ctx().input(|i| i.time);
                                    0.45 + 0.55 * ((t * 5.0).sin() as f32 * 0.5 + 0.5)
                                } else {
                                    1.0
                                };
                                (
                                    palette.color32(idx::WARN_BG),
                                    scale_alpha(palette.color32(idx::WARN), pulse),
                                    palette.warn_text_color(),
                                    "连接中...",
                                    72.0,
                                )
                            } else if state.serial_open_error.is_some() {
                                (
                                    palette.color32(idx::DANGER_BG),
                                    palette.color32(idx::ERR),
                                    palette.color32(idx::ERR),
                                    "打开失败",
                                    72.0,
                                )
                            } else {
                                (
                                    palette.color32(idx::FILL),
                                    palette.color32(idx::MUTED),
                                    palette.color32(idx::MUTED),
                                    "未连接",
                                    58.0,
                                )
                            };
                            let (pr, _) =
                                ui.allocate_exact_size(vec2(pill_w, 20.0), Sense::hover());
                            ui.painter().rect_filled(pr, CornerRadius::same(10), bg);
                            ui.painter().circle_filled(
                                Pos2::new(pr.left() + 10.0, pr.center().y),
                                3.0,
                                dot_c,
                            );
                            ui.painter().text(
                                Pos2::new(pr.left() + 17.5, pr.center().y),
                                Align2::LEFT_CENTER,
                                txt,
                                FontId::new(11.0, FontFamily::Proportional),
                                fg,
                            );
                        }
                        "pins" => {
                            let conn_t = animate_bool_cubic(
                                ui.ctx(),
                                ui.scope_id().with("pins_hdr_conn_col"),
                                state.is_connected,
                                0.16,
                                0.16,
                            );
                            ui.label(
                                RichText::new(if state.is_connected {
                                    "实时生效"
                                } else {
                                    "连接后可控"
                                })
                                .size(11.0)
                                .color(lerp_color(
                                    palette.color32(idx::MUTED),
                                    palette.color32(idx::OK),
                                    conn_t,
                                )),
                            );
                        }
                        "parse" => {
                            let mut parse_on = state.parse_enabled;
                            if ios_switch(ui, palette, &mut parse_on).changed() && !is_ghost {
                                state.parse_enabled = parse_on;
                                out.parse_toggled = true;
                            }
                        }
                        "log" => {
                            let mut log_on = state.log_active;
                            if ios_switch(ui, palette, &mut log_on).changed() && !is_ghost {
                                out.toggle_session_log = true;
                            }
                        }
                        _ => {}
                    }
                });
            });

            // Card body (with exact v1.8.5 margins + 220ms/200ms smooth dropdown expand/collapse for Parse & Log)
            match card_key {
                "conn" => {
                    egui::Frame::new()
                        .inner_margin(Margin {
                            left: 10,
                            right: 10,
                            top: 2,
                            bottom: 10,
                        })
                        .show(ui, |ui| draw_conn_card_body(ui, palette, state, out));
                }
                "pins" => {
                    egui::Frame::new()
                        .inner_margin(Margin {
                            left: 10,
                            right: 10,
                            top: 4,
                            bottom: 11,
                        })
                        .show(ui, |ui| draw_pins_card_body(ui, palette, state, out));
                }
                "rxcfg" => {
                    egui::Frame::new()
                        .inner_margin(Margin {
                            left: 11,
                            right: 11,
                            top: 4,
                            bottom: 10,
                        })
                        .show(ui, |ui| draw_rxcfg_card_body(ui, palette, state, out));
                }
                "parse" if parse_exp_t > 0.005 => {
                    if let Some(measured) = draw_collapsible_card_body(
                        ui,
                        parse_exp_t,
                        state.parse_enabled,
                        state.parse_body_h,
                        |ui| {
                            egui::Frame::new()
                                .inner_margin(Margin {
                                    left: 10,
                                    right: 10,
                                    top: 0,
                                    bottom: 10,
                                })
                                .show(ui, |ui| {
                                    ui.separator();
                                    ui.add_space(6.0);
                                    draw_parse_card_body(ui, palette, state, templates, out);
                                });
                        },
                    ) {
                        state.parse_body_h = measured;
                    }
                }
                "log" if log_exp_t > 0.005 => {
                    if let Some(measured) = draw_collapsible_card_body(
                        ui,
                        log_exp_t,
                        state.log_active,
                        state.log_body_h,
                        |ui| {
                            egui::Frame::new()
                                .inner_margin(Margin {
                                    left: 10,
                                    right: 10,
                                    top: 0,
                                    bottom: 10,
                                })
                                .show(ui, |ui| {
                                    ui.separator();
                                    ui.add_space(6.0);
                                    draw_log_card_body(ui, palette, state, out);
                                });
                        },
                    ) {
                        state.log_body_h = measured;
                    }
                }
                _ => {}
            }
        })
        .response;

    if card_key == "conn" && !is_ghost {
        state.last_conn_card_rect = card_resp.rect;
    }

    card_resp.rect.height()
}

/// Exact v1.8.5 `AnimateCollapsibleCard` body wrapper: 220ms expand / 200ms collapse height clip
/// + `TranslateY: -12 → 0` + opacity fade (`CubicOut` expand / `QuadIn` collapse).
fn draw_collapsible_card_body(
    ui: &mut Ui,
    expand_t: f32,
    is_opening: bool,
    natural_h: f32,
    body: impl FnOnce(&mut Ui),
) -> Option<f32> {
    if expand_t >= 0.995 {
        let resp = ui.scope(body).response;
        if resp.rect.height() > 12.0 {
            Some(resp.rect.height())
        } else {
            None
        }
    } else {
        let target_h = natural_h.max(40.0);
        let cur_h = (target_h * expand_t).max(0.0);
        let (clip_r, _) =
            ui.allocate_exact_size(vec2(ui.available_width().max(0.0), cur_h), Sense::hover());
        let shift_y = -(1.0 - expand_t) * 12.0;
        let op = if is_opening {
            expand_t
        } else {
            1.0 - quad_ease_in(1.0 - expand_t)
        };
        let inner_r = Rect::from_min_size(
            Pos2::new(clip_r.left(), clip_r.top() + shift_y),
            vec2(clip_r.width().max(0.0), target_h.max(320.0)),
        );
        let (_, used) = paint_clipped_child(
            ui,
            "collapsible_card_body_inner",
            clip_r,
            inner_r,
            op.clamp(0.0, 1.0),
            false,
            body,
        );
        let measured = used.height();
        if measured > 12.0 {
            Some(measured)
        } else {
            None
        }
    }
}

fn draw_conn_card_body(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
) {
    let prev_type = state.conn_type_index;
    let seg_w = ((ui.available_width() - 8.0) / 3.0).max(58.0);
    if segmented_control(
        ui,
        palette,
        "conn_type_seg",
        &["串口", "TCP", "SSH"],
        &mut state.conn_type_index,
        28.0,
        seg_w,
    ) && prev_type != state.conn_type_index
    {
        state.clear_serial_error();
        out.settings_changed = true;
        if state.is_connecting {
            out.cancel_connect = true;
        } else if state.is_connected {
            out.live_hot_switch_endpoint = true;
        }
    }
    ui.add_space(8.0);

    // Exact v1.8.5 MainWindow.xaml.cs:1572-1668 `AnimateConnForm`:
    // ALWAYS allocate ONE fixed container rect `(host_w, cur_h)` and paint outgoing/incoming panes
    // via `paint_clipped_child` with stable `("conn_form_slot", idx)` IDs — so `CardConn`'s width,
    // border, and cursor NEVER mutate or jump on ANY frame (`0.00px` drift)!
    let host_w = ui.available_width().max(180.0);
    let travel = (host_w * 0.36).clamp(58.0, 110.0);
    let conn_idx = state.conn_type_index.min(2);
    let slide = animate_dual_cross_slide(
        ui.ctx(),
        ui.scope_id().with("debug_conn_form_dual_slide"),
        conn_idx,
        travel,
        0.72,
        0.20,
        0.165,
        0.22,
        0.185,
    );
    let target_h = state.conn_form_heights[conn_idx].max(168.0);
    let cur_h = animate_scalar(
        ui.ctx(),
        ui.scope_id().with("debug_conn_form_host_h"),
        target_h,
        0.22,
        EaseKind::CubicOut,
    );
    let (clip_r, _) = ui.allocate_exact_size(vec2(host_w, cur_h.max(120.0)), Sense::hover());

    // Paint outgoing form BEHIND (non-interactive, isolated clipped child)
    if let Some((out_idx, out_x, out_op)) = slide.outgoing {
        let out_r = Rect::from_min_size(
            Pos2::new(clip_r.left() + out_x, clip_r.top()),
            vec2(host_w, state.conn_form_heights[out_idx.min(2)].max(220.0)),
        );
        let mut dummy_out = DebugViewOutput::default();
        let _ = paint_clipped_child(
            ui,
            ("conn_form_slot", out_idx),
            clip_r,
            out_r,
            out_op,
            true,
            |ui| draw_conn_form_slot(ui, palette, state, &mut dummy_out, out_idx),
        );
    }

    // Paint incoming/active form IN FRONT (same stable id_salt whether animating or settled!)
    let in_r = Rect::from_min_size(
        Pos2::new(clip_r.left() + slide.in_x, clip_r.top()),
        vec2(host_w, 340.0),
    );
    let (_, used_in) = paint_clipped_child(
        ui,
        ("conn_form_slot", conn_idx),
        clip_r,
        in_r,
        slide.in_opacity,
        false,
        |ui| draw_conn_form_slot(ui, palette, state, out, conn_idx),
    );
    let measured = used_in.height();
    if measured > 80.0 {
        let clamped_h = measured.max(168.0);
        if (state.conn_form_heights[conn_idx] - clamped_h).abs() > 1.5 {
            state.conn_form_heights[conn_idx] = clamped_h;
        }
    }

    // Full-width 33px Connect / Abort / Disconnect CTA (NEVER disabled while connecting!)
    ui.add_space(6.0);
    let full_w = ui.available_width();
    let conn_resp = if state.is_connected {
        icon_text_button(
            ui,
            palette,
            ButtonKind::Danger,
            Some(IconId::PlugOff),
            "断开连接",
            vec2(full_w, 33.0),
        )
    } else if state.is_connecting {
        icon_text_button(
            ui,
            palette,
            ButtonKind::Danger,
            Some(IconId::Xmark),
            "取消连接",
            vec2(full_w, 33.0),
        )
        .on_hover_text("立即手动打断当前连接尝试（快捷键 Esc）")
    } else {
        icon_text_button(
            ui,
            palette,
            ButtonKind::Primary,
            Some(IconId::Plug),
            "打开连接",
            vec2(full_w, 33.0),
        )
    };
    state.last_conn_btn_rect = conn_resp.rect;
    if let Some(error) = &state.serial_open_error {
        ui.add_space(3.0);
        egui::Frame::new()
            .fill(palette.color32(idx::DANGER_BG))
            .corner_radius(8)
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(
                    RichText::new(error).size(12.0).color(palette.color32(idx::TEXT)),
                ).wrap());
            });
    }
    if conn_resp.clicked() {
        if state.is_connecting {
            out.cancel_connect = true;
        } else {
            out.toggle_connect = true;
        }
    }
}

fn draw_conn_form_slot(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
    slot_idx: usize,
) {
    match slot_idx {
        0 => {
            // Port dropdown + 30x30 borderless IcoRefresh with exact v1.8.5 420ms 360° RefreshSpin
            ui.label(RichText::new("端口").size(11.5).color(palette.color32(idx::MUTED)));
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let port_labels: Vec<&str> = state.ports.iter().map(|p| p.display_name.as_str()).collect();
                let mut cur_port_idx = state
                    .ports
                    .iter()
                    .position(|p| p.port_name.eq_ignore_ascii_case(&state.selected_port_name))
                    // A missing selection must stay distinct from the first available port.
                    .unwrap_or(state.ports.len());
                let disp = state
                    .ports
                    .get(cur_port_idx)
                    .map_or(state.selected_port_name.as_str(), |p| p.display_name.as_str());
                let combo_w = (ui.available_width() - 34.0).max(120.0);
                if styled_combo(
                    ui,
                    palette,
                    "serial_port_combo",
                    disp,
                    if port_labels.is_empty() { "未检测到串口" } else { "请选择串口" },
                    &port_labels,
                    &mut cur_port_idx,
                    combo_w,
                    30.0,
                    true,
                ) && let Some(p) = state.ports.get(cur_port_idx)
                {
                    state.selected_port_name = p.port_name.clone();
                    state.clear_serial_error();
                    out.settings_changed = true;
                    if state.is_connected {
                        out.live_switch_port = Some(state.selected_port_name.clone());
                    }
                }
                let (ref_r, ref_resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
                let ref_hov = animate_hover(ui.ctx(), ref_resp.id.with("ref_hov"), ref_resp.hovered());
                if ref_hov > 0.01 {
                    ui.painter().rect_filled(
                        ref_r,
                        CornerRadius::same(8),
                        scale_alpha(palette.color32(idx::FILL), ref_hov),
                    );
                }
                let spin_rad = animate_spin_360(
                    ui.ctx(),
                    Id::NULL.with("serial_port_refresh_spin"),
                    state.refresh_spin_seq,
                    0.42,
                );
                let ref_col = lerp_color(
                    palette.color32(idx::MUTED),
                    palette.color32(idx::TEXT),
                    ref_hov,
                );
                paint_rotated_refresh(ui, ref_r.center(), 18.5, spin_rad, ref_col, 1.75);
                if ref_resp.on_hover_text("刷新串口列表").clicked() {
                    state.refresh_spin_seq = state.refresh_spin_seq.wrapping_add(1);
                    out.refresh_ports = true;
                }
            });

            // Full-width centered Baud ComboBox (matching 01_debug_expanded.png!)
            ui.add_space(6.0);
            ui.label(RichText::new("波特率").size(11.5).color(palette.color32(idx::MUTED)));
            ui.add_space(2.0);
            let full_w = ui.available_width();
            if inline_baud_combo(ui, palette, "debug_main_baud", &mut state.baud_combo, full_w)
                .is_some()
            {
                out.settings_changed = true;
                if state.is_connected {
                    out.live_reconfig_serial = true;
                }
            }

            // 3-column Data / Stop / Parity with centered headers (1* / 1* / 1.12*, matching 01_debug_expanded.png!)
            ui.add_space(7.0);
            let col_gap = 6.0_f32;
            let total_col_w = (ui.available_width() - col_gap * 2.0).max(160.0);
            let w_data = (total_col_w / 3.12).floor();
            let w_stop = w_data;
            let w_parity = (total_col_w - w_data - w_stop).max(52.0);

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = col_gap;

                // Col 0: 数据位
                ui.vertical(|ui| {
                    ui.set_width(w_data);
                    let (lr, _) = ui.allocate_exact_size(vec2(w_data, 16.0), Sense::hover());
                    ui.painter().text(
                        lr.center(),
                        Align2::CENTER_CENTER,
                        "数据位",
                        FontId::new(11.5, FontFamily::Proportional),
                        palette.color32(idx::MUTED),
                    );
                    let db_opts = ["5", "6", "7", "8"];
                    let mut db_idx = (state.data_bits.saturating_sub(5) as usize).min(3);
                    if styled_combo(
                        ui,
                        palette,
                        "serial_databits",
                        db_opts[db_idx],
                        "8",
                        &db_opts,
                        &mut db_idx,
                        w_data,
                        28.0,
                        false,
                    ) {
                        state.data_bits = 5 + db_idx as u8;
                        out.settings_changed = true;
                        if state.is_connected {
                            out.live_reconfig_serial = true;
                        }
                    }
                });

                // Col 1: 停止位
                ui.vertical(|ui| {
                    ui.set_width(w_stop);
                    let (lr, _) = ui.allocate_exact_size(vec2(w_stop, 16.0), Sense::hover());
                    ui.painter().text(
                        lr.center(),
                        Align2::CENTER_CENTER,
                        "停止位",
                        FontId::new(11.5, FontFamily::Proportional),
                        palette.color32(idx::MUTED),
                    );
                    const STOPS: [&str; 3] = ["1", "1.5", "2"];
                    let mut st_idx = state.stop_bits_idx.min(2);
                    if styled_combo(
                        ui,
                        palette,
                        "serial_stop",
                        STOPS[st_idx],
                        "1",
                        &STOPS,
                        &mut st_idx,
                        w_stop,
                        28.0,
                        false,
                    ) {
                        state.stop_bits_idx = st_idx;
                        out.settings_changed = true;
                        if state.is_connected {
                            out.live_reconfig_serial = true;
                        }
                    }
                });

                // Col 2: 校验
                ui.vertical(|ui| {
                    ui.set_width(w_parity);
                    let (lr, _) = ui.allocate_exact_size(vec2(w_parity, 16.0), Sense::hover());
                    ui.painter().text(
                        lr.center(),
                        Align2::CENTER_CENTER,
                        "校验",
                        FontId::new(11.5, FontFamily::Proportional),
                        palette.color32(idx::MUTED),
                    );
                    const PARITIES: [&str; 5] = ["无", "偶", "奇", "Mark", "Space"];
                    let mut p_idx = state.parity_idx.min(4);
                    if styled_combo(
                        ui,
                        palette,
                        "serial_parity",
                        PARITIES[p_idx],
                        "无",
                        &PARITIES,
                        &mut p_idx,
                        w_parity,
                        28.0,
                        false,
                    ) {
                        state.parity_idx = p_idx;
                        out.settings_changed = true;
                        if state.is_connected {
                            out.live_reconfig_serial = true;
                        }
                    }
                });
            });

            // Auto reconnect row
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("断线自动重连")
                        .size(11.5)
                        .color(palette.color32(idx::MUTED)),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ios_switch_xs(ui, palette, &mut state.auto_reconnect).changed() {
                        out.settings_changed = true;
                    }
                });
            });
        }
        1 => {
            // TCP form matching MainWindow.xaml
            ui.label(RichText::new("服务器地址").size(11.5).color(palette.color32(idx::MUTED)));
            let r1 = ui.add(
                input::mono(&mut state.tcp_host)
                    .desired_width(ui.available_width())
                    .hint_text("127.0.0.1 / 192.168.1.100"),
            );
            ui.add_space(6.0);
            let half = ((ui.available_width() - 8.0) * 0.5).max(80.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.label(RichText::new("端口").size(11.5).color(palette.color32(idx::MUTED)));
                    let r2 = ui.add(
                        input::mono(&mut state.tcp_port)
                            .desired_width(half),
                    );
                    if r2.lost_focus() && (r2.changed() || ui.input(|i| i.key_pressed(Key::Enter))) {
                        out.settings_changed = true;
                        if state.is_connected {
                            out.live_hot_switch_endpoint = true;
                        }
                    }
                });
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.label(RichText::new("超时 (ms)").size(11.5).color(palette.color32(idx::MUTED)));
                    let r3 = ui.add(
                        input::mono(&mut state.tcp_timeout_ms)
                            .desired_width(half),
                    );
                    if r3.lost_focus() && (r3.changed() || ui.input(|i| i.key_pressed(Key::Enter))) {
                        out.settings_changed = true;
                    }
                });
            });
            if r1.lost_focus() && (r1.changed() || ui.input(|i| i.key_pressed(Key::Enter))) {
                out.settings_changed = true;
                if state.is_connected {
                    out.live_hot_switch_endpoint = true;
                }
            }
            ui.add_space(8.0);
            palette.subcard_frame().show(ui, |ui| {
                ui.label(
                    RichText::new("TCP 透传模式 · 无需波特率与流控，已连接时修改地址/端口按回车自动热切换")
                        .size(11.0)
                        .color(palette.color32(idx::MUTED)),
                );
            });
        }
        _ => {
            // SSH form matching MainWindow.xaml (with dual-layer cross-slide for 密码 / 私钥!)
            let total = ui.available_width();
            // Reserve five port digits and give the rest to the longer host name.
            let port_w = ((total - 8.0) * 0.28).max(52.0);
            let host_w = (total - port_w - 8.0).max(110.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.vertical(|ui| {
                    ui.set_width(host_w);
                    ui.label(RichText::new("主机").size(11.5).color(palette.color32(idx::MUTED)));
                    if ui
                        .add(
                            input::mono(&mut state.ssh_host)
                                .desired_width(host_w),
                        )
                        .changed()
                    {
                        out.settings_changed = true;
                    }
                });
                ui.vertical(|ui| {
                    ui.set_width(port_w);
                    ui.label(RichText::new("端口").size(11.5).color(palette.color32(idx::MUTED)));
                    if ui
                        .add(
                            input::mono(&mut state.ssh_port)
                                .desired_width(port_w),
                        )
                        .changed()
                    {
                        out.settings_changed = true;
                    }
                });
            });
            ui.add_space(6.0);
            let half = ((total - 8.0) * 0.5).max(80.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.label(RichText::new("用户").size(11.5).color(palette.color32(idx::MUTED)));
                    if ui
                        .add(
                            input::mono(&mut state.ssh_user)
                                .desired_width(half),
                        )
                        .changed()
                    {
                        out.settings_changed = true;
                    }
                });
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.label(RichText::new("认证方式").size(11.5).color(palette.color32(idx::MUTED)));
                    if segmented_control(
                        ui,
                        palette,
                        "ssh_auth_seg",
                        &["密码", "私钥"],
                        &mut state.ssh_auth_index,
                        28.0,
                        (half - 8.0) * 0.5,
                    ) {
                        out.settings_changed = true;
                    }
                });
            });
            ui.add_space(6.0);

            // Exact v1.8.5 `AnimateSshAuthForm` (MainWindow.xaml.cs:1686-1760):
            // travel=clamp(W*0.34, 48, 96), out=0.72, out 195ms X / 160ms O, in 220ms X / 180ms O
            let auth_idx = if state.ssh_auth_index == 1 { 1 } else { 0 };
            let auth_w = total;
            let auth_travel = (auth_w * 0.34).clamp(48.0, 96.0);
            let auth_slide = animate_dual_cross_slide(
                ui.ctx(),
                ui.scope_id().with("debug_ssh_auth_dual_slide"),
                auth_idx,
                auth_travel,
                0.72,
                0.195,
                0.160,
                0.220,
                0.180,
            );
            let draw_auth_pane = |ui: &mut Ui, st: &mut DebugViewState, o: &mut DebugViewOutput, idx_a: usize| {
                if idx_a == 0 {
                    ui.label(
                        RichText::new("密码（仅内存，不落盘）")
                            .size(11.5)
                            .color(palette.color32(idx::MUTED)),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut st.ssh_password)
                            .password(true)
                            .align(Align2::LEFT_CENTER)
                            .desired_width(ui.available_width()),
                    );
                } else {
                    ui.label(RichText::new("私钥文件").size(11.5).color(palette.color32(idx::MUTED)));
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut st.ssh_key_path)
                                    .hint_text("id_ed25519…")
                                    .align(Align2::LEFT_CENTER)
                                    .desired_width((auth_w - 28.0 - ui.spacing().item_spacing.x).max(100.0)),
                            )
                            .changed()
                        {
                            o.settings_changed = true;
                        }
                        if borderless_icon_btn(
                            ui,
                            palette,
                            IconId::Folder,
                            28.0,
                            14.5,
                            "选择私钥文件…",
                            false,
                            false,
                        )
                        .clicked()
                        {
                            o.browse_ssh_key = true;
                        }
                    });
                    ui.add_space(4.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut st.ssh_key_passphrase)
                            .password(true)
                            .align(Align2::LEFT_CENTER)
                            .hint_text("口令（可选，仅存内存）")
                            .desired_width(ui.available_width()),
                    );
                }
            };

            let auth_h = state.ssh_auth_heights[auth_idx];
            let anim_auth_h = animate_scalar(
                ui.ctx(),
                ui.scope_id().with("debug_ssh_auth_h"),
                auth_h,
                0.22,
                EaseKind::CubicOut,
            );
            let (clip_r, _) = ui.allocate_exact_size(vec2(auth_w, anim_auth_h), Sense::hover());
            if let Some((out_i, out_x, out_op)) = auth_slide.outgoing {
                let mut dummy_o = DebugViewOutput::default();
                let out_r = Rect::from_min_size(
                    Pos2::new(clip_r.left() + out_x, clip_r.top()),
                    vec2(auth_w, state.ssh_auth_heights[out_i]),
                );
                let _ = paint_clipped_child(
                    ui,
                    ("ssh_auth_slot", out_i),
                    clip_r,
                    out_r,
                    out_op,
                    true,
                    |ui| draw_auth_pane(ui, state, &mut dummy_o, out_i),
                );
            }
            let in_r = Rect::from_min_size(
                Pos2::new(clip_r.left() + auth_slide.in_x, clip_r.top()),
                vec2(auth_w, auth_h),
            );
            let (_, content) = paint_clipped_child(
                ui,
                ("ssh_auth_slot", auth_idx),
                clip_r,
                in_r,
                auth_slide.in_opacity,
                false,
                |ui| draw_auth_pane(ui, state, out, auth_idx),
            );
            // Password and private-key fields have different natural heights at each font size.
            let measured = content.height().ceil() + 2.0;
            if (measured - auth_h).abs() > 1.0 {
                state.ssh_auth_heights[auth_idx] = measured;
                ui.ctx().request_repaint();
            }
        }
    }
}

fn draw_pins_card_body(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
) {
    // Exact centered 5-column aligned grid (`输出 [sw] RTS [sw] DTR` / `输入 [●] CTS [●] DSR`)
    // Smooth 160ms enabled-opacity fade on connect/disconnect + 150ms CTS/DSR LED color/glow transitions
    let enabled = state.is_connected;
    let en_t = animate_bool_cubic(
        ui.ctx(),
        ui.scope_id().with("pins_enabled_fade"),
        enabled,
        0.16,
        0.16,
    );
    let cts_t = animate_bool_cubic(
        ui.ctx(),
        ui.scope_id().with("pins_cts_led"),
        enabled && state.cts_state,
        0.15,
        0.15,
    );
    let dsr_t = animate_bool_cubic(
        ui.ctx(),
        ui.scope_id().with("pins_dsr_led"),
        enabled && state.dsr_state,
        0.15,
        0.15,
    );

    ui.scope(|ui| {
        ui.multiply_opacity(lerp_f32(0.58, 1.0, en_t));
        ui.add_enabled_ui(enabled, |ui| {
            let grid_w = 196.0_f32;
            let pad_x = ((ui.available_width() - grid_w) * 0.5).max(0.0);

            // Row 1: 输出 [sw] RTS [sw] DTR
            ui.horizontal(|ui| {
                ui.add_space(pad_x);
                ui.spacing_mut().item_spacing.x = 0.0;
                let lbl_w = 34.0;
                let sw_col = 38.0;
                let tag_w = 42.0;

                let (r, _) = ui.allocate_exact_size(vec2(lbl_w, 24.0), Sense::hover());
                ui.painter().text(
                    Pos2::new(r.left(), r.center().y),
                    Align2::LEFT_CENTER,
                    "输出",
                    FontId::new(11.5, FontFamily::Proportional),
                    palette.color32(idx::MUTED),
                );
                ui.allocate_ui_with_layout(
                    vec2(sw_col, 24.0),
                    Layout::centered_and_justified(egui::Direction::LeftToRight),
                    |ui| {
                        if ios_switch(ui, palette, &mut state.rts_enabled).changed() {
                            out.rts_dtr_changed = true;
                        }
                    },
                );
                let (r2, _) = ui.allocate_exact_size(vec2(tag_w, 24.0), Sense::hover());
                ui.painter().text(
                    Pos2::new(r2.left() + 6.0, r2.center().y),
                    Align2::LEFT_CENTER,
                    "RTS",
                    FontId::new(12.0, FontFamily::Proportional),
                    palette.color32(idx::TEXT),
                );
                ui.allocate_ui_with_layout(
                    vec2(sw_col, 24.0),
                    Layout::centered_and_justified(egui::Direction::LeftToRight),
                    |ui| {
                        if ios_switch(ui, palette, &mut state.dtr_enabled).changed() {
                            out.rts_dtr_changed = true;
                        }
                    },
                );
                let (r3, _) = ui.allocate_exact_size(vec2(38.0, 24.0), Sense::hover());
                ui.painter().text(
                    Pos2::new(r3.left() + 6.0, r3.center().y),
                    Align2::LEFT_CENTER,
                    "DTR",
                    FontId::new(12.0, FontFamily::Proportional),
                    palette.color32(idx::TEXT),
                );
            });

            ui.add_space(6.0);

            // Row 2: 输入 [●] CTS [●] DSR (LED dots centered 0px under switches with smooth color + subtle glow!)
            ui.horizontal(|ui| {
                ui.add_space(pad_x);
                ui.spacing_mut().item_spacing.x = 0.0;
                let lbl_w = 34.0;
                let sw_col = 38.0;
                let tag_w = 42.0;

                let (r, _) = ui.allocate_exact_size(vec2(lbl_w, 20.0), Sense::hover());
                ui.painter().text(
                    Pos2::new(r.left(), r.center().y),
                    Align2::LEFT_CENTER,
                    "输入",
                    FontId::new(11.5, FontFamily::Proportional),
                    palette.color32(idx::MUTED),
                );
                let (led1, _) = ui.allocate_exact_size(vec2(sw_col, 20.0), Sense::hover());
                if cts_t > 0.02 {
                    ui.painter().circle_filled(
                        led1.center(),
                        7.5,
                        scale_alpha(palette.color32(idx::OK), cts_t * 0.22),
                    );
                }
                ui.painter().circle_filled(
                    led1.center(),
                    4.5,
                    lerp_color(palette.color32(idx::SW_OFF), palette.color32(idx::OK), cts_t),
                );
                let (r2, _) = ui.allocate_exact_size(vec2(tag_w, 20.0), Sense::hover());
                ui.painter().text(
                    Pos2::new(r2.left() + 6.0, r2.center().y),
                    Align2::LEFT_CENTER,
                    "CTS",
                    FontId::new(12.0, FontFamily::Proportional),
                    palette.color32(idx::MUTED),
                );
                let (led2, _) = ui.allocate_exact_size(vec2(sw_col, 20.0), Sense::hover());
                if dsr_t > 0.02 {
                    ui.painter().circle_filled(
                        led2.center(),
                        7.5,
                        scale_alpha(palette.color32(idx::OK), dsr_t * 0.22),
                    );
                }
                ui.painter().circle_filled(
                    led2.center(),
                    4.5,
                    lerp_color(palette.color32(idx::SW_OFF), palette.color32(idx::OK), dsr_t),
                );
                let (r3, _) = ui.allocate_exact_size(vec2(38.0, 20.0), Sense::hover());
                ui.painter().text(
                    Pos2::new(r3.left() + 6.0, r3.center().y),
                    Align2::LEFT_CENTER,
                    "DSR",
                    FontId::new(12.0, FontFamily::Proportional),
                    palette.color32(idx::MUTED),
                );
            });
        });
    });
}

fn draw_rxcfg_card_body(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
) {
    // Row 1: Two-column switches (`时间戳` | `跟随最新`, matching 01_debug_expanded.png!)
    let half = ((ui.available_width() - 10.0) * 0.5).max(80.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.allocate_ui_with_layout(
            vec2(half, 22.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(RichText::new("时间戳").size(12.0).color(palette.color32(idx::TEXT)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut ts = state.rx_model.show_timestamp;
                    if ios_switch_xs(ui, palette, &mut ts).changed() {
                        state.rx_model.set_show_timestamp(ts);
                        out.settings_changed = true;
                    }
                });
            },
        );
        ui.allocate_ui_with_layout(
            vec2(half, 22.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(RichText::new("跟随最新").size(12.0).color(palette.color32(idx::TEXT)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ios_switch_xs(ui, palette, &mut state.rx_model.auto_scroll);
                });
            },
        );
    });

    let hairline = |ui: &mut Ui| {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
        ui.painter().line_segment(
            [Pos2::new(r.left(), r.center().y), Pos2::new(r.right(), r.center().y)],
            Stroke::new(0.8, palette.color32(idx::SEPARATOR)),
        );
    };
    hairline(ui);

    // Row 2: 超时分帧 [  20  ] ms
    let label_col = 54.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (lr, _) = ui.allocate_exact_size(vec2(label_col, 24.0), Sense::hover());
        ui.painter().text(
            Pos2::new(lr.left(), lr.center().y),
            Align2::LEFT_CENTER,
            "超时分帧",
            FontId::new(12.0, FontFamily::Proportional),
            palette.color32(idx::MUTED),
        );
        let input_w = (ui.available_width() - 26.0).max(60.0);
        let mut t_str = state.rx_timeout_ms.to_string();
        if ui
            .add(
                input::centered(&mut t_str)
                    .desired_width(input_w),
            )
            .changed()
            && let Ok(v) = t_str.trim().parse::<u32>()
        {
            state.rx_timeout_ms = v.min(5000);
            out.rx_timeout_changed = true;
            out.settings_changed = true;
        }
        ui.label(RichText::new("ms").size(11.5).color(palette.color32(idx::MUTED)));
    });

    hairline(ui);

    // Row 3: 文本编码 [ 自动 v ]
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (lr, _) = ui.allocate_exact_size(vec2(label_col, 24.0), Sense::hover());
        ui.painter().text(
            Pos2::new(lr.left(), lr.center().y),
            Align2::LEFT_CENTER,
            "文本编码",
            FontId::new(12.0, FontFamily::Proportional),
            palette.color32(idx::MUTED),
        );
        let enc_opts = ["自动", "UTF-8", "GBK"];
        let mut enc_idx = match state.rx_model.encoding_mode {
            TextEncodingMode::Auto => 0,
            TextEncodingMode::Utf8 => 1,
            TextEncodingMode::Gbk => 2,
        };
        let cw = ui.available_width().max(80.0);
        if styled_combo(
            ui,
            palette,
            "rx_enc_combo",
            enc_opts[enc_idx],
            "自动",
            &enc_opts,
            &mut enc_idx,
            cw,
            25.0,
            false,
        ) {
            let next = match enc_idx {
                1 => TextEncodingMode::Utf8,
                2 => TextEncodingMode::Gbk,
                _ => TextEncodingMode::Auto,
            };
            state.rx_model.set_encoding_mode(next);
            out.settings_changed = true;
        }
    });

    hairline(ui);

    // Row 4: 收发颜色 [● TX] [● RX] (exact 01_debug_expanded.png!)
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (lr, _) = ui.allocate_exact_size(vec2(label_col, 26.0), Sense::hover());
        ui.painter().text(
            Pos2::new(lr.left(), lr.center().y),
            Align2::LEFT_CENTER,
            "收发颜色",
            FontId::new(12.0, FontFamily::Proportional),
            palette.color32(idx::MUTED),
        );
        let pill_w = ((ui.available_width() - 6.0) * 0.5).max(52.0);
        ui.spacing_mut().item_spacing.x = 6.0;

        for (is_tx, label, col_idx) in [(true, "TX", idx::TX), (false, "RX", idx::RX)] {
            let (r, resp) = ui.allocate_exact_size(vec2(pill_w, 26.0), Sense::click());
            let bg = if resp.hovered() {
                palette.color32(idx::FILL2)
            } else {
                palette.color32(idx::FILL)
            };
            ui.painter().rect_filled(r, CornerRadius::same(13), bg);
            let dot_c = Pos2::new(r.center().x - 13.0, r.center().y);
            ui.painter()
                .circle_filled(dot_c, 5.5, palette.color32(col_idx));
            ui.painter().circle_stroke(
                dot_c,
                5.5,
                Stroke::new(0.8, palette.color32(idx::CONTROL_BORDER)),
            );
            ui.painter().text(
                Pos2::new(dot_c.x + 11.0, r.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::new(11.5, FontFamily::Proportional),
                palette.color32(idx::TEXT),
            );
            if resp
                .on_hover_text(if is_tx {
                    "点击调整发送行 (TX) 颜色"
                } else {
                    "点击调整接收行 (RX) 颜色"
                })
                .clicked()
            {
                state.quick_color_is_tx = is_tx;
                state.quick_color_pop.open_at(
                    if is_tx { "发送行颜色 (TX)" } else { "接收行颜色 (RX)" },
                    Pos2::new(r.right() + 10.0, r.top() - 80.0),
                    palette.get(col_idx),
                );
            }
        }
    });
}

fn draw_parse_card_body(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    templates: &[FrameTemplate],
    out: &mut DebugViewOutput,
) {
    // Row 1: Template selector combo + 32px Tinted Edit button
    let tpl_names: Vec<&str> = templates.iter().map(|t| t.name.as_str()).collect();
    if state.selected_template_idx >= tpl_names.len() {
        state.selected_template_idx = 0;
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let cw = (ui.available_width() - 38.0).max(100.0);
        let disp = tpl_names.get(state.selected_template_idx).copied().unwrap_or("");
        styled_combo(
            ui,
            palette,
            "parse_tpl_combo",
            disp,
            "无协议模板",
            &tpl_names,
            &mut state.selected_template_idx,
            cw,
            30.0,
            true,
        );
        if icon_text_button(
            ui,
            palette,
            ButtonKind::Tinted,
            Some(IconId::Edit),
            "",
            vec2(32.0, 30.0),
        )
        .on_hover_text("打开协议帧模板编辑器")
        .clicked()
        {
            out.jump_to_templates = true;
        }
    });

    ui.add_space(7.0);
    // Row 2: 并行仲裁 + [ok ✓ · err ✗] badge
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("并行仲裁")
                .size(11.5)
                .color(palette.color32(idx::MUTED)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            egui::Frame::new()
                .fill(palette.color32(idx::FILL))
                .corner_radius(CornerRadius::same(9))
                .inner_margin(Margin::symmetric(8, 2))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.label(
                            RichText::new(format!("{}", state.frame_ok_count))
                                .monospace()
                                .size(11.0)
                                .strong()
                                .color(palette.color32(idx::OK)),
                        );
                        ui.label(
                            RichText::new(" ✓ · ")
                                .size(11.0)
                                .color(palette.color32(idx::MUTED)),
                        );
                        ui.label(
                            RichText::new(format!("{}", state.frame_err_count))
                                .monospace()
                                .size(11.0)
                                .strong()
                                .color(palette.color32(idx::ERR)),
                        );
                        ui.label(
                            RichText::new(" ✗")
                                .size(11.0)
                                .color(palette.color32(idx::MUTED)),
                        );
                    });
                });
        });
    });

    // Clickable template arbitration chips
    ui.add_space(5.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for (i, t) in templates.iter().enumerate() {
            let btn = egui::Button::new(
                RichText::new(&t.name)
                    .size(11.0)
                    .color(if t.enabled {
                        palette.color32(idx::TINT_TEXT)
                    } else {
                        palette.color32(idx::MUTED)
                    }),
            )
            .fill(if t.enabled {
                palette.color32(idx::TINT_BG)
            } else {
                palette.color32(idx::FILL)
            })
            .stroke(if t.enabled {
                Stroke::new(0.8, palette.color32(idx::ACCENT))
            } else {
                Stroke::NONE
            })
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(0.0, 22.0));
            if ui.add(btn).clicked() {
                out.template_enabled_toggled = Some(i);
            }
        }
    });
}

fn draw_log_card_body(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
) {
    // Path pill box + two equal buttons (`更改位置` Subtle | `打开目录` Tinted)
    palette.subcard_frame().inner_margin(Margin::symmetric(8, 5)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let p_str = state.log_path.display().to_string();
        ui.label(
            RichText::new(&p_str)
                .monospace()
                .size(11.0)
                .color(palette.color32(idx::MUTED)),
        )
        .on_hover_text(p_str);
    });
    ui.add_space(7.0);
    let half = ((ui.available_width() - 6.0) * 0.5).max(80.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if icon_text_button(
            ui,
            palette,
            ButtonKind::Subtle,
            Some(IconId::Edit),
            "更改位置",
            vec2(half, 29.0),
        )
        .clicked()
        {
            out.browse_log_path = true;
        }
        if icon_text_button(
            ui,
            palette,
            ButtonKind::Tinted,
            Some(IconId::Folder),
            "打开目录",
            vec2(half, 29.0),
        )
        .clicked()
        {
            out.open_log_dir = true;
        }
    });
    if state.log_stats.written_bytes > 0 || state.log_stats.dropped_chunks > 0 {
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "已写入 {} 条 · {} B{}",
                state.log_stats.written_chunks,
                state.log_stats.written_bytes,
                if state.log_stats.dropped_chunks > 0 {
                    format!(" · 丢弃 {}", state.log_stats.dropped_chunks)
                } else {
                    String::new()
                }
            ))
            .size(11.0)
            .color(if state.log_stats.dropped_chunks > 0 || state.log_stats.write_errors > 0 {
                palette.color32(idx::ERR)
            } else {
                palette.ok_text_color()
            }),
        );
    }
}

fn draw_rx_card(
    ui: &mut Ui,
    palette: &Palette52,
    perf: &PerformanceProfile,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
) {
    let mut help_btn_rect: Option<Rect> = None;

    palette
        .card_frame()
        .inner_margin(Margin::same(0))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());

            // Keep a single row when there is room for the filter and both actions.
            egui::Frame::new()
                .fill(Color32::TRANSPARENT)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        // Left: `接收` + `0 行` pill + divider + `文本 | HEX` segmented control
                        ui.label(
                            RichText::new("接收")
                                .size(13.5)
                                .strong()
                                .color(palette.color32(idx::TEXT)),
                        );
                        let filtering = state.rx_model.is_filtering_active();
                        pill_badge(
                            ui,
                            &state.rx_model.line_count_text(),
                            if filtering {
                                palette.color32(idx::TINT_BG)
                            } else {
                                palette.color32(idx::FILL)
                            },
                            if filtering {
                                palette.color32(idx::TINT_TEXT)
                            } else {
                                palette.color32(idx::MUTED)
                            },
                        );

                        let (d1, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
                        ui.painter().line_segment(
                            [Pos2::new(d1.center().x, d1.top()), Pos2::new(d1.center().x, d1.bottom())],
                            Stroke::new(1.0, palette.color32(idx::SEPARATOR)),
                        );

                        let mut fmt_idx = if state.rx_model.show_hex { 1 } else { 0 };
                        if segmented_control(
                            ui,
                            palette,
                            "rx_fmt_seg_top",
                            &["文本", "HEX"],
                            &mut fmt_idx,
                            27.0,
                            46.0,
                        ) {
                            state.rx_model.set_show_hex(fmt_idx == 1);
                            out.settings_changed = true;
                        }

                        // Reserve the minimum usable filter width even with the send drawer open.
                        if ui.available_rect_before_wrap().width() < 248.0 {
                            ui.end_row();
                            ui.set_row_height(30.0);
                        }
                        // Right group: Clear + Divider + Info help + Elastic 28px rounded Filter Pill
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_text_button(
                                ui,
                                palette,
                                ButtonKind::Ghost,
                                Some(IconId::Trash),
                                "清空",
                                vec2(58.0, 28.0),
                            )
                            .on_hover_text("清空接收显示")
                            .clicked()
                            {
                                state.rx_model.clear();
                            }

                            let (d2, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
                            ui.painter().line_segment(
                                [Pos2::new(d2.center().x, d2.top()), Pos2::new(d2.center().x, d2.bottom())],
                                Stroke::new(1.0, palette.color32(idx::SEPARATOR)),
                            );

                            let info_resp = borderless_icon_btn(
                                ui,
                                palette,
                                IconId::Info,
                                26.0,
                                14.5,
                                "接收筛选与查找使用说明",
                                state.filter_help_open,
                                false,
                            );
                            help_btn_rect = Some(info_resp.rect);
                            if info_resp.clicked() {
                                state.filter_help_open = !state.filter_help_open;
                            }

                            // Exact 28px rounded Fill filter pill with dead-center vertical alignment (`Image #5`)
                            let pill_w = (ui.available_width() - 10.0).clamp(110.0, 228.0);
                            let active = state.rx_model.is_filtering_active();
                            egui::Frame::new()
                                .fill(if active {
                                    palette.color32(idx::TINT_BG)
                                } else {
                                    palette.color32(idx::FILL)
                                })
                                .stroke(if active {
                                    Stroke::new(1.0, palette.color32(idx::ACCENT))
                                } else {
                                    Stroke::NONE
                                })
                                .corner_radius(CornerRadius::same(14))
                                .inner_margin(Margin::symmetric(6, 2))
                                .show(ui, |ui| {
                                    ui.allocate_ui_with_layout(
                                        vec2((pill_w - 12.0).max(96.0), 24.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            if borderless_icon_btn(
                                                ui,
                                                palette,
                                                IconId::Filter,
                                                22.0,
                                                13.0,
                                                "启用 / 暂停过滤",
                                                active,
                                                false,
                                            )
                                            .clicked()
                                            {
                                                let next = !state.rx_model.filter_enabled;
                                                state.rx_model.set_filter_enabled(next);
                                            }
                                            let mut f_txt = state.rx_model.filter_text.clone();
                                            let clear_space = if state.rx_model.has_filter_text() {
                                                24.0
                                            } else {
                                                2.0
                                            };
                                            let ed_w =
                                                ((pill_w - 12.0) - 28.0 - clear_space).max(52.0);
                                            let ed = ui.add(
                                                egui::TextEdit::singleline(&mut f_txt)
                                                    .frame(egui::Frame::NONE)
                                                    .align(Align2::LEFT_CENTER)
                                                    .min_size(vec2(ed_w, 22.0))
                                                    .desired_width(ed_w)
                                                    .hint_text("过滤 HEX / 文本…"),
                                            );
                                            if ed.changed() {
                                                state.rx_model.set_filter_text(f_txt);
                                            }
                                            if state.rx_model.has_filter_text()
                                                && borderless_icon_btn(
                                                    ui,
                                                    palette,
                                                    IconId::XmarkCircle,
                                                    20.0,
                                                    13.0,
                                                    "清空筛选词",
                                                    false,
                                                    false,
                                                )
                                                .clicked()
                                            {
                                                state.rx_model.clear_filter();
                                            }
                                        },
                                    );
                                });
                        });
                    });
                });

            ui.separator();

            // Conditional Filter Status Bar (only visible when filter text is non-empty!)
            if state.rx_model.has_filter_text() {
                egui::Frame::new()
                    .fill(palette.color32(idx::SUB_CARD))
                    .inner_margin(Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            pill_badge(
                                ui,
                                state.rx_model.filter_mode_badge(),
                                if state.rx_model.is_filter_paused() {
                                    palette.color32(idx::FILL)
                                } else {
                                    palette.color32(idx::TINT_BG)
                                },
                                if state.rx_model.is_filter_paused() {
                                    palette.color32(idx::MUTED)
                                } else {
                                    palette.color32(idx::TINT_TEXT)
                                },
                            );
                            ui.label(
                                RichText::new(&state.rx_model.filter_text)
                                    .monospace()
                                    .size(11.5)
                                    .color(palette.color32(idx::TEXT)),
                            );
                            ui.label(
                                RichText::new(state.rx_model.filter_summary_text())
                                    .size(11.5)
                                    .color(palette.color32(idx::MUTED)),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if icon_text_button(
                                    ui,
                                    palette,
                                    ButtonKind::Ghost,
                                    None,
                                    "清除",
                                    vec2(40.0, 22.0),
                                )
                                .clicked()
                                {
                                    state.rx_model.clear_filter();
                                }
                                let pause_lbl = if state.rx_model.is_filter_paused() {
                                    "恢复"
                                } else {
                                    "暂停"
                                };
                                if icon_text_button(
                                    ui,
                                    palette,
                                    if state.rx_model.is_filter_paused() {
                                        ButtonKind::Tinted
                                    } else {
                                        ButtonKind::Ghost
                                    },
                                    None,
                                    pause_lbl,
                                    vec2(40.0, 22.0),
                                )
                                .clicked()
                                {
                                    let next = !state.rx_model.filter_enabled;
                                    state.rx_model.set_filter_enabled(next);
                                }
                                let mut fm = state.rx_model.filter_display_mode as usize;
                                if segmented_control(
                                    ui,
                                    palette,
                                    "rx_filter_mode_seg",
                                    &["仅看匹配", "高亮全部"],
                                    &mut fm,
                                    24.0,
                                    64.0,
                                ) {
                                    state.rx_model.set_filter_display_mode(if fm == 0 {
                                        RxFilterDisplayMode::MatchesOnly
                                    } else {
                                        RxFilterDisplayMode::HighlightAll
                                    });
                                }
                            });
                        });
                    });
                ui.separator();
            }

            // Optional floating-style Ctrl+F Find bar with smooth slide/expand reveal (180ms CubicOut)
            let find_t = animate_bool_cubic(
                ui.ctx(),
                Id::NULL.with("debug_rx_find_bar_reveal"),
                state.rx_model.find_open,
                0.18,
                0.15,
            );
            if find_t > 0.01 {
                let target_h = 34.0;
                let cur_h = (target_h * find_t).max(0.0);
                let (bar_rect, _) = ui.allocate_exact_size(
                    vec2(ui.available_width().max(0.0), cur_h),
                    Sense::hover(),
                );
                let shift_y = -(1.0 - find_t) * 10.0;
                let inner_rect = Rect::from_min_size(
                    Pos2::new(bar_rect.left(), bar_rect.top() + shift_y),
                    vec2(bar_rect.width().max(0.0), target_h),
                );
                let _ = paint_clipped_child(
                    ui,
                    "debug_rx_find_bar_inner",
                    bar_rect,
                    inner_rect,
                    find_t,
                    false,
                    |ui| {
                    egui::Frame::new()
                        .fill(palette.color32(idx::SUB_CARD))
                        .inner_margin(Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (sr, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                                paint_icon(ui, sr.center(), 13.5, IconId::Search, palette.color32(idx::MUTED));
                                let mut q = state.rx_model.find_text.clone();
                                let mut mc = state.rx_model.find_match_case;
                                let mut rx = state.rx_model.find_use_regex;
                                let sh = state.rx_model.find_smart_hex;
                                let ed = ui.add(
                                    egui::TextEdit::singleline(&mut q)
                                        .desired_width(180.0)
                                        .align(Align2::LEFT_CENTER)
                                        .hint_text("查找文本 / HEX / 正则…"),
                                );
                                if std::mem::take(&mut state.focus_find) {
                                    ed.request_focus();
                                }
                                let mut changed = ed.changed();
                                if ui.selectable_label(mc, "Aa").on_hover_text("区分大小写").clicked() {
                                    mc = !mc;
                                    changed = true;
                                }
                                if ui.selectable_label(rx, ".*").on_hover_text("正则表达式").clicked() {
                                    rx = !rx;
                                    changed = true;
                                }
                                if changed {
                                    state.rx_model.set_find_query(q, mc, rx, sh);
                                }

                                if let Some(err) = state.rx_model.find_error() {
                                    ui.label(
                                        RichText::new(err)
                                            .size(11.0)
                                            .color(palette.color32(idx::ERR)),
                                    );
                                } else if !state.rx_model.find_text.is_empty() {
                                    let vis_n = state.rx_model.find_matches.len();
                                    let cur = if vis_n == 0 {
                                        0
                                    } else {
                                        state.rx_model.current_find_idx + 1
                                    };
                                    ui.label(
                                        RichText::new(format!("{cur} / {vis_n}"))
                                            .monospace()
                                            .size(11.5)
                                            .color(palette.color32(idx::MUTED)),
                                    );
                                    if state.rx_model.hidden_find_count > 0
                                        && icon_text_button(
                                            ui,
                                            palette,
                                            ButtonKind::Tinted,
                                            None,
                                            &format!("+{} 隐藏", state.rx_model.hidden_find_count),
                                            vec2(64.0, 22.0),
                                        )
                                        .clicked()
                                    {
                                        state
                                            .rx_model
                                            .set_filter_display_mode(RxFilterDisplayMode::HighlightAll);
                                    }
                                }
                                if borderless_icon_btn(ui, palette, IconId::ChevronUp, 24.0, 12.0, "上一处", false, false).clicked() {
                                    state.scroll_to_row = state.rx_model.prev_find_match();
                                }
                                if borderless_icon_btn(ui, palette, IconId::ChevronDown, 24.0, 12.0, "下一处", false, false).clicked() {
                                    state.scroll_to_row = state.rx_model.next_find_match();
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if borderless_icon_btn(ui, palette, IconId::Xmark, 24.0, 11.5, "关闭查找 (Esc)", false, false).clicked() {
                                        state.rx_model.find_open = false;
                                    }
                                });
                            });
                        });
                });
                ui.separator();
            }

            state.refresh_rx_rows();

            // Main Rx log area (takes 100% remaining card height — bottom status bar is now global!)
            let list_h = ui.available_height().max(80.0);
            let font_size = palette.effective_font_size();
            let mono_font = FontId::new(font_size, FontFamily::Monospace);
            let char_w = ui.fonts_mut(|f| f.glyph_width(&mono_font, '0')).max(7.0);
            let row_h = (font_size + 7.0).max(20.0);
            let area = ui.interact(
                ui.available_rect_before_wrap(),
                ui.scope_id().with("debug-rx-log"),
                Sense::click_and_drag(),
            );
            let held = state.rx_selection.active() || state.log_menu.all;
            let capture_row = state.log_menu.begin(&area);
            let primary = egui::PointerButton::Primary;
            // Freeze the rows on press, before egui's drag threshold. A fast
            // connection can replace the entire buffer before the first move.
            let selecting = area.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
            let pressed = selecting && ui.input(|i| i.pointer.primary_pressed());
            let dragging = selecting || area.dragged_by(primary);
            let released = area.drag_stopped_by(primary);
            if dragging || released {
                area.request_focus();
                state.log_menu.all = false;
                state.log_menu.selected = None;
                state.log_menu.row = None;
            } else if state.log_menu.selected.is_none() {
                state.rx_selection.clear();
            }
            state.log_menu.can_scroll_down = false;

            if state.rx_model.records.is_empty() {
                // Exact v1.8.5 empty state (`01_debug_expanded.png`!)
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), list_h),
                    Layout::centered_and_justified(egui::Direction::TopDown),
                    |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(((list_h - 116.0) * 0.5).max(16.0));
                            let (box_r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                            ui.painter().rect_filled(
                                box_r,
                                CornerRadius::same(16),
                                palette.color32(idx::FILL),
                            );
                            paint_icon_stroke(
                                ui,
                                box_r.center(),
                                28.0,
                                IconId::FolderEmpty,
                                palette.color32(idx::MUTED),
                                1.5,
                            );
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new("暂无数据")
                                    .size(14.0)
                                    .strong()
                                    .color(palette.color32(idx::TEXT)),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("打开连接后，收发报文与热切换事件将在此实时显示")
                                    .size(12.0)
                                    .color(palette.color32(idx::MUTED)),
                            );
                        });
                    },
                );
            } else if state.rx_model.is_filter_no_match() {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), list_h),
                    Layout::centered_and_justified(egui::Direction::TopDown),
                    |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(((list_h - 132.0) * 0.5).max(16.0));
                            let (box_r, _) = ui.allocate_exact_size(vec2(52.0, 52.0), Sense::hover());
                            ui.painter().rect_filled(
                                box_r,
                                CornerRadius::same(15),
                                palette.color32(idx::FILL),
                            );
                            paint_icon(ui, box_r.center(), 24.0, IconId::Filter, palette.color32(idx::MUTED));
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new("无匹配筛选结果")
                                    .size(14.0)
                                    .strong()
                                    .color(palette.color32(idx::TEXT)),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!("当前筛选词「{}」未命中任何报文", state.rx_model.filter_text))
                                    .size(12.0)
                                    .color(palette.color32(idx::MUTED)),
                            );
                            ui.add_space(10.0);
                            if tinted_button(ui, palette, "清除过滤", vec2(88.0, 30.0)).clicked() {
                                state.rx_model.clear_filter();
                            }
                        });
                    },
                );
            } else {
                let total_rows = state.rx_model.visible_rows.len();
                if area.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                }
                let viewport_w = ui.available_width().max(120.0);
                // Estimate horizontal content width so long decoded lines scroll cleanly instead of clipping
                let max_row_px = state
                    .rx_model
                    .visible_rows
                    .iter()
                    .map(|row| {
                        let indent = row.continuation_indent.map_or(0, |s| s.chars().count());
                        let units: usize = row
                            .full_text
                            .chars()
                            .map(|c| if c.is_ascii() { 1 } else { 2 })
                            .sum();
                        (indent + units) as f32 * char_w + 32.0
                    })
                    .fold(viewport_w, f32::max);
                let mut scroll_area = ScrollArea::both()
                    .id_salt("debug_rx_virtual_scroll")
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .stick_to_bottom(state.rx_model.auto_scroll && !state.rx_model.paused && state.scroll_to_row.is_none());

                if let Some(target_row) = state.scroll_to_row.take() {
                    let spacing = ui.spacing().item_spacing.y;
                    let stride = row_h + spacing;
                    let bottom = (total_rows as f32 * stride - spacing - list_h).max(0.);
                    scroll_area = scroll_area.vertical_scroll_offset((target_row as f32 * stride).min(bottom));
                }

                let max_rects = perf.adorner_max_rects();
                let mut painted_rects = 0usize;

                let scroll = scroll_area.show_rows(ui, row_h, total_rows, |ui, row_range| {
                    ui.set_min_width(max_row_px);
                    let first = ui.cursor().min;
                    let text_x = |row: &RxVisualRow| {
                        let indent = row.continuation_indent.map_or(0, |s| s.chars().count());
                        first.x + 12.0 + indent as f32 * char_w
                    };
                    if (dragging || released) && let Some(pos) = area.interact_pointer_pos() {
                        let origin = if pressed || !state.rx_selection.active() {
                            Some(ui.input(|i| i.pointer.press_origin()).unwrap_or(pos))
                        } else {
                            None
                        };
                        let stride = row_h + ui.spacing().item_spacing.y;
                        state.rx_selection.update(
                            origin,
                            pos,
                            first.y - row_range.start as f32 * stride,
                            stride,
                            &state.rx_model.visible_rows,
                            |row| {
                                let job = build_rx_row_layout_job(row, palette, &mono_font);
                                (text_x(row), ui.painter().layout_job(job))
                            },
                        );
                    }
                    let cur_find = state
                        .rx_model
                        .find_matches
                        .get(state.rx_model.current_find_idx)
                        .cloned();

                    for r_idx in row_range {
                        let row = &state.rx_model.visible_rows[r_idx];
                        let (rect, _) = ui.allocate_exact_size(
                            vec2(max_row_px, row_h),
                            Sense::hover(),
                        );
                        let painter = ui.painter_at(rect);
                        if capture_row && ui.rect_contains_pointer(rect) {
                            state.log_menu.row = Some(row.full_text.clone());
                        }

                        if row.kind == RxLineKind::ParsedErr {
                            painter.rect_filled(rect, 0.0, palette.color32(idx::DANGER_BG));
                        } else if state.rx_model.is_filtering_active()
                            && state.rx_model.filter_display_mode
                                == RxFilterDisplayMode::HighlightAll
                            && row.is_filter_match
                        {
                            painter.rect_filled(rect, 0.0, palette.color32(idx::FILTER_MATCH_ROW_BG));
                            painter.rect_filled(
                                Rect::from_min_size(rect.min, vec2(2.5, rect.height())),
                                0.0,
                                palette.color32(idx::ACCENT),
                            );
                        }

                        let text_origin_x = text_x(row);

                        for sp in &row.filter_spans {
                            if painted_rects >= max_rects {
                                break;
                            }
                            let x0 = text_origin_x + sp.start as f32 * char_w;
                            let x1 = x0 + sp.length as f32 * char_w;
                            painter.rect_filled(
                                Rect::from_min_max(
                                    Pos2::new(x0, rect.top() + 1.0),
                                    Pos2::new(x1, rect.bottom() - 1.0),
                                ),
                                CornerRadius::same(3),
                                palette.color32(idx::FILTER_MATCH_BG),
                            );
                            painted_rects += 1;
                        }

                        if !state.rx_model.find_matches.is_empty() && painted_rects < max_rects {
                            for (m_row_idx, m) in &state.rx_model.find_matches {
                                if *m_row_idx != r_idx {
                                    continue;
                                }
                                let is_current = cur_find.as_ref().is_some_and(|(cr, cm)| {
                                    *cr == *m_row_idx && cm.primary_start == m.primary_start
                                });
                                let fill = if is_current {
                                    palette.color32(idx::FIND_CURRENT_BG)
                                } else {
                                    palette.color32(idx::FIND_MATCH_BG)
                                };
                                for sp in &m.visual_spans {
                                    if painted_rects >= max_rects {
                                        break;
                                    }
                                    let x0 = text_origin_x + sp.start as f32 * char_w;
                                    let x1 = x0 + sp.length as f32 * char_w;
                                    let mr = Rect::from_min_max(
                                        Pos2::new(x0, rect.top() + 1.0),
                                        Pos2::new(x1, rect.bottom() - 1.0),
                                    );
                                    painter.rect_filled(mr, CornerRadius::same(3), fill);
                                    if is_current {
                                        painter.rect_stroke(
                                            mr,
                                            CornerRadius::same(3),
                                            Stroke::new(
                                                1.5,
                                                palette.color32(idx::FIND_CURRENT_BORDER),
                                            ),
                                            egui::StrokeKind::Inside,
                                        );
                                    }
                                    painted_rects += 1;
                                }
                            }
                        }
                        let mut galley = painter.layout_job(build_rx_row_layout_job(row, palette, &mono_font));
                        state.rx_selection.paint(r_idx, state.log_menu.all, &mut galley, ui.visuals());
                        painter.galley(
                            Pos2::new(text_origin_x, rect.top() + 2.0),
                            galley,
                            palette.color32(idx::RX),
                        );
                    }
                });
                state.log_menu.can_scroll_down = scroll.content_size.y
                    - scroll.inner_rect.height() - scroll.state.clamped_offset().y > 1.;
            }
            let model = &mut state.rx_model;
            if released {
                state.log_menu.selected = state.rx_selection.text(&model.visible_rows);
            }
            match state.log_menu.show(
                &area, palette, !model.visible_rows.is_empty(), Some(model.show_hex), !model.records.is_empty(),
            ) {
                Some(LogAction::CopyAll) => {
                    let lines: Vec<_> = model.visible_rows.iter().map(|r| r.full_text.as_str()).collect();
                    ui.ctx().copy_text(lines.join("\n"));
                }
                Some(LogAction::Find) => {
                    model.find_open = true;
                    state.focus_find = true;
                }
                Some(LogAction::ToggleHex) => {
                    model.set_show_hex(!model.show_hex);
                    out.settings_changed = true;
                }
                Some(LogAction::Bottom) => {
                    state.log_menu.all = false;
                    state.log_menu.selected = None;
                    model.rebuild_if_dirty();
                    state.scroll_to_row = Some(model.visible_rows.len());
                }
                Some(LogAction::Clear) => model.clear(),
                None => {}
            }
            if !dragging && state.log_menu.selected.is_none() {
                state.rx_selection.clear();
            }
            let holding = state.rx_selection.active() || state.log_menu.all;
            if held && !holding && model.dirty && model.auto_scroll && !model.paused
                && !state.log_menu.can_scroll_down && state.scroll_to_row.is_none()
            {
                // Resolve the new bottom before show_rows computes the next visible range.
                model.rebuild_if_dirty();
                state.scroll_to_row = Some(model.visible_rows.len());
            }
            if held != holding {
                ui.ctx().request_repaint();
            }
        });

    // Floating RxFilterHelpPopup matching MainWindow.xaml
    if state.filter_help_open {
        draw_rx_filter_help_popover(ui.ctx(), palette, state, help_btn_rect);
    }
}

fn draw_rx_filter_help_popover(
    ctx: &egui::Context,
    palette: &Palette52,
    state: &mut DebugViewState,
    anchor: Option<Rect>,
) {
    let screen = ctx.content_rect();
    let w = 396.0_f32.min((screen.width() - 24.0).max(300.0));
    let pos = anchor.map_or_else(
        || Pos2::new((screen.center().x - w * 0.5).max(12.0), 102.0),
        |r| Pos2::new((r.right() - w).clamp(12.0, (screen.right() - w - 12.0).max(12.0)), r.bottom() + 6.0),
    );
    let (pop_op, pop_y) = animate_entrance(
        ctx,
        Id::NULL.with("rx_filter_help_ent"),
        true,
        -6.0,
        0.14,
        0.16,
    );
    let area = egui::Area::new(Id::NULL.with("rx_filter_help_popover"))
        .order(Order::Foreground)
        .fade_in(false)
        .fixed_pos(Pos2::new(pos.x, pos.y + pop_y))
        .show(ctx, |ui| {
            ui.multiply_opacity(pop_op);
            egui::Frame::new()
                .fill(palette.color32(idx::POP_BG))
                .stroke(Stroke::new(1.0, palette.color32(idx::CONTROL_BORDER)))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(0))
                .shadow(ui.style().visuals.popup_shadow)
                .show(ui, |ui| {
                    ui.set_width(w);
                    egui::Frame::new().inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (ir, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
                            paint_icon(ui, ir.center(), 15.0, IconId::Info, palette.color32(idx::TINT_TEXT));
                            ui.label(RichText::new("接收筛选与查找 · 说明").size(13.0).strong());
                            pill_badge(ui, "仅影响显示", palette.color32(idx::FILL), palette.color32(idx::MUTED));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if borderless_icon_btn(ui, palette, IconId::Xmark, 24.0, 12.0, "关闭", false, false).clicked() {
                                    state.filter_help_open = false;
                                }
                            });
                        });
                    });
                    ui.separator();
                    egui::Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
                        for (i, (head, desc)) in [
                            ("快捷筛选与快速查找 (Ctrl+F)", "键入关键词自动筛选；Ctrl+F 呼出查找条，支持 Aa 区分大小写、.* 正则与智能 HEX 字节匹配。"),
                            ("HEX ↔ 文本跨模式精准映射", "偶数位 HEX（如 AA 55）按整字节对齐匹配；HEX 视图输入纯文本按当前编码反推对应字节并跳过时间戳。"),
                            ("协议帧元数据与跨 │ 分隔高亮", "支持按 [模板名]、载荷摘要与跨 │ 分隔字节联合筛选。"),
                            ("仅看匹配 / 高亮全部 双模式", "原始缓冲与会话日志始终全量保存，筛选仅作用于当前显示视图。"),
                        ]
                        .iter()
                        .enumerate()
                        {
                            if i > 0 {
                                ui.add_space(7.0);
                            }
                            ui.horizontal_top(|ui| {
                                let (nr, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                                ui.painter().circle_filled(nr.center(), 9.0, palette.color32(idx::TINT_BG));
                                ui.painter().text(
                                    nr.center(),
                                    Align2::CENTER_CENTER,
                                    format!("{}", i + 1),
                                    FontId::new(10.5, FontFamily::Proportional),
                                    palette.color32(idx::TINT_TEXT),
                                );
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(*head).size(12.0).strong());
                                    ui.label(RichText::new(*desc).size(11.0).color(palette.color32(idx::MUTED)));
                                });
                            });
                        }
                    });
                    ui.separator();
                    egui::Frame::new()
                        .fill(palette.color32(idx::SUB_CARD))
                        .corner_radius(CornerRadius {
                            nw: 0,
                            ne: 0,
                            sw: 13,
                            se: 13,
                        })
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("快捷示例：").size(11.5).color(palette.color32(idx::MUTED)));
                                for sample in ["AA 55", "01 03", "OK", "ERROR"] {
                                    if tinted_button(ui, palette, sample, vec2(42.0, 22.0)).clicked() {
                                        state.rx_model.set_filter_text(sample.to_owned());
                                        state.filter_help_open = false;
                                    }
                                }
                            });
                        });
                });
        });

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.filter_help_open = false;
    } else if ctx.input(|i| i.pointer.any_pressed())
        && let Some(pos) = ctx.input(|i| i.pointer.interact_pos())
        && !area.response.rect.contains(pos)
        && !anchor.is_some_and(|r| r.contains(pos))
    {
        state.filter_help_open = false;
    }
}

fn build_rx_row_layout_job(
    row: &RxVisualRow,
    palette: &Palette52,
    font_id: &FontId,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let base_col = match row.kind {
        RxLineKind::Tx => palette.color32(idx::TX),
        RxLineKind::AutoReply => palette.color32(idx::AUTO),
        RxLineKind::System => palette.color32(idx::MUTED),
        RxLineKind::ParsedErr | RxLineKind::ConnectionError => palette.color32(idx::ERR),
        RxLineKind::Rx | RxLineKind::ParsedOk => palette.color32(idx::RX),
    };

    let chars: Vec<char> = row.full_text.chars().collect();
    let prefix_end = row.prefix_len.min(chars.len());
    if prefix_end > 0 {
        let p_str: String = chars[..prefix_end].iter().collect();
        job.append(
            &p_str,
            0.0,
            TextFormat {
                font_id: font_id.clone(),
                color: palette.color32(idx::MUTED),
                ..Default::default()
            },
        );
    }

    if let Some(ranges) = row.parsed_ranges
        && row.hex_segments.len() >= 2
    {
        let mut cur = prefix_end;
        for seg in &row.hex_segments {
            if seg.char_start > cur && seg.char_start <= chars.len() {
                let gap: String = chars[cur..seg.char_start].iter().collect();
                job.append(
                    &gap,
                    0.0,
                    TextFormat {
                        font_id: font_id.clone(),
                        color: palette.color32(idx::MUTED),
                        ..Default::default()
                    },
                );
                cur = seg.char_start;
            }
            let seg_len = (seg.byte_end - seg.byte_start) * 3 - 1;
            let seg_end = (seg.char_start + seg_len).min(chars.len());
            let seg_col = if seg.byte_start >= ranges.cmd_start && seg.byte_end <= ranges.cmd_end {
                palette.color32(idx::CMD)
            } else if seg.byte_start >= ranges.tail_start {
                palette.color32(idx::TAIL)
            } else {
                base_col
            };
            if seg_end > cur {
                let s: String = chars[cur..seg_end].iter().collect();
                job.append(
                    &s,
                    0.0,
                    TextFormat {
                        font_id: font_id.clone(),
                        color: seg_col,
                        ..Default::default()
                    },
                );
                cur = seg_end;
            }
        }
        if cur < chars.len() {
            let tail: String = chars[cur..].iter().collect();
            job.append(
                &tail,
                0.0,
                TextFormat {
                    font_id: font_id.clone(),
                    color: if row.kind == RxLineKind::ParsedErr {
                        palette.color32(idx::ERR)
                    } else {
                        palette.ok_text_color()
                    },
                    ..Default::default()
                },
            );
        }
    } else if prefix_end < chars.len() {
        let rest: String = chars[prefix_end..].iter().collect();
        job.append(
            &rest,
            0.0,
            TextFormat {
                font_id: font_id.clone(),
                color: base_col,
                ..Default::default()
            },
        );
    }

    job
}

pub(crate) fn draw_tx_composer_card(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
    ultra: bool,
) {
    let mut history_anchor: Option<Rect> = None;

    let card = if ultra {
        egui::Frame::NONE
    } else {
        palette.card_frame().inner_margin(Margin::ZERO)
    };
    let compact = ultra && ui.available_width() < 425.;
    let small = ultra && ui.available_height() < 136.;
    let button_size = if small { 25. } else { 32. };
    card
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());

            // 40px AGY Composer Top Bar (`01_debug_expanded.png`!)
            egui::Frame::new()
                .fill(Color32::TRANSPARENT)
                .inner_margin(if ultra { Margin::symmetric(0, 3) } else { Margin::symmetric(12, 6) })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if compact {
                            ui.spacing_mut().item_spacing.x = 4.;
                        } else {
                            ui.label(
                                RichText::new("发送")
                                    .size(13.5)
                                    .strong()
                                    .color(palette.color32(idx::TEXT)),
                            );
                        }
                        let mut tx_mode = if state.tx_is_hex { 1 } else { 0 };
                        if segmented_control(
                            ui,
                            palette,
                            "tx_mode_seg",
                            if ultra { &["ASCII", "HEX"] } else { &["文本", "HEX"] },
                            &mut tx_mode,
                            27.0,
                            46.0,
                        ) {
                            state.tx_is_hex = tx_mode == 1;
                            out.settings_changed = true;
                        }

                        // Smooth v1.8.5 TxLineEnding slide/width reveal when toggling 文本 / HEX (220ms CubicOut)
                        let le_t = animate_bool_cubic(
                            ui.ctx(),
                            ui.scope_id().with("tx_line_ending_reveal"),
                            !state.tx_is_hex,
                            0.22,
                            0.20,
                        );
                        if le_t > 0.01 {
                            const ENDINGS: [&str; 4] = ["无", "LF", "CR", "CRLF"];
                            let mut le = state.tx_line_ending_idx.min(3);
                            if le_t >= 0.995 {
                                if styled_combo(
                                    ui,
                                    palette,
                                    "tx_line_ending",
                                    ENDINGS[le],
                                    "无",
                                    &ENDINGS,
                                    &mut le,
                                    68.0,
                                    26.0,
                                    false,
                                ) {
                                    state.tx_line_ending_idx = le;
                                    out.settings_changed = true;
                                }
                            } else {
                                let cur_w = 68.0 * le_t;
                                let (slot_r, _) =
                                    ui.allocate_exact_size(vec2(cur_w, 26.0), Sense::hover());
                                let shift_x = -(1.0 - le_t) * 68.0;
                                let inner_r = Rect::from_min_size(
                                    Pos2::new(slot_r.left() + shift_x, slot_r.top()),
                                    vec2(68.0, 26.0),
                                );
                                let le_op = if !state.tx_is_hex {
                                    le_t
                                } else {
                                    1.0 - quad_ease_in(1.0 - le_t)
                                };
                                let _ = paint_clipped_child(
                                    ui,
                                    "tx_line_ending_slide_inner",
                                    slot_r,
                                    inner_r,
                                    le_op.clamp(0.0, 1.0),
                                    false,
                                    |ui| {
                                        let _ = styled_combo(
                                            ui,
                                            palette,
                                            "tx_line_ending",
                                            ENDINGS[le],
                                            "无",
                                            &ENDINGS,
                                            &mut le,
                                            68.0,
                                            26.0,
                                            false,
                                        );
                                    },
                                );
                            }
                        }

                        if !compact {
                            let (dv, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
                            ui.painter().line_segment(
                                [Pos2::new(dv.center().x, dv.top()), Pos2::new(dv.center().x, dv.bottom())],
                                Stroke::new(1.0, palette.color32(idx::SEPARATOR)),
                            );
                        }

                        // Cyclic send toggle chip with IcoRepeat
                        if icon_text_button(
                            ui,
                            palette,
                            if state.tx_cyclic {
                                ButtonKind::Tinted
                            } else {
                                ButtonKind::Subtle
                            },
                            Some(IconId::Repeat),
                            if compact { "" } else { "定时发送" },
                            vec2(if compact { 32. } else { 82. }, 26.0),
                        )
                        .on_hover_text(if state.tx_cyclic { "关闭定时发送" } else { "开启定时发送" })
                        .clicked()
                        {
                            state.tx_cyclic = !state.tx_cyclic;
                            out.settings_changed = true;
                        }

                        // Keep partial input editable without changing the running timer
                        // for every digit, e.g. while replacing 1000 with 2000.
                        let mut period = state.tx_period_edit.take()
                            .unwrap_or_else(|| state.tx_period_ms.to_string());
                        let edit = ui.add(
                            input::centered(&mut period)
                                .id_salt("tx_period")
                                .desired_width(if compact { 50. } else { 58. }),
                        );
                        if edit.has_focus() {
                            state.tx_period_edit = Some(period);
                        } else if edit.lost_focus() && let Ok(v) = period.trim().parse::<u32>() {
                            state.tx_period_ms = v.clamp(50, 3_600_000);
                            out.settings_changed = true;
                        }
                        ui.label(RichText::new("ms").size(12.0).color(palette.color32(idx::MUTED)));

                        if ui.available_width() > 170.0 {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new("Enter 发送 · Shift+Enter 换行")
                                        .size(11.5)
                                        .color(palette.color32(idx::MUTED)),
                                );
                            });
                        }
                    });
                });

            if !ultra { ui.separator(); } else { ui.add_space(3.); }

            // Unified 12px rounded AGY Composer Surface (`01_debug_expanded.png`!)
            let diag = if state.tx_is_hex {
                Some(hex::diagnose(Some(&state.tx_input)))
            } else {
                None
            };
            let hex_invalid = diag.as_ref().is_some_and(|d| !d.is_valid);

            let surface_bg = if hex_invalid {
                palette.color32(idx::DANGER_BG)
            } else {
                palette.color32(idx::INPUT_BG)
            };
            let surface_border = if hex_invalid {
                palette.color32(idx::ERR)
            } else {
                palette.color32(idx::CONTROL_BORDER)
            };

            egui::Frame::new()
                .fill(surface_bg)
                .stroke(Stroke::new(1.0, surface_border))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin {
                    left: 10,
                    right: 8,
                    top: 6,
                    bottom: 6,
                })
                .outer_margin(if ultra { Margin::ZERO } else { Margin {
                    left: 10,
                    right: 10,
                    top: 8,
                    bottom: 10,
                } })
                .show(ui, |ui| {
                    let hint = if state.tx_is_hex {
                        "输入要发送的 HEX 字节（如 01 03 00 00 00 02 C4 0B）…"
                    } else {
                        "输入要发送的文本内容（如 AT+RST）…"
                    };
                    let edit_h = (ui.available_height() - button_size - 4.).max(17.);
                    let mut output = ScrollArea::vertical()
                        .id_salt("tx_editor_scroll")
                        .auto_shrink([false, false])
                        .min_scrolled_height(edit_h)
                        .max_height(edit_h)
                        .show(ui, |ui| {
                            input::mono_multiline(&mut state.tx_input)
                                .id_salt("tx_input")
                                .frame(egui::Frame::NONE)
                                .hint_text(hint)
                                .desired_width(ui.available_width())
                                .desired_rows(1)
                                .min_size(vec2(ui.available_width(), edit_h))
                                .return_key(egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, Key::Enter))
                                .show(ui)
                        });
                    let edit_clip = output.inner_rect;
                    let output = &mut output.inner;
                    if !ultra {
                        out.settings_changed |= context::send_menu(&output.response, palette, &state.tx_input, &mut state.tx_is_hex);
                    }
                    if state.tx_is_hex && output.response.has_focus() {
                        ui.ctx().send_viewport_cmd(ViewportCommand::IMEAllowed(false));
                    }
                    if state.tx_is_hex && output.response.changed() {
                        let caret: usize = output
                            .cursor_range
                            .map_or(state.tx_input.chars().count(), |cr| cr.primary.index.into());
                        let fmt = hex::format_input(Some(&state.tx_input), caret, false);
                        if fmt.text != state.tx_input {
                            state.tx_input = fmt.text;
                            let cursor = egui::text::CCursor::new(fmt.caret_index);
                            output.state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
                            output.state.clone().store(ui.ctx(), output.response.id);
                        }
                    }

                    let diag = if state.tx_is_hex && output.response.changed() {
                        Some(hex::diagnose(Some(&state.tx_input)))
                    } else { diag };
                    let can_send = state.is_connected && !state.tx_input.trim().is_empty()
                        && diag.as_ref().is_none_or(|d| d.is_valid && d.byte_count > 0);
                    // Read modifiers on the key event itself. Shift may have been
                    // released before this frame is drawn.
                    if can_send && output.response.has_focus()
                        && ui.input(|i| i.events.iter().any(|event| matches!(event,
                            egui::Event::Key { key: Key::Enter, pressed: true, modifiers, .. }
                            if modifiers.is_none()
                        )))
                    {
                        out.send_composer_now = true;
                    }

                    if let Some(ref d) = diag
                        && !d.error_spans.is_empty()
                    {
                        let painter = ui.painter_at(edit_clip);
                        let mut start = 0;
                        for row in &output.galley.rows {
                            let end = start + row.glyphs.len();
                            let rect = row.rect().translate(output.galley_pos.to_vec2());
                            if rect.intersects(edit_clip) {
                                for sp in &d.error_spans {
                                    let a = start.max(sp.start);
                                    let b = end.min(sp.start + sp.length);
                                    if a < b {
                                        paint_wavy_underline(
                                            &painter,
                                            rect.left() + row.x_offset((a - start).into()),
                                            rect.left() + row.x_offset((b - start).into()),
                                            rect.bottom() - 1.,
                                            palette.color32(idx::ERR),
                                        );
                                    }
                                }
                            }
                            start = end + usize::from(row.ends_with_newline);
                        }
                    }

                    // Embedded bottom action strip: left byte count / diagnostic, right 3 circular 32px AGY buttons!
                    ui.horizontal(|ui| {
                        let (info_txt, info_col) = if let Some(ref d) = diag {
                            if !d.is_valid {
                                (
                                    d.error_message
                                        .clone()
                                        .unwrap_or_else(|| "HEX 格式有误".into()),
                                    if d.has_odd_nibble {
                                        palette.color32(idx::WARN)
                                    } else {
                                        palette.color32(idx::ERR)
                                    },
                                )
                            } else {
                                (format!("{} 字节", d.byte_count), palette.color32(idx::MUTED))
                            }
                        } else {
                            let extra = match state.tx_line_ending_idx {
                                1 | 2 => 1,
                                3 => 2,
                                _ => 0,
                            };
                            let n = if state.tx_input.is_empty() {
                                0
                            } else {
                                state.tx_input.len() + extra
                            };
                            (format!("{n} 字节"), palette.color32(idx::MUTED))
                        };
                        let info_w = (ui.available_width() - button_size * 3. - 26.).max(32.);
                        ui.allocate_ui_with_layout(
                            vec2(info_w, button_size), Layout::left_to_right(Align::Center), |ui| {
                                ui.add(egui::Label::new(
                                    RichText::new(&info_txt).size(11.5).color(info_col),
                                ).truncate()).on_hover_text(info_txt);
                            },
                        );

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            if circle_send_btn(ui, palette, button_size, can_send, "发送 (Enter)")
                                .clicked()
                            {
                                out.send_composer_now = true;
                            }
                            if circle_icon_btn(
                                ui,
                                palette,
                                IconId::Eraser,
                                button_size,
                                14.5,
                                "清空发送框",
                                false,
                            )
                            .clicked()
                            {
                                state.tx_input.clear();
                            }
                            let h_resp = circle_icon_btn(
                                ui,
                                palette,
                                IconId::History,
                                button_size,
                                14.5,
                                "发送历史",
                                state.tx_history_open,
                            );
                            history_anchor = Some(h_resp.rect);
                            if h_resp.clicked() {
                                state.tx_history_open = !state.tx_history_open;
                            }
                        });
                    });
                });
        });

    // Floating TxHistoryPopup (exact MainWindow.xaml)
    if state.tx_history_open {
        draw_tx_history_popover(ui.ctx(), ui.scope_id(), palette, state, history_anchor, out);
    }
}

fn draw_tx_history_popover(
    ctx: &egui::Context,
    id: Id,
    palette: &Palette52,
    state: &mut DebugViewState,
    anchor: Option<Rect>,
    out: &mut DebugViewOutput,
) {
    let screen = ctx.content_rect();
    let w = 340.0_f32;
    let est_h = 250.0_f32;
    let pos = anchor.map_or_else(
        || Pos2::new((screen.center().x - w * 0.5).max(12.0), (screen.bottom() - est_h - 60.0).max(48.0)),
        |r| {
            Pos2::new(
                (r.right() - w).clamp(12.0, (screen.right() - w - 12.0).max(12.0)),
                (r.top() - est_h - 6.0).max(48.0),
            )
        },
    );
    let (pop_op, pop_y) = animate_entrance(
        ctx,
        id.with("tx_history_ent"),
        true,
        6.0,
        0.14,
        0.16,
    );
    let area = egui::Area::new(id.with("tx_history_popover"))
        .order(Order::Foreground)
        .fade_in(false)
        .fixed_pos(Pos2::new(pos.x, pos.y + pop_y))
        .show(ctx, |ui| {
            ui.multiply_opacity(pop_op);
            egui::Frame::new()
                .fill(palette.color32(idx::POP_BG))
                .stroke(Stroke::new(1.0, palette.color32(idx::CONTROL_BORDER)))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(0))
                .shadow(ui.style().visuals.popup_shadow)
                .show(ui, |ui| {
                    ui.set_width(w);
                    egui::Frame::new().inner_margin(Margin::symmetric(11, 7)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (ir, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            paint_icon(ui, ir.center(), 13.5, IconId::History, palette.color32(idx::MUTED));
                            ui.label(RichText::new("发送历史").size(12.5).strong());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if !state.send_history.is_empty()
                                    && icon_text_button(ui, palette, ButtonKind::Ghost, None, "清空", vec2(40.0, 22.0)).clicked()
                                {
                                    state.send_history.clear();
                                    out.settings_changed = true;
                                }
                            });
                        });
                    });
                    ui.separator();
                    if state.send_history.is_empty() {
                        ui.add_space(16.0);
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new("暂无发送历史").size(12.0).color(palette.color32(idx::MUTED)));
                        });
                        ui.add_space(16.0);
                    } else {
                        ScrollArea::vertical().max_height(210.0).show(ui, |ui| {
                            egui::Frame::new().inner_margin(Margin::same(5)).show(ui, |ui| {
                                for entry in state.send_history.clone() {
                                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
                                    if resp.hovered() {
                                        ui.painter().rect_filled(r, CornerRadius::same(7), palette.color32(idx::HOVER));
                                    }
                                    let badge_r = Rect::from_min_size(Pos2::new(r.left() + 6.0, r.center().y - 8.0), vec2(34.0, 16.0));
                                    ui.painter().rect_filled(badge_r, CornerRadius::same(5), palette.color32(idx::FILL));
                                    ui.painter().text(
                                        badge_r.center(),
                                        Align2::CENTER_CENTER,
                                        if entry.is_hex { "HEX" } else { "TXT" },
                                        FontId::new(10.0, FontFamily::Monospace),
                                        palette.color32(idx::MUTED),
                                    );
                                    let preview: String = entry.content.chars().take(34).collect();
                                    ui.painter().text(
                                        Pos2::new(badge_r.right() + 8.0, r.center().y),
                                        Align2::LEFT_CENTER,
                                        preview,
                                        FontId::new(12.0, FontFamily::Monospace),
                                        palette.color32(idx::TEXT),
                                    );
                                    if resp.clicked() {
                                        state.tx_input = entry.content;
                                        state.tx_is_hex = entry.is_hex;
                                        state.tx_history_open = false;
                                        out.settings_changed = true;
                                    }
                                }
                            });
                        });
                    }
                });
        });

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.tx_history_open = false;
    } else if ctx.input(|i| i.pointer.any_pressed())
        && let Some(pos) = ctx.input(|i| i.pointer.interact_pos())
        && !area.response.rect.contains(pos)
        && !anchor.is_some_and(|r| r.contains(pos))
    {
        state.tx_history_open = false;
    }
}

fn draw_right_drawer(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
) {
    let card_resp = palette
        .card_frame()
        .inner_margin(Margin::same(0))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());

            // Exact 46px header aligned with Center Rx header (`01_debug_expanded.png`!)
            egui::Frame::new()
                .fill(Color32::TRANSPARENT)
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        segmented_control(
                            ui,
                            palette,
                            "right_drawer_tabs",
                            &["多帧发送", "自动应答"],
                            &mut state.right_drawer_tab,
                            27.0,
                            72.0,
                        );
                        let active_replies = state.auto_replies.iter().filter(|r| r.enabled).count();
                        if active_replies > 0 {
                            pill_badge(
                                ui,
                                &active_replies.to_string(),
                                palette.color32(idx::ACCENT),
                                palette.color32(idx::ACCENT_FG),
                            );
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if borderless_icon_btn(
                                ui,
                                palette,
                                IconId::Xmark,
                                26.0,
                                13.0,
                                "收起发送工具面板",
                                false,
                                false,
                            )
                            .clicked()
                            {
                                out.close_right_drawer = true;
                            }
                        });
                    });
                });
            ui.separator();

            // Smooth dual-layer directional cross-slide between 多帧发送 (0) and 自动应答 (1):
            // Allocate ONE fixed container rect first and render both panes via `paint_clipped_child`
            // with stable `("right_drawer_slot", idx)` IDs -> 0.00px border/width/header mutation!
            let avail = ui.available_size().max(vec2(1.0, 1.0));
            let (content_r, _) = ui.allocate_exact_size(avail, Sense::hover());
            let active_tab = state.right_drawer_tab.min(1);
            let travel = (content_r.width() * 0.24).clamp(60.0, 120.0);
            let tab_slide = animate_dual_cross_slide(
                ui.ctx(),
                Id::NULL.with("debug_right_drawer_tab_slide"),
                active_tab,
                travel,
                0.65,
                0.18,
                0.15,
                0.21,
                0.18,
            );
            if let Some((out_tab, out_x, out_op)) = tab_slide.outgoing {
                let mut dummy_out = DebugViewOutput::default();
                let out_r = content_r.translate(vec2(out_x, 0.0));
                let _ = paint_clipped_child(
                    ui,
                    ("right_drawer_slot", out_tab),
                    content_r,
                    out_r,
                    out_op,
                    true,
                    |ui| draw_right_drawer_tab_body(ui, palette, state, &mut dummy_out, out_tab),
                );
            }
            let in_r = content_r.translate(vec2(tab_slide.in_x, 0.0));
            let _ = paint_clipped_child(
                ui,
                ("right_drawer_slot", active_tab),
                content_r,
                in_r,
                tab_slide.in_opacity,
                false,
                |ui| draw_right_drawer_tab_body(ui, palette, state, out, active_tab),
            );
        })
        .response;
    state.last_right_drawer_rect = card_resp.rect;
}

fn draw_right_drawer_tab_body(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
    tab_idx: usize,
) {
    if tab_idx == 0 {
                // Exact single-row Multi-Frame Table matching WPF v1.8.5 (`MainWindow.xaml:2960-3130`):
                // - Proportional star weights `MultiFrameContentWeight : MultiFrameNoteWeight` (default 1.6 : 1.0)
                // - Exact min widths: 内容 >= 90 DIP, 备注 >= 54 DIP (outer column widths)
                // - Draggable `MultiFrameColResizeThumb` divider between 内容 and 备注 (header + inter-column gap,
                //   plus double-click reset to 1.6 : 1.0)
                // - In egui 0.38, `TextEdit::singleline().desired_width(w)` sets the exact outer box width `w`,
                //   so using the exact same column widths in header and rows keeps every column & divider
                //   dead-vertical to 0.0px!
                let avail_w = (ui.available_width() - 16.0 - 6.0).max(340.0);
                let col_idx_w = 20.0;
                let col_hex_w = 30.0;
                let col_period_box_w = 54.0;
                let col_period_outer_w = col_period_box_w;
                let col_cyc_w = 34.0;
                let col_send_w = 26.0;
                let col_del_w = 22.0;
                let spacing_total = 4.0 * 7.0;
                let fixed_sum = col_idx_w
                    + col_hex_w
                    + col_period_outer_w
                    + col_cyc_w
                    + col_send_w
                    + col_del_w
                    + spacing_total;
                let flex_total_outer = (avail_w - fixed_sum).max(144.0);
                let (col_content_outer_w, col_note_outer_w) = resolve_multi_frame_flex_columns(
                    flex_total_outer,
                    state.multi_frame_content_weight,
                    state.multi_frame_note_weight,
                );
                let col_content_w = col_content_outer_w;
                let col_note_w = col_note_outer_w;
                state.last_multi_frame_content_col_w = col_content_outer_w;
                state.last_multi_frame_note_col_w = col_note_outer_w;

                // Helper applying 1:1 WPF `MultiFrameColResizeThumb` drag & double-click semantics
                let apply_col_divider_interaction = |ui: &Ui,
                                                     resp: &egui::Response,
                                                     state: &mut DebugViewState,
                                                     out: &mut DebugViewOutput|
                 -> bool {
                    let mut is_dragging = false;
                    if resp.hovered() || resp.dragged() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    }
                    if resp.drag_started()
                        && let Some(p) = ui
                            .input(|i| i.pointer.press_origin())
                            .or_else(|| resp.interact_pointer_pos())
                    {
                        state.multi_frame_col_drag_anchor =
                            Some((p.x, col_content_outer_w, flex_total_outer));
                    }
                    if resp.dragged() {
                        is_dragging = true;
                        let next_c = if let (Some((sx, sc, st)), Some(p)) = (
                            state.multi_frame_col_drag_anchor,
                            resp.interact_pointer_pos(),
                        ) {
                            if st > MULTI_FRAME_CONTENT_MIN_W + MULTI_FRAME_NOTE_MIN_W {
                                Some((sc + (p.x - sx)).clamp(
                                    MULTI_FRAME_CONTENT_MIN_W,
                                    st - MULTI_FRAME_NOTE_MIN_W,
                                ))
                            } else {
                                None
                            }
                        } else {
                            let dx = resp.drag_delta().x;
                            if dx.is_finite() && dx.abs() > 0.0 && flex_total_outer > 144.0 {
                                Some((col_content_outer_w + dx).clamp(
                                    MULTI_FRAME_CONTENT_MIN_W,
                                    flex_total_outer - MULTI_FRAME_NOTE_MIN_W,
                                ))
                            } else {
                                None
                            }
                        };
                        if let Some(nc) = next_c {
                            let total_ref = state
                                .multi_frame_col_drag_anchor
                                .map_or(flex_total_outer, |(_, _, st)| st);
                            let nn = (total_ref - nc).max(MULTI_FRAME_NOTE_MIN_W);
                            state.multi_frame_content_weight = nc;
                            state.multi_frame_note_weight = nn;
                            out.settings_changed = true;
                        }
                    }
                    if resp.drag_stopped() {
                        state.multi_frame_col_drag_anchor = None;
                        out.settings_changed = true;
                    }
                    if resp.double_clicked() {
                        state.multi_frame_content_weight = MULTI_FRAME_DEFAULT_CONTENT_WEIGHT;
                        state.multi_frame_note_weight = MULTI_FRAME_DEFAULT_NOTE_WEIGHT;
                        state.multi_frame_col_drag_anchor = None;
                        out.settings_changed = true;
                    }
                    is_dragging
                };

                // Fixed table header with 1:1 WPF `MultiFrameColResizeThumb` between `内容` and `备注`
                let mut divider_x = 0.0_f32;
                let mut divider_dragging = false;
                let hdr_resp = egui::Frame::new()
                    .inner_margin(Margin {
                        left: 8,
                        right: 8,
                        top: 6,
                        bottom: 4,
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let hdr = |ui: &mut Ui, w: f32, txt: &str, center: bool| -> Rect {
                                let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
                                ui.painter().text(
                                    if center { r.center() } else { Pos2::new(r.left() + 3.0, r.center().y) },
                                    if center { Align2::CENTER_CENTER } else { Align2::LEFT_CENTER },
                                    txt,
                                    FontId::new(11.5, FontFamily::Proportional),
                                    palette.color32(idx::MUTED),
                                );
                                r
                            };
                            let _ = hdr(ui, col_idx_w, "#", true);
                            let content_hdr_r = hdr(ui, col_content_outer_w, "内容", false);
                            let _ = hdr(ui, col_note_outer_w, "备注", true);
                            let _ = hdr(ui, col_hex_w, "HEX", true);
                            let _ = hdr(ui, col_period_outer_w, "周期 ms", true);
                            let _ = hdr(ui, col_cyc_w, "循环", true);

                            // Column divider placed at the exact boundary between 内容 and 备注
                            divider_x = content_hdr_r.right() + 2.0;
                            let thumb_r = Rect::from_center_size(
                                Pos2::new(divider_x, content_hdr_r.center().y),
                                vec2(10.0, 22.0),
                            );
                            state.last_multi_frame_col_divider_rect = thumb_r;
                            let thumb_sense = if ui.is_enabled() && !state.view_transitioning {
                                Sense::click_and_drag()
                            } else {
                                Sense::empty()
                            };
                            let thumb_resp = ui.interact(
                                thumb_r,
                                ui.scope_id().with("mf_col_resize_thumb"),
                                thumb_sense,
                            );
                            if ui.is_enabled() && !state.view_transitioning {
                                if apply_col_divider_interaction(ui, &thumb_resp, state, out) {
                                    divider_dragging = true;
                                }
                                let bar_col = if thumb_resp.dragged() {
                                    palette.color32(idx::ACCENT)
                                } else if thumb_resp.hovered() {
                                    palette.color32(idx::CONTROL_BORDER)
                                } else {
                                    scale_alpha(palette.color32(idx::SEPARATOR), 0.85)
                                };
                                let bar_w = if thumb_resp.hovered() || thumb_resp.dragged() {
                                    2.0
                                } else {
                                    1.0
                                };
                                let bar_r = Rect::from_center_size(
                                    Pos2::new(divider_x, content_hdr_r.center().y),
                                    vec2(bar_w, 13.0),
                                );
                                ui.painter().rect_filled(bar_r, CornerRadius::same(1), bar_col);
                                let _ = thumb_resp
                                    .on_hover_text("左右拖动调整「内容」与「备注」列宽比例 · 双击还原");
                            }
                        });
                    });
                let header_bottom_y = hdr_resp.response.rect.bottom();
                ui.separator();

                // Rows + pinned full-width `+ 添加` button right below list
                let list_max_h = (ui.available_height() - 48.0).max(120.0);
                let scroll_out = ScrollArea::vertical()
                    .id_salt("multi_frame_scroll")
                    .max_height(list_max_h)
                    .show(ui, |ui| {
                        egui::Frame::new().inner_margin(Margin::symmetric(8, 2)).show(ui, |ui| {
                            let mut remove_idx: Option<usize> = None;
                            for i in 0..state.send_frames.len() {
                                let f = &mut state.send_frames[i];
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;

                                    // #
                                    let (ir, _) = ui.allocate_exact_size(vec2(col_idx_w, 28.0), Sense::hover());
                                    ui.painter().text(
                                        ir.center(),
                                        Align2::CENTER_CENTER,
                                        format!("{}", i + 1),
                                        FontId::new(11.5, FontFamily::Proportional),
                                        palette.color32(idx::MUTED),
                                    );

                                    // 内容
                                    let bad_hex = f.is_hex
                                        && !f.content.trim().is_empty()
                                        && !hex::diagnose(Some(&f.content)).is_valid;
                                    let mut ed = input::mono(&mut f.content)
                                        .desired_width(col_content_w)
                                        .hint_text(if f.is_hex { "HEX 字节（如 AA…" } else { "文本指令…" });
                                    if bad_hex {
                                        ed = ed.text_color(palette.color32(idx::ERR));
                                    }
                                    if ui.add(ed).changed() {
                                        out.send_frames_changed = true;
                                    }

                                    // 备注
                                    if ui
                                        .add(
                                            egui::TextEdit::singleline(&mut f.note)
                                                .desired_width(col_note_w)
                                                .margin(Margin::symmetric(4, 3))
                                                .align(Align2::CENTER_CENTER)
                                                .hint_text("备注"),
                                        )
                                        .changed()
                                    {
                                        out.send_frames_changed = true;
                                    }

                                    // HEX (blue rounded_checkbox!)
                                    ui.allocate_ui_with_layout(
                                        vec2(col_hex_w, 28.0),
                                        Layout::centered_and_justified(egui::Direction::LeftToRight),
                                        |ui| {
                                            if rounded_checkbox(ui, palette, &mut f.is_hex).changed() {
                                                out.send_frames_changed = true;
                                            }
                                        },
                                    );

                                    // 周期 ms
                                    let mut p_str = f.period_ms.to_string();
                                    if ui
                                        .add(
                                            input::centered(&mut p_str)
                                                .desired_width(col_period_box_w),
                                        )
                                        .changed()
                                        && let Ok(v) = p_str.trim().parse::<i32>()
                                    {
                                        f.period_ms = v.clamp(50, 3_600_000);
                                        out.send_frames_changed = true;
                                    }

                                    // 循环 (`ios_switch_xs`)
                                    ui.allocate_ui_with_layout(
                                        vec2(col_cyc_w, 28.0),
                                        Layout::centered_and_justified(egui::Direction::LeftToRight),
                                        |ui| {
                                            if ios_switch_xs(ui, palette, &mut f.is_cyclic).changed() {
                                                out.send_frames_changed = true;
                                            }
                                        },
                                    );

                                    // Circular 24px blue paper-plane Send button (`AgySendButtonSm`!)
                                    ui.allocate_ui_with_layout(
                                        vec2(col_send_w, 28.0),
                                        Layout::centered_and_justified(egui::Direction::LeftToRight),
                                        |ui| {
                                            if circle_send_btn(ui, palette, 24.0, true, "立即发送此帧").clicked() {
                                                out.send_multi_frame_idx = Some(i);
                                            }
                                        },
                                    );

                                    // Row Delete icon
                                    if borderless_icon_btn(
                                        ui,
                                        palette,
                                        IconId::Trash,
                                        col_del_w,
                                        13.0,
                                        "删除此行",
                                        false,
                                        true,
                                    )
                                    .clicked()
                                    {
                                        remove_idx = Some(i);
                                    }
                                });
                                ui.add_space(2.0);
                                ui.separator();
                            }
                            if let Some(ri) = remove_idx {
                                state.send_frames.remove(ri);
                                out.send_frames_changed = true;
                            }
                        });
                    });

                // Also allow dragging directly in the 4px gap between 内容 and 备注 columns across the row list,
                // and paint a crisp accent guide line while resizing!
                if ui.is_enabled() && !state.view_transitioning && divider_x > 0.0 {
                    let body_gap_r = Rect::from_min_max(
                        Pos2::new(divider_x - 3.0, scroll_out.inner_rect.top()),
                        Pos2::new(divider_x + 3.0, scroll_out.inner_rect.bottom()),
                    );
                    let body_resp = ui.interact(
                        body_gap_r,
                        ui.scope_id().with("mf_col_resize_body_gap"),
                        Sense::click_and_drag(),
                    );
                    if apply_col_divider_interaction(ui, &body_resp, state, out) {
                        divider_dragging = true;
                    }
                    if divider_dragging {
                        ui.painter().line_segment(
                            [
                                Pos2::new(divider_x, header_bottom_y),
                                Pos2::new(divider_x, scroll_out.inner_rect.bottom()),
                            ],
                            Stroke::new(1.5, scale_alpha(palette.color32(idx::ACCENT), 0.72)),
                        );
                    }
                }

                // Full-width `+ 添加` button right below list (`BottomAddFrameButtonStyle` in `01_debug_expanded.png`!)
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        let full = ui.available_width();
                        let (r, resp) = ui.allocate_exact_size(vec2(full, 32.0), Sense::click());
                        let bg = if resp.hovered() {
                            palette.color32(idx::FILL)
                        } else {
                            palette.color32(idx::SUB_CARD)
                        };
                        ui.painter().rect_filled(r, CornerRadius::same(9), bg);
                        ui.painter().rect_stroke(
                            r,
                            CornerRadius::same(9),
                            Stroke::new(1.0, palette.color32(idx::CONTROL_BORDER)),
                            egui::StrokeKind::Inside,
                        );
                        let fg = palette.color32(idx::MUTED);
                        paint_icon(ui, Pos2::new(r.center().x - 16.0, r.center().y), 13.0, IconId::Plus, fg);
                        ui.painter().text(
                            Pos2::new(r.center().x - 4.0, r.center().y),
                            Align2::LEFT_CENTER,
                            "添加",
                            FontId::new(12.5, FontFamily::Proportional),
                            fg,
                        );
                        if resp.on_hover_text("新增一条发送帧（循环周期 ≥ 50 ms）").clicked() {
                            state.send_frames.push(SendFrameDto::default());
                            out.send_frames_changed = true;
                        }
                    });
            } else {
                // Tab 1: Auto-Reply matching MainWindow.xaml
                if !state.parse_enabled {
                    egui::Frame::new()
                        .fill(palette.color32(idx::WARN_BG))
                        .stroke(Stroke::new(0.8, palette.color32(idx::WARN)))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(10, 7))
                        .outer_margin(Margin {
                            left: 10,
                            right: 10,
                            top: 8,
                            bottom: 0,
                        })
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (ir, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
                                paint_icon(ui, ir.center(), 14.5, IconId::Warn, palette.color32(idx::WARN));
                                ui.label(RichText::new("自动应答依赖「帧解析」校验后的完整帧").size(11.5));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if tinted_button(ui, palette, "开启帧解析", vec2(74.0, 24.0)).clicked() {
                                        state.parse_enabled = true;
                                        out.parse_toggled = true;
                                    }
                                });
                            });
                        });
                }

                egui::Frame::new().inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if icon_text_button(
                            ui,
                            palette,
                            ButtonKind::Tinted,
                            Some(IconId::Plus),
                            "添加规则",
                            vec2(80.0, 26.0),
                        )
                        .clicked()
                        {
                            let idx_n = state.auto_replies.len() + 1;
                            state.auto_replies.push(AutoReplyDto {
                                enabled: true,
                                name: format!("reply{idx_n}"),
                                ..Default::default()
                            });
                            state.auto_reply_hits.push(0);
                            out.auto_replies_changed = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ios_switch_xs(ui, palette, &mut state.auto_reply_master_enabled).changed() {
                                out.auto_replies_changed = true;
                            }
                            ui.label(RichText::new("总开关").size(11.5).color(palette.color32(idx::MUTED)));
                        });
                    });
                });
                ui.separator();

                ScrollArea::vertical()
                    .id_salt("auto_reply_scroll")
                    .show(ui, |ui| {
                        egui::Frame::new().inner_margin(Margin::same(10)).show(ui, |ui| {
                            let mut remove_idx: Option<usize> = None;
                            state.auto_reply_hits.resize(state.auto_replies.len(), 0);
                            for i in 0..state.auto_replies.len() {
                                let r = &mut state.auto_replies[i];
                                let hits = state.auto_reply_hits[i];
                                palette.subcard_frame().show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        if ios_switch_xs(ui, palette, &mut r.enabled).changed() {
                                            out.auto_replies_changed = true;
                                        }
                                        if ui
                                            .add(
                                                egui::TextEdit::singleline(&mut r.name)
                                                    .desired_width((ui.available_width() - 108.0).max(70.0))
                                                    .align(Align2::LEFT_CENTER)
                                                    .hint_text("规则名"),
                                            )
                                            .changed()
                                        {
                                            out.auto_replies_changed = true;
                                        }
                                        pill_badge(
                                            ui,
                                            &format!("命中 {hits}"),
                                            palette.color32(idx::FILL),
                                            palette.color32(idx::MUTED),
                                        );
                                        if borderless_icon_btn(ui, palette, IconId::Trash, 24.0, 13.0, "删除规则", false, true).clicked() {
                                            remove_idx = Some(i);
                                        }
                                    });
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("匹配").size(11.5).color(palette.color32(idx::MUTED)));
                                        if ui
                                            .add(
                                                input::mono(&mut r.match_hex)
                                                    .desired_width(ui.available_width())
                                                    .hint_text("匹配 HEX（如 AA 55）"),
                                            )
                                            .changed()
                                        {
                                            out.auto_replies_changed = true;
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("回复").size(11.5).color(palette.color32(idx::MUTED)));
                                        if ui
                                            .add(
                                                input::mono(&mut r.reply_hex)
                                                    .desired_width(ui.available_width())
                                                    .hint_text("回复 HEX（如 55 AA 00）"),
                                            )
                                            .changed()
                                        {
                                            out.auto_replies_changed = true;
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("延时").size(11.5).color(palette.color32(idx::MUTED)));
                                        let mut d_str = r.delay_ms.to_string();
                                        if ui
                                            .add(
                                                input::centered(&mut d_str)
                                                    .desired_width(54.0),
                                            )
                                            .changed()
                                            && let Ok(v) = d_str.trim().parse::<i32>()
                                        {
                                            r.delay_ms = v.clamp(0, 60_000);
                                            out.auto_replies_changed = true;
                                        }
                                        ui.label(RichText::new("ms").size(11.0).color(palette.color32(idx::MUTED)));
                                        ui.add_space(8.0);
                                        if rounded_checkbox(ui, palette, &mut r.once).changed() {
                                            out.auto_replies_changed = true;
                                        }
                                        ui.label(RichText::new("仅触发一次").size(11.5).color(palette.color32(idx::MUTED)));
                                    });
                                });
                                ui.add_space(5.0);
                            }
                            if let Some(ri) = remove_idx {
                                state.auto_replies.remove(ri);
                                if ri < state.auto_reply_hits.len() {
                                    state.auto_reply_hits.remove(ri);
                                }
                                out.auto_replies_changed = true;
                            }
                        });
                    });
            }
}
