//! Online update candidate selection, target executable filename strategy, and Windows PE header validation.
//!
//! 1:1 port of `SerialTool.Core/Updating/UpdatePlanResolver.cs`.

use crate::updating::github::{
    DEFAULT_RELEASE_ASSET_NAME, ReleaseCandidate, ends_with_ignore_ascii_case,
};
use crate::updating::semver::AppSemVer;

pub struct UpdatePlanResolver;

impl UpdatePlanResolver {
    /// Choose the highest available update strictly newer than `current_version`,
    /// preserving earlier candidates (e.g., Official Mirror) on equal versions.
    #[must_use]
    pub fn select_available_update<'a>(
        current_version: &AppSemVer,
        candidates: &'a [ReleaseCandidate],
        include_prerelease: bool,
        skipped_version: Option<&str>,
        ignore_skipped_version: bool,
    ) -> Option<&'a ReleaseCandidate> {
        let skipped_sem_ver = if !ignore_skipped_version {
            AppSemVer::try_parse(skipped_version)
        } else {
            None
        };

        let mut best: Option<&ReleaseCandidate> = None;
        for c in candidates {
            if !include_prerelease && c.is_prerelease {
                continue;
            }
            if &c.version <= current_version {
                continue;
            }
            if skipped_sem_ver.as_ref().is_some_and(|sv| sv == &c.version) {
                continue;
            }
            if best.is_none_or(|b| c.version > b.version) {
                best = Some(c);
            }
        }
        best
    }

    /// Check whether `file_name` matches legacy versioned package naming (`SerialTool_v1.7.0_win-x64.exe`).
    #[must_use]
    pub fn is_versioned_package_file_name(file_name: Option<&str>) -> bool {
        let Some(raw) = file_name else {
            return false;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return false;
        }
        let name = extract_basename(trimmed);
        if !ends_with_ignore_ascii_case(name, ".exe") {
            return false;
        }
        let stem = &name[..name.len() - 4];
        let rest = if stem.len() >= 12 && stem[..12].eq_ignore_ascii_case("SerialTool_v") {
            &stem[12..]
        } else if stem.len() >= 12 && stem[..12].eq_ignore_ascii_case("SerialTool-v") {
            &stem[12..]
        } else {
            return false;
        };
        rest.as_bytes().first().is_some_and(u8::is_ascii_digit)
    }

    /// Compute target executable filename after in-place update:
    /// - Fixed or user-customized names (`SerialTool.exe`, `Serial Tool.exe`, `串口调试助手.exe`) are preserved.
    /// - Legacy versioned package names (`SerialTool_v1.7.0_win-x64.exe`) migrate to `remote_asset_file_name` (or `SerialTool.exe`).
    #[must_use]
    pub fn resolve_target_executable_file_name(
        current_exe_path_or_name: &str,
        remote_asset_file_name: Option<&str>,
        _new_version: &AppSemVer,
    ) -> String {
        let current_name = sanitize_exe_file_name(current_exe_path_or_name, DEFAULT_RELEASE_ASSET_NAME);
        if !Self::is_versioned_package_file_name(Some(&current_name)) {
            return current_name;
        }
        match remote_asset_file_name {
            Some(r) if !r.trim().is_empty() => sanitize_exe_file_name(r, DEFAULT_RELEASE_ASSET_NAME),
            _ => DEFAULT_RELEASE_ASSET_NAME.to_owned(),
        }
    }

    /// Validate Windows PE executable header (AMD64 `0x8664`, ARM64 `0xAA64`, or I386 `0x014C`).
    #[must_use]
    pub fn is_valid_windows_executable_header(header_bytes: &[u8]) -> bool {
        if header_bytes.len() < 128 || header_bytes[0] != b'M' || header_bytes[1] != b'Z' {
            return false;
        }
        let pe_offset = i32::from_le_bytes([
            header_bytes[0x3C],
            header_bytes[0x3D],
            header_bytes[0x3E],
            header_bytes[0x3F],
        ]);
        if pe_offset < 0x40 || (pe_offset as usize) > header_bytes.len().saturating_sub(24) {
            return false;
        }
        let off = pe_offset as usize;
        if &header_bytes[off..off + 4] != b"PE\0\0" {
            return false;
        }
        let machine = u16::from_le_bytes([header_bytes[off + 4], header_bytes[off + 5]]);
        matches!(machine, 0x8664 | 0xAA64 | 0x014C)
    }
}

fn extract_basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn sanitize_exe_file_name(raw_name: &str, fallback: &str) -> String {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return fallback.to_owned();
    }
    let file_name = extract_basename(trimmed);
    if file_name.is_empty()
        || file_name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        || file_name.bytes().any(|b| b < 0x20)
        || !ends_with_ignore_ascii_case(file_name, ".exe")
        || file_name.eq_ignore_ascii_case(".exe")
    {
        return fallback.to_owned();
    }
    file_name.to_owned()
}
