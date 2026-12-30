//! Dual-source online update checker & verified streaming downloader:
//! - Sources: `Auto` (OfficialMirror -> GitHub fallback), `OfficialMirror`, `GitHub`
//! - ETag / `If-None-Match` + HTTP 304 empty-cache auto-retry (never stalls on empty cached JSON)
//! - HTTP 403/429 rate-limit downgrade via `/releases/latest` HTTP 302 redirect (display-only, NO auto-replace without SHA-256!)
//! - 30-minute auto-check cooldown (bypassed for manual check or loopback test endpoints)
//! - Streaming 64 KiB download + single-pass SHA-256 + PE64 header gate (`verify_staged_package`)

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header::{ACCEPT, ETAG, IF_NONE_MATCH, LOCATION, USER_AGENT};
use reqwest::redirect::Policy;
use serialtool_core::config::{MAX_CACHED_JSON_BYTES, UpdateSettingsData, UpdateSourceMode};
use serialtool_core::updating::{
    AppSemVer, GitHubReleaseParser, MirrorManifestParser, ReleaseCandidate, TargetArch,
    UpdatePlanResolver,
};
use sha2::{Digest, Sha256};

use crate::paths::replace_file_atomic;
use crate::self_update::verify_staged_package;

pub const DEFAULT_MIRROR_MANIFEST_URL: &str = "https://app.cor2m4tes.com/serial-tool/manifest.json";
pub const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com/repos/murakami-yu/Serial_Tool";
pub const DEFAULT_GITHUB_WEB_BASE: &str = "https://github.com/murakami-yu/Serial_Tool";
pub const AUTO_CHECK_COOLDOWN_SECS: u64 = 30 * 60;

#[derive(Debug, Clone)]
pub struct UpdateEndpoints {
    pub mirror_manifest_url: String,
    pub github_api_base: String,
    pub github_web_base: String,
    pub is_loopback_test: bool,
}

impl Default for UpdateEndpoints {
    fn default() -> Self {
        Self {
            mirror_manifest_url: DEFAULT_MIRROR_MANIFEST_URL.to_string(),
            github_api_base: DEFAULT_GITHUB_API_BASE.to_string(),
            github_web_base: DEFAULT_GITHUB_WEB_BASE.to_string(),
            is_loopback_test: false,
        }
    }
}

impl UpdateEndpoints {
    #[must_use]
    pub fn loopback(mirror_manifest_url: Option<String>, github_api_base: Option<String>) -> Self {
        let mut out = Self::default();
        if let Some(m) = mirror_manifest_url {
            out.mirror_manifest_url = m;
            out.is_loopback_test = true;
        }
        if let Some(g) = github_api_base {
            let trimmed = g.trim_end_matches('/').to_string();
            out.github_api_base = trimmed.clone();
            out.github_web_base = trimmed;
            out.is_loopback_test = true;
        }
        out
    }
}

#[derive(Debug, Clone)]
pub struct UpdateCheckOutcome {
    pub candidate: Option<ReleaseCandidate>,
    pub used_source: String,
    pub downgraded_no_auto_replace: bool,
    pub skipped_by_cooldown: bool,
    pub updated_settings: UpdateSettingsData,
}

#[derive(Debug, Clone)]
pub struct DownloadOutcome {
    pub staged_path: PathBuf,
    pub actual_sha256: String,
    pub total_bytes: u64,
}

/// Dual-source update client usable both headlessly (CLI/tests) and by desktop UI.
pub struct UpdateServiceClient {
    current_version: AppSemVer,
    endpoints: UpdateEndpoints,
    http: reqwest::Client,
    no_redirect_http: reqwest::Client,
}

