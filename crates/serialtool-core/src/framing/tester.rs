//! Live protocol frame tester, payload subfield decoder, compact summary formatter,
//! and sample frame generator.
//!
//! 1:1 port of `SerialTool.Core/Framing/FrameTester.cs`.

use crate::checksum;
use crate::framing::parser::{
    ParsedFrame, compute_wire_checksum, get_checksum_input, normalize_length_scope,
};
use crate::framing::template::{FrameField, FrameTemplate, PayloadSubField};
use crate::hex;

/// Single parsed segment for color-coded badge display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameTestSegment {
    pub kind: String,
    pub label: String,
    pub display_text: String,
    pub bytes: Vec<u8>,
    pub offset: usize,
    pub is_error: bool,
}

/// Decoded payload subfield value.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedSubField {
    pub name: String,
    pub data_type: String,
    pub raw_text: String,
    pub value_text: String,
    pub numeric_value: Option<f64>,
    pub unit: String,
}

/// Complete live frame test result.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameTestResult {
    pub ok: bool,
    pub summary: String,
    pub error: String,
    pub total_bytes: usize,
    pub raw_bytes: Vec<u8>,
    pub expected_checksum_hex: String,
    pub actual_checksum_hex: String,
    pub checksum_ok: Option<bool>,
    pub segments: Vec<FrameTestSegment>,
    pub sub_fields: Vec<DecodedSubField>,
}

/// Pure-function protocol template frame tester & sample generator.
pub struct FrameTester;

