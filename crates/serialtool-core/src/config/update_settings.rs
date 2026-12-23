//! `Config/update_settings.json` (`PascalCase` object, all 12 fields) — self-update preferences
//! and HTTP ETag/304 metadata cache (256 KiB cap).

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use super::serde_helpers::{null_to_default, null_to_true};

pub const UPDATE_SETTINGS_FILE_NAME: &str = "update_settings.json";
pub const MAX_CACHED_JSON_BYTES: usize = 262_144;

/// Update download source strategy matching `Config/update_settings.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UpdateSourceMode {
    #[default]
    Auto,
    OfficialMirror,
    GitHub,
}

fn deserialize_source_mode_tolerant<'de, D>(deserializer: D) -> Result<UpdateSourceMode, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(v) = val else {
        return Ok(UpdateSourceMode::Auto);
    };
    match v {
        serde_json::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "officialmirror" => Ok(UpdateSourceMode::OfficialMirror),
            "github" => Ok(UpdateSourceMode::GitHub),
            _ => Ok(UpdateSourceMode::Auto),
        },
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(1) => Ok(UpdateSourceMode::OfficialMirror),
            Some(2) => Ok(UpdateSourceMode::GitHub),
            _ => Ok(UpdateSourceMode::Auto),
        },
        _ => Ok(UpdateSourceMode::Auto),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UpdateSettingsData {
    #[serde(deserialize_with = "null_to_true")]
    pub auto_check_on_startup: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub auto_download_in_background: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub include_prerelease: bool,
    #[serde(deserialize_with = "deserialize_source_mode_tolerant")]
    pub source_mode: UpdateSourceMode,
    #[serde(deserialize_with = "null_to_default")]
    pub skipped_version: String,
    pub last_checked_utc: Option<String>,
    #[serde(rename = "StableETag", deserialize_with = "null_to_default")]
    pub stable_etag: String,
    #[serde(rename = "PreviewETag", deserialize_with = "null_to_default")]
    pub preview_etag: String,
    #[serde(deserialize_with = "null_to_default")]
    pub cached_stable_json: String,
    #[serde(deserialize_with = "null_to_default")]
    pub cached_preview_json: String,
    #[serde(rename = "MirrorETag", deserialize_with = "null_to_default")]
    pub mirror_etag: String,
    #[serde(deserialize_with = "null_to_default")]
    pub cached_mirror_json: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for UpdateSettingsData {
    fn default() -> Self {
        Self {
            auto_check_on_startup: true,
            auto_download_in_background: false,
            include_prerelease: false,
            source_mode: UpdateSourceMode::Auto,
            skipped_version: String::new(),
            last_checked_utc: None,
            stable_etag: String::new(),
            preview_etag: String::new(),
            cached_stable_json: String::new(),
            cached_preview_json: String::new(),
            mirror_etag: String::new(),
            cached_mirror_json: String::new(),
            extra: BTreeMap::new(),
        }
    }
}

impl UpdateSettingsData {
    #[must_use]
    pub fn normalized(&self) -> Self {
        let mut out = self.clone();
        out.skipped_version = out.skipped_version.trim().to_string();
        if out.cached_stable_json.len() > MAX_CACHED_JSON_BYTES {
            out.cached_stable_json.clear();
        }
        if out.cached_preview_json.len() > MAX_CACHED_JSON_BYTES {
            out.cached_preview_json.clear();
        }
        if out.cached_mirror_json.len() > MAX_CACHED_JSON_BYTES {
            out.cached_mirror_json.clear();
        }
        out
    }

    pub fn from_json_str(json: &str) -> Result<Self, String> {
        let parsed: Option<Self> =
            serde_json::from_str(json).map_err(|e| format!("update_settings.json 解析失败: {e}"))?;
        let data = parsed.ok_or_else(|| "update_settings.json 根对象为 null".to_string())?;
        Ok(data.normalized())
    }

    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&self.normalized())
            .map_err(|e| format!("update_settings.json 序列化失败: {e}"))
    }
}
