//! Diagnostic log scanner, unread crash detector, offline sanitized `.zip` exporter,
//! and direct submission to separate feedback and diagnostic endpoints.
//!
//! 1:1 wire contract & host-scoped `X-SerialTool-App-Key` guard matching `DiagnosticSupportService.cs`.

use std::fs::{self, File};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use chrono::{DateTime, Datelike, Utc};
use reqwest::header::USER_AGENT;
use reqwest::multipart::{Form, Part};
use serialtool_core::config::FeedbackSettingsData;
use serialtool_core::diagnostics::{
    DiagnosticEndpointValidator, DiagnosticEnvironmentInfo, DiagnosticLogFileItem,
    DiagnosticLogKind, DiagnosticReportBuilder, DirectFeedbackPayload, DirectLogMetadataPayload,
    DirectSubmissionProtocol, DirectSubmissionResult, EndpointHealthResult, FeedbackCategory,
    FeedbackDraft, LogSubmissionDraft, PrivacyRedactionOptions, PrivacyRedactor,
    SubmissionUploadLimits,
};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

const MAX_APP_LOG_FILES: usize = 10;
const MAX_CRASH_LOG_FILES: usize = 10;
const MAX_CRASH_DUMP_FILES: usize = 5;
const MAX_SESSION_LOG_FILES: usize = 20;
mod attachments;
pub use attachments::DiagnosticSelection;
const FIRST_RUN_CRASH_LOOKBACK_DAYS: i64 = 7;
pub const PRIVATE_FEEDBACK_URL: &str = "https://app.cor2m4tes.com/serial-tool-feedback";
pub const LOGS_UNSUPPORTED: &str =
    "此地址仅接收意见反馈，不支持诊断日志。请恢复默认地址或选择支持日志的服务。";

#[derive(Debug, Clone, Default)]
pub struct DiagnosticLogInventory {
    pub app_logs: Vec<DiagnosticLogFileItem>,
    pub crash_logs: Vec<DiagnosticLogFileItem>,
    pub crash_dumps: Vec<DiagnosticLogFileItem>,
    pub session_logs: Vec<DiagnosticLogFileItem>,
}

#[derive(Debug, Clone)]
pub struct UnreadCrashSummary {
    pub crash_count: usize,
    pub latest_crash_file_name: String,
    pub latest_crash_epoch_secs: i64,
}

#[derive(Debug, Clone)]
pub struct DiagnosticExportResult {
    pub success: bool,
    pub zip_path: Option<PathBuf>,
    pub packaged_file_count: usize,
    pub zip_size_bytes: u64,
    pub redaction_count: usize,
    pub error_message: Option<String>,
}

/// Configuration for [`DiagnosticSupportService`].
#[derive(Debug, Clone)]
pub struct DiagnosticServiceConfig {
    pub app_log_dir: PathBuf,
    pub crash_log_dir: PathBuf,
    pub session_log_dirs: Vec<PathBuf>,
    pub built_in_endpoint_url: Option<String>,
    /// Separate feedback intake for official packages. Legacy private relays serve both routes.
    pub built_in_feedback_url: Option<String>,
    pub built_in_app_key: Option<String>,
    pub redaction_options: PrivacyRedactionOptions,
    pub max_upload_bytes: u64,
}

impl DiagnosticServiceConfig {
    #[must_use]
    pub fn dedicated_feedback(&self, base_url: &str) -> bool {
        base_url == PRIVATE_FEEDBACK_URL
            || base_url
                .strip_prefix(PRIVATE_FEEDBACK_URL)
                .is_some_and(|rest| rest.starts_with('/'))
            || (DiagnosticEndpointValidator::try_normalize(self.built_in_feedback_url.as_deref())
                .as_deref()
                == Ok(base_url)
                && DiagnosticEndpointValidator::try_normalize(
                    self.built_in_endpoint_url.as_deref(),
                )
                .as_deref()
                    != Ok(base_url))
    }
}

