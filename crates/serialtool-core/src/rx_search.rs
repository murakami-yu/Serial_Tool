//! Receive quick-find engine (`Ctrl+F`): case-sensitive/insensitive search,
//! ReDoS-safe regex (linear-time `regex` with bounded `fancy-regex` fallback for lookarounds),
//! and smart HEX byte matching across `" │ "` separators without colliding with timestamps.
//!
//! 1:1 port of `SerialTool.Core/RxTextSearch.cs`.

use memchr::memmem;
use regex::RegexBuilder;

use crate::hex::hex_val;
use crate::rx_filter::{HexRenderSegment, TextSpan, fold_chars_for_ci, find_text_spans_folded};

/// Receive quick-find options (`Ctrl+F`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RxSearchOptions {
    pub match_case: bool,
    pub use_regex: bool,
    pub smart_hex_bytes: bool,
}

impl Default for RxSearchOptions {
    fn default() -> Self {
        Self {
            match_case: false,
            use_regex: false,
            smart_hex_bytes: true,
        }
    }
}

/// Logical match within a single display line.
/// Smart HEX spanning `" │ "` produces one logical match with multiple `visual_spans`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RxLineMatch {
    pub primary_start: usize,
    pub primary_length: usize,
    pub visual_spans: Vec<TextSpan>,
}

enum CompiledRegex {
    Linear(regex::Regex),
    Fancy(Box<fancy_regex::Regex>),
}

/// Compiled receive search engine.
pub struct RxTextSearch {
    query: String,
    query_chars: Vec<char>,
    query_chars_folded: Vec<char>,
    options: RxSearchOptions,
    regex: Option<CompiledRegex>,
    smart_hex_bytes: Option<Vec<u8>>,
    is_valid: bool,
    error_message: Option<String>,
}

impl RxTextSearch {
    /// Compile a search query with default options.
    #[must_use]
    pub fn compile_default(query: Option<&str>) -> Self {
        Self::compile(query, RxSearchOptions::default())
    }

    /// Compile a search query with explicit options. Invalid regex never panics;
    /// returns `is_valid() == false` with a concise Chinese `error_message()`.
    #[must_use]
    pub fn compile(query: Option<&str>, options: RxSearchOptions) -> Self {
        let normalized = query.unwrap_or_default().to_owned();
        if normalized.is_empty() {
            return Self {
                query: String::new(),
                query_chars: Vec::new(),
                query_chars_folded: Vec::new(),
                options,
                regex: None,
                smart_hex_bytes: None,
                is_valid: true,
                error_message: None,
            };
        }

        if options.use_regex {
            match RegexBuilder::new(&normalized)
                .case_insensitive(!options.match_case)
                .build()
            {
                Ok(re) => {
                    return Self {
                        query: normalized,
                        query_chars: Vec::new(),
                        query_chars_folded: Vec::new(),
                        options,
                        regex: Some(CompiledRegex::Linear(re)),
                        smart_hex_bytes: None,
                        is_valid: true,
                        error_message: None,
                    };
                }
                Err(linear_err) => {
                    // Fallback to fancy-regex only for patterns that use lookarounds/backreferences.
                    let fancy_pattern = if options.match_case {
                        normalized.clone()
                    } else {
                        format!("(?i){normalized}")
                    };
                    match fancy_regex::RegexBuilder::new(&fancy_pattern)
                        .backtrack_limit(100_000)
                        .build()
                    {
                        Ok(re) => {
                            return Self {
                                query: normalized,
                                query_chars: Vec::new(),
                                query_chars_folded: Vec::new(),
                                options,
                                regex: Some(CompiledRegex::Fancy(Box::new(re))),
                                smart_hex_bytes: None,
                                is_valid: true,
                                error_message: None,
                            };
                        }
                        Err(_) => {
                            return Self {
                                query: normalized,
                                query_chars: Vec::new(),
                                query_chars_folded: Vec::new(),
                                options,
                                regex: None,
                                smart_hex_bytes: None,
                                is_valid: false,
                                error_message: Some(format_regex_error(&linear_err)),
                            };
                        }
                    }
                }
            }
        }

        let smart_hex = if options.smart_hex_bytes {
            try_parse_smart_hex(&normalized).filter(|b| !b.is_empty())
        } else {
            None
        };

        let query_chars: Vec<char> = normalized.chars().collect();
        let query_chars_folded = fold_chars_for_ci(&normalized);
        Self {
            query: normalized,
            query_chars,
            query_chars_folded,
            options,
            regex: None,
            smart_hex_bytes: smart_hex,
            is_valid: true,
            error_message: None,
        }
    }

    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    #[must_use]
    pub const fn options(&self) -> RxSearchOptions {
        self.options
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.query.is_empty()
    }

