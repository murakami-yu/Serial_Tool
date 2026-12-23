//! Complete 11 `Config/*.json` v1.8.5-compatible schemas + update binary verification primitives.

pub mod auto_reply;
pub mod feedback_settings;
pub mod field_plots;
pub mod frame_templates;
pub mod known_hosts;
pub mod rtt_last;
pub mod send_frames;
pub mod serde_helpers;
pub mod terminal_sessions;
pub mod tools_settings;
pub mod ui_settings;
pub mod update_settings;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use auto_reply::{
    AUTO_REPLY_FILE_NAME, AutoReplyDto, default_auto_replies, load_auto_replies_from_str,
    save_auto_replies_to_string,
};
pub use feedback_settings::{FEEDBACK_SETTINGS_FILE_NAME, FeedbackSettingsData};
pub use field_plots::{
    DEFAULT_PLOT_PALETTE, FIELD_PLOTS_FILE_NAME, FieldPlotDto, default_field_plots,
    load_field_plots_from_str, save_field_plots_to_string,
};
pub use frame_templates::{
    FRAME_TEMPLATES_FILE_NAME, FrameTemplatesLoadResult, load_frame_templates_from_str,
    save_frame_templates_to_string,
};
pub use known_hosts::{
    KNOWN_HOSTS_FILE_NAME, KnownHostEntry, KnownHostResult, KnownHostsTable,
    load_known_hosts_from_str, save_known_hosts_to_string,
};
pub use rtt_last::{
    RTT_LAST_FILE_NAME, RttLastUsedDto, load_rtt_last_from_str, save_rtt_last_to_string,
};
pub use send_frames::{
    DEFAULT_SEND_FRAME_COUNT, SEND_FRAMES_FILE_NAME, SendFrameDto, default_send_frames,
    load_send_frames_from_str, save_send_frames_to_string,
};
pub use terminal_sessions::{
    SavedSessionDto, TERMINAL_SESSIONS_FILE_NAME, load_terminal_sessions_from_str,
    save_terminal_sessions_to_string,
};
pub use tools_settings::{TOOLS_SETTINGS_FILE_NAME, ToolsSettingsDto};
pub use ui_settings::{
    DEFAULT_SIDEBAR_CARDS, MAX_CUSTOM_BAUD, MAX_SEND_HISTORY, MIN_CUSTOM_BAUD, SendHistoryEntry,
    UI_SETTINGS_FILE_NAME, UiSettingsFile, is_valid_color_hex,
};
pub use update_settings::{
    MAX_CACHED_JSON_BYTES, UPDATE_SETTINGS_FILE_NAME, UpdateSettingsData, UpdateSourceMode,
};

/// Official mirror `manifest.json` (`schemaVersion: 1`, `camelCase`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorManifest {
    pub schema_version: u32,
    pub app_name: String,
    pub version: String,
    pub tag_name: String,
    pub title: String,
    pub channel: String,
    pub prerelease: bool,
    pub published_at: String,
    pub release_notes: String,
    pub html_url: String,
    pub packages: Vec<MirrorPackage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorPackage {
    pub rid: String,
    pub asset_name: String,
    pub url: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub self_contained: bool,
}

/// Compute lowercase hex SHA-256 digest of a byte slice.
#[must_use]
pub fn sha256_hex_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeValidationResult {
    ValidAmd64Pe32Plus,
    InvalidDosHeader,
    InvalidPeOffset,
    InvalidPeSignature,
    UnsupportedMachine(u16),
    NotPe32Plus(u16),
}

/// Strictly validate Windows PE64 (AMD64 + PE32+ optional header magic `0x020B`).
#[must_use]
pub fn validate_pe64_header(header: &[u8]) -> PeValidationResult {
    if header.len() < 128 || header[0] != b'M' || header[1] != b'Z' {
        return PeValidationResult::InvalidDosHeader;
    }
    let pe_offset =
        u32::from_le_bytes([header[0x3C], header[0x3D], header[0x3E], header[0x3F]]) as usize;
    if pe_offset < 0x40 || pe_offset.saturating_add(26) > header.len() {
        return PeValidationResult::InvalidPeOffset;
    }
    if &header[pe_offset..pe_offset + 4] != b"PE\0\0" {
        return PeValidationResult::InvalidPeSignature;
    }
    let machine = u16::from_le_bytes([header[pe_offset + 4], header[pe_offset + 5]]);
    if machine != 0x8664 {
        return PeValidationResult::UnsupportedMachine(machine);
    }
    let opt_magic = u16::from_le_bytes([header[pe_offset + 24], header[pe_offset + 25]]);
    if opt_magic != 0x020B {
        return PeValidationResult::NotPe32Plus(opt_magic);
    }
    PeValidationResult::ValidAmd64Pe32Plus
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pe64_validator_rejects_html_portal_and_accepts_synthetic_pe64() {
        let html = b"<!DOCTYPE html><html><body>Captive Portal Login</body></html>";
        assert_eq!(
            validate_pe64_header(html),
            PeValidationResult::InvalidDosHeader
        );

        let mut pe = vec![0u8; 256];
        pe[0] = b'M';
        pe[1] = b'Z';
        pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        pe[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
        pe[0x98..0x9A].copy_from_slice(&0x020Bu16.to_le_bytes());
        assert_eq!(
            validate_pe64_header(&pe),
            PeValidationResult::ValidAmd64Pe32Plus
        );
    }
}
