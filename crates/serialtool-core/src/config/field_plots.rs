//! `Config/field_plots.json` (`PascalCase` write, accepting `camelCase` aliases on read).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::serde_helpers::{clean_argb_hex, null_to_default, null_to_one_f64, null_to_true};

pub const FIELD_PLOTS_FILE_NAME: &str = "field_plots.json";

/// Default curve palette matching `FieldPlotViewModel.DefaultPalette`.
pub const DEFAULT_PLOT_PALETTE: &[&str] = &[
    "#007AFF", "#34C759", "#FF9500", "#AF52DE", "#FF2D55", "#00A6D6", "#FF3B30", "#5856D6",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct FieldPlotDto {
    #[serde(alias = "enabled", deserialize_with = "null_to_true")]
    pub enabled: bool,
    #[serde(alias = "name", deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(alias = "template", deserialize_with = "null_to_default")]
    pub template: String,
    #[serde(alias = "commandHex", deserialize_with = "null_to_default")]
    pub command_hex: String,
    #[serde(alias = "offset", deserialize_with = "null_to_default")]
    pub offset: i32,
    #[serde(alias = "width", deserialize_with = "null_to_default")]
    pub width: i32,
    #[serde(alias = "bigEndian", deserialize_with = "null_to_default")]
    pub big_endian: bool,
    #[serde(alias = "signed", deserialize_with = "null_to_default")]
    pub signed: bool,
    #[serde(alias = "scale", deserialize_with = "null_to_one_f64")]
    pub scale: f64,
    #[serde(alias = "unit", deserialize_with = "null_to_default")]
    pub unit: String,
    #[serde(alias = "colorHex")]
    pub color_hex: Option<String>,
    #[serde(alias = "isFloat", deserialize_with = "null_to_default")]
    pub is_float: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for FieldPlotDto {
    fn default() -> Self {
        Self {
            enabled: true,
            name: String::new(),
            template: String::new(),
            command_hex: String::new(),
            offset: 0,
            width: 2,
            big_endian: true,
            signed: false,
            scale: 1.0,
            unit: String::new(),
            color_hex: None,
            is_float: false,
            extra: BTreeMap::new(),
        }
    }
}

impl FieldPlotDto {
    #[must_use]
    pub fn normalized(&self, index: usize) -> Self {
        let mut out = self.clone();
        if out.name.trim().is_empty() {
            out.name = format!("curve{}", index + 1);
        }
        out.color_hex = Some(
            clean_argb_hex(out.color_hex.as_deref()).unwrap_or_else(|| {
                DEFAULT_PLOT_PALETTE[index % DEFAULT_PLOT_PALETTE.len()].to_string()
            }),
        );
        out.offset = out.offset.max(0);
        if out.is_float {
            out.width = 4;
            out.signed = false;
        } else if !matches!(out.width, 1 | 2 | 4) {
            out.width = 2;
        }
        if !out.scale.is_finite() || out.scale == 0.0 {
            out.scale = 1.0;
        }
        out
    }
}

/// Default sample curve matching `MainViewModel.LoadPlots`.
#[must_use]
pub fn default_field_plots() -> Vec<FieldPlotDto> {
    vec![FieldPlotDto {
        enabled: true,
        name: "temp".to_string(),
        template: "AA55 传感器遥测帧".to_string(),
        command_hex: "81".to_string(),
        offset: 0,
        width: 2,
        big_endian: true,
        signed: true,
        scale: 0.01,
        unit: "°C".to_string(),
        color_hex: Some(DEFAULT_PLOT_PALETTE[0].to_string()),
        is_float: false,
        extra: BTreeMap::new(),
    }]
}

pub fn load_field_plots_from_str(json: &str) -> Result<Vec<FieldPlotDto>, String> {
    let parsed: Option<Vec<FieldPlotDto>> =
        serde_json::from_str(json).map_err(|e| format!("field_plots.json 解析失败: {e}"))?;
    let list = parsed.ok_or_else(|| "field_plots.json 根对象为 null".to_string())?;
    if list.is_empty() {
        return Ok(default_field_plots());
    }
    Ok(list
        .iter()
        .enumerate()
        .map(|(i, p)| p.normalized(i))
        .collect())
}

pub fn save_field_plots_to_string(plots: &[FieldPlotDto]) -> Result<String, String> {
    serde_json::to_string_pretty(plots).map_err(|e| format!("field_plots.json 序列化失败: {e}"))
}