    #[must_use]
    pub const fn is_valid(&self) -> bool {
        self.is_valid
    }

    #[must_use]
    pub fn error_message(&self) -> Option<&str> {
        self.error_message.as_deref()
    }

    #[must_use]
    pub fn has_smart_hex_needle(&self) -> bool {
        self.smart_hex_bytes.as_ref().is_some_and(|b| !b.is_empty())
    }

    /// Find all logical matches in a display line (char offsets).
    #[must_use]
    pub fn find_matches_in_line(
        &self,
        full_line_text: &str,
        body_char_start: usize,
        body_char_length: usize,
        raw_bytes: &[u8],
        is_hex_body: bool,
        hex_segments: &[HexRenderSegment],
        max_matches: usize,
    ) -> Vec<RxLineMatch> {
        if self.is_empty() || !self.is_valid || full_line_text.is_empty() || max_matches == 0 {
            return Vec::new();
        }
        if self.options.use_regex {
            return self.find_regex_matches(full_line_text, max_matches);
        }

        let run_smart_hex = self.options.smart_hex_bytes
            && is_hex_body
            && self.has_smart_hex_needle()
            && !raw_bytes.is_empty();

        if !run_smart_hex {
            let spans = self.find_direct_text_spans(full_line_text, max_matches);
            return wrap_text_spans(spans);
        }

        let line_char_len = full_line_text.chars().count();
        let smart_matches = self.find_smart_hex_matches(
            line_char_len,
            body_char_start,
            body_char_length,
            raw_bytes,
            hex_segments,
            max_matches,
        );
        let direct_spans = self.find_direct_text_spans(full_line_text, max_matches);

        if smart_matches.is_empty() {
            return wrap_text_spans(direct_spans);
        }
        if direct_spans.is_empty() {
            return smart_matches;
        }
        merge_direct_and_smart_matches(&direct_spans, &smart_matches, max_matches)
    }

    /// Count all logical matches in a display line (consistent with `find_matches_in_line`).
    #[must_use]
    pub fn count_matches_in_line(
        &self,
        full_line_text: &str,
        body_char_start: usize,
        body_char_length: usize,
        raw_bytes: &[u8],
        is_hex_body: bool,
        hex_segments: &[HexRenderSegment],
    ) -> usize {
        if self.is_empty() || !self.is_valid || full_line_text.is_empty() {
            return 0;
        }
        if self.options.use_regex {
            return self.count_regex_matches(full_line_text);
        }

        let run_smart_hex = self.options.smart_hex_bytes
            && is_hex_body
            && self.has_smart_hex_needle()
            && !raw_bytes.is_empty();

        if !run_smart_hex {
            return self.find_direct_text_spans(full_line_text, usize::MAX).len();
        }

        let direct_spans = self.find_direct_text_spans(full_line_text, usize::MAX);
        let line_char_len = full_line_text.chars().count();
        if direct_spans.is_empty() {
            return self.count_smart_hex_matches_only(
                line_char_len,
                body_char_start,
                body_char_length,
                raw_bytes,
                hex_segments,
            );
        }

        let smart_matches = self.find_smart_hex_matches(
            line_char_len,
            body_char_start,
            body_char_length,
            raw_bytes,
            hex_segments,
            usize::MAX,
        );
        count_merged_direct_and_smart(&direct_spans, &smart_matches)
    }

    fn find_regex_matches(&self, full_line_text: &str, max_matches: usize) -> Vec<RxLineMatch> {
        let Some(re) = &self.regex else {
            return Vec::new();
        };
        let byte_to_char = build_byte_to_char_table(full_line_text);
        let mut list = Vec::new();
        match re {
            CompiledRegex::Linear(r) => {
                for m in r.find_iter(full_line_text) {
                    if m.start() == m.end() {
                        continue;
                    }
                    let c_start = byte_to_char[m.start()];
                    let c_end = byte_to_char[m.end()];
                    let c_len = c_end.saturating_sub(c_start);
                    if c_len == 0 {
                        continue;
                    }
                    let span = TextSpan::new(c_start, c_len);
                    list.push(RxLineMatch {
                        primary_start: c_start,
                        primary_length: c_len,
                        visual_spans: vec![span],
                    });
                    if list.len() >= max_matches {
                        break;
                    }
                }
            }
            CompiledRegex::Fancy(r) => {
                for res in r.find_iter(full_line_text) {
                    let Ok(m) = res else {
                        break;
                    };
                    if m.start() == m.end() {
                        continue;
                    }
                    let c_start = byte_to_char[m.start()];
                    let c_end = byte_to_char[m.end()];
                    let c_len = c_end.saturating_sub(c_start);
                    if c_len == 0 {
                        continue;
                    }
                    let span = TextSpan::new(c_start, c_len);
                    list.push(RxLineMatch {
                        primary_start: c_start,
                        primary_length: c_len,
                        visual_spans: vec![span],
                    });
                    if list.len() >= max_matches {
                        break;
                    }
                }
            }
        }
        list
    }

