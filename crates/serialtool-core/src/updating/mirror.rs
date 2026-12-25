//! Official mirror (`app.cor2m4tes.com/serial-tool/manifest.json`) parser & URL trust checks.
//!
//! 1:1 port of `SerialTool.Core/Updating/MirrorManifestParser.cs`.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::updating::github::{
    GitHubReleaseParser, ReleaseCandidate, TargetArch, ends_with_ignore_ascii_case,
    percent_decode_str, percent_encode_component,
};
use crate::updating::semver::AppSemVer;

pub const DEFAULT_MIRROR_MANIFEST_URL: &str = "https://app.cor2m4tes.com/serial-tool/manifest.json";
pub const DEFAULT_MIRROR_HOST: &str = "app.cor2m4tes.com";
pub const MIRROR_SOURCE_NAME: &str = "官方镜像";
pub const GITHUB_SOURCE_NAME: &str = "GitHub Releases";

/// Online update source strategy (`PascalCase` JSON strings in `update_settings.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UpdateSourceMode {
    #[default]
    Auto,
    OfficialMirror,
    GitHub,
}

impl UpdateSourceMode {
    #[must_use]
    pub fn from_str_tolerant(s: &str) -> Self {
        match s.trim() {
            "OfficialMirror" => Self::OfficialMirror,
            "GitHub" => Self::GitHub,
            "Auto" => Self::Auto,
            other if other.eq_ignore_ascii_case("officialmirror") => Self::OfficialMirror,
            other if other.eq_ignore_ascii_case("github") => Self::GitHub,
            _ => Self::Auto,
        }
    }
}

pub struct UpdateSourceEndpoints;

