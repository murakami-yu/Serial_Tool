//! Exact v1.8.5 AT line-ending numbering and HEX payload encoding.
//!
//! Verified against `MainViewModel.cs::CurrentLineEndingString`:
//! - `0` => None (`""`)   -> `AT` => `41 54`
//! - `1` => LF (`"\n"`)   -> `AT` => `41 54 0A`
//! - `2` => CR (`"\r"`)   -> `AT` => `41 54 0D`
//! - `3` => CRLF (`"\r\n"`) -> `AT` => `41 54 0D 0A`
//!
//! In HEX mode, input bytes (e.g. `41 54`) are ALWAYS transmitted verbatim without appending
//! any line ending regardless of `TxLineEndingIndex`.

use thiserror::Error;

/// Serialized `TxLineEndingIndex` values preserved 1:1 from SerialTool v1.8.5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum TxLineEnding {
    #[default]
    None = 0,
    Lf = 1,
    Cr = 2,
    CrLf = 3,
}

impl TxLineEnding {
    #[must_use]
    pub const fn from_index(index: i64) -> Self {
        match index {
            1 => Self::Lf,
            2 => Self::Cr,
            3 => Self::CrLf,
            _ => Self::None,
        }
    }

    #[must_use]
    pub const fn to_index(self) -> i64 {
        self as i64
    }

    #[must_use]
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::None => b"",
            Self::Lf => b"\n",
            Self::Cr => b"\r",
            Self::CrLf => b"\r\n",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "无",
            Self::Lf => "LF (\\n)",
            Self::Cr => "CR (\\r)",
            Self::CrLf => "CRLF (\\r\\n)",
        }
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum HexParseError {
    #[error("HEX 字节不完整（奇数位十六进制字符，位置 {position}）")]
    OddNibble { position: usize },
    #[error("HEX 含非法字符 '{ch}'（位置 {position}）")]
    InvalidChar { ch: char, position: usize },
}

/// Parse space/comma/newline separated HEX text (optionally `0x` prefixed tokens) into raw bytes.
pub fn parse_hex(input: &str) -> Result<Vec<u8>, HexParseError> {
    let mut out = Vec::with_capacity(input.len() / 2);
    let mut high_nibble: Option<(u8, usize)> = None;
    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let mut i = 0;

    while i < chars.len() {
        let (pos, ch) = chars[i];
        if ch.is_ascii_whitespace() || matches!(ch, ',' | ';' | '-' | ':' | '_') {
            if let Some((_, start_pos)) = high_nibble {
                return Err(HexParseError::OddNibble {
                    position: start_pos,
                });
            }
            i += 1;
            continue;
        }
        // Optional 0x / 0X prefix at token start
        if high_nibble.is_none()
            && ch == '0'
            && i + 1 < chars.len()
            && matches!(chars[i + 1].1, 'x' | 'X')
        {
            i += 2;
            continue;
        }

        let Some(val) = ch.to_digit(16).map(|d| d as u8) else {
            return Err(HexParseError::InvalidChar { ch, position: pos });
        };

        if let Some((hi, _)) = high_nibble.take() {
            out.push((hi << 4) | val);
        } else {
            high_nibble = Some((val, pos));
        }
        i += 1;
    }

    if let Some((_, start_pos)) = high_nibble {
        return Err(HexParseError::OddNibble {
            position: start_pos,
        });
    }
    Ok(out)
}

/// Format bytes as uppercase space-separated HEX (`"41 54 0D 0A"`).
#[must_use]
pub fn format_hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(bytes.len() * 3 - 1);
    for (idx, b) in bytes.iter().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02X}");
    }
    out
}

/// Build wire bytes for TX composer / multi-frame send.
///
/// - When `is_hex == true`: parses HEX verbatim and NEVER appends `line_ending`.
/// - When `is_hex == false`: encodes UTF-8 text and appends `line_ending.as_bytes()`.
pub fn build_tx_payload(
    input: &str,
    is_hex: bool,
    line_ending: TxLineEnding,
) -> Result<Vec<u8>, HexParseError> {
    if is_hex {
        parse_hex(input)
    } else {
        let suffix = line_ending.as_bytes();
        let mut out = Vec::with_capacity(input.len() + suffix.len());
        out.extend_from_slice(input.as_bytes());
        out.extend_from_slice(suffix);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_line_ending_indices_match_v185_wire_bytes() {
        let cases = [
            (0, b"AT".as_slice(), "41 54"),
            (1, b"AT\n".as_slice(), "41 54 0A"),
            (2, b"AT\r".as_slice(), "41 54 0D"),
            (3, b"AT\r\n".as_slice(), "41 54 0D 0A"),
        ];
        for (idx, expected_bytes, expected_hex) in cases {
            let le = TxLineEnding::from_index(idx);
            let wire = build_tx_payload("AT", false, le).expect("valid text");
            assert_eq!(wire, expected_bytes, "index {idx}");
            assert_eq!(format_hex(&wire), expected_hex, "index {idx}");
        }
    }

    #[test]
    fn hex_mode_sends_verbatim_for_all_four_line_endings() {
        for idx in 0..=3 {
            let le = TxLineEnding::from_index(idx);
            let wire = build_tx_payload("41 54", true, le).expect("valid hex");
            assert_eq!(
                wire,
                vec![0x41, 0x54],
                "HEX mode must never append line ending for index {idx}"
            );
        }
    }

    #[test]
    fn hex_parser_rejects_odd_nibble_and_invalid_chars() {
        assert_eq!(
            parse_hex("41 5"),
            Err(HexParseError::OddNibble { position: 3 })
        );
        assert_eq!(
            parse_hex("41 ZZ"),
            Err(HexParseError::InvalidChar {
                ch: 'Z',
                position: 3
            })
        );
        assert_eq!(parse_hex("0x41, 0X54").unwrap(), vec![0x41, 0x54]);
    }
}