    fn count_regex_matches(&self, full_line_text: &str) -> usize {
        let Some(re) = &self.regex else {
            return 0;
        };
        let mut count = 0usize;
        match re {
            CompiledRegex::Linear(r) => {
                for m in r.find_iter(full_line_text) {
                    if m.start() < m.end() {
                        count += 1;
                    }
                }
            }
            CompiledRegex::Fancy(r) => {
                for res in r.find_iter(full_line_text) {
                    let Ok(m) = res else {
                        break;
                    };
                    if m.start() < m.end() {
                        count += 1;
                    }
                }
            }
        }
        count
    }

    fn find_direct_text_spans(&self, full_line_text: &str, max_matches: usize) -> Vec<TextSpan> {
        if self.options.match_case {
            let hay: Vec<char> = full_line_text.chars().collect();
            find_text_spans_folded(&hay, &self.query_chars, max_matches)
        } else {
            let hay = fold_chars_for_ci(full_line_text);
            find_text_spans_folded(&hay, &self.query_chars_folded, max_matches)
        }
    }

    fn find_smart_hex_matches(
        &self,
        line_char_len: usize,
        body_char_start: usize,
        body_char_length: usize,
        raw_bytes: &[u8],
        hex_segments: &[HexRenderSegment],
        max_matches: usize,
    ) -> Vec<RxLineMatch> {
        let Some(needle) = &self.smart_hex_bytes else {
            return Vec::new();
        };
        if needle.is_empty() || raw_bytes.len() < needle.len() {
            return Vec::new();
        }
        let clamped_body_start = body_char_start.min(line_char_len);
        let clamped_body_end = clamped_body_start
            .saturating_add(body_char_length)
            .min(line_char_len);

        let finder = memmem::Finder::new(needle);
        let mut result = Vec::new();
        let mut pos = 0usize;
        let needle_len = needle.len();
        while pos + needle_len <= raw_bytes.len() && result.len() < max_matches {
            let Some(rel) = finder.find(&raw_bytes[pos..]) else {
                break;
            };
            let b_start = pos + rel;
            if !hex_segments.is_empty() {
                if let Some(m) = project_segmented_match(
                    b_start,
                    needle_len,
                    raw_bytes.len(),
                    line_char_len,
                    hex_segments,
                ) {
                    result.push(m);
                }
            } else {
                let c_start = clamped_body_start + b_start * 3;
                let c_len = needle_len * 3 - 1;
                if c_len > 0 && c_start >= clamped_body_start && c_start + c_len <= clamped_body_end
                {
                    let span = TextSpan::new(c_start, c_len);
                    result.push(RxLineMatch {
                        primary_start: c_start,
                        primary_length: c_len,
                        visual_spans: vec![span],
                    });
                }
            }
            pos = b_start + needle_len;
        }
        result
    }

    fn count_smart_hex_matches_only(
        &self,
        line_char_len: usize,
        body_char_start: usize,
        body_char_length: usize,
        raw_bytes: &[u8],
        hex_segments: &[HexRenderSegment],
    ) -> usize {
        let Some(needle) = &self.smart_hex_bytes else {
            return 0;
        };
        if needle.is_empty() || raw_bytes.len() < needle.len() {
            return 0;
        }
        let clamped_body_start = body_char_start.min(line_char_len);
        let clamped_body_end = clamped_body_start
            .saturating_add(body_char_length)
            .min(line_char_len);

        let finder = memmem::Finder::new(needle);
        let mut count = 0usize;
        let mut pos = 0usize;
        let needle_len = needle.len();
        while pos + needle_len <= raw_bytes.len() {
            let Some(rel) = finder.find(&raw_bytes[pos..]) else {
                break;
            };
            let b_start = pos + rel;
            if compute_smart_hex_bounds(
                b_start,
                needle_len,
                raw_bytes.len(),
                line_char_len,
                clamped_body_start,
                clamped_body_end,
                hex_segments,
            )
            .is_some()
            {
                count += 1;
            }
            pos = b_start + needle_len;
        }
        count
    }
}

