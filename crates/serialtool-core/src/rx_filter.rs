//! Receive view filter (byte-aligned HEX + case-insensitive text matching,
//! cross-encoding text-to-byte reverse mapping, and segmented HEX projection).
//!
//! 1:1 port of `SerialTool.Core/RxFilter.cs`.

use encoding_rs::{Encoding, GBK, UTF_8, UTF_16LE};
use memchr::memmem;

use crate::hex;
use crate::text_decode::{self, TextEncodingMode};

/// Auto-detected filter mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RxFilterMode {
    None = 0,
    TextOnly = 1,
    HexAndText = 2,
}

/// Character span (0-based char indices, half-open `[start, start + length)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextSpan {
    pub start: usize,
    pub length: usize,
}

impl TextSpan {
    #[must_use]
    pub const fn new(start: usize, length: usize) -> Self {
        Self { start, length }
    }
}

/// Raw byte span (0-based byte indices, half-open `[start, start + length)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteSpan {
    pub start: usize,
    pub length: usize,
}

impl ByteSpan {
    #[must_use]
    pub const fn new(start: usize, length: usize) -> Self {
        Self { start, length }
    }
}

/// Mapping segment describing raw byte range `[byte_start, byte_end)` projected
/// to display line char offset `char_start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HexRenderSegment {
    pub byte_start: usize,
    pub byte_end: usize,
    pub char_start: usize,
}

impl HexRenderSegment {
    #[must_use]
    pub const fn new(byte_start: usize, byte_end: usize, char_start: usize) -> Self {
        Self {
            byte_start,
            byte_end,
            char_start,
        }
    }
}

/// Standard 4-segment byte ranges of a parsed protocol frame:
/// Header `[0, header_end)`, Cmd `[cmd_start, cmd_end)`,
/// Payload `[payload_start, payload_end)`, Tail `[tail_start, raw_length)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedFrameByteRanges {
    pub header_end: usize,
    pub cmd_start: usize,
    pub cmd_end: usize,
    pub payload_start: usize,
    pub payload_end: usize,
    pub tail_start: usize,
}

impl ParsedFrameByteRanges {
    /// Compute 4-segment ranges from a [`crate::framing::ParsedFrame`].
    #[must_use]
    pub fn from_frame(frame: &crate::framing::ParsedFrame) -> Self {
        Self::from_offsets(
            frame.raw.len(),
            frame.command_offset,
            frame.payload_offset,
            frame.payload_length,
        )
    }

    /// Compute 4-segment ranges from raw length and offsets (clamping out-of-bounds and handling `command_offset < 0`).
    #[must_use]
    pub fn from_offsets(
        raw_length: usize,
        command_offset: i32,
        payload_offset: usize,
        payload_length: usize,
    ) -> Self {
        let len = raw_length;
        let pay_start = payload_offset.min(len);
        let pay_end = len.min(pay_start.saturating_add(payload_length));

        let (header_end, cmd_start, cmd_end) = if command_offset >= 0 {
            let cs = (command_offset as usize).min(pay_start);
            (cs, cs, pay_start)
        } else {
            (pay_start, pay_start, pay_start)
        };

        Self {
            header_end,
            cmd_start,
            cmd_end,
            payload_start: pay_start,
            payload_end: pay_end,
            tail_start: pay_end,
        }
    }

    /// Build non-empty `HexRenderSegment`s in standard 4-segment order.
    #[must_use]
    pub fn build_hex_segments(
        &self,
        raw_length: usize,
        first_segment_char_start: usize,
        separator_char_length: usize,
    ) -> Vec<HexRenderSegment> {
        let len = raw_length;
        let parts = [
            (0usize, self.header_end.min(len)),
            (self.cmd_start.min(len), self.cmd_end.min(len)),
            (self.payload_start.min(len), self.payload_end.min(len)),
            (self.tail_start.min(len), len),
        ];

        let mut result = Vec::with_capacity(4);
        let mut char_pos = first_segment_char_start;
        for (s, e) in parts {
            if e <= s {
                continue;
            }
            if !result.is_empty() {
                char_pos += separator_char_length;
            }
            result.push(HexRenderSegment::new(s, e, char_pos));
            char_pos += (e - s) * 3 - 1;
        }
        result
    }
}

/// Supported decoding encodings for reverse text->byte span mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterEncoding {
    Utf8,
    Gbk,
    Ascii,
    Utf16Le,
}

