//! Diagnostic log scanner, unread crash detector, offline sanitized `.zip` exporter,
//! and Cloudflare Worker direct-upload client (`/api/v1/health`, `/api/v1/feedback`, `/api/v1/logs`).
//!
//! 1:1 wire contract & host-scoped `X-SerialTool-App-Key` guard matching `DiagnosticSupportService.cs`.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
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
const MAX_TAIL_READ_BYTES: u64 = 262_144;
const FIRST_RUN_CRASH_LOOKBACK_DAYS: i64 = 7;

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
    pub built_in_app_key: Option<String>,
    pub redaction_options: PrivacyRedactionOptions,
    pub max_upload_bytes: u64,
}

pub struct DiagnosticSupportService {
    cfg: DiagnosticServiceConfig,
    http: std::sync::OnceLock<Result<reqwest::Client, String>>,
}

impl DiagnosticSupportService {
    pub fn new(cfg: DiagnosticServiceConfig) -> Result<Self, String> {
        Ok(Self { cfg, http: Default::default() })
    }

    fn client(&self) -> Result<&reqwest::Client, String> {
        self.http.get_or_init(|| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .build()
                .map_err(|e| format!("初始化诊断 HTTP 客户端失败: {e}"))
        }).as_ref().map_err(Clone::clone)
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
        if let Some(ref custom) = settings.submission_endpoint_url
            && let Ok(norm) = DiagnosticEndpointValidator::try_normalize(Some(custom))
        {
            return Some(norm);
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

    /// Resolve effective `X-SerialTool-App-Key` with strict host-scope guard:
    /// NEVER sends the built-in app key to a third-party custom endpoint!
    #[must_use]
    pub fn resolve_app_key_for_endpoint(
        &self,
        settings: &FeedbackSettingsData,
        target_base_url: &str,
    ) -> Option<String> {
        if let Some(ref custom_key) = settings.submission_app_key {
            let trimmed = custom_key.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        if let (Some(built_in_url), Some(built_in_key)) = (
            self.cfg.built_in_endpoint_url.as_deref(),
            self.cfg.built_in_app_key.as_deref(),
        ) && same_origin(built_in_url, target_base_url)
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
                if !name.starts_with("app_")
                    && !name.starts_with("crash_")
                    && name != "session.log"
                {
                    session_logs.push(item);
                }
            }
        }
        session_logs.sort_by(|a, b| b.last_write_utc_secs.cmp(&a.last_write_utc_secs));
        session_logs.truncate(MAX_SESSION_LOG_FILES);

        DiagnosticLogInventory {
            app_logs,
            crash_logs,
            crash_dumps,
            session_logs,
        }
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

    /// Export a sanitized offline diagnostic `.zip` containing `summary.md` and selected logs.
    pub fn export_diagnostic_zip(
        &self,
        draft: &LogSubmissionDraft,
        env: &DiagnosticEnvironmentInfo,
        output_zip_path: &Path,
    ) -> DiagnosticExportResult {
        let inv = self.scan_logs();
        let mut selected: Vec<DiagnosticLogFileItem> = Vec::new();
        if draft.include_app_logs {
            selected.extend(inv.app_logs.clone());
        }
        if draft.include_crash_logs {
            selected.extend(inv.crash_logs.clone());
        }
        if draft.include_crash_dumps {
            selected.extend(inv.crash_dumps.clone());
        }
        if draft.include_session_logs {
            selected.extend(inv.session_logs.clone());
        }

        let app_tail = if draft.include_app_logs {
            inv.app_logs.first().and_then(|f| read_tail_utf8(&f.file_path))
        } else {
            None
        };
        let crash_tail = if draft.include_crash_logs {
            inv.crash_logs
                .iter()
                .find(|f| f.kind == DiagnosticLogKind::CrashLog)
                .and_then(|f| read_tail_utf8(&f.file_path))
        } else {
            None
        };

        let zip_name = output_zip_path.file_name().and_then(|n| n.to_str());
        let (summary_md, mut total_redactions) =
            DiagnosticReportBuilder::build_log_submission_markdown(
                draft,
                env,
                app_tail.as_deref(),
                crash_tail.as_deref(),
                zip_name,
                Some(&self.cfg.redaction_options),
            );

        if let Some(parent) = output_zip_path.parent()
            && let Err(e) = fs::create_dir_all(parent)
        {
            return DiagnosticExportResult {
                success: false,
                zip_path: None,
                packaged_file_count: 0,
                zip_size_bytes: 0,
                redaction_count: total_redactions,
                error_message: Some(format!("创建导出目录失败: {e}")),
            };
        }

        let file = match File::create(output_zip_path) {
            Ok(f) => f,
            Err(e) => {
                return DiagnosticExportResult {
                    success: false,
                    zip_path: None,
                    packaged_file_count: 0,
                    zip_size_bytes: 0,
                    redaction_count: total_redactions,
                    error_message: Some(format!("创建诊断压缩包失败: {e}")),
                };
            }
        };

        let mut zip = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        if let Err(e) = zip
            .start_file("summary.md", opts)
            .and_then(|()| zip.write_all(summary_md.as_bytes()).map_err(Into::into))
        {
            return DiagnosticExportResult {
                success: false,
                zip_path: None,
                packaged_file_count: 0,
                zip_size_bytes: 0,
                redaction_count: total_redactions,
                error_message: Some(format!("写入 summary.md 失败: {e}")),
            };
        }

        let mut packaged = 1usize;
        for item in &selected {
            let Ok(raw_bytes) = fs::read(&item.file_path) else {
                continue;
            };
            let entry_bytes = if item.kind == DiagnosticLogKind::CrashDump {
                raw_bytes
            } else {
                let text = String::from_utf8_lossy(&raw_bytes);
                if draft.redact_privacy {
                    let red = PrivacyRedactor::redact_with_stats(
                        Some(&text),
                        Some(&self.cfg.redaction_options),
                    );
                    total_redactions += red.replacement_count;
                    red.text.into_bytes()
                } else {
                    text.into_owned().into_bytes()
                }
            };
            if zip.start_file(&item.archive_entry_path, opts).is_ok()
                && zip.write_all(&entry_bytes).is_ok()
            {
                packaged += 1;
            }
        }

        if let Err(e) = zip.finish() {
            return DiagnosticExportResult {
                success: false,
                zip_path: None,
                packaged_file_count: packaged,
                zip_size_bytes: 0,
                redaction_count: total_redactions,
                error_message: Some(format!("完成压缩包失败: {e}")),
            };
        }

        let zip_size = fs::metadata(output_zip_path).map_or(0, |m| m.len());
        DiagnosticExportResult {
            success: true,
            zip_path: Some(output_zip_path.to_path_buf()),
            packaged_file_count: packaged,
            zip_size_bytes: zip_size,
            redaction_count: total_redactions,
            error_message: None,
        }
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
            Err(message) => return EndpointHealthResult {
                is_reachable: false,
                service_name: None,
                service_version: None,
                max_upload_bytes: None,
                message,
            },
        };
        let resp = client
            .get(&url)
            .timeout(Duration::from_secs(10))
            .header(USER_AGENT, format!("SerialTool/{app_version}"))
            .header(DirectSubmissionProtocol::APP_VERSION_HEADER, app_version)
            .send()
            .await;

        match resp {
            Ok(r) => {
                let status = r.status().as_u16();
                let body = r.text().await.unwrap_or_default();
                DirectSubmissionProtocol::parse_health_response(status, Some(&body))
            }
            Err(e) => EndpointHealthResult {
                is_reachable: false,
                service_name: None,
                service_version: None,
                max_upload_bytes: None,
                message: format!("连接测试失败：{e}"),
            },
        }
    }

