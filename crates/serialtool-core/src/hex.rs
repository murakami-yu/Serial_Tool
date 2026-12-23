//! HEX / ASCII conversion, live 2-digit auto-formatting with caret remapping,
//! and character-level diagnostics.
//!
//! 1:1 port of `SerialTool.Core/Hex.cs`.

/// HEX input diagnostic error kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HexErrorKind {
    /// Non-hexadecimal character (e.g., G-Z, symbols, Chinese).
    InvalidChar,
    /// Trailing odd nibble.
    OddNibble,
}

/// Character span (0-based char indices) to underline in HEX input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HexErrorSpan {
    pub start: usize,
    pub length: usize,
    pub kind: HexErrorKind,
}

/// Auto-formatted HEX text with remapped caret index (0-based char index).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexFormatResult {
    pub text: String,
    pub caret_index: usize,
}

/// Live HEX diagnostic result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexDiagnostic {
    pub is_valid: bool,
    pub has_invalid_char: bool,
    pub has_odd_nibble: bool,
    pub byte_count: usize,
    pub error_message: Option<String>,
    pub error_spans: Vec<HexErrorSpan>,
}

const fn build_hex_pair_lut() -> [[u8; 2]; 256] {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut lut = [[0u8; 2]; 256];
    let mut i = 0usize;
    while i < 256 {
        lut[i] = [DIGITS[i >> 4], DIGITS[i & 0x0F]];
        i += 1;
    }
    lut
}

static HEX_PAIR_LUT: [[u8; 2]; 256] = build_hex_pair_lut();

#[inline]
fn is_separator(c: char) -> bool {
    matches!(c, ' ' | ',' | '-' | ':' | '\t' | '\r' | '\n' | '\x0B' | '\x0C')
        || (c > '\x7F' && c.is_whitespace())
}

#[inline]
fn is_inline_separator(c: char) -> bool {
    matches!(c, ' ' | ',' | '-' | ':' | '\t' | '\x0B' | '\x0C')
        || (c > '\x7F' && c.is_whitespace())
}

#[inline]
pub(crate) const fn hex_val(c: char) -> i32 {
    match c {
        '0'..='9' => (c as i32) - ('0' as i32),
        'a'..='f' => (c as i32) - ('a' as i32) + 10,
        'A'..='F' => (c as i32) - ('A' as i32) + 10,
        _ => -1,
    }
}

/// Tolerant HEX parser: accepts space/newline/comma/hyphen/colon separators.
/// Empty or separator-only text yields `Ok(vec![])`.
/// Rejects `0x` prefix, odd nibbles, or invalid characters with a Chinese diagnostic message.
pub fn try_parse_detailed(input: Option<&str>) -> Result<Vec<u8>, String> {
    let Some(input) = input else {
        return Ok(Vec::new());
    };
    if input.is_empty() {
        return Ok(Vec::new());
    }

    let mut hex_count = 0usize;
    let mut last_hex_pos = 0usize;
    for (idx, c) in input.chars().enumerate() {
        if is_separator(c) {
            continue;
        }
        if hex_val(c) < 0 {
            let pos = idx + 1;
            let display = if c.is_control() {
                format!("U+{:04X}", c as u32)
            } else {
                format!("'{c}'")
            };
            return Err(format!(
                "第 {pos} 个字符 {display} 不是合法十六进制字符（0-9/A-F）"
            ));
        }
        hex_count += 1;
        last_hex_pos = idx + 1;
    }

    if hex_count == 0 {
        return Ok(Vec::new());
    }
    if (hex_count & 1) != 0 {
        return Err(format!(
            "第 {last_hex_pos} 个字符处为奇数个十六进制位（共 {hex_count} 位，需成对输入）"
        ));
    }

    let mut result = Vec::with_capacity(hex_count / 2);
    let mut high = -1i32;
    for c in input.chars() {
        if is_separator(c) {
            continue;
        }
        let v = hex_val(c);
        if high < 0 {
            high = v;
        } else {
            result.push(((high << 4) | v) as u8);
            high = -1;
        }
    }
    Ok(result)
}