pub struct DiagnosticSupportService {
    cfg: DiagnosticServiceConfig,
    approved: Option<DiagnosticLogInventory>,
    http: std::sync::OnceLock<Result<reqwest::Client, String>>,
}

impl DiagnosticSupportService {
    pub fn new(cfg: DiagnosticServiceConfig) -> Result<Self, String> {
        Ok(Self {
            cfg,
            approved: None,
            http: Default::default(),
        })
    }

    fn client(&self) -> Result<&reqwest::Client, String> {
        self.http
            .get_or_init(|| {
                reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(60))
                    .build()
                    .map_err(|e| format!("初始化诊断 HTTP 客户端失败: {e}"))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    fn upload_client(&self, id: &str) -> Result<&reqwest::Client, DirectSubmissionResult> {
        self.client().map_err(|message| DirectSubmissionResult {
            success: false,
            submission_id: Some(id.to_owned()),
            issue_number: None,
            bundle_uploaded: false,
            http_status_code: 0,
            message,
            error_detail: Some("network_error".into()),
        })
    }

    /// Resolve effective submission endpoint: custom setting -> built-in -> env `SERIALTOOL_FEEDBACK_ENDPOINT`.
    #[must_use]
    pub fn effective_endpoint(&self, settings: &FeedbackSettingsData) -> Option<String> {
        if let Some(custom) = settings
            .submission_endpoint_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            // Invalid explicit overrides must not silently route data to the official service.
            return DiagnosticEndpointValidator::try_normalize(Some(custom)).ok();
        }
        if let Some(ref built_in) = self.cfg.built_in_endpoint_url
            && let Ok(norm) = DiagnosticEndpointValidator::try_normalize(Some(built_in))
        {
            return Some(norm);
        }
        std::env::var("SERIALTOOL_FEEDBACK_ENDPOINT")
            .ok()
            .and_then(|v| DiagnosticEndpointValidator::try_normalize(Some(&v)).ok())
    }

    #[must_use]
    pub fn feedback_endpoint(&self, settings: &FeedbackSettingsData) -> Option<String> {
        if settings.submission_endpoint_url.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            return self.effective_endpoint(settings);
        }
        match &self.cfg.built_in_feedback_url {
            Some(url) => DiagnosticEndpointValidator::try_normalize(Some(url)).ok(),
            None => self.effective_endpoint(settings),
        }
    }

