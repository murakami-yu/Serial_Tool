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

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use chrono::Local;
use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Key, Layout, Margin, Panel, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, TextFormat, Ui, ViewportCommand, text::LayoutJob, vec2,
};
use serialtool_backends::LoggerStats;
use serialtool_core::config::{
    AutoReplyDto, DEFAULT_SIDEBAR_CARDS, MAX_SEND_HISTORY, SendFrameDto, SendHistoryEntry,
};
use serialtool_core::framing::ParsedFrame;
use serialtool_core::hex;
use serialtool_core::rx_filter::{
    CompiledRxFilter, FilterEncoding, HexRenderSegment, ParsedFrameByteRanges, RxFilterMode,
    TextSpan,
};
use serialtool_core::rx_search::{RxLineMatch, RxSearchOptions, RxTextSearch};
use serialtool_core::text_decode::{TextEncodingMode, to_display_with};
use serialtool_platform::EnumeratedPort;
use serialtool_ui::{
    BaudComboBoxState, Palette52, PerformanceProfile, VectorIcon, danger_button, icon_button,
    idx, inline_baud_combo, ios_switch, paint_wavy_underline, pill_badge, primary_button,
    segmented_control, status_dot, subtle_button, tinted_button,
};

pub const CONTINUATION_INDENT_TEMPLATE: &str = "[00:00:00.000] ← ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RxLineKind {
    Rx,
    Tx,
    AutoReply,
    System,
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
    pub id: u64,
    pub kind: RxLineKind,
    pub timestamp_str: String,
    pub raw_bytes: Bytes,
    pub meta_text: Option<String>,
    pub parsed_ranges: Option<ParsedFrameByteRanges>,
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
        let id = self.next_id;
        self.next_id += 1;
        let ts = Local::now().format("%H:%M:%S%.3f").to_string();
        self.records.push_back(RxRecord {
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

    pub fn push_parsed_frame(&mut self, frame: &ParsedFrame, summary: Option<&str>, max_lines: usize) {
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
        self.push_record(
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
    if rec.kind == RxLineKind::System {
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
    if let Some(ranges) = rec.parsed_ranges {
        let sep = " │ ";
        let segs = ranges.build_hex_segments(rec.raw_bytes.len(), prefix_chars, sep.chars().count());
        let mut hex_body = String::new();
        for (i, seg) in segs.iter().enumerate() {
            if i > 0 {
                hex_body.push_str(sep);
            }
            hex_body.push_str(&hex::encode(&rec.raw_bytes[seg.byte_start..seg.byte_end]));
        }
        let meta_suffix = rec
            .meta_text
            .as_deref()
            .map(|m| format!("  {m}"))
            .unwrap_or_default();
        return vec![RxVisualRow {
            line_id: rec.id,
            kind: rec.kind,
            full_text: format!("{prefix}{hex_body}{meta_suffix}"),
            timestamp_len: ts_chars,
            prefix_len: prefix_chars,
            continuation_indent: None,
            raw_bytes: rec.raw_bytes.clone(),
            is_hex_body: true,
            hex_segments: segs,
            parsed_ranges: Some(ranges),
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

pub struct DebugViewState {
    // Sidebar geometry & card order
    pub sidebar_collapsed: bool,
    pub sidebar_card_order: Vec<String>,
    pub show_right_drawer: bool,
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
    pub hot_hint: Option<(String, bool)>, // (text, is_error)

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

    // Tx composer
    pub tx_input: String,
    pub tx_is_hex: bool,
    pub tx_line_ending_idx: usize, // 0=None, 1=LF, 2=CR, 3=CRLF
    pub tx_cyclic: bool,
    pub tx_period_ms: u32,
    pub send_history: Vec<SendHistoryEntry>,

    // Right drawer: Multi-frame send & Auto-reply
    pub send_frames: Vec<SendFrameDto>,
    pub auto_reply_master_enabled: bool,
    pub auto_replies: Vec<AutoReplyDto>,
    pub auto_reply_hits: Vec<u64>,
}

impl DebugViewState {
    #[must_use]
    pub fn new(default_log_path: PathBuf) -> Self {
        Self {
            sidebar_collapsed: false,
            sidebar_card_order: DEFAULT_SIDEBAR_CARDS.iter().map(|s| (*s).to_owned()).collect(),
            show_right_drawer: true,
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
            hot_hint: None,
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
            tx_input: String::new(),
            tx_is_hex: false,
            tx_line_ending_idx: 0,
            tx_cyclic: false,
            tx_period_ms: 1000,
            send_history: Vec::new(),
            send_frames: Vec::new(),
            auto_reply_master_enabled: false,
            auto_replies: Vec::new(),
            auto_reply_hits: Vec::new(),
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

/// Actions emitted by `draw_debug_view` for the coordinator (`SerialToolApp`) to execute.
#[derive(Debug, Clone, Default)]
pub struct DebugViewOutput {
    pub toggle_connect: bool,
    pub refresh_ports: bool,
    pub live_reconfig_serial: bool,
    pub live_switch_port: Option<String>,
    pub live_hot_switch_endpoint: bool,
    pub rts_dtr_changed: bool,
    pub rx_timeout_changed: bool,
    pub parse_toggled: bool,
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
}

/// Draw View 1 (`DebugView`) inside the main central area.
pub fn draw_debug_view(
    ui: &mut Ui,
    palette: &Palette52,
    perf: &PerformanceProfile,
    state: &mut DebugViewState,
    enabled_template_count: usize,
) -> DebugViewOutput {
    let mut out = DebugViewOutput::default();
    state.rx_model.rebuild_if_dirty();

    // Ctrl+F shortcut toggles/focuses Find bar
    if ui.input(|i| i.modifiers.ctrl && i.key_pressed(Key::F)) {
        state.rx_model.find_open = !state.rx_model.find_open;
    }

    // 1. Left collapsible & reorderable 5-card sidebar
    let left_w = if state.sidebar_collapsed { 42.0 } else { 268.0 };
    Panel::left("debug_left_sidebar")
        .exact_size(left_w)
        .frame(
            egui::Frame::new()
                .fill(palette.color32(idx::MAIN_BG))
                .inner_margin(Margin {
                    left: 10,
                    right: 4,
                    top: 8,
                    bottom: 8,
                }),
        )
        .show(ui, |ui| {
            draw_left_sidebar(ui, palette, state, enabled_template_count, &mut out);
        });

    // 2. Right collapsible drawer (Multi-Frame Send / Auto-Reply)
    if state.show_right_drawer {
        Panel::right("debug_right_drawer")
            .resizable(true)
            .default_size(316.0)
            .size_range(280.0..=520.0)
            .frame(
                egui::Frame::new()
                    .fill(palette.color32(idx::MAIN_BG))
                    .inner_margin(Margin {
                        left: 4,
                        right: 10,
                        top: 8,
                        bottom: 8,
                    }),
            )
            .show(ui, |ui| {
                draw_right_drawer(ui, palette, state, &mut out);
            });
    }

    // 3. Center area: Rx high-throughput viewer + Bottom Tx composer
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(palette.color32(idx::MAIN_BG))
                .inner_margin(Margin {
                    left: 4,
                    right: if state.show_right_drawer { 4 } else { 10 },
                    top: 8,
                    bottom: 8,
                }),
        )
        .show(ui, |ui| {
            let composer_h = 152.0_f32;
            let rx_h = (ui.available_height() - composer_h - 8.0).max(200.0);

            // Upper Rx Card
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), rx_h),
                Layout::top_down(Align::LEFT),
                |ui| {
                    draw_rx_card(ui, palette, perf, state, &mut out);
                },
            );

            ui.add_space(8.0);

            // Lower Tx Composer Card
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), composer_h.min(ui.available_height())),
                Layout::top_down(Align::LEFT),
                |ui| {
                    draw_tx_composer_card(ui, palette, state, &mut out);
                },
            );
        });

    out
}

fn draw_left_sidebar(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    enabled_template_count: usize,
    out: &mut DebugViewOutput,
) {
    if state.sidebar_collapsed {
        palette.card_frame().inner_margin(Margin::same(4)).show(ui, |ui| {
            ui.set_min_height(ui.available_height());
            ui.vertical_centered(|ui| {
                if ui
                    .button("»")
                    .on_hover_text("展开左侧配置栏")
                    .clicked()
                {
                    state.sidebar_collapsed = false;
                    out.settings_changed = true;
                }
                ui.add_space(8.0);
                status_dot(
                    ui,
                    if state.is_connected {
                        palette.color32(idx::OK)
                    } else {
                        palette.color32(idx::MUTED)
                    },
                    9.0,
                );
                if state.log_active {
                    ui.add_space(6.0);
                    status_dot(ui, palette.color32(idx::ERR), 8.0);
                }
            });
        });
        return;
    }

    // Sidebar header with collapse button
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("连接与配置")
                .size(12.0)
                .strong()
                .color(palette.color32(idx::MUTED)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add(
                    egui::Button::new(RichText::new("«").size(12.0).color(palette.color32(idx::MUTED)))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE),
                )
                .on_hover_text("收起左侧配置栏")
                .clicked()
            {
                state.sidebar_collapsed = true;
                out.settings_changed = true;
            }
        });
    });

    ScrollArea::vertical()
        .id_salt("debug_sidebar_scroll")
        .show(ui, |ui| {
            let mut swap_req: Option<(usize, usize)> = None;
            let card_order = state.sidebar_card_order.clone();
            let count = card_order.len();

            for (pos, card_key) in card_order.iter().enumerate() {
                let title = match card_key.as_str() {
                    "conn" => "连接设置",
                    "pins" => "信号线控制",
                    "rxcfg" => "接收设置",
                    "parse" => "协议解析",
                    "log" => "会话日志",
                    _ => continue,
                };
                palette.card_frame().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    // Card header with micro up/down reorder buttons
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(title)
                                .size(12.5)
                                .strong()
                                .color(palette.color32(idx::TEXT)),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if pos + 1 < count
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("↓")
                                                .size(10.5)
                                                .color(palette.color32(idx::MUTED)),
                                        )
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::NONE)
                                        .min_size(vec2(18.0, 18.0)),
                                    )
                                    .on_hover_text("下移卡片")
                                    .clicked()
                            {
                                swap_req = Some((pos, pos + 1));
                            }
                            if pos > 0
                                && ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("↑")
                                                .size(10.5)
                                                .color(palette.color32(idx::MUTED)),
                                        )
                                        .fill(Color32::TRANSPARENT)
                                        .stroke(Stroke::NONE)
                                        .min_size(vec2(18.0, 18.0)),
                                    )
                                    .on_hover_text("上移卡片")
                                    .clicked()
                            {
                                swap_req = Some((pos, pos - 1));
                            }
                        });
                    });
                    ui.add_space(4.0);

                    match card_key.as_str() {
                        "conn" => draw_conn_card_body(ui, palette, state, out),
                        "pins" => draw_pins_card_body(ui, palette, state, out),
                        "rxcfg" => draw_rxcfg_card_body(ui, palette, state, out),
                        "parse" => draw_parse_card_body(ui, palette, state, enabled_template_count, out),
                        "log" => draw_log_card_body(ui, palette, state, out),
                        _ => {}
                    }
                });
                ui.add_space(6.0);
            }

            if let Some((a, b)) = swap_req {
                state.sidebar_card_order.swap(a, b);
                out.settings_changed = true;
            }
        });
}