/// Tolerant HEX parser returning `Option<Vec<u8>>`.
#[must_use]
pub fn try_parse(input: Option<&str>) -> Option<Vec<u8>> {
    try_parse_detailed(input).ok()
}

/// Zero-allocation tolerant HEX parser writing into caller-provided `destination`.
/// Returns `Some(bytes_written)` on success or `None` on error/insufficient capacity.
#[must_use]
pub fn try_parse_into(input: &str, destination: &mut [u8]) -> Option<usize> {
    if input.is_empty() {
        return Some(0);
    }

    let mut bi = 0usize;
    let mut high = -1i32;
    for c in input.chars() {
        if is_separator(c) {
            continue;
        }
        let v = hex_val(c);
        if v < 0 {
            return None;
        }
        if high < 0 {
            high = v;
        } else {
            if bi >= destination.len() {
                return None;
            }
            destination[bi] = ((high << 4) | v) as u8;
            bi += 1;
            high = -1;
        }
    }

    if high >= 0 {
        return None;
    }
    Some(bi)
}

/// Reformat HEX input into 2-char space-separated pairs and remap the caret index (0-based char index).
/// Preserves original case, explicit newlines, and invalid chars (so diagnostics can underline them).
#[must_use]
pub fn format_input(input: Option<&str>, caret_index: usize, keep_trailing_space: bool) -> HexFormatResult {
    let Some(input) = input else {
        return HexFormatResult {
            text: String::new(),
            caret_index: 0,
        };
    };
    if input.is_empty() {
        return HexFormatResult {
            text: String::new(),
            caret_index: 0,
        };
    }

    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let caret_index = caret_index.min(len);

    let mut out_chars: Vec<char> = Vec::with_capacity(len + len / 2 + 2);
    let mut new_caret = 0usize;
    let mut caret_resolved = false;

    let mut pos = 0usize;
    while pos <= len {
        let line_start = pos;
        let mut line_end = pos;
        while line_end < len && !matches!(chars[line_end], '\r' | '\n') {
            line_end += 1;
        }

        let mut nl_end = line_end;
        if nl_end < len {
            if chars[nl_end] == '\r' && nl_end + 1 < len && chars[nl_end + 1] == '\n' {
                nl_end += 2;
            } else {
                nl_end += 1;
            }
        }

        let out_line_start = out_chars.len();
        let caret_in_this_line = !caret_resolved && caret_index >= line_start && caret_index <= line_end;
        let mut payload_count = 0usize;
        let mut payload_before_caret = 0usize;
        let mut last_payload_idx: Option<usize> = None;

        for (i, &c) in chars.iter().enumerate().take(line_end).skip(line_start) {
            if is_inline_separator(c) {
                continue;
            }
            if payload_count > 0 && (payload_count & 1) == 0 {
                out_chars.push(' ');
            }
            out_chars.push(c);
            if caret_in_this_line && i < caret_index {
                payload_before_caret += 1;
            }
            payload_count += 1;
            last_payload_idx = Some(i);
        }

        let raw_line_has_trailing_sep =
            last_payload_idx.is_some_and(|idx| idx + 1 < line_end);
        let kept_trailing_space = keep_trailing_space
            && payload_count > 0
            && (payload_count & 1) == 0
            && raw_line_has_trailing_sep;
        if kept_trailing_space {
            out_chars.push(' ');
        }

        if caret_in_this_line {
            let k = payload_before_caret;
            let mut caret_in_line = if k == 0 { 0 } else { k + (k - 1) / 2 };

            if keep_trailing_space {
                if kept_trailing_space
                    && k == payload_count
                    && last_payload_idx.is_some_and(|idx| caret_index > idx + 1)
                {
                    caret_in_line += 1;
                } else if k > 0 && (k & 1) == 0 {
                    let abs_idx = out_line_start + caret_in_line;
                    if abs_idx < out_chars.len() && out_chars[abs_idx] == ' ' {
                        caret_in_line += 1;
                    }
                }
            }

            new_caret = out_line_start + caret_in_line;
            caret_resolved = true;
        }

        if nl_end > line_end {
            out_chars.extend_from_slice(&chars[line_end..nl_end]);
            if !caret_resolved && caret_index > line_end && caret_index < nl_end {
                new_caret = out_chars.len();
                caret_resolved = true;
            }
        }

        if nl_end >= len {
            if !caret_resolved {
                new_caret = out_chars.len();
            }
            break;
        }

        pos = nl_end;
    }

    let clamped_caret = new_caret.min(out_chars.len());
    let text: String = out_chars.into_iter().collect();
    HexFormatResult {
        text,
        caret_index: clamped_caret,
    }
}