    /// Resolve effective `X-SerialTool-App-Key` with strict host-scope guard:
    /// NEVER sends the built-in app key to a third-party custom endpoint!
    #[must_use]
    pub fn resolve_app_key_for_endpoint(
        &self,
        settings: &FeedbackSettingsData,
        target_base_url: &str,
    ) -> Option<String> {
        if self.cfg.dedicated_feedback(target_base_url) {
            return None;
        }
        if self.effective_endpoint(settings).as_deref() == Some(target_base_url)
            && let Some(ref custom_key) = settings.submission_app_key
        {
            let trimmed = custom_key.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        if let (Some(built_in_url), Some(built_in_key)) = (
            self.cfg.built_in_endpoint_url.as_deref(),
            self.cfg.built_in_app_key.as_deref(),
        ) && same_origin(built_in_url, target_base_url)
            && (settings.submission_endpoint_url.is_none()
                || DiagnosticEndpointValidator::try_normalize(Some(built_in_url)).as_deref()
                    == Ok(target_base_url))
        {
            let trimmed = built_in_key.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        None
    }

    fn crash_logs(&self) -> Vec<DiagnosticLogFileItem> {
        scan_matching(
            &self.cfg.crash_log_dir,
            "crash_",
            ".log",
            DiagnosticLogKind::CrashLog,
            "crash_logs",
            true,
            MAX_CRASH_LOG_FILES,
        )
    }

    /// Scan local app logs, crash logs, crash dumps, and user session logs.
    #[must_use]
    pub fn scan_logs(&self) -> DiagnosticLogInventory {
        let app_logs = scan_matching(
            &self.cfg.app_log_dir,
            "app_",
            ".log",
            DiagnosticLogKind::AppLog,
            "app_logs",
            true,
            MAX_APP_LOG_FILES,
        );
        let mut crash_logs = self.crash_logs();
        let marker_path = self.cfg.crash_log_dir.join("session.log");
        if let Some(item) = make_log_item(
            &marker_path,
            "crash_logs/session.log",
            DiagnosticLogKind::SessionMarker,
            true,
        ) {
            crash_logs.push(item);
        }
        let crash_dumps = scan_matching(
            &self.cfg.crash_log_dir,
            "crash_",
            ".dmp",
            DiagnosticLogKind::CrashDump,
            "crash_dumps",
            false,
            MAX_CRASH_DUMP_FILES,
        );

        let mut session_logs = Vec::new();
        for dir in &self.cfg.session_log_dirs {
            let items = scan_matching(
                dir,
                "",
                ".log",
                DiagnosticLogKind::SerialSessionLog,
                "session_logs",
                false,
                MAX_SESSION_LOG_FILES,
            );
            for item in items {
                let name = item.file_name.to_ascii_lowercase();
                if !name.starts_with("app_") && !name.starts_with("crash_") && name != "session.log"
                {
                    session_logs.push(item);
                }
            }
        }
        session_logs.sort_by(|a, b| b.last_write_utc_secs.cmp(&a.last_write_utc_secs));
        let mut seen = std::collections::HashSet::new();
        session_logs.retain(|item| seen.insert(item.file_path.to_lowercase()));
        session_logs.truncate(MAX_SESSION_LOG_FILES);

        let mut inventory = DiagnosticLogInventory {
            app_logs,
            crash_logs,
            crash_dumps,
            session_logs,
        };
        inventory.prepare_names(&self.cfg.redaction_options);
        inventory
    }

    /// Detect unread crash logs newer than `last_acknowledged_crash_utc` (or within 7 days on first run).
    #[must_use]
    pub fn detect_unread_crash(
        &self,
        settings: &FeedbackSettingsData,
        now_utc_secs: i64,
    ) -> Option<UnreadCrashSummary> {
        Self::unread_from_logs(&self.crash_logs(), settings, now_utc_secs)
    }

    #[must_use]
    pub fn unread_from_logs(
        logs: &[DiagnosticLogFileItem],
        settings: &FeedbackSettingsData,
        now_utc_secs: i64,
    ) -> Option<UnreadCrashSummary> {
        let ack_secs = settings
            .last_acknowledged_crash_utc
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc).timestamp());

        if !DiagnosticReportBuilder::has_new_crash_since(
            logs,
            ack_secs,
            now_utc_secs,
            FIRST_RUN_CRASH_LOOKBACK_DAYS,
        ) {
            return None;
        }

        let cutoff = now_utc_secs - FIRST_RUN_CRASH_LOOKBACK_DAYS * 86_400;
        let mut unread: Vec<&DiagnosticLogFileItem> = logs
            .iter()
            .filter(|item| {
                item.kind == DiagnosticLogKind::CrashLog
                    && match ack_secs {
                        Some(ack) => item.last_write_utc_secs > ack,
                        None => item.last_write_utc_secs >= cutoff,
                    }
            })
            .collect();
        if unread.is_empty() {
            return None;
        }
        unread.sort_by(|a, b| b.last_write_utc_secs.cmp(&a.last_write_utc_secs));
        let latest = unread[0];
        Some(UnreadCrashSummary {
            crash_count: unread.len(),
            latest_crash_file_name: latest.file_name.clone(),
            latest_crash_epoch_secs: latest.last_write_utc_secs,
        })
    }

