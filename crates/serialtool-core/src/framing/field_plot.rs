//! Protocol frame field plot configuration and numeric/float evaluator.
//!
//! 1:1 port of `SerialTool.Core/Framing/FieldPlot.cs`.

use crate::framing::parser::ParsedFrame;
use crate::hex;

/// Field plot extraction configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldPlotConfig {
    pub name: String,
    pub enabled: bool,
    pub template: String,
    pub command_hex: String,
    pub offset: i32,
    pub width: i32,
    pub big_endian: bool,
    pub signed: bool,
    pub is_float: bool,
    pub scale: f64,
    pub unit: String,
}

impl Default for FieldPlotConfig {
    fn default() -> Self {
        Self {
            name: "curve1".to_owned(),
            enabled: true,
            template: String::new(),
            command_hex: String::new(),
            offset: 0,
            width: 2,
            big_endian: false,
            signed: false,
            is_float: false,
            scale: 1.0,
            unit: String::new(),
        }
    }
}

/// Pure-function evaluator extracting numeric series points from a [`ParsedFrame`].
pub struct FieldPlotEvaluator;

impl FieldPlotEvaluator {
    /// Evaluate `c` against `f`. Returns `None` on disabled, mismatch, out-of-range,
    /// invalid width, invalid command HEX, or non-finite float.
    #[must_use]
    pub fn evaluate(c: &FieldPlotConfig, f: &ParsedFrame) -> Option<f64> {
        if !c.enabled {
            return None;
        }
        if !c.template.is_empty() && c.template != f.template_name {
            return None;
        }

        if !c.command_hex.trim().is_empty() {
            let cmd = hex::try_parse(Some(&c.command_hex))?;
            if !cmd.is_empty() {
                if f.command_offset < 0 {
                    return None;
                }
                let cs = f.command_offset as usize;
                if cs.saturating_add(cmd.len()) > f.raw.len() {
                    return None;
                }
                if f.raw[cs..cs + cmd.len()] != *cmd {
                    return None;
                }
            }
        }

        if !matches!(c.width, 1 | 2 | 4) {
            return None;
        }
        if c.offset < 0 {
            return None;
        }
        let width = c.width as usize;
        let start = f.payload_offset.saturating_add(c.offset as usize);
        let payload_end = f.payload_offset.saturating_add(f.payload_length);
        if start.saturating_add(width) > payload_end || start.saturating_add(width) > f.raw.len() {
            return None;
        }

        if c.is_float {
            if width != 4 {
                return None;
            }
            let arr = [f.raw[start], f.raw[start + 1], f.raw[start + 2], f.raw[start + 3]];
            let fv = if c.big_endian {
                f32::from_be_bytes(arr)
            } else {
                f32::from_le_bytes(arr)
            };
            if !fv.is_finite() {
                return None;
            }
            let scaled = f64::from(fv) * c.scale;
            return scaled.is_finite().then_some(scaled);
        }

        let mut v: i64 = 0;
        if c.big_endian {
            for i in 0..width {
                v = (v << 8) | i64::from(f.raw[start + i]);
            }
        } else {
            for i in 0..width {
                v |= i64::from(f.raw[start + i]) << (8 * i);
            }
        }

        if c.signed {
            let bits = width * 8;
            if bits < 64 && (v & (1i64 << (bits - 1))) != 0 {
                v -= 1i64 << bits;
            }
        }
        Some((v as f64) * c.scale)
    }
}