fn draw_conn_card_body(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
) {
    let prev_type = state.conn_type_index;
    let seg_w = ((ui.available_width() - 12.0) / 3.0).max(58.0);
    if segmented_control(
        ui,
        palette,
        "conn_type_seg",
        &["串口", "TCP", "SSH"],
        &mut state.conn_type_index,
        26.0,
        seg_w,
    ) && prev_type != state.conn_type_index
    {
        out.settings_changed = true;
        if state.is_connected {
            out.live_hot_switch_endpoint = true;
        }
    }
    ui.add_space(6.0);

    match state.conn_type_index {
        0 => {
            // Serial Port selector + refresh
            ui.label(RichText::new("串口设备").size(11.5).color(palette.color32(idx::MUTED)));
            ui.horizontal(|ui| {
                let selected_label = state
                    .ports
                    .iter()
                    .find(|p| p.port_name.eq_ignore_ascii_case(&state.selected_port_name))
                    .map_or_else(
                        || {
                            if state.selected_port_name.is_empty() {
                                "（无可用串口）".to_owned()
                            } else {
                                state.selected_port_name.clone()
                            }
                        },
                        |p| p.display_name.clone(),
                    );
                egui::ComboBox::from_id_salt("serial_port_combo")
                    .selected_text(selected_label)
                    .width((ui.available_width() - 34.0).max(120.0))
                    .show_ui(ui, |ui| {
                        for p in &state.ports {
                            let sel = p.port_name.eq_ignore_ascii_case(&state.selected_port_name);
                            if ui.selectable_label(sel, &p.display_name).clicked() && !sel {
                                state.selected_port_name = p.port_name.clone();
                                out.settings_changed = true;
                                if state.is_connected {
                                    out.live_switch_port = Some(p.port_name.clone());
                                }
                            }
                        }
                    });
                if icon_button(ui, palette, VectorIcon::Refresh, "刷新串口列表", false, false)
                    .clicked()
                {
                    out.refresh_ports = true;
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("波特率").size(11.5).color(palette.color32(idx::MUTED)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if inline_baud_combo(
                        ui,
                        palette,
                        "debug_main_baud",
                        &mut state.baud_combo,
                        148.0,
                    )
                    .is_some()
                    {
                        out.settings_changed = true;
                        if state.is_connected {
                            out.live_reconfig_serial = true;
                        }
                    }
                });
            });

            ui.add_space(4.0);
            // Data / Parity / Stop compact grid
            ui.horizontal(|ui| {
                ui.label(RichText::new("数据").size(11.0).color(palette.color32(idx::MUTED)));
                egui::ComboBox::from_id_salt("serial_databits")
                    .selected_text(format!("{}", state.data_bits))
                    .width(44.0)
                    .show_ui(ui, |ui| {
                        for db in [5u8, 6, 7, 8] {
                            if ui.selectable_label(state.data_bits == db, format!("{db}")).clicked()
                            {
                                state.data_bits = db;
                                out.settings_changed = true;
                                if state.is_connected {
                                    out.live_reconfig_serial = true;
                                }
                            }
                        }
                    });
                ui.label(RichText::new("校验").size(11.0).color(palette.color32(idx::MUTED)));
                const PARITIES: [&str; 5] = ["无", "偶", "奇", "Mark", "Space"];
                egui::ComboBox::from_id_salt("serial_parity")
                    .selected_text(PARITIES[state.parity_idx.min(4)])
                    .width(56.0)
                    .show_ui(ui, |ui| {
                        for (i, &lbl) in PARITIES.iter().enumerate() {
                            if ui.selectable_label(state.parity_idx == i, lbl).clicked() {
                                state.parity_idx = i;
                                out.settings_changed = true;
                                if state.is_connected {
                                    out.live_reconfig_serial = true;
                                }
                            }
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("停止位").size(11.0).color(palette.color32(idx::MUTED)));
                const STOPS: [&str; 3] = ["1", "1.5", "2"];
                egui::ComboBox::from_id_salt("serial_stop")
                    .selected_text(STOPS[state.stop_bits_idx.min(2)])
                    .width(58.0)
                    .show_ui(ui, |ui| {
                        for (i, &lbl) in STOPS.iter().enumerate() {
                            if ui.selectable_label(state.stop_bits_idx == i, lbl).clicked() {
                                state.stop_bits_idx = i;
                                out.settings_changed = true;
                                if state.is_connected {
                                    out.live_reconfig_serial = true;
                                }
                            }
                        }
                    });
            });
        }
        1 => {
            // TCP endpoint configuration
            ui.label(RichText::new("目标地址").size(11.5).color(palette.color32(idx::MUTED)));
            let r1 = ui.add(
                egui::TextEdit::singleline(&mut state.tcp_host)
                    .desired_width(ui.available_width())
                    .hint_text("127.0.0.1 / 192.168.1.100"),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("端口").size(11.5).color(palette.color32(idx::MUTED)));
                let r2 = ui.add(
                    egui::TextEdit::singleline(&mut state.tcp_port)
                        .desired_width(64.0)
                        .font(FontId::new(12.0, FontFamily::Monospace)),
                );
                ui.label(RichText::new("超时ms").size(11.0).color(palette.color32(idx::MUTED)));
                let r3 = ui.add(
                    egui::TextEdit::singleline(&mut state.tcp_timeout_ms)
                        .desired_width(54.0)
                        .font(FontId::new(12.0, FontFamily::Monospace)),
                );
                if (r1.lost_focus() || r2.lost_focus() || r3.lost_focus())
                    && (r1.changed() || r2.changed() || r3.changed() || ui.input(|i| i.key_pressed(Key::Enter)))
                {
                    out.settings_changed = true;
                    if state.is_connected {
                        out.live_hot_switch_endpoint = true;
                    }
                }
            });
        }
        _ => {
            // SSH endpoint configuration
            ui.label(RichText::new("主机与端口").size(11.5).color(palette.color32(idx::MUTED)));
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut state.ssh_host)
                            .desired_width((ui.available_width() - 62.0).max(100.0))
                            .hint_text("192.168.1.100"),
                    )
                    .changed()
                {
                    out.settings_changed = true;
                }
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut state.ssh_port)
                            .desired_width(50.0)
                            .font(FontId::new(12.0, FontFamily::Monospace)),
                    )
                    .changed()
                {
                    out.settings_changed = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("用户名").size(11.5).color(palette.color32(idx::MUTED)));
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut state.ssh_user)
                            .desired_width(ui.available_width()),
                    )
                    .changed()
                {
                    out.settings_changed = true;
                }
            });
            let auth_w = ((ui.available_width() - 10.0) * 0.5).max(74.0);
            if segmented_control(
                ui,
                palette,
                "ssh_auth_seg",
                &["密码", "私钥"],
                &mut state.ssh_auth_index,
                24.0,
                auth_w,
            ) {
                out.settings_changed = true;
            }
            if state.ssh_auth_index == 0 {
                ui.add(
                    egui::TextEdit::singleline(&mut state.ssh_password)
                        .password(true)
                        .hint_text("SSH 密码（仅存内存）")
                        .desired_width(ui.available_width()),
                );
            } else {
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut state.ssh_key_path)
                                .hint_text("OpenSSH / PEM 私钥路径")
                                .desired_width((ui.available_width() - 48.0).max(90.0)),
                        )
                        .changed()
                    {
                        out.settings_changed = true;
                    }
                    if subtle_button(ui, palette, "浏览", vec2(42.0, 24.0)).clicked() {
                        out.browse_ssh_key = true;
                    }
                });
                ui.add(
                    egui::TextEdit::singleline(&mut state.ssh_key_passphrase)
                        .password(true)
                        .hint_text("私钥口令（可选，仅存内存）")
                        .desired_width(ui.available_width()),
                );
            }
        }
    }

    ui.add_space(6.0);
    // Primary Connect / Danger Disconnect button
    let full_w = ui.available_width();
    let conn_clicked = if state.is_connected {
        danger_button(ui, palette, "断开连接", vec2(full_w, 32.0)).clicked()
    } else {
        primary_button(ui, palette, "打开连接", vec2(full_w, 32.0)).clicked()
    };
    if conn_clicked {
        out.toggle_connect = true;
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("断线自动重连").size(11.5).color(palette.color32(idx::MUTED)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ios_switch(ui, palette, &mut state.auto_reconnect).changed() {
                out.settings_changed = true;
            }
        });
    });

    if let Some((ref msg, is_err)) = state.hot_hint {
        ui.add_space(3.0);
        let (bg, fg) = if is_err {
            (palette.color32(idx::DANGER_BG), palette.color32(idx::ERR))
        } else {
            (palette.color32(idx::OK_BG), palette.ok_text_color())
        };
        egui::Frame::new()
            .fill(bg)
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.label(RichText::new(msg).size(11.0).color(fg));
            });
    }
}

