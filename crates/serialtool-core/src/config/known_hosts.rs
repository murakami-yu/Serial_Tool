//! `Config/known_hosts.json` (`PascalCase` array) — SSH TOFU host-key fingerprint store.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::serde_helpers::null_to_default;

pub const KNOWN_HOSTS_FILE_NAME: &str = "known_hosts.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct KnownHostEntry {
    #[serde(deserialize_with = "null_to_default")]
    pub host: String,
    #[serde(deserialize_with = "null_to_default")]
    pub port: i32,
    #[serde(deserialize_with = "null_to_default")]
    pub algorithm: String,
    #[serde(deserialize_with = "null_to_default")]
    pub fingerprint_sha256: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for KnownHostEntry {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 22,
            algorithm: String::new(),
            fingerprint_sha256: String::new(),
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnownHostResult {
    Trusted,
    New,
    Changed,
}

/// Pure-logic TOFU table matching `SerialTool.Backends.Ssh.KnownHostsStore`.
#[derive(Debug, Clone, Default)]
pub struct KnownHostsTable {
    entries: Vec<KnownHostEntry>,
}

impl KnownHostsTable {
    #[must_use]
    pub fn from_entries(entries: Vec<KnownHostEntry>) -> Self {
        let filtered = entries
            .into_iter()
            .filter(|e| !e.host.trim().is_empty() && (1..=65535).contains(&e.port))
            .collect();
        Self { entries: filtered }
    }

    #[must_use]
    pub fn entries(&self) -> &[KnownHostEntry] {
        &self.entries
    }

    #[must_use]
    pub fn verify(&self, host: &str, port: i32, fingerprint_sha256: &str) -> KnownHostResult {
        for e in &self.entries {
            if !e.host.eq_ignore_ascii_case(host) || e.port != port {
                continue;
            }
            return if e.fingerprint_sha256 == fingerprint_sha256 {
                KnownHostResult::Trusted
            } else {
                KnownHostResult::Changed
            };
        }
        KnownHostResult::New
    }

    pub fn trust(&mut self, host: &str, port: i32, algorithm: &str, fingerprint_sha256: &str) {
        self.entries
            .retain(|e| !(e.host.eq_ignore_ascii_case(host) && e.port == port));
        self.entries.push(KnownHostEntry {
            host: host.to_string(),
            port,
            algorithm: algorithm.to_string(),
            fingerprint_sha256: fingerprint_sha256.to_string(),
            extra: BTreeMap::new(),
        });
    }

    pub fn remove(&mut self, host: &str, port: i32) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|e| !(e.host.eq_ignore_ascii_case(host) && e.port == port));
        self.entries.len() != before
    }
}

/// Parse `Config/known_hosts.json`. Note: callers MUST NOT auto-overwrite a corrupt file on disk
/// (matching `KnownHostsStore.cs`); only write on explicit `trust` / `remove`.
pub fn load_known_hosts_from_str(json: &str) -> Result<Vec<KnownHostEntry>, String> {
    let parsed: Option<Vec<KnownHostEntry>> =
        serde_json::from_str(json).map_err(|e| format!("known_hosts.json 解析失败: {e}"))?;
    let list = parsed.ok_or_else(|| "known_hosts.json 根对象为 null".to_string())?;
    Ok(list
        .into_iter()
        .filter(|e| !e.host.trim().is_empty() && (1..=65535).contains(&e.port))
        .collect())
}

pub fn save_known_hosts_to_string(entries: &[KnownHostEntry]) -> Result<String, String> {
    serde_json::to_string_pretty(entries).map_err(|e| format!("known_hosts.json 序列化失败: {e}"))
}