    /// Probe `GET /api/v1/health` (10s timeout).
    pub async fn test_endpoint(
        &self,
        settings: &FeedbackSettingsData,
        candidate_url: Option<&str>,
        app_version: &str,
    ) -> EndpointHealthResult {
        let base_url = if let Some(cand) = candidate_url.filter(|s| !s.trim().is_empty()) {
            match DiagnosticEndpointValidator::try_normalize(Some(cand)) {
                Ok(u) => u,
                Err(err) => {
                    return EndpointHealthResult {
                        is_reachable: false,
                        supports_feedback: None,
                        supports_logs: None,
                        service_name: None,
                        service_version: None,
                        max_upload_bytes: None,
                        message: err,
                    };
                }
            }
        } else {
            match self.effective_endpoint(settings) {
                Some(u) => u,
                None => {
                    return EndpointHealthResult {
                        is_reachable: false,
                        supports_feedback: None,
                        supports_logs: None,
                        service_name: None,
                        service_version: None,
                        max_upload_bytes: None,
                        message: "尚未配置提交服务器地址。".into(),
                    };
                }
            }
        };

        let url = format!("{base_url}{}", DirectSubmissionProtocol::HEALTH_PATH);
        let client = match self.client() {
            Ok(client) => client,
            Err(message) => {
                return EndpointHealthResult {
                    is_reachable: false,
                    supports_feedback: None,
                    supports_logs: None,
                    service_name: None,
                    service_version: None,
                    max_upload_bytes: None,
                    message,
                };
            }
        };
        // Discover public receiver capabilities without credentials. Only answer an
        // authentication challenge at the exact saved target, never at a draft URL.
        let request = || {
            client
                .get(&url)
                .timeout(Duration::from_secs(10))
                .header(USER_AGENT, format!("SerialTool/{app_version}"))
                .header(DirectSubmissionProtocol::APP_VERSION_HEADER, app_version)
        };
        let mut probe = request();
        let mut anonymous = true;
        loop {
            match probe.send().await {
                Ok(r) => {
                    let status = r.status().as_u16();
                    let body = r.text().await.unwrap_or_default();
                    let mut result =
                        DirectSubmissionProtocol::parse_health_response(status, Some(&body));
                    if self.cfg.dedicated_feedback(&base_url) {
                        result.supports_logs = Some(false);
                    }
                    if anonymous
                        && matches!(status, 401 | 403)
                        && result.supports_logs != Some(false)
                        && self.effective_endpoint(settings).as_deref() == Some(&base_url)
                        && let Some(key) = self.resolve_app_key_for_endpoint(settings, &base_url)
                    {
                        anonymous = false;
                        probe = request().header(DirectSubmissionProtocol::APP_KEY_HEADER, key);
                        continue;
                    }
                    return result;
                }
                Err(e) => {
                    return EndpointHealthResult {
                        is_reachable: false,
                        supports_feedback: None,
                        supports_logs: None,
                        service_name: None,
                        service_version: None,
                        max_upload_bytes: None,
                        message: format!("连接测试失败：{e}"),
                    };
                }
            }
        }
    }

    /// Submit feedback JSON directly (`POST /api/v1/feedback`).
    pub async fn submit_feedback_direct(
        &self,
        settings: &FeedbackSettingsData,
        draft: &FeedbackDraft,
        env: &DiagnosticEnvironmentInfo,
    ) -> DirectSubmissionResult {
        let now = Utc::now();
        let id = DirectSubmissionProtocol::generate_submission_id("FB", now.year(), now.month(), now.day());
        self.submit_feedback_with_id(settings, draft, env, id).await
    }

