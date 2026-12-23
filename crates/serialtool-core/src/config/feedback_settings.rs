//! `Config/feedback_settings.json` (`PascalCase` object, all 4 fields) — diagnostic log & feedback prefs.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::serde_helpers::null_to_true;

pub const FEEDBACK_SETTINGS_FILE_NAME: &str = "feedback_settings.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct FeedbackSettingsData {
    pub last_acknowledged_crash_utc: Option<String>,
    #[serde(deserialize_with = "null_to_true")]
    pub prefer_redact_privacy: bool,
    pub submission_endpoint_url: Option<String>,
    pub submission_app_key: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for FeedbackSettingsData {
    fn default() -> Self {
        Self {
            last_acknowledged_crash_utc: None,
            prefer_redact_privacy: true,
            submission_endpoint_url: None,
            submission_app_key: None,
            extra: BTreeMap::new(),
        }
    }
}

impl FeedbackSettingsData {
    #[must_use]
    pub fn normalized(&self) -> Self {
        Self {
            last_acknowledged_crash_utc: self
                .last_acknowledged_crash_utc
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
            prefer_redact_privacy: self.prefer_redact_privacy,
            submission_endpoint_url: self
                .submission_endpoint_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
            submission_app_key: self
                .submission_app_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
            extra: self.extra.clone(),
        }
    }

    pub fn from_json_str(json: &str) -> Result<Self, String> {
        let parsed: Option<Self> = serde_json::from_str(json)
            .map_err(|e| format!("feedback_settings.json 解析失败: {e}"))?;
        let data = parsed.ok_or_else(|| "feedback_settings.json 根对象为 null".to_string())?;
        Ok(data.normalized())
    }

    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&self.normalized())
            .map_err(|e| format!("feedback_settings.json 序列化失败: {e}"))
    }
}