impl FilterEncoding {
    /// Resolve `TextEncodingMode` to concrete encoding for `raw`.
    #[must_use]
    pub fn resolve(raw: &[u8], mode: TextEncodingMode) -> Self {
        match mode {
            TextEncodingMode::Utf8 => Self::Utf8,
            TextEncodingMode::Gbk => Self::Gbk,
            TextEncodingMode::Auto => {
                if std::str::from_utf8(raw).is_ok() {
                    Self::Utf8
                } else {
                    Self::Gbk
                }
            }
        }
    }
}

/// Normalize HEX match text: strip whitespace/`,`, `-`, `:` and uppercase.
#[must_use]
pub fn normalize_hex(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if !c.is_whitespace() && !matches!(c, ',' | '-' | ':') {
            for uc in c.to_uppercase() {
                out.push(uc);
            }
        }
    }
    out
}

/// One-shot filter match (empty/whitespace needle always matches).
#[must_use]
pub fn is_match(needle: Option<&str>, hay: &[u8]) -> bool {
    let Some(needle) = needle else {
        return true;
    };
    if needle.trim().is_empty() {
        return true;
    }
    if hay.is_empty() {
        return false;
    }
    CompiledRxFilter::compile(Some(needle)).is_match(hay, None)
}

/// Project raw byte spans to flat `hex::encode` char spans (coalescing adjacent bytes, capped at `max_char_spans`).
#[must_use]
pub fn project_byte_spans_to_hex_char_spans(
    byte_spans: &[ByteSpan],
    raw_length: usize,
    max_char_spans: usize,
) -> Vec<TextSpan> {
    if byte_spans.is_empty() || raw_length == 0 || max_char_spans == 0 {
        return Vec::new();
    }
    let coalesced = coalesce_byte_spans(byte_spans, raw_length);
    let take = coalesced.len().min(max_char_spans);
    coalesced[..take]
        .iter()
        .map(|bs| TextSpan::new(bs.start * 3, bs.length * 3 - 1))
        .collect()
}

/// Project raw byte spans to segmented HEX char spans (never painting across separators).
#[must_use]
pub fn project_byte_spans_to_segmented_hex_char_spans(
    byte_spans: &[ByteSpan],
    raw_length: usize,
    segments: &[HexRenderSegment],
    max_char_spans: usize,
) -> Vec<TextSpan> {
    if byte_spans.is_empty() || raw_length == 0 || segments.is_empty() || max_char_spans == 0 {
        return Vec::new();
    }
    let coalesced = coalesce_byte_spans(byte_spans, raw_length);
    if coalesced.is_empty() {
        return Vec::new();
    }

    let mut result = Vec::new();
    for seg in segments {
        let seg_start = seg.byte_start;
        let seg_end = seg.byte_end.min(raw_length);
        if seg_end <= seg_start {
            continue;
        }
        for bs in &coalesced {
            let b_start = bs.start;
            let b_end = bs.start + bs.length;
            if b_end <= seg_start {
                continue;
            }
            if b_start >= seg_end {
                break;
            }
            let o_start = b_start.max(seg_start);
            let o_end = b_end.min(seg_end);
            if o_end <= o_start {
                continue;
            }
            let char_start = seg.char_start + (o_start - seg.byte_start) * 3;
            let char_len = (o_end - o_start) * 3 - 1;
            result.push(TextSpan::new(char_start, char_len));
            if result.len() >= max_char_spans {
                return result;
            }
        }
    }
    result
}

/// Clamp, sort, and merge overlapping or adjacent byte spans.
#[must_use]
pub(crate) fn coalesce_byte_spans(input: &[ByteSpan], raw_length: usize) -> Vec<ByteSpan> {
    let mut list = Vec::with_capacity(input.len());
    let mut sorted = true;
    let mut prev_start = 0usize;

    for &bs in input {
        if bs.length == 0 {
            continue;
        }
        let start = bs.start.min(raw_length);
        let end = raw_length.min(bs.start.saturating_add(bs.length));
        if end <= start {
            continue;
        }
        if !list.is_empty() && start < prev_start {
            sorted = false;
        }
        prev_start = start;
        list.push(ByteSpan::new(start, end - start));
    }

    if list.len() <= 1 {
        return list;
    }

    if !sorted {
        list.sort_unstable_by(|a, b| a.start.cmp(&b.start).then(a.length.cmp(&b.length)));
    }

    let mut merged = Vec::with_capacity(list.len());
    let mut cur_start = list[0].start;
    let mut cur_end = cur_start + list[0].length;
    for next in &list[1..] {
        let next_end = next.start + next.length;
        if next.start <= cur_end {
            if next_end > cur_end {
                cur_end = next_end;
            }
        } else {
            merged.push(ByteSpan::new(cur_start, cur_end - cur_start));
            cur_start = next.start;
            cur_end = next_end;
        }
    }
    merged.push(ByteSpan::new(cur_start, cur_end - cur_start));
    merged
}