impl FrameTester {
    /// Dissect, verify checksum/framing, and decode subfields for a test frame.
    #[must_use]
    pub fn test(template: &FrameTemplate, raw_input: &str) -> FrameTestResult {
        let mut segs = Vec::new();
        let mut sub_fields = Vec::new();

        if raw_input.trim().is_empty() {
            return fail("请输入原始报文进行实时解析", Vec::new(), segs, sub_fields);
        }

        let Some(hb) = hex::try_parse(Some(&template.header)) else {
            return fail("模板帧头 HEX 非法", Vec::new(), segs, sub_fields);
        };
        let Some(fb) = hex::try_parse(Some(&template.footer)) else {
            return fail("模板帧尾 HEX 非法", Vec::new(), segs, sub_fields);
        };

        let is_ascii = template.format.eq_ignore_ascii_case("ascii");
        let bytes = if is_ascii {
            let ascii_bytes = raw_input.as_bytes().to_vec();
            if let Some(hex_bytes) = hex::try_parse(Some(raw_input))
                && !hex_bytes.is_empty()
                && (hb.is_empty()
                    || hex_bytes.starts_with(&hb)
                    || !ascii_bytes.starts_with(&hb))
            {
                hex_bytes
            } else {
                ascii_bytes
            }
        } else {
            let Some(hex_bytes) = hex::try_parse(Some(raw_input)).filter(|b| !b.is_empty()) else {
                return fail(
                    "HEX 格式无效（需成对十六进制字符）",
                    Vec::new(),
                    segs,
                    sub_fields,
                );
            };
            hex_bytes
        };

        let ck_size = checksum::size_of(template.checksum_alg());
        let mut pos = 0usize;

        // 1. Header check
        if !hb.is_empty() {
            if bytes.len() < hb.len() || !bytes.starts_with(&hb) {
                let actual_head = bytes[..bytes.len().min(hb.len())].to_vec();
                segs.push(FrameTestSegment {
                    kind: "head".to_owned(),
                    label: "帧头错误".to_owned(),
                    display_text: hex::encode(&actual_head),
                    bytes: actual_head,
                    offset: 0,
                    is_error: true,
                });
                return fail(
                    &format!("帧头不匹配（期望 {}）", hex::encode(&hb)),
                    bytes,
                    segs,
                    sub_fields,
                );
            }
            segs.push(FrameTestSegment {
                kind: "head".to_owned(),
                label: "帧头 Sync".to_owned(),
                display_text: hex::encode(&hb),
                bytes: hb.clone(),
                offset: 0,
                is_error: false,
            });
            pos = hb.len();
        }

        // 2. Footer check
        let mut end = bytes.len();
        if !fb.is_empty() {
            if end < pos + fb.len() || !bytes[end - fb.len()..end].eq(&fb) {
                return fail(
                    &format!("帧尾不匹配（期望 {}）", hex::encode(&fb)),
                    bytes,
                    segs,
                    sub_fields,
                );
            }
            end -= fb.len();
        }

        // 3. Checksum slice
        if end < pos + ck_size {
            return fail(
                &format!("报文长度不足（需至少 {} 字节）", pos + ck_size + fb.len()),
                bytes,
                segs,
                sub_fields,
            );
        }

        let actual_ck = if ck_size > 0 {
            bytes[end - ck_size..end].to_vec()
        } else {
            Vec::new()
        };
        let body_end = end - ck_size;
        let body_start = pos;

        // 4. Field chain
        let fields = &template.fields;
        let data_idx = fields.iter().position(|f| f.kind == "data");
        let after_data_len: usize = data_idx.map_or(0, |idx| {
            fields[idx + 1..]
                .iter()
                .map(|f| f.size.max(1) as usize)
                .sum()
        });

        let framing_mode = if template.framing_mode.is_empty() {
            "length"
        } else {
            template.framing_mode.as_str()
        };
        let honor_length_field = framing_mode == "length";

        let mut declared_len: Option<i64> = None;
        let mut declared_scope: &'static str = "payload";
        let mut declared_offset: i32 = 0;
        let mut cmd_bytes_total = 0usize;
        let mut payload_offset = body_start;
        let mut payload_bytes: Vec<u8> = Vec::new();
        let mut data_field: Option<&FrameField> = None;
        let mut errors: Vec<String> = Vec::new();

        for f in fields {
            if f.kind == "data" {
                data_field = Some(f);
                let p_end = body_end.saturating_sub(after_data_len).max(pos);
                payload_offset = pos;
                payload_bytes = bytes[pos..p_end].to_vec();
                let label = if f.label.trim().is_empty() {
                    format!("载荷 ({} 字节)", payload_bytes.len())
                } else {
                    format!("{} ({} 字节)", f.label, payload_bytes.len())
                };
                let disp = if is_ascii {
                    if payload_bytes.is_empty() {
                        "—".to_owned()
                    } else {
                        format_ascii_display(&payload_bytes)
                    }
                } else if payload_bytes.is_empty() {
                    "—".to_owned()
                } else {
                    hex::encode(&payload_bytes)
                };
                segs.push(FrameTestSegment {
                    kind: "data".to_owned(),
                    label,
                    display_text: disp,
                    bytes: payload_bytes.clone(),
                    offset: pos,
                    is_error: false,
                });
                pos = p_end;
            } else {
                let sz = f.size.max(1) as usize;
                if pos + sz > body_end {
                    return fail(
                        &format!("段「{}」越界（报文长度不足）", field_short_name(f)),
                        bytes,
                        segs,
                        sub_fields,
                    );
                }
                let slice = &bytes[pos..pos + sz];
                if f.kind == "cmd" {
                    cmd_bytes_total += sz;
                }

                if f.kind == "length" && honor_length_field {
                    let val = read_unsigned_int(slice, f.big_endian);
                    declared_len = Some(val);
                    declared_scope = normalize_length_scope(&f.length_scope);
                    declared_offset = f.length_offset;
                    let label = if f.label.trim().is_empty() {
                        format!("长度 ({val})")
                    } else {
                        format!("{} ({val})", f.label)
                    };
                    segs.push(FrameTestSegment {
                        kind: "length".to_owned(),
                        label,
                        display_text: hex::encode(slice),
                        bytes: slice.to_vec(),
                        offset: pos,
                        is_error: false,
                    });
                } else {
                    let mut match_err = false;
                    if f.kind != "length"
                        && !f.match_hex.trim().is_empty()
                        && let Some(mb) = hex::try_parse(Some(&f.match_hex))
                        && !mb.is_empty()
                        && (mb.len() > slice.len() || slice[..mb.len()] != *mb)
                    {
                        match_err = true;
                        errors.push(format!(
                            "段「{}」不匹配（期望 {}，实际 {}）",
                            field_short_name(f),
                            hex::encode(&mb),
                            hex::encode(slice)
                        ));
                    }

                    let kind = match f.kind.as_str() {
                        "addr" | "cmd" | "fixed" => f.kind.clone(),
                        _ => "fixed".to_owned(),
                    };
                    let label = if f.label.trim().is_empty() {
                        field_short_name(f).to_owned()
                    } else {
                        f.label.clone()
                    };
                    segs.push(FrameTestSegment {
                        kind,
                        label,
                        display_text: hex::encode(slice),
                        bytes: slice.to_vec(),
                        offset: pos,
                        is_error: match_err,
                    });
                }
                pos += sz;
            }
        }

        // 5. Length consistency
        if let Some(d_len) = declared_len {
            let actual_scope_len = match declared_scope {
                "total" => bytes.len() as i64,
                "cmdAndPayload" => (cmd_bytes_total + payload_bytes.len()) as i64,
                _ => payload_bytes.len() as i64,
            };
            let expected_scope_len = d_len + i64::from(declared_offset);
            if actual_scope_len != expected_scope_len {
                errors.push(format!(
                    "长度域不符（声明 {expected_scope_len} 字节，实际 {actual_scope_len} 字节）"
                ));
            }
        } else if let Some(df) = data_field {
            if !df.scan_to_footer && !matches!(framing_mode, "footer" | "timeout") {
                if payload_bytes.len() as i32 != df.data_fixed_size {
                    errors.push(format!(
                        "载荷定长不符（期望 {} 字节，实际 {} 字节）",
                        df.data_fixed_size,
                        payload_bytes.len()
                    ));
                }
            }
        } else if pos != body_end {
            errors.push(format!(
                "总帧长不符（实际 {} 字节，期望 {} 字节）",
                bytes.len(),
                pos + ck_size + fb.len()
            ));
        }

        // 6. Checksum verification
        let mut expected_ck_hex = String::new();
        let actual_ck_hex = hex::encode(&actual_ck);
        let mut ck_ok = None;

        if ck_size > 0 {
            let ck_input = get_checksum_input(
                template,
                &bytes,
                hb.len(),
                ck_size,
                fb.len(),
                payload_offset,
                payload_bytes.len(),
            );
            let expected_ck = compute_wire_checksum(template, ck_input);
            expected_ck_hex = hex::encode(&expected_ck);
            let matched = expected_ck == actual_ck;
            ck_ok = Some(matched);
            if !matched {
                errors.push(format!(
                    "校验不匹配（期望 {expected_ck_hex}，实际 {actual_ck_hex}）"
                ));
            }
            segs.push(FrameTestSegment {
                kind: "checksum".to_owned(),
                label: format!(
                    "{} {}",
                    checksum_short_name(&template.checksum),
                    if matched { "✓" } else { "✗" }
                ),
                display_text: actual_ck_hex.clone(),
                bytes: actual_ck,
                offset: body_end,
                is_error: !matched,
            });
        }

        // 7. Footer segment
        if !fb.is_empty() {
            segs.push(FrameTestSegment {
                kind: "tail".to_owned(),
                label: "帧尾 Tail".to_owned(),
                display_text: hex::encode(&fb),
                bytes: fb,
                offset: end,
                is_error: false,
            });
        }

        // 8. Subfield decoding
        if let Some(df) = data_field
            && !df.sub_fields.is_empty()
            && !payload_bytes.is_empty()
        {
            sub_fields.extend(Self::decode_sub_fields(&df.sub_fields, &payload_bytes));
        }

        let error = errors.join("；");
        let ok = errors.is_empty();
        let total_bytes = bytes.len();
        let summary = if ok {
            format!("校验通过 · {total_bytes} 字节")
        } else {
            error.clone()
        };

        FrameTestResult {
            ok,
            summary,
            error,
            total_bytes,
            raw_bytes: bytes,
            expected_checksum_hex: expected_ck_hex,
            actual_checksum_hex: actual_ck_hex,
            checksum_ok: ck_ok,
            segments: segs,
            sub_fields,
        }
    }

