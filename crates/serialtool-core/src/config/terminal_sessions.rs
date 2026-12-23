//! `Config/terminal_sessions.json` (`PascalCase` array) — saved SSH/Telnet/RTT terminal sessions.
//! Passwords and private-key passphrases are NEVER persisted.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::serde_helpers::null_to_default;

pub const TERMINAL_SESSIONS_FILE_NAME: &str = "terminal_sessions.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SavedSessionDto {
    #[serde(deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(deserialize_with = "null_to_default")]
    pub kind: String,
    #[serde(deserialize_with = "null_to_default")]
    pub host: String,
    #[serde(deserialize_with = "null_to_default")]
    pub port: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub user: String,
    #[serde(deserialize_with = "null_to_default")]
    pub auth_index: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub key_path: String,
    #[serde(deserialize_with = "null_to_default")]
    pub notes: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for SavedSessionDto {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: "ssh".to_string(),
            host: String::new(),
            port: 22,
            user: String::new(),
            auth_index: 0,
            key_path: String::new(),
            notes: String::new(),
            extra: BTreeMap::new(),
        }
    }
}

impl SavedSessionDto {
    #[must_use]
    pub fn normalized(&self) -> Self {
        let mut out = self.clone();
        out.name = out.name.trim().to_string();
        out.host = out.host.trim().to_string();
        let kind_lower = out.kind.trim().to_ascii_lowercase();
        out.kind = match kind_lower.as_str() {
            "ssh" | "telnet" | "rtt" => kind_lower,
            _ => "ssh".to_string(),
        };
        if out.port <= 0 || out.port > 65535 {
            out.port = match out.kind.as_str() {
                "telnet" => 23,
                "rtt" => 4000,
                _ => 22,
            };
        }
        out.auth_index = out.auth_index.clamp(0, 1);
        // Defensive: never persist secret credential keys even if injected via unknown fields
        out.extra.retain(|k, _| {
            !k.eq_ignore_ascii_case("password") && !k.eq_ignore_ascii_case("passphrase")
        });
        out
    }
}

pub fn load_terminal_sessions_from_str(json: &str) -> Result<Vec<SavedSessionDto>, String> {
    let parsed: Option<Vec<SavedSessionDto>> =
        serde_json::from_str(json).map_err(|e| format!("terminal_sessions.json 解析失败: {e}"))?;
    let list = parsed.ok_or_else(|| "terminal_sessions.json 根对象为 null".to_string())?;
    Ok(list
        .into_iter()
        .filter(|s| !s.name.trim().is_empty() && !s.host.trim().is_empty())
        .map(|s| s.normalized())
        .collect())
}

pub fn save_terminal_sessions_to_string(sessions: &[SavedSessionDto]) -> Result<String, String> {
    let cleaned: Vec<SavedSessionDto> = sessions
        .iter()
        .filter(|s| !s.name.trim().is_empty() && !s.host.trim().is_empty())
        .map(SavedSessionDto::normalized)
        .collect();
    serde_json::to_string_pretty(&cleaned)
        .map_err(|e| format!("terminal_sessions.json 序列化失败: {e}"))
}