/// Precompiled receive filter for zero-repeat parsing on hot paths.
#[derive(Debug, Clone)]
pub struct CompiledRxFilter {
    needle_text: String,
    needle_chars_folded: Vec<char>,
    needle_bytes: Option<Vec<u8>>,
}

impl CompiledRxFilter {
    /// Compile a filter needle (empty/whitespace compiles to empty filter).
    #[must_use]
    pub fn compile(needle: Option<&str>) -> Self {
        let Some(raw) = needle else {
            return Self::empty();
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Self::empty();
        }
        let hex_bytes = hex::try_parse(Some(raw)).filter(|b| !b.is_empty());
        let needle_chars_folded = fold_chars_for_ci(trimmed);
        Self {
            needle_text: trimmed.to_owned(),
            needle_chars_folded,
            needle_bytes: hex_bytes,
        }
    }

    #[must_use]
    pub fn empty() -> Self {
        Self {
            needle_text: String::new(),
            needle_chars_folded: Vec::new(),
            needle_bytes: None,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.needle_text.is_empty()
    }

    #[must_use]
    pub fn needle_text(&self) -> &str {
        &self.needle_text
    }

    #[must_use]
    pub fn has_hex_bytes(&self) -> bool {
        self.needle_bytes.as_ref().is_some_and(|b| !b.is_empty())
    }

    #[must_use]
    pub fn mode(&self) -> RxFilterMode {
        if self.is_empty() {
            RxFilterMode::None
        } else if self.has_hex_bytes() {
            RxFilterMode::HexAndText
        } else {
            RxFilterMode::TextOnly
        }
    }

    #[must_use]
    pub fn hex_bytes(&self) -> &[u8] {
        self.needle_bytes.as_deref().unwrap_or(&[])
    }

    /// Match raw bytes (and optional pre-decoded display text) using Auto encoding.
    #[must_use]
    pub fn is_match(&self, raw: &[u8], predecoded_text: Option<&str>) -> bool {
        self.is_match_with_mode(raw, TextEncodingMode::Auto, predecoded_text)
    }

    /// Match raw bytes using explicit `TextEncodingMode`.
    #[must_use]
    pub fn is_match_with_mode(
        &self,
        raw: &[u8],
        encoding_mode: TextEncodingMode,
        predecoded_text: Option<&str>,
    ) -> bool {
        if self.is_empty() {
            return true;
        }
        if raw.is_empty() {
            return predecoded_text.is_some_and(|t| contains_ci(t, &self.needle_chars_folded));
        }
        if let Some(nb) = &self.needle_bytes
            && !nb.is_empty()
            && memmem::find(raw, nb).is_some()
        {
            return true;
        }
        if let Some(t) = predecoded_text {
            contains_ci(t, &self.needle_chars_folded)
        } else {
            let decoded = text_decode::to_display_with(raw, encoding_mode, false);
            contains_ci(&decoded, &self.needle_chars_folded)
        }
    }

    /// Match parsed frame metadata (template name, summary, or error text). Empty filter returns `false`.
    #[must_use]
    pub fn matches_parsed_frame_meta(
        &self,
        template_name: Option<&str>,
        summary: Option<&str>,
        error_text: Option<&str>,
    ) -> bool {
        if self.is_empty() {
            return false;
        }
        if let Some(name) = template_name
            && !name.is_empty()
        {
            if contains_ci(name, &self.needle_chars_folded) {
                return true;
            }
            if self.needle_text.contains(['[', ']']) {
                let bracketed = format!("[{name}]");
                if contains_ci(&bracketed, &self.needle_chars_folded) {
                    return true;
                }
            }
        }
        if let Some(s) = summary
            && !s.is_empty()
            && contains_ci(s, &self.needle_chars_folded)
        {
            return true;
        }
        if let Some(e) = error_text
            && !e.is_empty()
            && contains_ci(e, &self.needle_chars_folded)
        {
            return true;
        }
        false
    }

    /// Find all non-overlapping case-insensitive char spans in `text` (capped at `max_spans`).
    #[must_use]
    pub fn find_text_spans(&self, text: Option<&str>, max_spans: usize) -> Vec<TextSpan> {
        let Some(text) = text else {
            return Vec::new();
        };
        if self.is_empty() || text.is_empty() || max_spans == 0 {
            return Vec::new();
        }
        let hay_folded = fold_chars_for_ci(text);
        find_text_spans_folded(&hay_folded, &self.needle_chars_folded, max_spans)
    }

    /// Find all non-overlapping byte-aligned HEX matches in `raw`.
    #[must_use]
    pub fn find_hex_byte_spans(&self, raw: &[u8]) -> Vec<ByteSpan> {
        let Some(nb) = &self.needle_bytes else {
            return Vec::new();
        };
        if self.is_empty() || nb.is_empty() || raw.len() < nb.len() {
            return Vec::new();
        }
        let finder = memmem::Finder::new(nb);
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos + nb.len() <= raw.len() {
            let Some(rel) = finder.find(&raw[pos..]) else {
                break;
            };
            let hit = pos + rel;
            out.push(ByteSpan::new(hit, nb.len()));
            pos = hit + nb.len();
        }
        out
    }

    /// Decode `raw` under `encoding`, match text case-insensitively, and reverse-map back to raw byte spans.
    #[must_use]
    pub fn find_text_byte_spans(&self, raw: &[u8], encoding: FilterEncoding) -> Vec<ByteSpan> {
        if self.is_empty() || raw.is_empty() {
            return Vec::new();
        }
        match encoding {
            FilterEncoding::Ascii => self.find_text_byte_spans_ascii(raw),
            FilterEncoding::Utf8 => {
                if raw.is_ascii() {
                    self.find_text_byte_spans_ascii_direct(raw)
                } else {
                    self.find_text_byte_spans_utf8(raw)
                }
            }
            FilterEncoding::Gbk => {
                if raw.is_ascii() {
                    self.find_text_byte_spans_ascii_direct(raw)
                } else {
                    self.find_text_byte_spans_gbk(raw)
                }
            }
            FilterEncoding::Utf16Le => self.find_text_byte_spans_utf16le(raw),
        }
    }

    /// Convenience overload taking `TextEncodingMode`.
    #[must_use]
    pub fn find_text_byte_spans_mode(
        &self,
        raw: &[u8],
        encoding_mode: TextEncodingMode,
    ) -> Vec<ByteSpan> {
        self.find_text_byte_spans(raw, FilterEncoding::resolve(raw, encoding_mode))
    }

    /// Merge HEX byte spans (if applicable) and reverse-mapped text byte spans, then coalesce.
    #[must_use]
    pub fn find_all_matching_byte_spans(
        &self,
        raw: &[u8],
        encoding: FilterEncoding,
    ) -> Vec<ByteSpan> {
        if self.is_empty() || raw.is_empty() {
            return Vec::new();
        }
        let hex_spans = if self.has_hex_bytes() {
            self.find_hex_byte_spans(raw)
        } else {
            Vec::new()
        };
        let text_spans = self.find_text_byte_spans(raw, encoding);

        if hex_spans.is_empty() && text_spans.is_empty() {
            return Vec::new();
        }
        if hex_spans.is_empty() {
            return coalesce_byte_spans(&text_spans, raw.len());
        }
        if text_spans.is_empty() {
            return coalesce_byte_spans(&hex_spans, raw.len());
        }
        let mut combined = Vec::with_capacity(hex_spans.len() + text_spans.len());
        combined.extend_from_slice(&hex_spans);
        combined.extend_from_slice(&text_spans);
        coalesce_byte_spans(&combined, raw.len())
    }

    /// Convenience overload taking `TextEncodingMode`.
    #[must_use]
    pub fn find_all_matching_byte_spans_mode(
        &self,
        raw: &[u8],
        encoding_mode: TextEncodingMode,
    ) -> Vec<ByteSpan> {
        self.find_all_matching_byte_spans(raw, FilterEncoding::resolve(raw, encoding_mode))
    }

    fn find_text_byte_spans_ascii_direct(&self, raw: &[u8]) -> Vec<ByteSpan> {
        if raw.len() < self.needle_chars_folded.len() {
            return Vec::new();
        }
        let hay: Vec<char> = raw
            .iter()
            .map(|&b| (b as char).to_ascii_lowercase())
            .collect();
        find_text_spans_folded(&hay, &self.needle_chars_folded, usize::MAX)
            .into_iter()
            .map(|ts| ByteSpan::new(ts.start, ts.length))
            .collect()
    }

    fn find_text_byte_spans_ascii(&self, raw: &[u8]) -> Vec<ByteSpan> {
        // High bytes (>= 0x80) map to U+FFFD replacement char (never '?').
        let hay: Vec<char> = raw
            .iter()
            .map(|&b| {
                if b < 0x80 {
                    (b as char).to_ascii_lowercase()
                } else {
                    '\u{FFFD}'
                }
            })
            .collect();
        find_text_spans_folded(&hay, &self.needle_chars_folded, usize::MAX)
            .into_iter()
            .map(|ts| ByteSpan::new(ts.start, ts.length))
            .collect()
    }

    fn find_text_byte_spans_utf8(&self, raw: &[u8]) -> Vec<ByteSpan> {
        let mut hay_folded: Vec<char> = Vec::with_capacity(raw.len());
        let mut char_byte_ranges: Vec<(usize, usize)> = Vec::with_capacity(raw.len());

        let mut bi = 0usize;
        while bi < raw.len() {
            match std::str::from_utf8(&raw[bi..]) {
                Ok(valid) => {
                    let mut off = bi;
                    for ch in valid.chars() {
                        let len = ch.len_utf8();
                        hay_folded.push(fold_char_single(ch));
                        char_byte_ranges.push((off, off + len));
                        off += len;
                    }
                    break;
                }
                Err(err) => {
                    let valid_up_to = err.valid_up_to();
                    if valid_up_to > 0 {
                        // SAFETY: `valid_up_to` bytes from `bi` are valid UTF-8.
                        let valid = unsafe { std::str::from_utf8_unchecked(&raw[bi..bi + valid_up_to]) };
                        let mut off = bi;
                        for ch in valid.chars() {
                            let len = ch.len_utf8();
                            hay_folded.push(fold_char_single(ch));
                            char_byte_ranges.push((off, off + len));
                            off += len;
                        }
                        bi += valid_up_to;
                    }
                    let err_len = err.error_len().unwrap_or(raw.len() - bi).max(1);
                    hay_folded.push('\u{FFFD}');
                    char_byte_ranges.push((bi, (bi + err_len).min(raw.len())));
                    bi += err_len;
                }
            }
        }

        let text_spans = find_text_spans_folded(&hay_folded, &self.needle_chars_folded, usize::MAX);
        map_char_spans_to_bytes(&text_spans, &char_byte_ranges, raw.len())
    }

    fn find_text_byte_spans_gbk(&self, raw: &[u8]) -> Vec<ByteSpan> {
        let mut hay_folded: Vec<char> = Vec::with_capacity(raw.len());
        let mut char_byte_ranges: Vec<(usize, usize)> = Vec::with_capacity(raw.len());

        let mut bi = 0usize;
        while bi < raw.len() {
            let b = raw[bi];
            if b < 0x80 {
                hay_folded.push((b as char).to_ascii_lowercase());
                char_byte_ranges.push((bi, bi + 1));
                bi += 1;
            } else if (0x81..=0xFE).contains(&b) {
                if bi + 1 < raw.len() {
                    let b2 = raw[bi + 1];
                    if (0x40..=0xFE).contains(&b2) && b2 != 0x7F {
                        let (cow, _, _) = GBK.decode(&raw[bi..bi + 2]);
                        if cow.is_empty() {
                            hay_folded.push('\u{FFFD}');
                            char_byte_ranges.push((bi, bi + 2));
                        } else {
                            for ch in cow.chars() {
                                hay_folded.push(fold_char_single(ch));
                                char_byte_ranges.push((bi, bi + 2));
                            }
                        }
                        bi += 2;
                        continue;
                    }
                }
                hay_folded.push('\u{FFFD}');
                char_byte_ranges.push((bi, bi + 1));
                bi += 1;
            } else {
                let (cow, _, _) = GBK.decode(&raw[bi..bi + 1]);
                if cow.is_empty() {
                    hay_folded.push('\u{FFFD}');
                    char_byte_ranges.push((bi, bi + 1));
                } else {
                    for ch in cow.chars() {
                        hay_folded.push(fold_char_single(ch));
                        char_byte_ranges.push((bi, bi + 1));
                    }
                }
                bi += 1;
            }
        }

        let text_spans = find_text_spans_folded(&hay_folded, &self.needle_chars_folded, usize::MAX);
        map_char_spans_to_bytes(&text_spans, &char_byte_ranges, raw.len())
    }

    fn find_text_byte_spans_utf16le(&self, raw: &[u8]) -> Vec<ByteSpan> {
        let mut hay_folded: Vec<char> = Vec::with_capacity(raw.len() / 2 + 1);
        let mut char_byte_ranges: Vec<(usize, usize)> = Vec::with_capacity(raw.len() / 2 + 1);

        let mut bi = 0usize;
        while bi + 1 < raw.len() {
            let unit = u16::from_le_bytes([raw[bi], raw[bi + 1]]);
            if (0xD800..=0xDBFF).contains(&unit) && bi + 3 < raw.len() {
                let low = u16::from_le_bytes([raw[bi + 2], raw[bi + 3]]);
                if (0xDC00..=0xDFFF).contains(&low) {
                    let (cow, _, _) = UTF_16LE.decode(&raw[bi..bi + 4]);
                    for ch in cow.chars() {
                        hay_folded.push(fold_char_single(ch));
                        char_byte_ranges.push((bi, bi + 4));
                    }
                    bi += 4;
                    continue;
                }
            }
            let (cow, _, _) = UTF_16LE.decode(&raw[bi..bi + 2]);
            for ch in cow.chars() {
                hay_folded.push(fold_char_single(ch));
                char_byte_ranges.push((bi, bi + 2));
            }
            bi += 2;
        }
        if bi < raw.len() {
            hay_folded.push('\u{FFFD}');
            char_byte_ranges.push((bi, raw.len()));
        }

        let text_spans = find_text_spans_folded(&hay_folded, &self.needle_chars_folded, usize::MAX);
        map_char_spans_to_bytes(&text_spans, &char_byte_ranges, raw.len())
    }
}

/// Expose encoding_rs encodings cleanly for callers if needed.
#[must_use]
pub fn resolve_encoding_rs(raw: &[u8], mode: TextEncodingMode) -> &'static Encoding {
    match mode {
        TextEncodingMode::Utf8 => UTF_8,
        TextEncodingMode::Gbk => GBK,
        TextEncodingMode::Auto => {
            if std::str::from_utf8(raw).is_ok() {
                UTF_8
            } else {
                GBK
            }
        }
    }
}