    /// Decode payload subfields.
    #[must_use]
    pub fn decode_sub_fields(
        definitions: &[PayloadSubField],
        payload: &[u8],
    ) -> Vec<DecodedSubField> {
        let mut result = Vec::with_capacity(definitions.len());
        for sf in definitions {
            if sf.offset < 0 || (sf.offset as usize) >= payload.len() {
                continue;
            }
            let off = sf.offset as usize;
            if sf.data_type == "ascii" {
                let len = if sf.length > 0 {
                    (sf.length as usize).min(payload.len() - off)
                } else {
                    payload.len() - off
                };
                if len == 0 {
                    continue;
                }
                let slice = &payload[off..off + len];
                let text = String::from_utf8_lossy(slice)
                    .trim_end_matches('\0')
                    .to_owned();
                result.push(DecodedSubField {
                    name: sf.name.clone(),
                    data_type: sf.data_type.clone(),
                    raw_text: hex::encode(slice),
                    value_text: text,
                    numeric_value: None,
                    unit: sf.unit.clone(),
                });
                continue;
            }

            let width = sf.byte_width();
            if width == 0 || off + width > payload.len() {
                continue;
            }
            let span = &payload[off..off + width];
            let raw = decode_numeric_raw(&sf.data_type, span, sf.big_endian);
            let scale = if sf.scale.is_finite() { sf.scale } else { 1.0 };
            let scaled = raw * scale;
            let value_text = format_numeric_value(scaled, &sf.data_type, scale);
            result.push(DecodedSubField {
                name: sf.name.clone(),
                data_type: sf.data_type.clone(),
                raw_text: hex::encode(span),
                value_text,
                numeric_value: Some(scaled),
                unit: sf.unit.clone(),
            });
        }
        result
    }