    /// Submit feedback JSON directly (`POST /api/v1/feedback`).
    pub async fn submit_feedback_direct(
        &self,
        settings: &FeedbackSettingsData,
        draft: &FeedbackDraft,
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

        let now = Utc::now();
        let submission_id = DirectSubmissionProtocol::generate_submission_id(
            "FB",
            now.year(),
            now.month(),
            now.day(),
        );
        let (markdown, _) = DiagnosticReportBuilder::build_feedback_markdown(
            draft,
            env,
            Some(&self.cfg.redaction_options),
        );
        let category_label = DiagnosticReportBuilder::category_display_name(draft.category);
        let labels: Vec<String> =
            DiagnosticReportBuilder::category_github_labels(draft.category)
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
                message: format!("提交意见反馈失败：{e}"),
                error_detail: Some("network_error".into()),
            },
        }
    }

    /// Pack sanitized diagnostic `.zip` and upload via `POST /api/v1/logs` (`multipart/form-data`: `metadata` + `bundle`).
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

        let now = Utc::now();
        let submission_id = DirectSubmissionProtocol::generate_submission_id(
            "LOG",
            now.year(),
            now.month(),
            now.day(),
        );
        let bundle_file_name = format!("SerialTool_Diag_{submission_id}.zip");
        let temp_zip = std::env::temp_dir().join(&bundle_file_name);

        let export = self.export_diagnostic_zip(draft, env, &temp_zip);
        if !export.success {
            let _ = fs::remove_file(&temp_zip);
            return DirectSubmissionResult {
                success: false,
                submission_id: Some(submission_id),
                issue_number: None,
                bundle_uploaded: false,
                http_status_code: 0,
                message: export
                    .error_message
                    .unwrap_or_else(|| "打包诊断日志失败。".into()),
                error_detail: None,
            };
        }

        if export.zip_size_bytes > self.cfg.max_upload_bytes {
            let _ = fs::remove_file(&temp_zip);
            return DirectSubmissionResult {
                success: false,
                submission_id: Some(submission_id),
                issue_number: None,
                bundle_uploaded: false,
                http_status_code: 0,
                message: format!(
                    "诊断包体积（{}）超过直传上限（{}），请取消勾选内存转储 (.dmp) 或改用离线导出诊断包 (.zip)。",
                    DiagnosticReportBuilder::format_file_size(export.zip_size_bytes as i64),
                    DiagnosticReportBuilder::format_file_size(self.cfg.max_upload_bytes as i64)
                ),
                error_detail: Some("payload_too_large".into()),
            };
        }

        let zip_bytes = match fs::read(&temp_zip) {
            Ok(b) => b,
            Err(e) => {
                let _ = fs::remove_file(&temp_zip);
                return DirectSubmissionResult {
                    success: false,
                    submission_id: Some(submission_id),
                    issue_number: None,
                    bundle_uploaded: false,
                    http_status_code: 0,
                    message: format!("读取临时诊断包失败: {e}"),
                    error_detail: None,
                };
            }
        };
        let _ = fs::remove_file(&temp_zip);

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

        let (summary_md, _) = DiagnosticReportBuilder::build_log_submission_markdown(
            draft,
            env,
            None,
            None,
            Some(&bundle_file_name),
            Some(&self.cfg.redaction_options),
        );

        let metadata = DirectLogMetadataPayload {
            submission_id: submission_id.clone(),
            title: maybe_redact(&raw_title),
            problem_description: maybe_redact(draft.problem_description.trim()),
            reproduction_steps: maybe_redact(draft.reproduction_steps.trim()),
            app_version: env.app_version.trim().to_string(),
            os_version: maybe_redact(env.os_version.trim()),
            redacted: draft.redact_privacy,
            redaction_count: export.redaction_count,
            packaged_file_count: export.packaged_file_count,
            bundle_file_name: bundle_file_name.clone(),
            markdown: summary_md,
        };
        let metadata_json = serde_json::to_string(&metadata).unwrap_or_else(|_| "{}".into());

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
        && ua.host_str().map(str::to_ascii_lowercase)
            == ub.host_str().map(str::to_ascii_lowercase)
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
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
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

fn read_tail_utf8(path: &str) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len > MAX_TAIL_READ_BYTES {
        let _ = file.seek(SeekFrom::Start(len - MAX_TAIL_READ_BYTES));
    }
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}