    /// Reuse the original request ID only for an unchanged manual retry.
    pub async fn submit_feedback_with_id(
        &self,
        settings: &FeedbackSettingsData,
        draft: &FeedbackDraft,
        env: &DiagnosticEnvironmentInfo,
        submission_id: String,
    ) -> DirectSubmissionResult {
        let Some(base_url) = self.feedback_endpoint(settings) else {
            return DirectSubmissionResult {
                success: false,
                submission_id: None,
                issue_number: None,
                bundle_uploaded: false,
                http_status_code: 0,
                message: "尚未配置提交服务器地址，请先填写服务器地址或使用离线导出诊断包".into(),
                error_detail: None,
            };
        };

        if draft.title.trim().is_empty() && draft.description.trim().is_empty() {
            return DirectSubmissionResult {
                success: false,
                submission_id: None,
                issue_number: None,
                bundle_uploaded: false,
                http_status_code: 0,
                message: "请至少填写反馈标题或详细说明后再提交。".into(),
                error_detail: None,
            };
        }

        // Keep the structured title out of the Markdown body.
        let mut body = draft.clone();
        body.title.clear();
        let (markdown, _) = DiagnosticReportBuilder::build_feedback_markdown(
            &body,
            env,
            Some(&self.cfg.redaction_options),
        );
        let category_label = DiagnosticReportBuilder::category_display_name(draft.category);
        let labels: Vec<String> = DiagnosticReportBuilder::category_github_labels(draft.category)
            .iter()
            .map(|s| (*s).to_string())
            .collect();

        let raw_title = if draft.title.trim().is_empty() {
            format!("[意见反馈] {category_label}")
        } else {
            draft.title.trim().to_string()
        };
        let wire_os = if draft.include_environment_info {
            PrivacyRedactor::redact(Some(&env.os_version), Some(&self.cfg.redaction_options))
        } else {
            String::new()
        };

        let payload = DirectFeedbackPayload {
            submission_id: submission_id.clone(),
            category: category_wire_name(draft.category).to_string(),
            category_label: category_label.to_string(),
            labels,
            title: PrivacyRedactor::redact(Some(&raw_title), Some(&self.cfg.redaction_options)),
            description: PrivacyRedactor::redact(
                Some(draft.description.trim()),
                Some(&self.cfg.redaction_options),
            ),
            expected_outcome: PrivacyRedactor::redact(
                Some(draft.expected_outcome.trim()),
                Some(&self.cfg.redaction_options),
            ),
            include_environment_info: draft.include_environment_info,
            app_version: env.app_version.trim().to_string(),
            os_version: wire_os,
            markdown,
        };

        let json_body = match serde_json::to_string(&payload) {
            Ok(s) => s,
            Err(e) => {
                return DirectSubmissionResult {
                    success: false,
                    submission_id: Some(submission_id),
                    issue_number: None,
                    bundle_uploaded: false,
                    http_status_code: 0,
                    message: format!("序列化反馈内容失败: {e}"),
                    error_detail: None,
                };
            }
        };
        if json_body.len() > SubmissionUploadLimits::MAX_FEEDBACK_PAYLOAD_BYTES {
            return DirectSubmissionResult {
                success: false,
                submission_id: Some(submission_id),
                issue_number: None,
                bundle_uploaded: false,
                http_status_code: 0,
                message: "反馈内容超出单次提交上限（128 KB），请精简描述后再试。".into(),
                error_detail: None,
            };
        }

        let url = format!("{base_url}{}", DirectSubmissionProtocol::FEEDBACK_PATH);
        let clean_ver = env.app_version.split('+').next().unwrap_or("1.9.0").trim();
        let client = match self.upload_client(&submission_id) {
            Ok(client) => client,
            Err(failure) => return failure,
        };
        let mut req = client
            .post(&url)
            .timeout(Duration::from_secs(20))
            .header(USER_AGENT, format!("SerialTool/{clean_ver}"))
            .header(DirectSubmissionProtocol::APP_VERSION_HEADER, clean_ver)
            .header("Content-Type", "application/json")
            .body(json_body);

        // The dedicated receiver never needs a Worker key or a reader credential.
        let mut dedicated = self.cfg.dedicated_feedback(&base_url);
        if let Some(key) = self.resolve_app_key_for_endpoint(settings, &base_url) {
            // A custom alias for the new receiver must not inherit the old relay's key.
            let mut attach_key = true;
            if self.custom_relay(settings) {
                let health = self
                    .test_endpoint(settings, Some(&base_url), clean_ver)
                    .await;
                dedicated = health
                    .service_name
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case("serialtool-feedback"));
                attach_key = !dedicated && health.supports_logs != Some(false);
            }
            if attach_key {
                req = req.header(DirectSubmissionProtocol::APP_KEY_HEADER, key);
            }
        }