    /// Format compact physical quantity summary for a parsed frame (`"temp=25.31°C  humi=58.0%"`).
    #[must_use]
    pub fn format_sub_field_summary(template: &FrameTemplate, frame: &ParsedFrame) -> String {
        if !frame.ok || template.fields.is_empty() {
            return String::new();
        }
        let Some(data_field) = template.fields.iter().find(|f| f.kind == "data") else {
            return String::new();
        };
        if data_field.sub_fields.is_empty() || frame.payload_length == 0 {
            return String::new();
        }
        if frame.payload_offset.saturating_add(frame.payload_length) > frame.raw.len() {
            return String::new();
        }
        Self::format_sub_field_summary_from_payload(
            &data_field.sub_fields,
            &frame.raw[frame.payload_offset..frame.payload_offset + frame.payload_length],
        )
    }

    /// Format compact physical quantity summary directly from subfield defs and payload slice.
    #[must_use]
    pub fn format_sub_field_summary_from_payload(
        definitions: &[PayloadSubField],
        payload: &[u8],
    ) -> String {
        if definitions.is_empty() || payload.is_empty() {
            return String::new();
        }
        let mut out = String::new();
        let mut emitted = 0usize;

        for sf in definitions {
            if sf.offset < 0 || (sf.offset as usize) >= payload.len() {
                continue;
            }
            let off = sf.offset as usize;
            if sf.data_type == "ascii" {
                let len = if sf.length > 0 {
                    (sf.length as usize).min(payload.len() - off)
                } else {
                    payload.len() - off
                };
                if len == 0 {
                    continue;
                }
                let slice = &payload[off..off + len];
                let cow = String::from_utf8_lossy(slice);
                let trimmed = cow.trim_end_matches('\0');
                if emitted > 0 {
                    out.push_str("  ");
                }
                out.push_str(&sf.name);
                out.push('=');
                out.push_str(trimmed);
                if !sf.unit.trim().is_empty() {
                    out.push_str(&sf.unit);
                }
                emitted += 1;
                continue;
            }

            let width = sf.byte_width();
            if width == 0 || off + width > payload.len() {
                continue;
            }
            let span = &payload[off..off + width];
            let raw = decode_numeric_raw(&sf.data_type, span, sf.big_endian);
            let scale = if sf.scale.is_finite() { sf.scale } else { 1.0 };
            let scaled = raw * scale;
            if emitted > 0 {
                out.push_str("  ");
            }
            out.push_str(&sf.name);
            out.push('=');
            out.push_str(&format_numeric_value(scaled, &sf.data_type, scale));
            if !sf.unit.trim().is_empty() {
                out.push_str(&sf.unit);
            }
            emitted += 1;
        }
        out
    }