fn draw_pins_card_body(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("RTS").size(12.0));
        if ios_switch(ui, palette, &mut state.rts_enabled).changed() {
            out.rts_dtr_changed = true;
        }
        ui.add_space(12.0);
        ui.label(RichText::new("DTR").size(12.0));
        if ios_switch(ui, palette, &mut state.dtr_enabled).changed() {
            out.rts_dtr_changed = true;
        }
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        status_dot(
            ui,
            if state.cts_state {
                palette.color32(idx::OK)
            } else {
                palette.color32(idx::MUTED)
            },
            8.0,
        );
        ui.label(
            RichText::new(if state.cts_state { "CTS 高" } else { "CTS 低" })
                .size(11.5)
                .color(palette.color32(idx::MUTED)),
        );
        ui.add_space(14.0);
        status_dot(
            ui,
            if state.dsr_state {
                palette.color32(idx::OK)
            } else {
                palette.color32(idx::MUTED)
            },
            8.0,
        );
        ui.label(
            RichText::new(if state.dsr_state { "DSR 高" } else { "DSR 低" })
                .size(11.5)
                .color(palette.color32(idx::MUTED)),
        );
    });
}

fn draw_rxcfg_card_body(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
) {
    let mut mode_idx = if state.rx_model.show_hex { 1 } else { 0 };
    let seg_w = ((ui.available_width() - 10.0) * 0.5).max(74.0);
    if segmented_control(
        ui,
        palette,
        "rx_fmt_seg",
        &["文本", "HEX"],
        &mut mode_idx,
        24.0,
        seg_w,
    ) {
        state.rx_model.set_show_hex(mode_idx == 1);
        out.settings_changed = true;
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("编码").size(11.5).color(palette.color32(idx::MUTED)));
        let enc_label = match state.rx_model.encoding_mode {
            TextEncodingMode::Auto => "自动",
            TextEncodingMode::Utf8 => "UTF-8",
            TextEncodingMode::Gbk => "GBK",
        };
        egui::ComboBox::from_id_salt("rx_enc_combo")
            .selected_text(enc_label)
            .width(74.0)
            .show_ui(ui, |ui| {
                for (m, lbl) in [
                    (TextEncodingMode::Auto, "自动"),
                    (TextEncodingMode::Utf8, "UTF-8"),
                    (TextEncodingMode::Gbk, "GBK"),
                ] {
                    if ui.selectable_label(state.rx_model.encoding_mode == m, lbl).clicked() {
                        state.rx_model.set_encoding_mode(m);
                        out.settings_changed = true;
                    }
                }
            });
        ui.label(RichText::new("分帧").size(11.0).color(palette.color32(idx::MUTED)));
        if ui
            .add(
                egui::DragValue::new(&mut state.rx_timeout_ms)
                    .range(0..=5000)
                    .suffix("ms"),
            )
            .changed()
        {
            out.rx_timeout_changed = true;
            out.settings_changed = true;
        }
    });
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("时间戳").size(11.5).color(palette.color32(idx::MUTED)));
        let mut ts = state.rx_model.show_timestamp;
        if ios_switch(ui, palette, &mut ts).changed() {
            state.rx_model.set_show_timestamp(ts);
            out.settings_changed = true;
        }
        ui.add_space(6.0);
        ui.label(RichText::new("滚底").size(11.5).color(palette.color32(idx::MUTED)));
        ios_switch(ui, palette, &mut state.rx_model.auto_scroll);
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("暂停显示").size(11.5).color(palette.color32(idx::MUTED)));
        ios_switch(ui, palette, &mut state.rx_model.paused);
    });
}

