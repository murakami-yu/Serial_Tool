//! `Config/rtt_last.json` (`PascalCase` object) — J-Link RTT last-used probe & target memory.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::serde_helpers::null_to_default;

pub const RTT_LAST_FILE_NAME: &str = "rtt_last.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct RttLastUsedDto {
    #[serde(deserialize_with = "null_to_default")]
    pub device: String,
    #[serde(deserialize_with = "null_to_default")]
    pub speed_khz: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub iface: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub channel: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub reset: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub sn: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for RttLastUsedDto {
    fn default() -> Self {
        Self {
            device: String::new(),
            speed_khz: 4000,
            iface: 0,
            channel: 0,
            reset: false,
            sn: String::new(),
            extra: BTreeMap::new(),
        }
    }
}

impl RttLastUsedDto {
    #[must_use]
    pub fn normalized(&self) -> Self {
        let mut out = self.clone();
        out.device = out.device.trim().to_string();
        out.sn = out.sn.trim().to_string();
        if out.speed_khz <= 0 {
            out.speed_khz = 4000;
        } else {
            out.speed_khz = out.speed_khz.clamp(1, 50_000);
        }
        out.iface = out.iface.clamp(0, 1);
        out.channel = out.channel.clamp(0, 15);
        out
    }
}

pub fn load_rtt_last_from_str(json: &str) -> Result<Option<RttLastUsedDto>, String> {
    let parsed: Option<RttLastUsedDto> =
        serde_json::from_str(json).map_err(|e| format!("rtt_last.json 解析失败: {e}"))?;
    Ok(parsed.map(|v| v.normalized()))
}

pub fn save_rtt_last_to_string(value: &RttLastUsedDto) -> Result<String, String> {
    serde_json::to_string_pretty(&value.normalized())
        .map_err(|e| format!("rtt_last.json 序列化失败: {e}"))
}