        match req.send().await {
            Ok(r) => {
                let status = r.status().as_u16();
                let body = r.text().await.unwrap_or_default();
                if dedicated && (200..300).contains(&status) {
                    let receipt = serde_json::from_str::<serde_json::Value>(&body).unwrap_or_default();
                    if !matches!(status, 200 | 201)
                        || receipt["ok"] != true
                        || receipt["submissionId"].as_str() != Some(submission_id.as_str())
                        || receipt["receivedAt"].as_str().is_none_or(|s| DateTime::parse_from_rfc3339(s).is_err())
                    {
                        return DirectSubmissionProtocol::parse_submission_response(status, None, &submission_id);
                    }
                }
                DirectSubmissionProtocol::parse_submission_response(
                    status,
                    Some(&body),
                    &submission_id,
                )
            }
            Err(e) => DirectSubmissionResult {
                success: false,
                submission_id: Some(submission_id),
                issue_number: None,
                bundle_uploaded: false,
                http_status_code: 0,
                message: format!("提交意见反馈失败：{e}"),
                error_detail: Some("network_error".into()),
            },
        }
    }

    fn custom_relay(&self, settings: &FeedbackSettingsData) -> bool {
        settings
            .submission_endpoint_url
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
            || self.cfg.built_in_endpoint_url.is_none()
            || self.cfg.built_in_feedback_url == self.cfg.built_in_endpoint_url
    }

    /// Pack sanitized diagnostic ZIP and upload via multipart POST to /api/v1/logs.
    /// Always cleans up the temporary `.zip` after upload completes or fails.
    pub async fn submit_logs_direct(
        &self,
        settings: &FeedbackSettingsData,
        draft: &LogSubmissionDraft,
        env: &DiagnosticEnvironmentInfo,
    ) -> DirectSubmissionResult {
        let Some(base_url) = self.effective_endpoint(settings) else {
            return DirectSubmissionResult {
                success: false,
                submission_id: None,
                issue_number: None,
                bundle_uploaded: false,
                http_status_code: 0,
                message: "尚未配置提交服务器地址，请先填写服务器地址或使用离线导出诊断包".into(),
                error_detail: None,
            };
        };

        // A legacy POST-only or authenticated relay need not expose public health.
        // Only a known or explicitly advertised restriction blocks log submission.
        if self.cfg.dedicated_feedback(&base_url)
            || (self.custom_relay(settings)
                && self
                    .test_endpoint(settings, Some(&base_url), &env.app_version)
                    .await
                    .supports_logs
                    == Some(false))
        {
            return DirectSubmissionResult {
                success: false,
                submission_id: None,
                issue_number: None,
                bundle_uploaded: false,
                http_status_code: 0,
                message: LOGS_UNSUPPORTED.into(),
                error_detail: Some("logs_unsupported".into()),
            };
        }
        let now = Utc::now();
        let submission_id = DirectSubmissionProtocol::generate_submission_id(
            "LOG",
            now.year(),
            now.month(),
            now.day(),
        );
        let bundle_file_name = format!("SerialTool_Diag_{submission_id}.zip");
        let selection = self.resolve_selection(draft);
        let fail = |message: String| DirectSubmissionResult {
            success: false,
            submission_id: Some(submission_id.clone()),
            issue_number: None,
            bundle_uploaded: false,
            http_status_code: 0,
            message,
            error_detail: None,
        };
        // Anonymous temporary file: cleaned up even on cancellation or panic.
        let archive = tempfile::tempfile()
            .map_err(|e| e.to_string())
            .and_then(|file| {
                selection.write_zip(
                    file,
                    env,
                    &self.cfg.redaction_options,
                    Some(&bundle_file_name),
                )
            });
        let (mut file, redaction_count) = match archive {
            Ok(zip) => zip,
            Err(e) => return fail(format!("打包诊断日志失败：{e}")),
        };
        let size = match file.metadata() {
            Ok(meta) => meta.len(),
            Err(e) => return fail(format!("读取诊断包大小失败：{e}")),
        };
        if size > self.cfg.max_upload_bytes {
            let mut result = fail(format!(
                "诊断包体积（{}）超过直传上限（{}），请减少附件或改用离线导出。",
                DiagnosticReportBuilder::format_file_size(size as i64),
                DiagnosticReportBuilder::format_file_size(self.cfg.max_upload_bytes as i64)
            ));
            result.error_detail = Some("payload_too_large".into());
            return result;
        }
        let mut zip_bytes = Vec::with_capacity(size as usize);
        if let Err(e) = file.rewind().and_then(|_| file.read_to_end(&mut zip_bytes)) {
            return fail(format!("读取诊断包失败：{e}"));
        }
        drop(file);

        let clean_ver = env.app_version.split('+').next().unwrap_or("1.9.0").trim();
        let raw_title = if draft.title.trim().is_empty() {
            format!("[日志诊断] Serial Tool v{clean_ver} 问题反馈")
        } else {
            draft.title.trim().to_string()
        };
        let maybe_redact = |text: &str| {
            if draft.redact_privacy {
                PrivacyRedactor::redact(Some(text), Some(&self.cfg.redaction_options))
            } else {
                text.to_string()
            }
        };

        let (summary_md, _) = selection.summary(
            env,
            &self.cfg.redaction_options,
            Some(&bundle_file_name),
            false,
        );
        let metadata = DirectLogMetadataPayload {
            submission_id: submission_id.clone(),
            title: maybe_redact(&raw_title),
            problem_description: maybe_redact(draft.problem_description.trim()),
            reproduction_steps: maybe_redact(draft.reproduction_steps.trim()),
            app_version: env.app_version.trim().to_string(),
            os_version: maybe_redact(env.os_version.trim()),
            redacted: draft.redact_privacy,
            redaction_count,
            packaged_file_count: selection.files.len() + 1,
            bundle_file_name: bundle_file_name.clone(),
            markdown: summary_md,
        };
        #[derive(serde::Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Manifest<'a> {
            #[serde(flatten)]
            metadata: DirectLogMetadataPayload,
            attachments: Vec<&'a str>,
            session_log_count: usize,
            include_app_logs: bool,
            include_crash_logs: bool,
            include_crash_dumps: bool,
            include_session_logs: bool,
        }
        let actual = &selection.draft;
        let metadata_json = match serde_json::to_string(&Manifest {
            metadata,
            attachments: selection
                .files
                .iter()
                .map(|f| f.archive_entry_path.as_str())
                .collect(),
            session_log_count: actual.selected_session_log_paths.len(),
            include_app_logs: actual.include_app_logs,
            include_crash_logs: actual.include_crash_logs,
            include_crash_dumps: actual.include_crash_dumps,
            include_session_logs: actual.include_session_logs,
        }) {
            Ok(json) => json,
            Err(e) => return fail(format!("序列化诊断摘要失败：{e}")),
        };

        let meta_part = match Part::text(metadata_json).mime_str("application/json") {
            Ok(p) => p,
            Err(e) => {
                return DirectSubmissionResult {
                    success: false,
                    submission_id: Some(submission_id),
                    issue_number: None,
                    bundle_uploaded: false,
                    http_status_code: 0,
                    message: format!("构建元数据表单失败: {e}"),
                    error_detail: None,
                };
            }
        };
        let bundle_part = match Part::bytes(zip_bytes)
            .file_name(bundle_file_name)
            .mime_str("application/zip")
        {
            Ok(p) => p,
            Err(e) => {
                return DirectSubmissionResult {
                    success: false,
                    submission_id: Some(submission_id),
                    issue_number: None,
                    bundle_uploaded: false,
                    http_status_code: 0,
                    message: format!("构建压缩包表单失败: {e}"),
                    error_detail: None,
                };
            }
        };

        let form = Form::new()
            .part("metadata", meta_part)
            .part("bundle", bundle_part);

        let url = format!("{base_url}{}", DirectSubmissionProtocol::LOGS_PATH);
        let client = match self.upload_client(&submission_id) {
            Ok(client) => client,
            Err(failure) => return failure,
        };
        let mut req = client
            .post(&url)
            .timeout(Duration::from_secs(60))
            .header(USER_AGENT, format!("SerialTool/{clean_ver}"))
            .header(DirectSubmissionProtocol::APP_VERSION_HEADER, clean_ver)
            .multipart(form);

        if let Some(key) = self.resolve_app_key_for_endpoint(settings, &base_url) {
            req = req.header(DirectSubmissionProtocol::APP_KEY_HEADER, key);
        }

        match req.send().await {
            Ok(r) => {
                let status = r.status().as_u16();
                let body = r.text().await.unwrap_or_default();
                DirectSubmissionProtocol::parse_submission_response(
                    status,
                    Some(&body),
                    &submission_id,
                )
            }
            Err(e) => DirectSubmissionResult {
                success: false,
                submission_id: Some(submission_id),
                issue_number: None,
                bundle_uploaded: false,
                http_status_code: 0,
                message: format!("提交诊断日志失败：{e}"),
                error_detail: Some("network_error".into()),
            },
        }
    }
}

