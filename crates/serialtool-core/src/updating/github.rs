//! GitHub Releases JSON parser, architecture-aware asset selector, and 302 redirect fallback.
//!
//! 1:1 port of `SerialTool.Core/Updating/GitHubReleaseModels.cs`.

use serde::{Deserialize, Serialize};
use url::Url;

use crate::updating::mirror::GITHUB_SOURCE_NAME;
use crate::updating::semver::AppSemVer;

/// Fixed official single-file release asset name (since v1.7.1).
pub const DEFAULT_RELEASE_ASSET_NAME: &str = "SerialTool.exe";

/// Target OS architecture for asset selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetArch {
    X64,
    Arm64,
    X86,
}

impl TargetArch {
    #[must_use]
    pub const fn current() -> Self {
        #[cfg(target_arch = "aarch64")]
        {
            Self::Arm64
        }
        #[cfg(target_arch = "x86")]
        {
            Self::X86
        }
        #[cfg(not(any(target_arch = "aarch64", target_arch = "x86")))]
        {
            Self::X64
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitHubReleaseDto {
    pub tag_name: Option<String>,
    pub name: Option<String>,
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    pub html_url: Option<String>,
    pub published_at: Option<String>,
    pub assets: Option<Vec<GitHubReleaseAssetDto>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitHubReleaseAssetDto {
    pub name: Option<String>,
    #[serde(default)]
    pub size: i64,
    pub browser_download_url: Option<String>,
    pub content_type: Option<String>,
    pub digest: Option<String>,
}

/// Normalized installable release candidate (shared by GitHub and Official Mirror).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseCandidate {
    pub version: AppSemVer,
    pub tag_name: String,
    pub title: String,
    pub release_notes: String,
    pub is_prerelease: bool,
    pub published_at: Option<String>,
    pub html_url: String,
    pub asset_name: String,
    pub asset_size: u64,
    pub download_url: String,
    pub sha256_hex: Option<String>,
    pub is_fallback_redirect: bool,
    pub source_name: String,
}

pub struct GitHubReleaseParser;

impl GitHubReleaseParser {
    /// Extract lowercase 64-hex SHA-256 from optional `"sha256:<hex>"` or raw 64-hex string.
    #[must_use]
    pub fn try_extract_sha256_hex(digest: Option<&str>) -> Option<String> {
        let mut s = digest?.trim();
        if s.len() >= 7 && s[..7].eq_ignore_ascii_case("sha256:") {
            s = s[7..].trim();
        }
        if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(s.to_ascii_lowercase())
    }

    /// Parse a single GitHub Release JSON (`/releases/latest`).
    #[must_use]
    pub fn try_parse_single_release_json(json: &str, os_arch: TargetArch) -> Option<ReleaseCandidate> {
        Self::try_parse_single_release_json_with_loopback(json, os_arch, false)
    }

    /// Parse a single GitHub Release JSON, optionally allowing loopback download URLs for `--test-update-api`.
    #[must_use]
    pub fn try_parse_single_release_json_with_loopback(
        json: &str,
        os_arch: TargetArch,
        allow_loopback: bool,
    ) -> Option<ReleaseCandidate> {
        if json.trim().is_empty() {
            return None;
        }
        let dto: GitHubReleaseDto = serde_json::from_str(json).ok()?;
        Self::try_convert_release_with_loopback(&dto, os_arch, allow_loopback)
    }

    /// Parse a list of GitHub Releases JSON (`/releases?per_page=N`).
    #[must_use]
    pub fn parse_release_list_json(json: &str, os_arch: TargetArch) -> Vec<ReleaseCandidate> {
        Self::parse_release_list_json_with_loopback(json, os_arch, false)
    }

    /// Parse a list of GitHub Releases JSON, optionally allowing loopback download URLs for `--test-update-api`.
    #[must_use]
    pub fn parse_release_list_json_with_loopback(
        json: &str,
        os_arch: TargetArch,
        allow_loopback: bool,
    ) -> Vec<ReleaseCandidate> {
        if json.trim().is_empty() {
            return Vec::new();
        }
        let Ok(list) = serde_json::from_str::<Vec<GitHubReleaseDto>>(json) else {
            return Vec::new();
        };
        list.iter()
            .filter_map(|dto| Self::try_convert_release_with_loopback(dto, os_arch, allow_loopback))
            .collect()
    }

    #[must_use]
    pub fn try_convert_release(dto: &GitHubReleaseDto, os_arch: TargetArch) -> Option<ReleaseCandidate> {
        Self::try_convert_release_with_loopback(dto, os_arch, false)
    }

    #[must_use]
    pub fn try_convert_release_with_loopback(
        dto: &GitHubReleaseDto,
        os_arch: TargetArch,
        allow_loopback: bool,
    ) -> Option<ReleaseCandidate> {
        if dto.draft {
            return None;
        }
        let tag = dto.tag_name.as_deref()?.trim();
        if tag.is_empty() {
            return None;
        }
        let ver = AppSemVer::try_parse(Some(tag))?;

        let assets = dto.assets.as_deref()?;
        let asset = Self::select_best_exe_asset(assets, os_arch)?;
        let asset_name = asset.name.as_deref()?.trim();
        let download_url = asset.browser_download_url.as_deref()?.trim();
        if asset_name.is_empty() || download_url.is_empty() {
            return None;
        }
        let url_ok = Self::is_safe_https_github_url(Some(download_url))
            || (allow_loopback && is_loopback_http_url(download_url));
        if !url_ok {
            return None;
        }

        let sha256 = Self::try_extract_sha256_hex(asset.digest.as_deref());
        let html_url = match dto.html_url.as_deref().map(str::trim) {
            Some(u) if !u.is_empty() && Self::is_safe_https_github_url(Some(u)) => u.to_owned(),
            _ => format!(
                "https://github.com/murakami-yu/Serial_Tool/releases/tag/{}",
                percent_encode_component(tag)
            ),
        };

        let title = match dto.name.as_deref().map(str::trim) {
            Some(n) if !n.is_empty() => n.to_owned(),
            _ => format!("Serial Tool {}", ver.to_tag_string()),
        };

        Some(ReleaseCandidate {
            is_prerelease: dto.prerelease || ver.is_prerelease(),
            version: ver,
            tag_name: tag.to_owned(),
            title,
            release_notes: dto.body.as_deref().map(str::trim).unwrap_or("").to_owned(),
            published_at: dto.published_at.clone(),
            html_url,
            asset_name: asset_name.to_owned(),
            asset_size: asset.size.max(0) as u64,
            download_url: download_url.to_owned(),
            sha256_hex: sha256,
            is_fallback_redirect: false,
            source_name: GITHUB_SOURCE_NAME.to_owned(),
        })
    }

    /// Select the best `.exe` asset for `os_arch`.
    #[must_use]
    pub fn select_best_exe_asset(
        assets: &[GitHubReleaseAssetDto],
        os_arch: TargetArch,
    ) -> Option<&GitHubReleaseAssetDto> {
        let mut exact_match = None;
        let mut x64_fallback_for_arm = None;
        let mut generic_exe = None;

        for a in assets {
            let Some(name) = a.name.as_deref().map(str::trim) else {
                continue;
            };
            let Some(url) = a.browser_download_url.as_deref().map(str::trim) else {
                continue;
            };
            if name.is_empty() || url.is_empty() || !ends_with_ignore_ascii_case(name, ".exe") {
                continue;
            }

            let lower = name.to_ascii_lowercase();
            let has_arm64 = lower.contains("arm64");
            let has_x64 = lower.contains("x64");
            let has_x86 = lower.contains("x86") || lower.contains("win32");

            match os_arch {
                TargetArch::Arm64 => {
                    if has_arm64 {
                        exact_match.get_or_insert(a);
                    } else if has_x64 {
                        x64_fallback_for_arm.get_or_insert(a);
                    } else if !has_x86 {
                        generic_exe.get_or_insert(a);
                    }
                }
                TargetArch::X86 => {
                    if has_x86 {
                        exact_match.get_or_insert(a);
                    } else if !has_x64 && !has_arm64 {
                        generic_exe.get_or_insert(a);
                    }
                }
                TargetArch::X64 => {
                    if has_x64 && !has_arm64 {
                        exact_match.get_or_insert(a);
                    } else if !has_arm64 && !has_x86 {
                        generic_exe.get_or_insert(a);
                    }
                }
            }
        }

        exact_match.or(x64_fallback_for_arm).or(generic_exe)
    }

    /// Derive a stable release candidate from a GitHub `/releases/latest` 302 `Location` URL.
    #[must_use]
    pub fn try_create_from_latest_redirect_location(
        location: &str,
        repo_owner: &str,
        repo_name: &str,
        _os_arch: TargetArch,
    ) -> Option<ReleaseCandidate> {
        if repo_owner.trim().is_empty() || repo_name.trim().is_empty() {
            return None;
        }
        let path = if let Ok(u) = Url::parse(location) {
            u.path().to_owned()
        } else {
            location.to_owned()
        };
        let marker = "/releases/tag/";
        let lower = path.to_ascii_lowercase();
        let idx = lower.find(marker)?;
        let mut raw_tag = path[idx + marker.len()..].trim_matches('/');
        if let Some(q) = raw_tag.find(['?', '#']) {
            raw_tag = &raw_tag[..q];
        }
        let decoded_tag = percent_decode_str(raw_tag);
        let raw_tag = decoded_tag.trim();
        if raw_tag.is_empty() {
            return None;
        }
        let ver = AppSemVer::try_parse(Some(raw_tag))?;
        if ver.is_prerelease() {
            return None;
        }

        let escaped_tag = percent_encode_component(raw_tag);
        let asset_name = DEFAULT_RELEASE_ASSET_NAME;
        Some(ReleaseCandidate {
            title: format!("Serial Tool {}", ver.to_tag_string()),
            version: ver,
            tag_name: raw_tag.to_owned(),
            release_notes: "（当前网络出口触发 GitHub API 匿名限流，已通过官方版本重定向通道检测到新版；可点击右上角「GitHub 页面」查看详细更新说明。）".to_owned(),
            is_prerelease: false,
            published_at: None,
            html_url: format!("https://github.com/{repo_owner}/{repo_name}/releases/tag/{escaped_tag}"),
            asset_name: asset_name.to_owned(),
            asset_size: 0,
            download_url: format!(
                "https://github.com/{repo_owner}/{repo_name}/releases/download/{escaped_tag}/{}",
                percent_encode_component(asset_name)
            ),
            sha256_hex: None,
            is_fallback_redirect: true,
            source_name: GITHUB_SOURCE_NAME.to_owned(),
        })
    }

    #[must_use]
    pub fn is_safe_https_github_url(url: Option<&str>) -> bool {
        let Some(raw) = url else {
            return false;
        };
        let Ok(uri) = Url::parse(raw) else {
            return false;
        };
        if !uri.scheme().eq_ignore_ascii_case("https") {
            return false;
        }
        let Some(host) = uri.host_str() else {
            return false;
        };
        host.eq_ignore_ascii_case("github.com")
            || ends_with_ignore_ascii_case(host, ".github.com")
            || ends_with_ignore_ascii_case(host, ".githubusercontent.com")
    }
}

fn is_loopback_http_url(raw: &str) -> bool {
    let Ok(uri) = Url::parse(raw) else {
        return false;
    };
    if !matches!(uri.scheme(), "http" | "https") {
        return false;
    }
    match uri.host() {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

pub(crate) fn ends_with_ignore_ascii_case(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len() && s[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// RFC 3986 unreserved percent-encoding (matches .NET `Uri.EscapeDataString`).
#[must_use]
pub(crate) fn percent_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

pub(crate) fn percent_decode_str(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push(((h << 4) | l) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