fn project_segmented_match(
    byte_start: usize,
    byte_length: usize,
    raw_length: usize,
    line_length: usize,
    hex_segments: &[HexRenderSegment],
) -> Option<RxLineMatch> {
    let b_end = byte_start + byte_length;
    let mut covered_bytes = 0usize;
    let mut visual_spans = Vec::new();

    for seg in hex_segments {
        let seg_start = seg.byte_start;
        let seg_end = seg.byte_end.min(raw_length);
        if seg_end <= seg_start {
            continue;
        }
        let o_start = byte_start.max(seg_start);
        let o_end = b_end.min(seg_end);
        if o_end <= o_start {
            continue;
        }
        let c_start = seg.char_start + (o_start - seg.byte_start) * 3;
        let c_len = (o_end - o_start) * 3 - 1;
        if c_len == 0 || c_start + c_len > line_length {
            continue;
        }
        covered_bytes += o_end - o_start;
        visual_spans.push(TextSpan::new(c_start, c_len));
    }

    if visual_spans.is_empty() || covered_bytes < byte_length {
        return None;
    }

    let first = visual_spans[0];
    let last = visual_spans[visual_spans.len() - 1];
    Some(RxLineMatch {
        primary_start: first.start,
        primary_length: (last.start + last.length) - first.start,
        visual_spans,
    })
}

fn compute_smart_hex_bounds(
    byte_start: usize,
    byte_length: usize,
    raw_length: usize,
    line_length: usize,
    clamped_body_start: usize,
    clamped_body_end: usize,
    hex_segments: &[HexRenderSegment],
) -> Option<(usize, usize)> {
    if hex_segments.is_empty() {
        let c_start = clamped_body_start + byte_start * 3;
        let c_len = byte_length * 3 - 1;
        if c_len > 0 && c_start >= clamped_body_start && c_start + c_len <= clamped_body_end {
            return Some((c_start, c_start + c_len));
        }
        return None;
    }

    let b_end = byte_start + byte_length;
    let mut covered_bytes = 0usize;
    let mut first_start: Option<usize> = None;
    let mut last_end = 0usize;

    for seg in hex_segments {
        let seg_start = seg.byte_start;
        let seg_end = seg.byte_end.min(raw_length);
        if seg_end <= seg_start {
            continue;
        }
        let o_start = byte_start.max(seg_start);
        let o_end = b_end.min(seg_end);
        if o_end <= o_start {
            continue;
        }
        let c_start = seg.char_start + (o_start - seg.byte_start) * 3;
        let c_len = (o_end - o_start) * 3 - 1;
        if c_len == 0 || c_start + c_len > line_length {
            continue;
        }
        covered_bytes += o_end - o_start;
        if first_start.is_none() {
            first_start = Some(c_start);
        }
        last_end = c_start + c_len;
    }

    if let Some(fs) = first_start
        && covered_bytes >= byte_length
    {
        Some((fs, last_end))
    } else {
        None
    }
}

fn wrap_text_spans(spans: Vec<TextSpan>) -> Vec<RxLineMatch> {
    spans
        .into_iter()
        .map(|s| RxLineMatch {
            primary_start: s.start,
            primary_length: s.length,
            visual_spans: vec![s],
        })
        .collect()
}

fn merge_direct_and_smart_matches(
    direct_spans: &[TextSpan],
    smart_matches: &[RxLineMatch],
    max_matches: usize,
) -> Vec<RxLineMatch> {
    let mut result = Vec::with_capacity(max_matches.min(direct_spans.len() + smart_matches.len()));
    let mut d_idx = 0usize;
    let mut s_idx = 0usize;

    while s_idx < smart_matches.len() && result.len() < max_matches {
        let sm = &smart_matches[s_idx];
        s_idx += 1;
        let s_start = sm.primary_start;
        let s_end = sm.primary_start + sm.primary_length;

        while d_idx < direct_spans.len() && direct_spans[d_idx].start + direct_spans[d_idx].length <= s_start {
            let ds = direct_spans[d_idx];
            d_idx += 1;
            result.push(RxLineMatch {
                primary_start: ds.start,
                primary_length: ds.length,
                visual_spans: vec![ds],
            });
            if result.len() >= max_matches {
                return result;
            }
        }

        while d_idx < direct_spans.len() && direct_spans[d_idx].start < s_end {
            d_idx += 1;
        }

        result.push(sm.clone());
    }

    while d_idx < direct_spans.len() && result.len() < max_matches {
        let ds = direct_spans[d_idx];
        d_idx += 1;
        result.push(RxLineMatch {
            primary_start: ds.start,
            primary_length: ds.length,
            visual_spans: vec![ds],
        });
    }
    result
}