fn draw_parse_card_body(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    enabled_template_count: usize,
    out: &mut DebugViewOutput,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("启用帧解析").size(12.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ios_switch(ui, palette, &mut state.parse_enabled).changed() {
                out.parse_toggled = true;
            }
        });
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        pill_badge(
            ui,
            &format!("{enabled_template_count} 套已启用"),
            palette.color32(idx::FILL),
            palette.color32(idx::MUTED),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if subtle_button(ui, palette, "管理模板 →", vec2(82.0, 24.0)).clicked() {
                out.jump_to_templates = true;
            }
        });
    });
}

fn draw_log_card_body(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
) {
    let full_w = ui.available_width();
    let clicked = if state.log_active {
        danger_button(ui, palette, "■ 停止会话日志", vec2(full_w, 28.0)).clicked()
    } else {
        tinted_button(ui, palette, "● 开始会话日志", vec2(full_w, 28.0)).clicked()
    };
    if clicked {
        out.toggle_session_log = true;
    }

    ui.add_space(4.0);
    let fname = state
        .log_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("session.log");
    ui.label(
        RichText::new(fname)
            .monospace()
            .size(11.0)
            .color(palette.color32(idx::MUTED)),
    )
    .on_hover_text(state.log_path.display().to_string());

    ui.horizontal(|ui| {
        let half = ((ui.available_width() - 6.0) * 0.5).max(74.0);
        if subtle_button(ui, palette, "更改位置", vec2(half, 24.0)).clicked() {
            out.browse_log_path = true;
        }
        if subtle_button(ui, palette, "打开目录", vec2(half, 24.0)).clicked() {
            out.open_log_dir = true;
        }
    });

    if state.log_active || state.log_stats.written_bytes > 0 {
        ui.add_space(3.0);
        ui.label(
            RichText::new(format!(
                "已落盘 {} 条 · {} B{}",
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
    _out: &mut DebugViewOutput,
) {
    palette
        .card_frame()
        .inner_margin(Margin::same(0))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());

            // Top Rx toolbar (Filter pill + mode + Find + Clear)
            egui::Frame::new()
                .fill(Color32::TRANSPARENT)
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        // Filter pill
                        egui::Frame::new()
                            .fill(palette.color32(idx::INPUT_BG))
                            .stroke(Stroke::new(
                                1.0,
                                if state.rx_model.is_filtering_active() {
                                    palette.color32(idx::ACCENT)
                                } else {
                                    palette.color32(idx::CONTROL_BORDER)
                                },
                            ))
                            .corner_radius(CornerRadius::same(14))
                            .inner_margin(Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let active = state.rx_model.is_filtering_active();
                                    let f_btn = icon_button(
                                        ui,
                                        palette,
                                        VectorIcon::Filter,
                                        "启用 / 暂停过滤",
                                        active,
                                        false,
                                    );
                                    if f_btn.clicked() {
                                        let next = !state.rx_model.filter_enabled;
                                        state.rx_model.set_filter_enabled(next);
                                    }
                                    let mut f_txt = state.rx_model.filter_text.clone();
                                    let ed = ui.add(
                                        egui::TextEdit::singleline(&mut f_txt)
                                            .frame(egui::Frame::NONE)
                                            .hint_text("过滤关键字 / HEX 字节（如 AA 55 或 OK）")
                                            .desired_width(190.0),
                                    );
                                    if ed.changed() {
                                        state.rx_model.set_filter_text(f_txt);
                                    }
                                    if state.rx_model.has_filter_text() {
                                        pill_badge(
                                            ui,
                                            state.rx_model.filter_mode_badge(),
                                            palette.color32(idx::FILL),
                                            palette.color32(idx::MUTED),
                                        );
                                        if ui.small_button("×").on_hover_text("清除过滤").clicked()
                                        {
                                            state.rx_model.clear_filter();
                                        }
                                    }
                                });
                            });

                        if state.rx_model.has_filter_text() {
                            let mut fm = state.rx_model.filter_display_mode as usize;
                            if segmented_control(
                                ui,
                                palette,
                                "rx_filter_mode_seg",
                                &["仅看匹配", "高亮全部"],
                                &mut fm,
                                26.0,
                                68.0,
                            ) {
                                state.rx_model.set_filter_display_mode(if fm == 0 {
                                    RxFilterDisplayMode::MatchesOnly
                                } else {
                                    RxFilterDisplayMode::HighlightAll
                                });
                            }
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if subtle_button(ui, palette, "清空", vec2(48.0, 26.0)).clicked() {
                                state.rx_model.clear();
                            }
                            if icon_button(
                                ui,
                                palette,
                                VectorIcon::Search,
                                "查找 (Ctrl+F)",
                                state.rx_model.find_open,
                                false,
                            )
                            .clicked()
                            {
                                state.rx_model.find_open = !state.rx_model.find_open;
                            }
                            ui.label(
                                RichText::new(state.rx_model.filter_summary_text())
                                    .size(11.5)
                                    .color(palette.color32(idx::MUTED)),
                            );
                        });
                    });

                    // Collapsible Ctrl+F Find bar
                    if state.rx_model.find_open {
                        ui.add_space(5.0);
                        egui::Frame::new()
                            .fill(palette.color32(idx::SUB_CARD))
                            .stroke(Stroke::new(1.0, palette.color32(idx::SEPARATOR)))
                            .corner_radius(CornerRadius::same(9))
                            .inner_margin(Margin::symmetric(8, 4))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let mut q = state.rx_model.find_text.clone();
                                    let mut mc = state.rx_model.find_match_case;
                                    let mut rx = state.rx_model.find_use_regex;
                                    let sh = state.rx_model.find_smart_hex;
                                    let ed = ui.add(
                                        egui::TextEdit::singleline(&mut q)
                                            .desired_width(180.0)
                                            .hint_text("查找（支持跨 │ 智能 HEX）"),
                                    );
                                    let mut changed = ed.changed();
                                    if ui
                                        .selectable_label(mc, "Aa")
                                        .on_hover_text("区分大小写")
                                        .clicked()
                                    {
                                        mc = !mc;
                                        changed = true;
                                    }
                                    if ui
                                        .selectable_label(rx, ".*")
                                        .on_hover_text("正则表达式")
                                        .clicked()
                                    {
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
                                        let hid = if state.rx_model.hidden_find_count > 0 {
                                            format!(" (+{} 隐藏)", state.rx_model.hidden_find_count)
                                        } else {
                                            String::new()
                                        };
                                        ui.label(
                                            RichText::new(format!("{cur} / {vis_n}{hid}"))
                                                .monospace()
                                                .size(11.5)
                                                .color(palette.color32(idx::MUTED)),
                                        );
                                    }

                                    if ui.small_button("↑").on_hover_text("上一处").clicked() {
                                        state.scroll_to_row = state.rx_model.prev_find_match();
                                    }
                                    if ui.small_button("↓").on_hover_text("下一处").clicked() {
                                        state.scroll_to_row = state.rx_model.next_find_match();
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.small_button("×").clicked() {
                                            state.rx_model.find_open = false;
                                        }
                                    });
                                });
                            });
                    }
                });

            ui.separator();
            state.rx_model.rebuild_if_dirty();

            // Virtualized Rx log rows with dual-layer highlights
            let status_bar_h = 26.0;
            let list_h = (ui.available_height() - status_bar_h - 1.0).max(80.0);
            let font_size = palette.effective_font_size();
            let mono_font = FontId::new(font_size, FontFamily::Monospace);
            let char_w = ui.fonts_mut(|f| f.glyph_width(&mono_font, '0')).max(7.0);
            let row_h = (font_size + 7.0).max(19.0);

            if state.rx_model.is_filter_no_match() {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), list_h),
                    Layout::centered_and_justified(egui::Direction::TopDown),
                    |ui| {
                        ui.label(
                            RichText::new(format!(
                                "没有命中过滤词「{}」的记录（可切换「高亮全部」查看上下文）",
                                state.rx_model.filter_text
                            ))
                            .color(palette.color32(idx::MUTED)),
                        );
                    },
                );
            } else {
                let total_rows = state.rx_model.visible_rows.len();
                let mut scroll_area = ScrollArea::vertical()
                    .id_salt("debug_rx_virtual_scroll")
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .stick_to_bottom(state.rx_model.auto_scroll && !state.rx_model.paused);

                if let Some(target_row) = state.scroll_to_row.take() {
                    scroll_area = scroll_area.vertical_scroll_offset(target_row as f32 * row_h);
                }

                let max_rects = perf.adorner_max_rects();
                let mut painted_rects = 0usize;

                scroll_area.show_rows(ui, row_h, total_rows, |ui, row_range| {
                    ui.set_min_width(ui.available_width());
                    let cur_find = state
                        .rx_model
                        .find_matches
                        .get(state.rx_model.current_find_idx)
                        .cloned();

                    for r_idx in row_range {
                        let row = &state.rx_model.visible_rows[r_idx];
                        let (rect, _) = ui.allocate_exact_size(
                            vec2(ui.available_width(), row_h),
                            Sense::hover(),
                        );
                        let painter = ui.painter_at(rect);

                        // Row-level background (HighlightAll matched row OR parsed error row)
                        if row.kind == RxLineKind::ParsedErr {
                            painter.rect_filled(rect, 0.0, palette.color32(idx::DANGER_BG));
                        } else if state.rx_model.is_filtering_active()
                            && state.rx_model.filter_display_mode
                                == RxFilterDisplayMode::HighlightAll
                            && row.is_filter_match
                        {
                            painter.rect_filled(rect, 0.0, palette.color32(idx::FILTER_MATCH_ROW_BG));
                        }

                        let indent_chars = row
                            .continuation_indent
                            .map_or(0, |s| s.chars().count());
                        let text_origin_x = rect.left() + 8.0 + indent_chars as f32 * char_w;

                        // Layer 1 (under text): Cold filter keyword highlight rects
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

                        // Colored monospace text LayoutJob
                        let job = build_rx_row_layout_job(row, palette, &mono_font);
                        let galley = painter.layout_job(job);
                        painter.galley(
                            Pos2::new(text_origin_x, rect.top() + 2.0),
                            galley,
                            palette.color32(idx::RX),
                        );

                        // Layer 2 (over text): Warm Ctrl+F find highlight rects + current focus border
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
                    }
                });
            }

            // Bottom telemetry status bar
            ui.separator();
            egui::Frame::new()
                .fill(palette.color32(idx::SUB_CARD))
                .corner_radius(CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 11,
                    se: 11,
                })
                .inner_margin(Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        status_dot(
                            ui,
                            if state.is_connected {
                                palette.color32(idx::OK)
                            } else {
                                palette.color32(idx::MUTED)
                            },
                            7.0,
                        );
                        ui.label(
                            RichText::new(if state.is_connected {
                                state.main_link_badge()
                            } else {
                                "未连接".to_owned()
                            })
                            .size(11.5)
                            .color(palette.color32(idx::TEXT)),
                        );
                        ui.separator();
                        ui.label(
                            RichText::new(format!("RX {} B", state.total_rx_bytes))
                                .monospace()
                                .size(11.5)
                                .color(palette.color32(idx::RX)),
                        );
                        ui.label(
                            RichText::new(format!("TX {} B", state.total_tx_bytes))
                                .monospace()
                                .size(11.5)
                                .color(palette.color32(idx::TX)),
                        );
                        if state.parse_enabled {
                            ui.separator();
                            ui.label(
                                RichText::new(format!(
                                    "帧 通过 {} / 错 {}",
                                    state.frame_ok_count, state.frame_err_count
                                ))
                                .size(11.5)
                                .color(palette.color32(idx::MUTED)),
                            );
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(state.rx_model.line_count_text())
                                    .size(11.0)
                                    .color(palette.color32(idx::MUTED)),
                            );
                        });
                    });
                });
        });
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
        RxLineKind::ParsedErr => palette.color32(idx::ERR),
        RxLineKind::Rx | RxLineKind::ParsedOk => palette.color32(idx::RX),
    };

    // Split timestamp/prefix in Muted color and body in semantic color (with CMD/TAIL coloring on parsed frames)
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