fn category_wire_name(cat: FeedbackCategory) -> &'static str {
    match cat {
        FeedbackCategory::FeatureSuggestion => "FeatureSuggestion",
        FeedbackCategory::BugReport => "BugReport",
        FeedbackCategory::UiUxImprovement => "UiUxImprovement",
        FeedbackCategory::PerformanceIssue => "PerformanceIssue",
        FeedbackCategory::Other => "Other",
    }
}

fn same_origin(a: &str, b: &str) -> bool {
    let (Ok(ua), Ok(ub)) = (url::Url::parse(a), url::Url::parse(b)) else {
        return false;
    };
    ua.scheme().eq_ignore_ascii_case(ub.scheme())
        && ua.host_str().map(str::to_ascii_lowercase) == ub.host_str().map(str::to_ascii_lowercase)
        && ua.port_or_known_default() == ub.port_or_known_default()
}

fn scan_matching(
    dir: &Path,
    prefix: &str,
    suffix: &str,
    kind: DiagnosticLogKind,
    archive_folder: &str,
    default_included: bool,
    max_count: usize,
) -> Vec<DiagnosticLogFileItem> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if !lower.starts_with(prefix) || !lower.ends_with(suffix) {
            continue;
        }
        if let Some(item) = make_log_item(
            &path,
            &format!("{archive_folder}/{name}"),
            kind,
            default_included,
        ) {
            items.push(item);
        }
    }
    items.sort_by(|a, b| b.last_write_utc_secs.cmp(&a.last_write_utc_secs));
    items.truncate(max_count);
    items
}

fn make_log_item(
    path: &Path,
    archive_entry_path: &str,
    kind: DiagnosticLogKind,
    is_included_by_default: bool,
) -> Option<DiagnosticLogFileItem> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || File::open(path).is_err() {
        return None;
    }
    let secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    let file_name = path.file_name()?.to_string_lossy().into_owned();
    Some(DiagnosticLogFileItem {
        file_path: path.to_string_lossy().into_owned(),
        file_name,
        archive_entry_path: archive_entry_path.to_string(),
        kind,
        size_bytes: meta.len(),
        last_write_utc_secs: secs,
        is_included_by_default,
    })
}
