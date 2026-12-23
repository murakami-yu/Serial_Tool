//! `Config/auto_reply.json` (`PascalCase` write, accepting `camelCase` aliases on read).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::serde_helpers::null_to_default;

pub const AUTO_REPLY_FILE_NAME: &str = "auto_reply.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AutoReplyDto {
    #[serde(alias = "enabled", deserialize_with = "null_to_default")]
    pub enabled: bool,
    #[serde(alias = "name", deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(alias = "template", deserialize_with = "null_to_default")]
    pub template: String,
    #[serde(alias = "commandHex", deserialize_with = "null_to_default")]
    pub command_hex: String,
    #[serde(alias = "matchHex", deserialize_with = "null_to_default")]
    pub match_hex: String,
    #[serde(alias = "replyHex", deserialize_with = "null_to_default")]
    pub reply_hex: String,
    #[serde(alias = "delayMs", deserialize_with = "null_to_default")]
    pub delay_ms: i32,
    #[serde(alias = "once", deserialize_with = "null_to_default")]
    pub once: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for AutoReplyDto {
    fn default() -> Self {
        Self {
            enabled: false,
            name: String::new(),
            template: String::new(),
            command_hex: String::new(),
            match_hex: String::new(),
            reply_hex: String::new(),
            delay_ms: 0,
            once: false,
            extra: BTreeMap::new(),
        }
    }
}

impl AutoReplyDto {
    #[must_use]
    pub fn normalized(&self) -> Self {
        let mut out = self.clone();
        if out.name.trim().is_empty() {
            out.name = "reply".to_string();
        }
        out.delay_ms = out.delay_ms.max(0);
        out
    }
}

/// Default 2 disabled placeholder rules matching `MainViewModel.LoadReplies`.
#[must_use]
pub fn default_auto_replies() -> Vec<AutoReplyDto> {
    vec![
        AutoReplyDto {
            name: "reply1".to_string(),
            ..Default::default()
        },
        AutoReplyDto {
            name: "reply2".to_string(),
            ..Default::default()
        },
    ]
}

pub fn load_auto_replies_from_str(json: &str) -> Result<Vec<AutoReplyDto>, String> {
    let parsed: Option<Vec<AutoReplyDto>> =
        serde_json::from_str(json).map_err(|e| format!("auto_reply.json 解析失败: {e}"))?;
    let list = parsed.ok_or_else(|| "auto_reply.json 根对象为 null".to_string())?;
    if list.is_empty() {
        return Ok(default_auto_replies());
    }
    Ok(list.iter().map(AutoReplyDto::normalized).collect())
}

pub fn save_auto_replies_to_string(replies: &[AutoReplyDto]) -> Result<String, String> {
    serde_json::to_string_pretty(replies).map_err(|e| format!("auto_reply.json 序列化失败: {e}"))
}