#[inline]
pub(crate) fn fold_char_single(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

pub(crate) fn fold_chars_for_ci(s: &str) -> Vec<char> {
    s.chars().map(fold_char_single).collect()
}

fn contains_ci(haystack: &str, needle_folded: &[char]) -> bool {
    if needle_folded.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_folded.iter().all(|c| c.is_ascii()) {
        let h = haystack.as_bytes();
        let n_len = needle_folded.len();
        if h.len() < n_len {
            return false;
        }
        let first = needle_folded[0] as u8;
        let first_upper = first.to_ascii_uppercase();
        for i in 0..=h.len() - n_len {
            let b = h[i];
            if b != first && b != first_upper {
                continue;
            }
            let mut ok = true;
            for j in 1..n_len {
                if h[i + j].to_ascii_lowercase() != needle_folded[j] as u8 {
                    ok = false;
                    break;
                }
            }
            if ok {
                return true;
            }
        }
        return false;
    }
    let hay = fold_chars_for_ci(haystack);
    !find_text_spans_folded(&hay, needle_folded, 1).is_empty()
}

pub(crate) fn find_text_spans_folded(
    haystack: &[char],
    needle: &[char],
    max_spans: usize,
) -> Vec<TextSpan> {
    if needle.is_empty() || haystack.len() < needle.len() || max_spans == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let n_len = needle.len();
    let mut pos = 0usize;
    while pos + n_len <= haystack.len() && out.len() < max_spans {
        if haystack[pos..pos + n_len] == *needle {
            out.push(TextSpan::new(pos, n_len));
            pos += n_len;
        } else {
            pos += 1;
        }
    }
    out
}

fn map_char_spans_to_bytes(
    text_spans: &[TextSpan],
    char_byte_ranges: &[(usize, usize)],
    raw_len: usize,
) -> Vec<ByteSpan> {
    let mut result = Vec::with_capacity(text_spans.len());
    for ts in text_spans {
        if ts.length == 0 {
            continue;
        }
        let first_idx = ts.start;
        let last_idx = ts.start + ts.length - 1;
        if last_idx >= char_byte_ranges.len() {
            continue;
        }
        let b_start = char_byte_ranges[first_idx].0.min(raw_len);
        let b_end = char_byte_ranges[last_idx].1.clamp(b_start, raw_len);
        if b_end > b_start {
            result.push(ByteSpan::new(b_start, b_end - b_start));
        }
    }
    result
}
