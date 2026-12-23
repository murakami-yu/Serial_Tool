//! Stateful & stateless text decoding (Auto UTF-8/GBK, UTF-8, GBK) with
//! cross-chunk multi-byte buffering and `\r` + `\n` merging.
//!
//! 1:1 port of `SerialTool.Core/TextDecode.cs`.

use encoding_rs::GBK;
use serde::{Deserialize, Serialize};

/// Text decoding mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum TextEncodingMode {
    /// Validate UTF-8 first; fall back to GBK when invalid.
    #[default]
    Auto = 0,
    /// Fixed UTF-8.
    Utf8 = 1,
    /// Fixed GBK (CP936 / GB18030 compatible).
    Gbk = 2,
}

impl TextEncodingMode {
    #[must_use]
    pub const fn from_index(index: i64) -> Self {
        match index {
            1 => Self::Utf8,
            2 => Self::Gbk,
            _ => Self::Auto,
        }
    }

    #[must_use]
    pub const fn to_index(self) -> i64 {
        self as i64
    }
}

/// Decode bytes to displayable string (Auto UTF-8/GBK, control chars replaced with `'.'`).
#[must_use]
pub fn to_display(data: &[u8]) -> String {
    to_display_with(data, TextEncodingMode::Auto, false)
}

/// Decode bytes with explicit encoding mode and optional newline preservation (`\r\n` -> `\n`, keeps `\t`).
#[must_use]
pub fn to_display_with(data: &[u8], mode: TextEncodingMode, preserve_newlines: bool) -> String {
    if data.is_empty() {
        return String::new();
    }
    let decoded = decode_bytes(data, mode);
    let mut pending_cr = false;
    sanitize(&decoded, preserve_newlines, &mut pending_cr)
}

pub(crate) fn decode_bytes(data: &[u8], mode: TextEncodingMode) -> String {
    if data.is_empty() {
        return String::new();
    }
    match mode {
        TextEncodingMode::Utf8 => String::from_utf8_lossy(data).into_owned(),
        TextEncodingMode::Gbk => {
            let (cow, _, _) = GBK.decode(data);
            cow.into_owned()
        }
        TextEncodingMode::Auto => match std::str::from_utf8(data) {
            Ok(s) => s.to_owned(),
            Err(_) => {
                let (cow, _, _) = GBK.decode(data);
                cow.into_owned()
            }
        },
    }
}

#[inline]
fn is_sanitize_char_all(c: char) -> bool {
    c.is_control() || c == '\u{FFFD}'
}

#[inline]
fn is_sanitize_char_preserve_newlines(c: char) -> bool {
    c == '\r' || (c.is_control() && !matches!(c, '\n' | '\t')) || c == '\u{FFFD}'
}

pub(crate) fn sanitize(decoded: &str, preserve_newlines: bool, pending_cr: &mut bool) -> String {
    if decoded.is_empty() {
        return String::new();
    }

    if !preserve_newlines {
        *pending_cr = false;
        if !decoded.chars().any(is_sanitize_char_all) {
            return decoded.to_owned();
        }
        let mut out = String::with_capacity(decoded.len());
        for c in decoded.chars() {
            out.push(if is_sanitize_char_all(c) { '.' } else { c });
        }
        return out;
    }

    let mut slice = decoded;
    if *pending_cr {
        *pending_cr = false;
        if let Some(rest) = slice.strip_prefix('\n') {
            slice = rest;
            if slice.is_empty() {
                return String::new();
            }
        }
    }

    if !slice.chars().any(is_sanitize_char_preserve_newlines) {
        return slice.to_owned();
    }

    let mut out = String::with_capacity(slice.len());
    let mut chars = slice.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            out.push('\n');
            if let Some(&next) = chars.peek() {
                if next == '\n' {
                    chars.next();
                }
            } else {
                *pending_cr = true;
            }
        } else if matches!(c, '\n' | '\t') {
            out.push(c);
        } else if c.is_control() || c == '\u{FFFD}' {
            out.push('.');
        } else {
            out.push(c);
        }
    }
    out
}

/// Stateful cross-chunk text decoder buffering incomplete trailing UTF-8 (1–3 B)
/// or GBK (1 B) sequences and merging cross-chunk `\r` + `\n`.
#[derive(Debug, Default, Clone)]
pub struct StreamTextDecoder {
    pending: [u8; 4],
    pending_len: usize,
    pending_cr: bool,
}