/// Character-level HEX diagnosis: exposes only the first error (invalid char run preferred over odd nibble).
#[must_use]
pub fn diagnose(input: Option<&str>) -> HexDiagnostic {
    let Some(input) = input else {
        return HexDiagnostic {
            is_valid: true,
            has_invalid_char: false,
            has_odd_nibble: false,
            byte_count: 0,
            error_message: None,
            error_spans: Vec::new(),
        };
    };
    if input.is_empty() {
        return HexDiagnostic {
            is_valid: true,
            has_invalid_char: false,
            has_odd_nibble: false,
            byte_count: 0,
            error_message: None,
            error_spans: Vec::new(),
        };
    }

    let mut first_invalid_span: Option<HexErrorSpan> = None;
    let mut first_invalid_err: Option<String> = None;
    let mut has_invalid = false;

    let mut total_payload = 0usize;
    let mut total_valid_hex = 0usize;
    let mut last_payload_idx: Option<usize> = None;

    let mut line_payload = 0usize;
    let mut line_last_payload_idx: Option<usize> = None;
    let mut first_odd_line_tail_idx: Option<usize> = None;

    let mut invalid_run_start: Option<usize> = None;

    let flush_invalid_run = |end_exclusive: usize,
                             invalid_run_start: &mut Option<usize>,
                             first_invalid_span: &mut Option<HexErrorSpan>| {
        if let Some(start) = invalid_run_start.take() {
            if first_invalid_span.is_none() {
                *first_invalid_span = Some(HexErrorSpan {
                    start,
                    length: end_exclusive - start,
                    kind: HexErrorKind::InvalidChar,
                });
            }
        }
    };

    let finish_line = |line_payload: &mut usize,
                       line_last_payload_idx: &mut Option<usize>,
                       first_odd_line_tail_idx: &mut Option<usize>| {
        if (*line_payload & 1) != 0
            && let Some(idx) = *line_last_payload_idx
            && first_odd_line_tail_idx.is_none()
        {
            *first_odd_line_tail_idx = Some(idx);
        }
        *line_payload = 0;
        *line_last_payload_idx = None;
    };

    let mut char_count = 0usize;
    for (i, c) in input.chars().enumerate() {
        char_count = i + 1;
        if matches!(c, '\r' | '\n') {
            flush_invalid_run(i, &mut invalid_run_start, &mut first_invalid_span);
            finish_line(
                &mut line_payload,
                &mut line_last_payload_idx,
                &mut first_odd_line_tail_idx,
            );
            continue;
        }
        if is_inline_separator(c) {
            flush_invalid_run(i, &mut invalid_run_start, &mut first_invalid_span);
            continue;
        }

        total_payload += 1;
        line_payload += 1;
        last_payload_idx = Some(i);
        line_last_payload_idx = Some(i);

        if hex_val(c) >= 0 {
            flush_invalid_run(i, &mut invalid_run_start, &mut first_invalid_span);
            total_valid_hex += 1;
        } else {
            has_invalid = true;
            if first_invalid_span.is_none() && invalid_run_start.is_none() {
                invalid_run_start = Some(i);
            }
            if first_invalid_err.is_none() {
                let pos = i + 1;
                let display = if c.is_control() {
                    format!("U+{:04X}", c as u32)
                } else {
                    format!("'{c}'")
                };
                first_invalid_err = Some(format!(
                    "第 {pos} 个字符 {display} 不是合法十六进制字符（0-9/A-F）"
                ));
            }
        }
    }

    flush_invalid_run(char_count, &mut invalid_run_start, &mut first_invalid_span);
    finish_line(
        &mut line_payload,
        &mut line_last_payload_idx,
        &mut first_odd_line_tail_idx,
    );

    if total_payload == 0 {
        return HexDiagnostic {
            is_valid: true,
            has_invalid_char: false,
            has_odd_nibble: false,
            byte_count: 0,
            error_message: None,
            error_spans: Vec::new(),
        };
    }

    let has_odd = (total_payload & 1) != 0;
    let byte_count = if has_invalid {
        total_valid_hex / 2
    } else {
        total_payload / 2
    };

    if has_invalid && let Some(inv_span) = first_invalid_span {
        return HexDiagnostic {
            is_valid: false,
            has_invalid_char: true,
            has_odd_nibble: has_odd,
            byte_count,
            error_message: first_invalid_err,
            error_spans: vec![inv_span],
        };
    }

    if has_odd {
        let odd_idx = first_odd_line_tail_idx.or(last_payload_idx);
        let err_msg = match odd_idx {
            Some(idx) => format!(
                "第 {} 个字符处为奇数个十六进制位（共 {total_payload} 位，需成对输入）",
                idx + 1
            ),
            None => format!("奇数个十六进制位（共 {total_payload} 位，需成对输入）"),
        };
        let spans = odd_idx
            .map(|idx| {
                vec![HexErrorSpan {
                    start: idx,
                    length: 1,
                    kind: HexErrorKind::OddNibble,
                }]
            })
            .unwrap_or_default();
        return HexDiagnostic {
            is_valid: false,
            has_invalid_char: false,
            has_odd_nibble: true,
            byte_count,
            error_message: Some(err_msg),
            error_spans: spans,
        };
    }

    HexDiagnostic {
        is_valid: true,
        has_invalid_char: false,
        has_odd_nibble: false,
        byte_count,
        error_message: None,
        error_spans: Vec::new(),
    }
}