    /// Construct a valid canonical sample frame (uppercase space-separated HEX) for any template.
    #[must_use]
    pub fn build_sample_hex(
        template: &FrameTemplate,
        payload_override: Option<&[u8]>,
        cmd_override: Option<&[u8]>,
    ) -> String {
        let hb = hex::try_parse(Some(&template.header)).unwrap_or_default();
        let fb = hex::try_parse(Some(&template.footer)).unwrap_or_default();
        let ck_size = checksum::size_of(template.checksum_alg());
        let fields = &template.fields;
        let is_ascii = template.format.eq_ignore_ascii_case("ascii");

        let sample_payload: Vec<u8> = if let Some(p) = payload_override {
            p.to_vec()
        } else if is_ascii {
            b"TEMP,25.31,58.2".to_vec()
        } else {
            let data_field = fields.iter().find(|x| x.kind == "data");
            let mode = if template.framing_mode.is_empty() {
                "length"
            } else {
                template.framing_mode.as_str()
            };
            let has_length = mode == "length" && fields.iter().any(|x| x.kind == "length");
            let target_len = match data_field {
                None => 0,
                Some(df)
                    if mode == "fixed"
                        || (!has_length
                            && !df.scan_to_footer
                            && !matches!(mode, "footer" | "timeout")) =>
                {
                    df.data_fixed_size.max(0) as usize
                }
                Some(df) if !df.sub_fields.is_empty() => df
                    .sub_fields
                    .iter()
                    .map(|sf| sf.offset.max(0) as usize + sf.byte_width().max(1))
                    .max()
                    .unwrap_or(4)
                    .max(4),
                Some(_) => 4,
            };
            (0..target_len)
                .map(|i| ((0x10 + i * 0x11) & 0xFF) as u8)
                .collect()
        };

        let mut seg_bytes: Vec<Vec<u8>> = Vec::with_capacity(fields.len());
        let mut cmd_bytes_total = 0usize;
        let mut body_total = 0usize;

        for field in fields {
            let seg = if field.kind == "data" {
                sample_payload.clone()
            } else {
                let sz = field.size.max(1) as usize;
                if field.kind == "length" {
                    vec![0u8; sz]
                } else if field.kind == "cmd" {
                    cmd_bytes_total += sz;
                    if let Some(ov) = cmd_override
                        && !ov.is_empty()
                    {
                        let mut buf = vec![0u8; sz];
                        let n = ov.len().min(sz);
                        buf[..n].copy_from_slice(&ov[..n]);
                        buf
                    } else if !field.match_hex.trim().is_empty()
                        && let Some(cm) = hex::try_parse(Some(&field.match_hex))
                        && !cm.is_empty()
                    {
                        let mut buf = vec![0u8; sz];
                        let n = cm.len().min(sz);
                        buf[..n].copy_from_slice(&cm[..n]);
                        buf
                    } else {
                        encode_unsigned_int(0x03, sz, template.default_big_endian)
                    }
                } else {
                    let mut buf = vec![0u8; sz];
                    if !field.match_hex.trim().is_empty()
                        && let Some(mb) = hex::try_parse(Some(&field.match_hex))
                        && !mb.is_empty()
                    {
                        let n = mb.len().min(sz);
                        buf[..n].copy_from_slice(&mb[..n]);
                    } else if field.kind == "addr" {
                        buf[0] = 0x01;
                    }
                    buf
                }
            };
            body_total += seg.len();
            seg_bytes.push(seg);
        }

        let full_total = hb.len() + body_total + ck_size + fb.len();

        for (i, field) in fields.iter().enumerate() {
            if field.kind != "length" {
                continue;
            }
            let sz = field.size.max(1) as usize;
            let scope_len = match normalize_length_scope(&field.length_scope) {
                "total" => full_total as i64,
                "cmdAndPayload" => (cmd_bytes_total + sample_payload.len()) as i64,
                _ => sample_payload.len() as i64,
            };
            let raw_val = (scope_len - i64::from(field.length_offset)).max(0);
            seg_bytes[i] = encode_unsigned_int(raw_val, sz, field.big_endian);
        }

        let mut frame = vec![0u8; full_total];
        let mut cursor = 0usize;
        frame[cursor..cursor + hb.len()].copy_from_slice(&hb);
        cursor += hb.len();

        let mut payload_offset_in_body = 0usize;
        for (i, seg) in seg_bytes.iter().enumerate() {
            if fields[i].kind == "data" {
                payload_offset_in_body = cursor;
            }
            frame[cursor..cursor + seg.len()].copy_from_slice(seg);
            cursor += seg.len();
        }

        if ck_size > 0 {
            let ck_input = get_checksum_input(
                template,
                &frame,
                hb.len(),
                ck_size,
                fb.len(),
                payload_offset_in_body,
                sample_payload.len(),
            );
            let ck = compute_wire_checksum(template, ck_input);
            frame[cursor..cursor + ck.len()].copy_from_slice(&ck);
            cursor += ck.len();
        }

        if !fb.is_empty() {
            frame[cursor..cursor + fb.len()].copy_from_slice(&fb);
        }

        hex::encode(&frame)
    }
}