impl UpdateServiceClient {
    pub fn new(current_version: AppSemVer, endpoints: UpdateEndpoints) -> Result<Self, String> {
        let ua = format!("SerialTool/{}", current_version.to_normalized_string());
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .user_agent(ua.clone())
            .build()
            .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))?;
        let no_redirect_http = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .redirect(Policy::none())
            .user_agent(ua)
            .build()
            .map_err(|e| format!("初始化无重定向 HTTP 客户端失败: {e}"))?;
        Ok(Self {
            current_version,
            endpoints,
            http,
            no_redirect_http,
        })
    }

    /// Check whether an automatic startup check is within the 30-minute cooldown window.
    #[must_use]
    pub fn is_within_cooldown(&self, last_checked_epoch_sec: Option<u64>, now_epoch_sec: u64) -> bool {
        if self.endpoints.is_loopback_test {
            return false;
        }
        let Some(last) = last_checked_epoch_sec else {
            return false;
        };
        now_epoch_sec.saturating_sub(last) < AUTO_CHECK_COOLDOWN_SECS
    }

    /// Perform a dual-source update check following `settings.source_mode`.
    pub async fn check_for_updates(
        &self,
        settings: &UpdateSettingsData,
        is_manual: bool,
        last_checked_epoch_sec: Option<u64>,
    ) -> Result<UpdateCheckOutcome, String> {
        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());

        if !is_manual && self.is_within_cooldown(last_checked_epoch_sec, now_sec) {
            return Ok(UpdateCheckOutcome {
                candidate: None,
                used_source: "cooldown".into(),
                downgraded_no_auto_replace: false,
                skipped_by_cooldown: true,
                updated_settings: settings.clone(),
            });
        }

        let mut next_settings = settings.clone();
        next_settings.last_checked_utc = Some(chrono::Utc::now().to_rfc3339());

        let (candidates, default_source, mut downgraded) = match settings.source_mode {
            UpdateSourceMode::OfficialMirror => {
                let c = self.fetch_mirror(&mut next_settings).await?;
                (c, "OfficialMirror".to_string(), false)
            }
            UpdateSourceMode::GitHub => {
                let (c, down) = self
                    .fetch_github(&mut next_settings, settings.include_prerelease)
                    .await?;
                (c, "GitHub".to_string(), down)
            }
            UpdateSourceMode::Auto => {
                let mirror_res = self.fetch_mirror(&mut next_settings).await;
                if !settings.include_prerelease {
                    match mirror_res {
                        Ok(c) if !c.is_empty() => (c, "OfficialMirror".to_string(), false),
                        _ => {
                            let (c, down) = self.fetch_github(&mut next_settings, false).await?;
                            (c, "GitHub(fallback)".to_string(), down)
                        }
                    }
                } else {
                    // Match WPF v1.8.5 Auto + Preview behavior: merge Mirror candidates FIRST
                    // and GitHub preview candidates SECOND so equal versions prefer Official Mirror
                    // while newer GitHub prereleases are still discovered.
                    let gh_res = self.fetch_github(&mut next_settings, true).await;
                    let mut combined = Vec::new();
                    let mut gh_down = false;
                    let mut mirror_err = None;
                    let mut gh_err = None;
                    match mirror_res {
                        Ok(c) => combined.extend(c),
                        Err(e) => mirror_err = Some(e),
                    }
                    match gh_res {
                        Ok((c, down)) => {
                            combined.extend(c);
                            gh_down = down;
                        }
                        Err(e) => gh_err = Some(e),
                    }
                    if combined.is_empty() {
                        if let Some(e) = gh_err.or(mirror_err) {
                            return Err(e);
                        }
                    }
                    (combined, "Auto(Mirror+GitHub)".to_string(), gh_down)
                }
            }
        };

        let selected = UpdatePlanResolver::select_available_update(
            &self.current_version,
            &candidates,
            settings.include_prerelease,
            if settings.skipped_version.is_empty() {
                None
            } else {
                Some(settings.skipped_version.as_str())
            },
            is_manual,
        )
        .cloned();

        let used_source = if default_source == "Auto(Mirror+GitHub)" {
            if let Some(ref c) = selected {
                downgraded = c.is_fallback_redirect;
                if c.source_name.contains("镜像") {
                    "OfficialMirror".to_string()
                } else {
                    "GitHub(preview)".to_string()
                }
            } else {
                "GitHub(preview)".to_string()
            }
        } else {
            if let Some(ref c) = selected {
                downgraded = c.is_fallback_redirect;
            }
            default_source
        };

        Ok(UpdateCheckOutcome {
            candidate: selected,
            used_source,
            downgraded_no_auto_replace: downgraded,
            skipped_by_cooldown: false,
            updated_settings: next_settings,
        })
    }

    async fn fetch_mirror(
        &self,
        settings: &mut UpdateSettingsData,
    ) -> Result<Vec<ReleaseCandidate>, String> {
        // Send ETag even if cached_mirror_json is empty when testing 304 empty-cache recovery,
        // and retry once without If-None-Match if server replies 304 while local cache is empty.
        let mut send_etag = !settings.mirror_etag.is_empty();

        for attempt in 0..2 {
            let mut req = self
                .http
                .get(&self.endpoints.mirror_manifest_url)
                .header(ACCEPT, "application/json");
            if send_etag && attempt == 0 {
                req = req.header(IF_NONE_MATCH, &settings.mirror_etag);
            }
            let resp = req
                .send()
                .await
                .map_err(|e| format!("请求官方高速镜像失败: {e}"))?;

            if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
                if !settings.cached_mirror_json.is_empty() {
                    return Ok(MirrorManifestParser::try_parse_manifest_json(
                        &settings.cached_mirror_json,
                        &self.endpoints.mirror_manifest_url,
                        TargetArch::current(),
                        self.endpoints.is_loopback_test,
                    )
                    .into_iter()
                    .collect());
                }
                // HTTP 304 with empty cache -> retry immediately without If-None-Match!
                send_etag = false;
                continue;
            }

            if !resp.status().is_success() {
                return Err(format!("官方高速镜像返回 HTTP {}", resp.status().as_u16()));
            }

            if let Some(etag) = resp.headers().get(ETAG).and_then(|v| v.to_str().ok()) {
                settings.mirror_etag = etag.to_string();
            }
            let body = resp
                .text()
                .await
                .map_err(|e| format!("读取官方高速镜像响应失败: {e}"))?;
            if body.len() <= MAX_CACHED_JSON_BYTES {
                settings.cached_mirror_json = body.clone();
            }
            return Ok(MirrorManifestParser::try_parse_manifest_json(
                &body,
                &self.endpoints.mirror_manifest_url,
                TargetArch::current(),
                self.endpoints.is_loopback_test,
            )
            .into_iter()
            .collect());
        }

        Err("官方高速镜像 304 缓存为空且重试失败".into())
    }

    async fn fetch_github(
        &self,
        settings: &mut UpdateSettingsData,
        include_preview: bool,
    ) -> Result<(Vec<ReleaseCandidate>, bool), String> {
        let url = if include_preview {
            format!("{}/releases?per_page=10", self.endpoints.github_api_base)
        } else {
            format!("{}/releases/latest", self.endpoints.github_api_base)
        };

        let cached_etag = if include_preview {
            settings.preview_etag.clone()
        } else {
            settings.stable_etag.clone()
        };
        let cached_json = if include_preview {
            settings.cached_preview_json.clone()
        } else {
            settings.cached_stable_json.clone()
        };

        let mut send_etag = !cached_etag.is_empty();

        for attempt in 0..2 {
            let mut req = self
                .http
                .get(&url)
                .header(ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28");
            if send_etag && attempt == 0 {
                req = req.header(IF_NONE_MATCH, &cached_etag);
            }
            let resp = req
                .send()
                .await
                .map_err(|e| format!("请求 GitHub Releases API 失败: {e}"))?;

            let status = resp.status();
            if status == reqwest::StatusCode::NOT_MODIFIED {
                if !cached_json.is_empty() {
                    return Ok((
                        parse_github_body(
                            &cached_json,
                            include_preview,
                            self.endpoints.is_loopback_test,
                        ),
                        false,
                    ));
                }
                send_etag = false;
                continue;
            }

            // HTTP 403 / 429 rate-limit -> downgrade to /releases/latest 302 redirect (NO auto-replace!)
            if status == reqwest::StatusCode::FORBIDDEN
                || status == reqwest::StatusCode::TOO_MANY_REQUESTS
            {
                let candidate = self.probe_github_redirect_downgrade().await?;
                return Ok((candidate.into_iter().collect(), true));
            }

            if !status.is_success() {
                return Err(format!("GitHub Releases API 返回 HTTP {}", status.as_u16()));
            }

            if let Some(etag) = resp.headers().get(ETAG).and_then(|v| v.to_str().ok()) {
                if include_preview {
                    settings.preview_etag = etag.to_string();
                } else {
                    settings.stable_etag = etag.to_string();
                }
            }
            let body = resp
                .text()
                .await
                .map_err(|e| format!("读取 GitHub Releases 响应失败: {e}"))?;
            if body.len() <= MAX_CACHED_JSON_BYTES {
                if include_preview {
                    settings.cached_preview_json = body.clone();
                } else {
                    settings.cached_stable_json = body.clone();
                }
            }
            return Ok((
                parse_github_body(&body, include_preview, self.endpoints.is_loopback_test),
                false,
            ));
        }

        Err("GitHub API 304 缓存为空且重试失败".into())
    }

    /// Downgrade probe when GitHub API returns 403/429: follows `/releases/latest` 302 `Location`
    /// to extract the latest tag version without SHA-256 (caller must NOT auto-replace!).
    async fn probe_github_redirect_downgrade(&self) -> Result<Option<ReleaseCandidate>, String> {
        let probe_url = format!("{}/releases/latest", self.endpoints.github_web_base);
        let resp = self
            .no_redirect_http
            .get(&probe_url)
            .header(
                USER_AGENT,
                format!("SerialTool/{}", self.current_version.to_normalized_string()),
            )
            .send()
            .await
            .map_err(|e| format!("GitHub 302 降级探测失败: {e}"))?;

        let Some(loc) = resp.headers().get(LOCATION).and_then(|v| v.to_str().ok()) else {
            return Ok(None);
        };
        if let Some(mut cand) = GitHubReleaseParser::try_create_from_latest_redirect_location(
            loc,
            "murakami-yu",
            "Serial_Tool",
            TargetArch::current(),
        ) {
            // Explicitly enforce Section 3.3: 302 downgrade NEVER carries SHA-256 or allows auto-replace
            cand.sha256_hex = None;
            cand.is_fallback_redirect = true;
            return Ok(Some(cand));
        }

        let tag = loc.rsplit('/').next().unwrap_or("").trim();
        let Some(ver) = AppSemVer::try_parse(Some(tag)) else {
            return Ok(None);
        };
        Ok(Some(ReleaseCandidate {
            version: ver.clone(),
            tag_name: tag.to_string(),
            title: format!("Serial Tool {}", ver.to_tag_string()),
            release_notes: "GitHub API 触发限流，已通过 302 重定向探测到新版本；因缺少 SHA-256 校验摘要，请前往发布页手动下载或切换至官方高速镜像。".into(),
            is_prerelease: ver.is_prerelease(),
            published_at: None,
            html_url: loc.to_string(),
            asset_name: "SerialTool.exe".into(),
            asset_size: 0,
            download_url: String::new(),
            sha256_hex: None,
            is_fallback_redirect: true,
            source_name: "GitHub (302 降级，仅手动下载)".into(),
        }))
    }

    /// Stream-download an update package, compute single-pass SHA-256,
    /// enforce strict SHA-256 + PE64 verification, and move atomically to `dest_path`.
    pub async fn download_and_verify(
        &self,
        candidate: &ReleaseCandidate,
        dest_path: &Path,
    ) -> Result<DownloadOutcome, String> {
        self.download_and_verify_with_progress(candidate, dest_path, None)
            .await
    }

    /// Stream-download with optional `(downloaded_bytes, total_bytes)` progress callback.
    pub async fn download_and_verify_with_progress(
        &self,
        candidate: &ReleaseCandidate,
        dest_path: &Path,
        progress_cb: Option<std::sync::Arc<dyn Fn(u64, u64) + Send + Sync>>,
    ) -> Result<DownloadOutcome, String> {
        if candidate.is_fallback_redirect || candidate.sha256_hex.is_none() {
            return Err("该更新来源未提供可信 SHA-256 摘要，禁止自动下载替换（请通过官方高速镜像或手动下载）".into());
        }
        let expected_sha = candidate.sha256_hex.as_deref().unwrap();
        if candidate.download_url.trim().is_empty() {
            return Err("更新候选缺少下载地址".into());
        }

        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建暂存目录失败: {e}"))?;
        }

        let part_path = dest_path.with_extension("exe.part");
        let resp = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .user_agent(format!(
                "SerialTool/{}",
                self.current_version.to_normalized_string()
            ))
            .build()
            .map_err(|e| format!("初始化下载客户端失败: {e}"))?
            .get(&candidate.download_url)
            .send()
            .await
            .map_err(|e| format!("下载安装包失败: {e}"))?;

        if !resp.status().is_success() {
            return Err(format!("下载服务器返回 HTTP {}", resp.status().as_u16()));
        }

        let expected_total = resp.content_length().unwrap_or(candidate.asset_size);
        let mut file = File::create(&part_path).map_err(|e| format!("创建临时下载文件失败: {e}"))?;
        let mut hasher = Sha256::new();
        let mut total = 0u64;
        let mut resp = resp;

        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("流式下载中断: {e}"))?
        {
            file.write_all(&chunk)
                .map_err(|e| format!("写入临时下载文件失败: {e}"))?;
            hasher.update(&chunk);
            total += chunk.len() as u64;
            if let Some(ref cb) = progress_cb {
                cb(total, expected_total);
            }
        }
        file.flush()
            .map_err(|e| format!("刷盘临时下载文件失败: {e}"))?;
        drop(file);

        let actual_sha = hex::encode(hasher.finalize());
        if let Err(err) = verify_staged_package(&part_path, expected_sha) {
            let _ = fs::remove_file(&part_path);
            return Err(err.to_string());
        }
        if candidate.asset_size > 0 && total != candidate.asset_size {
            let _ = fs::remove_file(&part_path);
            return Err(format!(
                "安装包体积不匹配：预期 {} 字节，实际 {} 字节",
                candidate.asset_size, total
            ));
        }

        replace_file_atomic(&part_path, dest_path)
            .map_err(|e| format!("落盘已校验安装包失败: {e}"))?;

        Ok(DownloadOutcome {
            staged_path: dest_path.to_path_buf(),
            actual_sha256: actual_sha,
            total_bytes: total,
        })
    }
}

fn parse_github_body(
    body: &str,
    include_preview: bool,
    allow_loopback: bool,
) -> Vec<ReleaseCandidate> {
    if include_preview {
        GitHubReleaseParser::parse_release_list_json_with_loopback(
            body,
            TargetArch::current(),
            allow_loopback,
        )
    } else {
        GitHubReleaseParser::try_parse_single_release_json_with_loopback(
            body,
            TargetArch::current(),
            allow_loopback,
        )
        .into_iter()
        .collect()
    }
}
