//! `Config/send_frames.json` (`PascalCase` array) — multi-frame quick send presets.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::serde_helpers::{null_to_1000_i32, null_to_default, null_to_true};

pub const SEND_FRAMES_FILE_NAME: &str = "send_frames.json";
pub const DEFAULT_SEND_FRAME_COUNT: usize = 8;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SendFrameDto {
    #[serde(deserialize_with = "null_to_default")]
    pub content: String,
    #[serde(deserialize_with = "null_to_default")]
    pub note: String,
    #[serde(deserialize_with = "null_to_true")]
    pub is_hex: bool,
    #[serde(deserialize_with = "null_to_1000_i32")]
    pub period_ms: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub is_cyclic: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for SendFrameDto {
    fn default() -> Self {
        Self {
            content: String::new(),
            note: String::new(),
            is_hex: true,
            period_ms: 1000,
            is_cyclic: false,
            extra: BTreeMap::new(),
        }
    }
}

impl SendFrameDto {
    #[must_use]
    pub fn normalized(&self) -> Self {
        let mut out = self.clone();
        if out.period_ms <= 0 {
            out.period_ms = 1000;
        }
        out
    }
}

/// Default 8 empty HEX frames matching `MainViewModel.LoadFrames`.
#[must_use]
pub fn default_send_frames() -> Vec<SendFrameDto> {
    (0..DEFAULT_SEND_FRAME_COUNT)
        .map(|_| SendFrameDto::default())
        .collect()
}

pub fn load_send_frames_from_str(json: &str) -> Result<Vec<SendFrameDto>, String> {
    let parsed: Option<Vec<SendFrameDto>> =
        serde_json::from_str(json).map_err(|e| format!("send_frames.json 解析失败: {e}"))?;
    let list = parsed.ok_or_else(|| "send_frames.json 根对象为 null".to_string())?;
    if list.is_empty() {
        return Ok(default_send_frames());
    }
    Ok(list.iter().map(SendFrameDto::normalized).collect())
}

pub fn save_send_frames_to_string(frames: &[SendFrameDto]) -> Result<String, String> {
    serde_json::to_string_pretty(frames).map_err(|e| format!("send_frames.json 序列化失败: {e}"))
}