impl StreamTextDecoder {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            pending: [0u8; 4],
            pending_len: 0,
            pending_cr: false,
        }
    }

    /// Decode a chunk of streaming bytes, retaining incomplete trailing bytes.
    pub fn decode(&mut self, data: &[u8], mode: TextEncodingMode, preserve_newlines: bool) -> String {
        if data.is_empty() {
            return String::new();
        }
        if self.pending_len == 0 {
            return self.decode_core(data, mode, preserve_newlines);
        }

        let combined_len = self.pending_len + data.len();
        if combined_len <= 256 {
            let mut stack = [0u8; 256];
            stack[..self.pending_len].copy_from_slice(&self.pending[..self.pending_len]);
            stack[self.pending_len..combined_len].copy_from_slice(data);
            self.pending_len = 0;
            self.decode_core(&stack[..combined_len], mode, preserve_newlines)
        } else {
            let mut merged = Vec::with_capacity(combined_len);
            merged.extend_from_slice(&self.pending[..self.pending_len]);
            merged.extend_from_slice(data);
            self.pending_len = 0;
            self.decode_core(&merged, mode, preserve_newlines)
        }
    }

    fn decode_core(&mut self, work: &[u8], mode: TextEncodingMode, preserve_newlines: bool) -> String {
        let (tail_len, resolved_mode) = match mode {
            TextEncodingMode::Utf8 => (count_incomplete_utf8_tail(work), TextEncodingMode::Utf8),
            TextEncodingMode::Gbk => (count_incomplete_gbk_tail(work), TextEncodingMode::Gbk),
            TextEncodingMode::Auto => {
                let utf8_tail = count_incomplete_utf8_tail(work);
                if utf8_tail > 0 && std::str::from_utf8(&work[..work.len() - utf8_tail]).is_ok() {
                    (utf8_tail, TextEncodingMode::Utf8)
                } else if std::str::from_utf8(work).is_ok() {
                    (0, TextEncodingMode::Utf8)
                } else {
                    (count_incomplete_gbk_tail(work), TextEncodingMode::Gbk)
                }
            }
        };

        if tail_len > 0 {
            let start = work.len() - tail_len;
            self.pending[..tail_len].copy_from_slice(&work[start..]);
            self.pending_len = tail_len;
        }

        let complete = &work[..work.len() - tail_len];
        if complete.is_empty() {
            return String::new();
        }

        let decoded = decode_bytes(complete, resolved_mode);
        sanitize(&decoded, preserve_newlines, &mut self.pending_cr)
    }

    /// Flush any retained incomplete trailing bytes (on disconnect or encoding switch).
    pub fn flush(&mut self, mode: TextEncodingMode, preserve_newlines: bool) -> String {
        if self.pending_len == 0 {
            self.pending_cr = false;
            return String::new();
        }
        let len = self.pending_len;
        self.pending_len = 0;
        let decoded = decode_bytes(&self.pending[..len], mode);
        let text = sanitize(&decoded, preserve_newlines, &mut self.pending_cr);
        self.pending_cr = false;
        text
    }

    /// Clear internal cross-chunk state.
    pub fn reset(&mut self) {
        self.pending_len = 0;
        self.pending_cr = false;
    }
}

fn count_incomplete_utf8_tail(data: &[u8]) -> usize {
    if data.is_empty() {
        return 0;
    }
    let last = data[data.len() - 1];
    if last < 0x80 {
        return 0;
    }

    let max_back = 3.min(data.len());
    let mut lead_offset = None;
    for back in 1..=max_back {
        let b = data[data.len() - back];
        if (b & 0xC0) != 0x80 {
            lead_offset = Some(back);
            break;
        }
    }

    let Some(avail) = lead_offset else {
        return 0;
    };

    let lead_idx = data.len() - avail;
    let lead = data[lead_idx];

    if (0xC2..=0xDF).contains(&lead) {
        return if avail < 2 { avail } else { 0 };
    }
    if (0xE0..=0xEF).contains(&lead) {
        if avail >= 3 {
            return 0;
        }
        if avail == 2 {
            let b1 = data[lead_idx + 1];
            if lead == 0xE0 && b1 < 0xA0 {
                return 0;
            }
            if lead == 0xED && b1 > 0x9F {
                return 0;
            }
        }
        return avail;
    }
    if (0xF0..=0xF4).contains(&lead) {
        if avail >= 4 {
            return 0;
        }
        if avail >= 2 {
            let b1 = data[lead_idx + 1];
            if lead == 0xF0 && b1 < 0x90 {
                return 0;
            }
            if lead == 0xF4 && b1 > 0x8F {
                return 0;
            }
        }
        return avail;
    }

    0
}

fn count_incomplete_gbk_tail(data: &[u8]) -> usize {
    if data.is_empty() {
        return 0;
    }
    let last = data[data.len() - 1];
    if !(0x81..=0xFE).contains(&last) {
        return 0;
    }

    let mut start = 0usize;
    if data.len() >= 2 {
        for k in (0..=data.len() - 2).rev() {
            let b = data[k];
            if b < 0x40 || b == 0x7F || b == 0xFF {
                start = k + 1;
                break;
            }
        }
    }

    let mut i = start;
    while i < data.len() {
        let b = data[i];
        if (0x81..=0xFE).contains(&b) {
            if i + 1 >= data.len() {
                return 1;
            }
            let b2 = data[i + 1];
            i += if (0x40..=0xFE).contains(&b2) && b2 != 0x7F {
                2
            } else {
                1
            };
        } else {
            i += 1;
        }
    }
    0
}
