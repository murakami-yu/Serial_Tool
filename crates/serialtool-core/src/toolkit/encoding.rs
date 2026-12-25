//! Encoding converter: ASCII / UTF-8 / GBK text<->bytes, tolerant HEX / C-array / comments parser,
//! multi-format HEX/C output, C-escape round-trip, and Base64 codec.
//!
//! 1:1 port of `SerialTool.Core/Toolkit/EncodingConverter.cs`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use encoding_rs::GBK;

use crate::hex::{self, hex_val};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncodingKind {
    Ascii = 0,
    Utf8 = 1,
    Gbk = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HexOutputFormat {
    SpacedHex = 0,
    CompactHex = 1,
    Prefix0x = 2,
    CArray = 3,
    CEscape = 4,
}

pub struct EncodingConverter;

impl EncodingConverter {
    #[must_use]
    pub fn text_to_bytes(text: Option<&str>, encoding: TextEncodingKind) -> Vec<u8> {
        let Some(text) = text else {
            return Vec::new();
        };
        if text.is_empty() {
            return Vec::new();
        }
        match encoding {
            TextEncodingKind::Ascii => text
                .chars()
                .map(|c| if (c as u32) <= 0x7F { c as u8 } else { b'?' })
                .collect(),
            TextEncodingKind::Utf8 => text.as_bytes().to_vec(),
            TextEncodingKind::Gbk => {
                let (cow, _, _) = GBK.encode(text);
                cow.into_owned()
            }
        }
    }

    #[must_use]
    pub fn bytes_to_text(data: &[u8], encoding: TextEncodingKind, replace_control_chars: bool) -> String {
        if data.is_empty() {
            return String::new();
        }
        let decoded = decode_with_kind(data, encoding);
        if !replace_control_chars {
            return decoded;
        }
        sanitize_for_preview(&decoded, true)
    }

    #[must_use]
    pub fn bytes_to_printable_preview(
        data: &[u8],
        encoding: TextEncodingKind,
        preserve_newlines: bool,
    ) -> String {
        if data.is_empty() {
            return String::new();
        }
        let decoded = decode_with_kind(data, encoding);
        sanitize_for_preview(&decoded, preserve_newlines)
    }

    #[must_use]
    pub fn format_bytes(data: &[u8], format: HexOutputFormat) -> String {
        match format {
            HexOutputFormat::SpacedHex => hex::encode(data),
            HexOutputFormat::CompactHex => {
                let mut s = String::with_capacity(data.len() * 2);
                const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
                for &b in data {
                    s.push(DIGITS[(b >> 4) as usize] as char);
                    s.push(DIGITS[(b & 0x0F) as usize] as char);
                }
                s
            }
            HexOutputFormat::Prefix0x => format_prefix_0x(data),
            HexOutputFormat::CArray => Self::format_c_array(data, "data"),
            HexOutputFormat::CEscape => format_c_escape(data),
        }
    }

    #[must_use]
    pub fn format_c_array(data: &[u8], variable_name: &str) -> String {
        let name = if variable_name.trim().is_empty() {
            "data"
        } else {
            variable_name.trim()
        };
        if data.is_empty() {
            return format!("const uint8_t {name}[0] = {{}};");
        }
        format!(
            "const uint8_t {name}[{}] = {{ {} }};",
            data.len(),
            format_prefix_0x(data)
        )
    }

    /// Tolerant HEX parser supporting C comments (`//`, `/* */`), C array wrappers, and `0x` prefixes.
    pub fn try_parse_hex(input: Option<&str>) -> Result<Vec<u8>, String> {
        let Some(input) = input else {
            return Ok(Vec::new());
        };
        if input.trim().is_empty() {
            return Ok(Vec::new());
        }

        let uncommented = strip_c_comments(input)?;
        let body = uncommented.trim();
        if body.is_empty() {
            return Ok(Vec::new());
        }

        let body = unwrap_c_array(body)?;
        if body.is_empty() {
            return Ok(Vec::new());
        }

        let chars: Vec<char> = body.chars().collect();
        let mut result = Vec::with_capacity((chars.len() / 2).max(16));
        let mut i = 0usize;
        while i < chars.len() {
            while i < chars.len() && is_hex_token_separator(chars[i]) {
                i += 1;
            }
            if i >= chars.len() {
                break;
            }
            let start = i;
            while i < chars.len() && !is_hex_token_separator(chars[i]) {
                i += 1;
            }
            let token = &chars[start..i];
            let has_prefix = token.len() >= 2 && token[0] == '0' && matches!(token[1], 'x' | 'X');
            let digits = if has_prefix { &token[2..] } else { token };

            if has_prefix && digits.is_empty() {
                let tok_s: String = token.iter().collect();
                return Err(format!(
                    "存在不完整的十六进制前缀 \"{tok_s}\"，缺少十六进制数字"
                ));
            }

            for &c in digits {
                if hex_val(c) < 0 {
                    let tok_s: String = token.iter().collect();
                    let display = if c.is_control() {
                        format!("U+{:04X}", c as u32)
                    } else {
                        format!("'{c}'")
                    };
                    return Err(format!(
                        "非法十六进制标记 \"{tok_s}\"：包含非法字符 {display}（仅允许 0-9 / A-F）"
                    ));
                }
            }

            if has_prefix && digits.len() == 1 {
                result.push(hex_val(digits[0]) as u8);
                continue;
            }

            if (digits.len() & 1) != 0 {
                let tok_s: String = token.iter().collect();
                return Err(format!(
                    "标记 \"{tok_s}\" 包含奇数个十六进制位（共 {} 位，需成对输入）",
                    digits.len()
                ));
            }

            for pair in digits.chunks_exact(2) {
                let hi = hex_val(pair[0]);
                let lo = hex_val(pair[1]);
                result.push(((hi << 4) | lo) as u8);
            }
        }

        Ok(result)
    }

    #[must_use]
    pub fn bytes_to_base64(data: &[u8]) -> String {
        if data.is_empty() {
            String::new()
        } else {
            BASE64_STD.encode(data)
        }
    }

    pub fn try_base64_to_bytes(input: Option<&str>) -> Result<Vec<u8>, String> {
        let Some(raw) = input else {
            return Ok(Vec::new());
        };
        if raw.trim().is_empty() {
            return Ok(Vec::new());
        }
        let compact: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.is_empty() {
            return Ok(Vec::new());
        }
        if (compact.len() & 3) != 0 {
            return Err(format!(
                "Base64 长度无效（有效字符共 {} 个，应为 4 的倍数）",
                compact.len()
            ));
        }
        BASE64_STD
            .decode(compact.as_bytes())
            .map_err(|_| "Base64 格式无效：包含非法字符或填充符 '=' 位置错误".to_owned())
    }

    pub fn try_unescape_c_string(
        input: Option<&str>,
        encoding: TextEncodingKind,
    ) -> Result<Vec<u8>, String> {
        let Some(input) = input else {
            return Ok(Vec::new());
        };
        if input.is_empty() {
            return Ok(Vec::new());
        }

        let chars: Vec<char> = input.chars().collect();
        let mut result = Vec::with_capacity(input.len());
        let mut literal = String::new();

        let flush_literal = |lit: &mut String, res: &mut Vec<u8>| {
            if !lit.is_empty() {
                res.extend_from_slice(&Self::text_to_bytes(Some(lit.as_str()), encoding));
                lit.clear();
            }
        };

        let mut i = 0usize;
        while i < chars.len() {
            if chars[i] != '\\' {
                literal.push(chars[i]);
                i += 1;
                continue;
            }

            flush_literal(&mut literal, &mut result);

            if i + 1 >= chars.len() {
                return Err(format!("第 {} 个字符处存在未闭合的反斜杠转义符 '\\'", i + 1));
            }

            let next = chars[i + 1];
            match next {
                'r' => {
                    result.push(b'\r');
                    i += 2;
                }
                'n' => {
                    result.push(b'\n');
                    i += 2;
                }
                't' => {
                    result.push(b'\t');
                    i += 2;
                }
                '0' => {
                    result.push(0x00);
                    i += 2;
                }
                '\\' => {
                    result.push(b'\\');
                    i += 2;
                }
                '"' => {
                    result.push(b'"');
                    i += 2;
                }
                '\'' => {
                    result.push(b'\'');
                    i += 2;
                }
                'x' | 'X' => {
                    if i + 3 >= chars.len() {
                        return Err(format!(
                            "第 {} 个字符处的 \\{next} 转义需要 2 位十六进制数字",
                            i + 1
                        ));
                    }
                    let hi = hex_val(chars[i + 2]);
                    let lo = hex_val(chars[i + 3]);
                    if hi < 0 || lo < 0 {
                        return Err(format!(
                            "第 {} 个字符处的转义序列 \"\\{next}{}{}\" 不是合法的两位十六进制字节",
                            i + 1,
                            chars[i + 2],
                            chars[i + 3]
                        ));
                    }
                    result.push(((hi << 4) | lo) as u8);
                    i += 4;
                }
                _ => {
                    return Err(format!(
                        "第 {} 个字符处存在不支持的转义序列 \"\\{next}\"",
                        i + 1
                    ));
                }
            }
        }

        flush_literal(&mut literal, &mut result);
        Ok(result)
    }
}

fn decode_with_kind(data: &[u8], encoding: TextEncodingKind) -> String {
    match encoding {
        TextEncodingKind::Ascii => data
            .iter()
            .map(|&b| if b <= 0x7F { b as char } else { '?' })
            .collect(),
        TextEncodingKind::Utf8 => String::from_utf8_lossy(data).into_owned(),
        TextEncodingKind::Gbk => {
            let (cow, _, _) = GBK.decode(data);
            cow.into_owned()
        }
    }
}

fn format_prefix_0x(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut sb = String::with_capacity(data.len() * 6);
    for (i, &b) in data.iter().enumerate() {
        if i > 0 {
            sb.push_str(", ");
        }
        sb.push_str("0x");
        sb.push(DIGITS[(b >> 4) as usize] as char);
        sb.push(DIGITS[(b & 0x0F) as usize] as char);
    }
    sb
}

fn format_c_escape(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut sb = String::with_capacity(data.len() * 4);
    for &b in data {
        match b {
            0x00 => sb.push_str(r"\0"),
            0x09 => sb.push_str(r"\t"),
            0x0A => sb.push_str(r"\n"),
            0x0D => sb.push_str(r"\r"),
            0x22 => sb.push_str("\\\""),
            0x5C => sb.push_str(r"\\"),
            0x20..=0x7E => sb.push(b as char),
            _ => {
                sb.push_str(r"\x");
                sb.push(DIGITS[(b >> 4) as usize] as char);
                sb.push(DIGITS[(b & 0x0F) as usize] as char);
            }
        }
    }
    sb
}

fn sanitize_for_preview(decoded: &str, preserve_newlines: bool) -> String {
    let mut sb = String::with_capacity(decoded.len());
    for c in decoded.chars() {
        if preserve_newlines && matches!(c, '\r' | '\n' | '\t') {
            sb.push(c);
        } else if c.is_control() || c == '\u{FFFD}' {
            sb.push('.');
        } else {
            sb.push(c);
        }
    }
    sb
}

fn strip_c_comments(input: &str) -> Result<String, String> {
    if !input.contains("//") && !input.contains("/*") {
        return Ok(input.to_owned());
    }
    let bytes = input.as_bytes();
    let mut sb = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && !matches!(bytes[i], b'\r' | b'\n') {
                i += 1;
            }
            sb.push(' ');
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            let Some(rel) = input[i + 2..].find("*/") else {
                let char_pos = input[..i].chars().count() + 1;
                return Err(format!("第 {char_pos} 个字符处的块注释 /* 未闭合（缺少 */）"));
            };
            sb.push(' ');
            i = i + 2 + rel + 2;
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        sb.push(ch);
        i += ch.len_utf8();
    }
    Ok(sb)
}