fn count_merged_direct_and_smart(direct_spans: &[TextSpan], smart_matches: &[RxLineMatch]) -> usize {
    let mut count = 0usize;
    let mut d_idx = 0usize;
    for sm in smart_matches {
        let s_start = sm.primary_start;
        let s_end = sm.primary_start + sm.primary_length;
        while d_idx < direct_spans.len() && direct_spans[d_idx].start + direct_spans[d_idx].length <= s_start {
            count += 1;
            d_idx += 1;
        }
        while d_idx < direct_spans.len() && direct_spans[d_idx].start < s_end {
            d_idx += 1;
        }
        count += 1;
    }
    count + (direct_spans.len() - d_idx)
}

#[inline]
fn is_smart_hex_separator(c: char) -> bool {
    matches!(c, ' ' | '\t' | '-' | ',')
}

/// Parse smart HEX query: accepts space, tab, `-`, `,` separators and optional `0x`/`0X` prefix per token.
/// Requires each non-empty token to have an even (>= 2) number of hex digits.
/// Colon `:` is NOT a separator so timestamps like `23:27:59` never misparse as HEX.
pub(crate) fn try_parse_smart_hex(input: &str) -> Option<Vec<u8>> {
    if input.is_empty() {
        return None;
    }
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut total_bytes = 0usize;
    let mut i = 0usize;

    while i < len {
        while i < len && is_smart_hex_separator(chars[i]) {
            i += 1;
        }
        if i >= len {
            break;
        }
        if i + 1 < len && chars[i] == '0' && matches!(chars[i + 1], 'x' | 'X') {
            i += 2;
        }
        let mut token_digits = 0usize;
        while i < len && !is_smart_hex_separator(chars[i]) {
            if hex_val(chars[i]) < 0 {
                return None;
            }
            token_digits += 1;
            i += 1;
        }
        if token_digits == 0 || (token_digits & 1) != 0 {
            return None;
        }
        total_bytes += token_digits / 2;
    }

    if total_bytes == 0 {
        return None;
    }

    let mut result = Vec::with_capacity(total_bytes);
    i = 0;
    while i < len {
        while i < len && is_smart_hex_separator(chars[i]) {
            i += 1;
        }
        if i >= len {
            break;
        }
        if i + 1 < len && chars[i] == '0' && matches!(chars[i + 1], 'x' | 'X') {
            i += 2;
        }
        while i < len && !is_smart_hex_separator(chars[i]) {
            let hi = hex_val(chars[i]);
            let lo = hex_val(chars[i + 1]);
            i += 2;
            result.push(((hi << 4) | lo) as u8);
        }
    }
    Some(result)
}

fn build_byte_to_char_table(s: &str) -> Vec<usize> {
    let mut table = vec![0usize; s.len() + 1];
    let mut ci = 0usize;
    for (bi, ch) in s.char_indices() {
        table[bi] = ci;
        ci += 1;
        let _ = ch;
    }
    table[s.len()] = ci;
    table
}

fn format_regex_error(err: &regex::Error) -> String {
    let msg = err.to_string();
    if msg.contains("unclosed group") {
        "正则无效：缺少右括号 ')'".to_owned()
    } else if msg.contains("unopened group") {
        "正则无效：多余的右括号 ')'".to_owned()
    } else if msg.contains("unclosed character class") {
        "正则无效：缺少右中括号 ']'".to_owned()
    } else if msg.contains("repetition operator missing expression") {
        "正则无效：量词前缺少匹配项".to_owned()
    } else if msg.contains("range") {
        "正则无效：字符或量词范围错误".to_owned()
    } else if msg.contains("incomplete escape") {
        "正则无效：末尾存在孤立转义符 '\\'".to_owned()
    } else {
        "正则表达式语法错误".to_owned()
    }
}

/// Helper to slice a `&str` by char span `[start, start + length)`.
#[must_use]
pub fn slice_by_char_span(s: &str, span: TextSpan) -> &str {
    let mut byte_start = s.len();
    let mut byte_end = s.len();
    let target_end = span.start + span.length;
    for (ci, (bi, ch)) in s.char_indices().enumerate() {
        if ci == span.start {
            byte_start = bi;
        }
        if ci + 1 == target_end {
            byte_end = bi + ch.len_utf8();
            break;
        }
    }
    if span.length == 0 {
        byte_end = byte_start;
    }
    if byte_start <= byte_end && byte_end <= s.len() {
        &s[byte_start..byte_end]
    } else {
        ""
    }
}