fn fail(
    error: &str,
    raw_bytes: Vec<u8>,
    segments: Vec<FrameTestSegment>,
    sub_fields: Vec<DecodedSubField>,
) -> FrameTestResult {
    let total_bytes = raw_bytes.len();
    FrameTestResult {
        ok: false,
        summary: error.to_owned(),
        error: error.to_owned(),
        total_bytes,
        raw_bytes,
        expected_checksum_hex: String::new(),
        actual_checksum_hex: String::new(),
        checksum_ok: None,
        segments,
        sub_fields,
    }
}

fn decode_numeric_raw(data_type: &str, span: &[u8], big_endian: bool) -> f64 {
    match data_type {
        "u8" => f64::from(span[0]),
        "i8" => f64::from(span[0] as i8),
        "u16" => {
            let arr = [span[0], span[1]];
            f64::from(if big_endian {
                u16::from_be_bytes(arr)
            } else {
                u16::from_le_bytes(arr)
            })
        }
        "i16" => {
            let arr = [span[0], span[1]];
            f64::from(if big_endian {
                i16::from_be_bytes(arr)
            } else {
                i16::from_le_bytes(arr)
            })
        }
        "u32" => {
            let arr = [span[0], span[1], span[2], span[3]];
            f64::from(if big_endian {
                u32::from_be_bytes(arr)
            } else {
                u32::from_le_bytes(arr)
            })
        }
        "i32" => {
            let arr = [span[0], span[1], span[2], span[3]];
            f64::from(if big_endian {
                i32::from_be_bytes(arr)
            } else {
                i32::from_le_bytes(arr)
            })
        }
        "f32" => {
            let arr = [span[0], span[1], span[2], span[3]];
            f64::from(if big_endian {
                f32::from_be_bytes(arr)
            } else {
                f32::from_le_bytes(arr)
            })
        }
        _ => 0.0,
    }
}

fn read_unsigned_int(bytes: &[u8], big_endian: bool) -> i64 {
    let mut v = 0i64;
    if big_endian {
        for &b in bytes {
            v = (v << 8) | i64::from(b);
        }
    } else {
        for (i, &b) in bytes.iter().enumerate() {
            v |= i64::from(b) << (8 * i);
        }
    }
    v
}

fn encode_unsigned_int(mut value: i64, size: usize, big_endian: bool) -> Vec<u8> {
    let mut buf = vec![0u8; size];
    if big_endian {
        for i in (0..size).rev() {
            buf[i] = (value & 0xFF) as u8;
            value >>= 8;
        }
    } else {
        for slot in &mut buf {
            *slot = (value & 0xFF) as u8;
            value >>= 8;
        }
    }
    buf
}