fn draw_tx_composer_card(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
) {
    palette.card_frame().show(ui, |ui| {
        ui.set_min_size(ui.available_size());

        // Composer toolbar
        ui.horizontal(|ui| {
            let mut tx_mode = if state.tx_is_hex { 1 } else { 0 };
            if segmented_control(
                ui,
                palette,
                "tx_mode_seg",
                &["文本", "HEX"],
                &mut tx_mode,
                25.0,
                50.0,
            ) {
                state.tx_is_hex = tx_mode == 1;
                out.settings_changed = true;
            }

            if !state.tx_is_hex {
                const ENDINGS: [&str; 4] = ["无换行", "LF (\\n)", "CR (\\r)", "CRLF (\\r\\n)"];
                egui::ComboBox::from_id_salt("tx_line_ending")
                    .selected_text(ENDINGS[state.tx_line_ending_idx.min(3)])
                    .width(92.0)
                    .show_ui(ui, |ui| {
                        for (i, &lbl) in ENDINGS.iter().enumerate() {
                            if ui.selectable_label(state.tx_line_ending_idx == i, lbl).clicked() {
                                state.tx_line_ending_idx = i;
                                out.settings_changed = true;
                            }
                        }
                    });
            }

            // Cyclic send chip + ms
            let cyc_btn = egui::Button::new(
                RichText::new("定时发送")
                    .size(11.5)
                    .color(if state.tx_cyclic {
                        palette.color32(idx::ACCENT_FG)
                    } else {
                        palette.color32(idx::MUTED)
                    }),
            )
            .fill(if state.tx_cyclic {
                palette.color32(idx::ACCENT)
            } else {
                palette.color32(idx::FILL)
            })
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(12))
            .min_size(vec2(68.0, 24.0));
            if ui.add(cyc_btn).clicked() {
                state.tx_cyclic = !state.tx_cyclic;
                out.settings_changed = true;
            }
            if ui
                .add(
                    egui::DragValue::new(&mut state.tx_period_ms)
                        .range(10..=3_600_000)
                        .suffix("ms"),
                )
                .changed()
            {
                out.settings_changed = true;
            }

            // History dropdown
            egui::ComboBox::from_id_salt("tx_history_combo")
                .selected_text(format!("历史 ({})", state.send_history.len()))
                .width(86.0)
                .show_ui(ui, |ui| {
                    if state.send_history.is_empty() {
                        ui.label(
                            RichText::new("暂无发送历史")
                                .size(11.5)
                                .color(palette.color32(idx::MUTED)),
                        );
                    } else {
                        for entry in &state.send_history.clone() {
                            let tag = if entry.is_hex { "[HEX] " } else { "[TXT] " };
                            let preview: String = entry.content.chars().take(36).collect();
                            if ui.selectable_label(false, format!("{tag}{preview}")).clicked() {
                                state.tx_input = entry.content.clone();
                                state.tx_is_hex = entry.is_hex;
                                out.settings_changed = true;
                            }
                        }
                    }
                });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let diag = if state.tx_is_hex {
                    Some(hex::diagnose(Some(&state.tx_input)))
                } else {
                    None
                };
                let hex_bad = diag.as_ref().is_some_and(|d| !d.is_valid);
                if ui
                    .add_enabled(
                        !hex_bad,
                        egui::Button::new(
                            RichText::new("发送 (Ctrl+Enter)")
                                .color(palette.color32(idx::ACCENT_FG))
                                .strong(),
                        )
                        .fill(palette.color32(idx::ACCENT))
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(9))
                        .min_size(vec2(118.0, 26.0)),
                    )
                    .clicked()
                {
                    out.send_composer_now = true;
                }
                if subtle_button(ui, palette, "清空", vec2(44.0, 26.0)).clicked() {
                    state.tx_input.clear();
                }
            });
        });

        ui.add_space(4.0);

        // Multi-line Tx input with HEX auto-grouping + wavy red underline + IMEAllowed(false)
        let diag = if state.tx_is_hex {
            Some(hex::diagnose(Some(&state.tx_input)))
        } else {
            None
        };
        let hint = if state.tx_is_hex {
            "输入 HEX 字节（如 AA 55 01 03，自动按 2 位分组）"
        } else {
            "输入待发送文本（Ctrl+Enter 快速发送）"
        };
        let mono = FontId::new(palette.effective_font_size(), FontFamily::Monospace);
        let edit_h = (ui.available_height() - if diag.as_ref().is_some_and(|d| !d.is_valid) { 18.0 } else { 2.0 }).max(48.0);

        let output = egui::TextEdit::multiline(&mut state.tx_input)
            .font(mono.clone())
            .hint_text(hint)
            .desired_width(ui.available_width())
            .desired_rows(3)
            .min_size(vec2(ui.available_width(), edit_h))
            .show(ui);

        if state.tx_is_hex && output.response.has_focus() {
            ui.ctx().send_viewport_cmd(ViewportCommand::IMEAllowed(false));
        }
        if output.response.has_focus()
            && ui.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Enter))
            && diag.as_ref().is_none_or(|d| d.is_valid)
        {
            out.send_composer_now = true;
        }

        // Live HEX 2-digit grouping + caret remapping
        if state.tx_is_hex && output.response.changed() {
            let caret: usize = output
                .cursor_range
                .map_or(state.tx_input.chars().count(), |cr| cr.primary.index.into());
            let fmt = hex::format_input(Some(&state.tx_input), caret, false);
            if fmt.text != state.tx_input {
                state.tx_input = fmt.text;
            }
        }

        // Paint wavy red underline over invalid/odd HEX spans
        if let Some(ref d) = diag
            && !d.error_spans.is_empty()
        {
            let char_w = ui.fonts_mut(|f| f.glyph_width(&mono, '0')).max(7.0);
            let base_x = output.response.rect.left() + 6.0;
            let base_y = output.response.rect.top() + palette.effective_font_size() + 6.0;
            for sp in &d.error_spans {
                let x0 = (base_x + sp.start as f32 * char_w).min(output.response.rect.right() - 4.0);
                let x1 = (x0 + sp.length.max(1) as f32 * char_w).min(output.response.rect.right() - 4.0);
                paint_wavy_underline(ui.painter(), x0, x1, base_y, palette.color32(idx::ERR));
            }
            if let Some(ref msg) = d.error_message {
                ui.label(
                    RichText::new(msg)
                        .size(11.0)
                        .color(palette.color32(idx::ERR)),
                );
            }
        }
    });
}