fn unwrap_c_array(input: &str) -> Result<&str, String> {
    let first_open = input.find('{');
    let last_close = input.rfind('}');

    match (first_open, last_close) {
        (None, None) => Ok(input),
        (Some(open), Some(close)) if close >= open => {
            let suffix = input[close + 1..].trim();
            if !suffix.chars().all(|c| matches!(c, ';' | ' ' | '\t' | '\r' | '\n')) {
                return Err(format!("花括号后存在无法识别的尾随文本 \"{suffix}\""));
            }
            let prefix = input[..open].trim();
            if !prefix.is_empty() {
                let Some(eq_idx) = prefix.find('=') else {
                    return Err(format!(
                        "花括号前存在无效前缀 \"{prefix}\"（如需 C 数组格式请包含 '=' 声明头）"
                    ));
                };
                let decl = prefix[..eq_idx].trim();
                if decl.is_empty() {
                    return Err("数组声明缺少变量名".to_owned());
                }
                for c in decl.chars() {
                    if !c.is_alphanumeric()
                        && !matches!(c, '_' | ' ' | '\t' | '\r' | '\n' | '[' | ']' | '*')
                    {
                        return Err(format!("数组声明头包含非法字符 '{c}'"));
                    }
                }
            }
            Ok(input[open + 1..close].trim())
        }
        (Some(_), _) => Err("花括号未闭合（缺少 '}'）".to_owned()),
        (None, Some(_)) => Err("存在多余的闭合花括号 '}'".to_owned()),
    }
}

#[inline]
fn is_hex_token_separator(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\r' | '\n' | '\x0B' | '\x0C' | ',' | ':' | '-' | ';' | '{' | '}'
    ) || (c > '\x7F' && c.is_whitespace())
}