fn format_numeric_value(val: f64, data_type: &str, scale: f64) -> String {
    if !val.is_finite() {
        return format!("{val}");
    }
    if data_type == "f32" {
        return format_g(val, 6);
    }
    let decimals = infer_scale_decimals(scale);
    if decimals == 0 && (val - val.round()).abs() < 1e-9 {
        let rounded = val.round();
        let rounded = if rounded == 0.0 { 0.0 } else { rounded };
        return format!("{rounded:.0}");
    }
    let d = decimals.clamp(1, 8);
    format!("{val:.d$}")
}

/// Format float similar to .NET `"G{sig}"` invariant culture.
pub(crate) fn format_g(val: f64, sig: usize) -> String {
    if val == 0.0 {
        return "0".to_owned();
    }
    if !val.is_finite() {
        return format!("{val}");
    }
    let abs = val.abs();
    let exp = abs.log10().floor() as i32;
    if exp >= -4 && exp < sig as i32 {
        let dec = ((sig as i32) - 1 - exp).max(0) as usize;
        let s = format!("{val:.dec$}");
        trim_trailing_zeros_decimal(&s)
    } else {
        let dec = sig.saturating_sub(1);
        let s = format!("{val:.dec$e}");
        if let Some((mantissa, exponent)) = s.split_once('e') {
            let trimmed = trim_trailing_zeros_decimal(mantissa);
            let exp_num: i32 = exponent.parse().unwrap_or(0);
            if exp_num >= 0 {
                format!("{trimmed}E+{exp_num:02}")
            } else {
                format!("{trimmed}E-{:02}", exp_num.unsigned_abs())
            }
        } else {
            s
        }
    }
}

fn trim_trailing_zeros_decimal(s: &str) -> String {
    if !s.contains('.') {
        return s.to_owned();
    }
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn infer_scale_decimals(scale: f64) -> usize {
    if scale == 1.0 {
        return 0;
    }
    if scale == 0.1 || scale == 0.5 {
        return 1;
    }
    if scale == 0.01 || scale == 0.25 {
        return 2;
    }
    if scale == 0.001 || scale == 0.125 {
        return 3;
    }
    if scale == 0.0001 {
        return 4;
    }
    let s = format_g(scale, 15);
    if let Some((mantissa, exp_str)) = s.split_once(['E', 'e']) {
        let mantissa_dec = mantissa
            .find('.')
            .map_or(0, |dot| mantissa.len() - dot - 1);
        if let Ok(exp) = exp_str.parse::<i32>()
            && exp < 0
        {
            return (mantissa_dec as i32 - exp).min(6).max(0) as usize;
        }
        return 0;
    }
    s.find('.')
        .map_or(0, |dot| (s.len() - dot - 1).min(6))
}

fn format_ascii_display(data: &[u8]) -> String {
    let mut sb = String::with_capacity(data.len());
    for &b in data {
        if (0x20..0x7F).contains(&b) {
            sb.push(b as char);
        } else if b == 0x0D {
            sb.push_str(r"\r");
        } else if b == 0x0A {
            sb.push_str(r"\n");
        } else if b == 0x09 {
            sb.push_str(r"\t");
        } else {
            sb.push('.');
        }
    }
    sb
}

fn field_short_name(f: &FrameField) -> &str {
    match f.kind.as_str() {
        "addr" => "地址 Addr",
        "cmd" => "命令 Cmd",
        "fixed" => "固定域 Fixed",
        "length" => "长度 Len",
        "data" => "载荷 Data",
        other => other,
    }
}

fn checksum_short_name(checksum: &str) -> &str {
    match checksum {
        "xor" => "XOR8",
        "sum8" => "Sum8",
        "crc8" => "CRC8",
        "crc16Modbus" => "CRC16-Modbus",
        "crc16Ccitt" => "CRC16-CCITT",
        "crc32" => "CRC32",
        other => other,
    }
}