/// Zero-allocation encode of `data` into uppercase space-separated ASCII bytes (`"AA 55 01"`).
/// Returns number of bytes written.
///
/// # Panics
/// Panics if `destination.len() < data.len() * 3 - 1` (for non-empty `data`).
pub fn encode_to_ascii_bytes(data: &[u8], destination: &mut [u8]) -> usize {
    if data.is_empty() {
        return 0;
    }
    let required = data.len() * 3 - 1;
    assert!(
        destination.len() >= required,
        "destination buffer too small: {} < {required}",
        destination.len()
    );
    let last = data.len() - 1;
    let mut out_idx = 0usize;
    for &b in &data[..last] {
        let pair = HEX_PAIR_LUT[b as usize];
        destination[out_idx] = pair[0];
        destination[out_idx + 1] = pair[1];
        destination[out_idx + 2] = b' ';
        out_idx += 3;
    }
    let tail = HEX_PAIR_LUT[data[last] as usize];
    destination[out_idx] = tail[0];
    destination[out_idx + 1] = tail[1];
    required
}

/// Encode bytes as uppercase space-separated HEX (`"AA 55 01"`).
#[must_use]
pub fn encode(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }
    let mut buf = vec![0u8; data.len() * 3 - 1];
    encode_to_ascii_bytes(data, &mut buf);
    // SAFETY: HEX_PAIR_LUT and b' ' are strictly valid ASCII.
    unsafe { String::from_utf8_unchecked(buf) }
}

/// Encode printable ASCII (`0x20..=0x7E`), replacing all other bytes with `'.'`.
#[must_use]
pub fn to_ascii(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }
    let mut buf = Vec::with_capacity(data.len());
    for &b in data {
        buf.push(if (0x20..=0x7E).contains(&b) { b } else { b'.' });
    }
    // SAFETY: every byte in `buf` is strictly ASCII.
    unsafe { String::from_utf8_unchecked(buf) }
}