fn draw_right_drawer(
    ui: &mut Ui,
    palette: &Palette52,
    state: &mut DebugViewState,
    out: &mut DebugViewOutput,
) {
    palette.card_frame().show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        let tab_w = ((ui.available_width() - 10.0) * 0.5).max(100.0);
        segmented_control(
            ui,
            palette,
            "right_drawer_tabs",
            &["多帧发送", "自动应答"],
            &mut state.right_drawer_tab,
            28.0,
            tab_w,
        );
        ui.add_space(6.0);

        if state.right_drawer_tab == 0 {
            // Multi-Frame Send List
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("共 {} 条快捷帧", state.send_frames.len()))
                        .size(11.5)
                        .color(palette.color32(idx::MUTED)),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if subtle_button(ui, palette, "+ 添加帧", vec2(68.0, 24.0)).clicked() {
                        state.send_frames.push(SendFrameDto::default());
                        out.send_frames_changed = true;
                    }
                });
            });
            ui.add_space(4.0);

            ScrollArea::vertical()
                .id_salt("multi_frame_scroll")
                .show(ui, |ui| {
                    let mut remove_idx: Option<usize> = None;
                    for i in 0..state.send_frames.len() {
                        let f = &mut state.send_frames[i];
                        palette.subcard_frame().show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui.checkbox(&mut f.is_cyclic, "").on_hover_text("参与循环发送").changed() {
                                    out.send_frames_changed = true;
                                }
                                let hex_lbl = if f.is_hex { "HEX" } else { "TXT" };
                                if subtle_button(ui, palette, hex_lbl, vec2(38.0, 22.0)).clicked() {
                                    f.is_hex = !f.is_hex;
                                    out.send_frames_changed = true;
                                }
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut f.note)
                                            .desired_width((ui.available_width() - 96.0).max(60.0))
                                            .hint_text("备注"),
                                    )
                                    .changed()
                                {
                                    out.send_frames_changed = true;
                                }
                                if tinted_button(ui, palette, "发", vec2(32.0, 22.0)).clicked() {
                                    out.send_multi_frame_idx = Some(i);
                                }
                                if icon_button(
                                    ui,
                                    palette,
                                    VectorIcon::Trash,
                                    "删除该帧",
                                    false,
                                    true,
                                )
                                .clicked()
                                {
                                    remove_idx = Some(i);
                                }
                            });
                            ui.add_space(3.0);
                            let bad_hex =
                                f.is_hex && !f.content.trim().is_empty() && !hex::diagnose(Some(&f.content)).is_valid;
                            let mut ed = egui::TextEdit::singleline(&mut f.content)
                                .desired_width(ui.available_width())
                                .font(FontId::new(12.0, FontFamily::Monospace))
                                .hint_text(if f.is_hex { "AA 55 01" } else { "文本指令" });
                            if bad_hex {
                                ed = ed.text_color(palette.color32(idx::ERR));
                            }
                            if ui.add(ed).changed() {
                                out.send_frames_changed = true;
                            }
                        });
                        ui.add_space(4.0);
                    }
                    if let Some(ri) = remove_idx {
                        state.send_frames.remove(ri);
                        out.send_frames_changed = true;
                    }
                });
        } else {
            // Auto-Reply Rules
            ui.horizontal(|ui| {
                ui.label(RichText::new("启用自动应答").size(12.0).strong());
                if ios_switch(ui, palette, &mut state.auto_reply_master_enabled).changed() {
                    out.auto_replies_changed = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if subtle_button(ui, palette, "+ 添加规则", vec2(74.0, 24.0)).clicked() {
                        let idx_n = state.auto_replies.len() + 1;
                        state.auto_replies.push(AutoReplyDto {
                            enabled: true,
                            name: format!("reply{idx_n}"),
                            ..Default::default()
                        });
                        state.auto_reply_hits.push(0);
                        out.auto_replies_changed = true;
                    }
                });
            });
            ui.add_space(4.0);

            ScrollArea::vertical()
                .id_salt("auto_reply_scroll")
                .show(ui, |ui| {
                    let mut remove_idx: Option<usize> = None;
                    state.auto_reply_hits.resize(state.auto_replies.len(), 0);
                    for i in 0..state.auto_replies.len() {
                        let r = &mut state.auto_replies[i];
                        let hits = state.auto_reply_hits[i];
                        palette.subcard_frame().show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui.checkbox(&mut r.enabled, "").changed() {
                                    out.auto_replies_changed = true;
                                }
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut r.name)
                                            .desired_width((ui.available_width() - 108.0).max(70.0))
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
                                if icon_button(
                                    ui,
                                    palette,
                                    VectorIcon::Trash,
                                    "删除规则",
                                    false,
                                    true,
                                )
                                .clicked()
                                {
                                    remove_idx = Some(i);
                                }
                            });
                            ui.add_space(3.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("匹配").size(11.0).color(palette.color32(idx::MUTED)));
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut r.match_hex)
                                            .desired_width(ui.available_width())
                                            .font(FontId::new(11.5, FontFamily::Monospace))
                                            .hint_text("匹配 HEX（如 AA 55）"),
                                    )
                                    .changed()
                                {
                                    out.auto_replies_changed = true;
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("回复").size(11.0).color(palette.color32(idx::MUTED)));
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut r.reply_hex)
                                            .desired_width(ui.available_width())
                                            .font(FontId::new(11.5, FontFamily::Monospace))
                                            .hint_text("回复 HEX（如 55 AA 00）"),
                                    )
                                    .changed()
                                {
                                    out.auto_replies_changed = true;
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("延时").size(11.0).color(palette.color32(idx::MUTED)));
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut r.delay_ms)
                                            .range(0..=60_000)
                                            .suffix("ms"),
                                    )
                                    .changed()
                                {
                                    out.auto_replies_changed = true;
                                }
                                if ui.checkbox(&mut r.once, "仅一次").changed() {
                                    out.auto_replies_changed = true;
                                }
                            });
                        });
                        ui.add_space(4.0);
                    }
                    if let Some(ri) = remove_idx {
                        state.auto_replies.remove(ri);
                        if ri < state.auto_reply_hits.len() {
                            state.auto_reply_hits.remove(ri);
                        }
                        out.auto_replies_changed = true;
                    }
                });
        }
    });
}