impl UpdateSourceEndpoints {
    #[must_use]
    pub const fn display_name(mode: UpdateSourceMode) -> &'static str {
        match mode {
            UpdateSourceMode::OfficialMirror => "官方镜像 (app.cor2m4tes.com)",
            UpdateSourceMode::GitHub => "GitHub Releases",
            UpdateSourceMode::Auto => "自动（优先官方镜像）",
        }
    }

    #[must_use]
    pub const fn short_display_name(mode: UpdateSourceMode) -> &'static str {
        match mode {
            UpdateSourceMode::OfficialMirror => "官方镜像",
            UpdateSourceMode::GitHub => "GitHub",
            UpdateSourceMode::Auto => "自动（优先镜像）",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorManifestDto {
    #[serde(default)]
    pub schema_version: i32,
    pub app_name: Option<String>,
    pub version: Option<String>,
    pub tag_name: Option<String>,
    pub title: Option<String>,
    pub channel: Option<String>,
    #[serde(default)]
    pub prerelease: bool,
    pub published_at: Option<String>,
    pub release_notes: Option<String>,
    pub html_url: Option<String>,
    pub packages: Option<Vec<MirrorPackageDto>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorPackageDto {
    pub rid: Option<String>,
    pub asset_name: Option<String>,
    pub url: Option<String>,
    pub sha256: Option<String>,
    #[serde(default)]
    pub size_bytes: i64,
    #[serde(default)]
    pub self_contained: bool,
}

pub struct MirrorManifestParser;

impl MirrorManifestParser {
    /// Parse `manifest.json` (`schemaVersion == 1`) and resolve download URL relative to `manifest_url`.
    #[must_use]
    pub fn try_parse_manifest_json(
        json: &str,
        manifest_url: &str,
        os_arch: TargetArch,
        allow_loopback: bool,
    ) -> Option<ReleaseCandidate> {
        if json.trim().is_empty() {
            return None;
        }
        let manifest_uri = Url::parse(manifest_url).ok()?;
        let dto: MirrorManifestDto = serde_json::from_str(json).ok()?;
        if dto.schema_version != 1 {
            return None;
        }

        let raw_version = dto
            .version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| dto.tag_name.as_deref().map(str::trim).filter(|s| !s.is_empty()))?;
        let ver = AppSemVer::try_parse(Some(raw_version))?;

        let pkg = Self::select_best_package(dto.packages.as_deref()?, os_arch)?;
        let raw_pkg_url = pkg.url.as_deref()?.trim();
        if raw_pkg_url.is_empty() {
            return None;
        }
        let download_uri = Self::try_resolve_download_uri(raw_pkg_url, &manifest_uri, allow_loopback)?;

        let sha256 = if let Some(raw_sha) = pkg.sha256.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(GitHubReleaseParser::try_extract_sha256_hex(Some(raw_sha))?)
        } else {
            None
        };

        let asset_name = pkg
            .asset_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| extract_file_name(&download_uri));
        if asset_name.is_empty() || !ends_with_ignore_ascii_case(&asset_name, ".exe") {
            return None;
        }

        let tag_name = dto
            .tag_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| ver.to_tag_string());

        let is_prerelease = dto.prerelease
            || ver.is_prerelease()
            || dto
                .channel
                .as_deref()
                .is_some_and(|c| c.trim().eq_ignore_ascii_case("preview"));

        let html_url = match dto.html_url.as_deref().map(str::trim) {
            Some(u) if !u.is_empty() && Self::is_safe_release_page_url(Some(u)) => u.to_owned(),
            _ => format!(
                "https://github.com/murakami-yu/Serial_Tool/releases/tag/{}",
                percent_encode_component(&tag_name)
            ),
        };

        let title = match dto.title.as_deref().map(str::trim) {
            Some(t) if !t.is_empty() => t.to_owned(),
            _ => format!("Serial Tool {}", ver.to_tag_string()),
        };

        Some(ReleaseCandidate {
            version: ver,
            tag_name,
            title,
            release_notes: dto.release_notes.as_deref().map(str::trim).unwrap_or("").to_owned(),
            is_prerelease,
            published_at: dto.published_at,
            html_url,
            asset_name,
            asset_size: pkg.size_bytes.max(0) as u64,
            download_url: download_uri.to_string(),
            sha256_hex: sha256,
            is_fallback_redirect: false,
            source_name: MIRROR_SOURCE_NAME.to_owned(),
        })
    }

    #[must_use]
    pub fn select_best_package(
        packages: &[MirrorPackageDto],
        os_arch: TargetArch,
    ) -> Option<&MirrorPackageDto> {
        let mut exact = None;
        let mut x64_fallback_for_arm = None;
        let mut generic = None;

        for pkg in packages {
            let Some(url) = pkg.url.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let rid = pkg.rid.as_deref().map(str::trim).unwrap_or("");
            let name = pkg.asset_name.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(url);
            if !ends_with_ignore_ascii_case(name, ".exe") {
                continue;
            }

            let lower_name = name.to_ascii_lowercase();
            let is_arm64 = rid.eq_ignore_ascii_case("win-arm64") || lower_name.contains("arm64");
            let is_x64 = rid.eq_ignore_ascii_case("win-x64") || lower_name.contains("x64");
            let is_x86 = rid.eq_ignore_ascii_case("win-x86")
                || lower_name.contains("x86")
                || lower_name.contains("win32");

            match os_arch {
                TargetArch::Arm64 => {
                    if is_arm64 {
                        exact.get_or_insert(pkg);
                    } else if is_x64 {
                        x64_fallback_for_arm.get_or_insert(pkg);
                    } else if !is_x86 {
                        generic.get_or_insert(pkg);
                    }
                }
                TargetArch::X86 => {
                    if is_x86 {
                        exact.get_or_insert(pkg);
                    } else if !is_x64 && !is_arm64 {
                        generic.get_or_insert(pkg);
                    }
                }
                TargetArch::X64 => {
                    if is_x64 && !is_arm64 {
                        exact.get_or_insert(pkg);
                    } else if !is_arm64 && !is_x86 {
                        generic.get_or_insert(pkg);
                    }
                }
            }
        }

        exact.or(x64_fallback_for_arm).or(generic)
    }

    #[must_use]
    pub fn try_resolve_download_uri(
        raw_url: &str,
        manifest_uri: &Url,
        allow_loopback: bool,
    ) -> Option<Url> {
        let trimmed = raw_url.trim();
        if trimmed.is_empty() {
            return None;
        }
        let candidate = Url::parse(trimmed).or_else(|_| manifest_uri.join(trimmed)).ok()?;
        if !Self::is_safe_mirror_download_uri(&candidate, manifest_uri, allow_loopback) {
            return None;
        }
        Some(candidate)
    }

    #[must_use]
    pub fn is_safe_mirror_download_uri(
        uri: &Url,
        manifest_uri: &Url,
        allow_loopback: bool,
    ) -> bool {
        if allow_loopback && is_loopback_url(uri) && is_loopback_url(manifest_uri) {
            return uri.scheme().eq_ignore_ascii_case("http")
                || uri.scheme().eq_ignore_ascii_case("https");
        }
        if !uri.scheme().eq_ignore_ascii_case("https") {
            return false;
        }
        let Some(host) = uri.host_str() else {
            return false;
        };
        host.eq_ignore_ascii_case(DEFAULT_MIRROR_HOST)
            || ends_with_ignore_ascii_case(host, ".cor2m4tes.com")
    }

    #[must_use]
    pub fn is_safe_release_page_url(url: Option<&str>) -> bool {
        if GitHubReleaseParser::is_safe_https_github_url(url) {
            return true;
        }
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
        host.eq_ignore_ascii_case(DEFAULT_MIRROR_HOST)
            || ends_with_ignore_ascii_case(host, ".cor2m4tes.com")
    }
}

pub(crate) fn is_loopback_url(uri: &Url) -> bool {
    match uri.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => IpAddr::V4(ip).is_loopback(),
        Some(Host::Ipv6(ip)) => IpAddr::V6(ip).is_loopback(),
        None => false,
    }
}

fn extract_file_name(uri: &Url) -> String {
    let path = uri.path();
    match path.rfind('/') {
        Some(idx) => percent_decode_str(&path[idx + 1..]),
        None => percent_decode_str(path),
    }
}
