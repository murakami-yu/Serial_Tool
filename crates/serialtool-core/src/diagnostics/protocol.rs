//! Cloudflare Worker direct submission protocol, endpoint validator,
//! submission ID generator, and JSON response parsers.
//!
//! 1:1 port of `SerialTool.Core/Diagnostics/DirectSubmissionModels.cs`.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::diagnostics::report_builder::DiagnosticReportBuilder;

pub struct SubmissionUploadLimits;

impl SubmissionUploadLimits {
    /// Default direct diagnostic zip upload limit: 12 MiB.
    pub const DEFAULT_MAX_UPLOAD_BYTES: u64 = 12 * 1024 * 1024;
    /// Feedback JSON payload limit: 128 KiB.
    pub const MAX_FEEDBACK_PAYLOAD_BYTES: usize = 128 * 1024;
}

/// Validates and normalizes the Cloudflare Worker base URL.
pub struct DiagnosticEndpointValidator;

impl DiagnosticEndpointValidator {
    pub const REMOTE_HTTP_REJECTED_MESSAGE: &'static str = "远程服务器地址必须使用 HTTPS 协议";

    /// Validate & normalize endpoint base URL (remote requires HTTPS; loopback allows HTTP;
    /// strips trailing slashes; rejects userinfo, query, fragment, whitespace/control chars).
    pub fn try_normalize(raw_url: Option<&str>) -> Result<String, String> {
        let Some(raw) = raw_url else {
            return Err("请输入提交服务器地址。".to_owned());
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("请输入提交服务器地址。".to_owned());
        }

        if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("服务器地址不能包含空格或控制字符。".to_owned());
        }
        if trimmed.contains(['?', '#']) {
            return Err("服务器地址不允许包含查询参数（?）或锚点（#）。".to_owned());
        }

        if has_userinfo_delimiter_in_authority(trimmed) {
            return Err("服务器地址不允许包含用户名或密码凭据。".to_owned());
        }

        let Ok(uri) = Url::parse(trimmed) else {
            return Err(
                "服务器地址格式无效，请输入完整的 HTTPS 地址（例如 https://example.workers.dev）。"
                    .to_owned(),
            );
        };

        let is_https = uri.scheme().eq_ignore_ascii_case("https");
        let is_http = uri.scheme().eq_ignore_ascii_case("http");
        if !is_https && !is_http {
            return Err(
                "仅支持 HTTPS 协议地址（本地调试允许 http://localhost 或 http://127.0.0.1）。"
                    .to_owned(),
            );
        }

        if !uri.username().is_empty() || uri.password().is_some() {
            return Err("服务器地址不允许包含用户名或密码凭据。".to_owned());
        }

        let Some(host) = uri.host() else {
            return Err("服务器地址缺少有效的主机名或端口。".to_owned());
        };
        if uri.port_or_known_default().is_none_or(|p| p == 0) {
            return Err("服务器地址缺少有效的主机名或端口。".to_owned());
        }

        if is_http && !is_strict_loopback_host(&host) {
            return Err(Self::REMOTE_HTTP_REJECTED_MESSAGE.to_owned());
        }

        let host_str = match host {
            Host::Domain(d) => d.to_ascii_lowercase(),
            Host::Ipv4(ip) => ip.to_string(),
            Host::Ipv6(ip) => format!("[{ip}]"),
        };
        let scheme = uri.scheme().to_ascii_lowercase();
        let authority = match uri.port() {
            Some(p) => format!("{scheme}://{host_str}:{p}"),
            None => format!("{scheme}://{host_str}"),
        };
        let path = uri.path().trim_end_matches('/');
        if path.is_empty() {
            Ok(authority)
        } else {
            Ok(format!("{authority}{path}"))
        }
    }
}

fn is_strict_loopback_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(d) => d.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(ip) => *ip == Ipv4Addr::LOCALHOST,
        Host::Ipv6(ip) => *ip == Ipv6Addr::LOCALHOST,
    }
}

fn has_userinfo_delimiter_in_authority(raw_url: &str) -> bool {
    let Some(scheme_sep) = raw_url.find("://") else {
        return false;
    };
    let authority_start = scheme_sep + 3;
    let authority_end = raw_url[authority_start..]
        .find('/')
        .map_or(raw_url.len(), |rel| authority_start + rel);
    raw_url[authority_start..authority_end].contains('@')
}

/// Direct submission outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectSubmissionResult {
    pub success: bool,
    pub submission_id: Option<String>,
    pub issue_number: Option<i32>,
    pub bundle_uploaded: bool,
    pub http_status_code: u16,
    pub message: String,
    pub error_detail: Option<String>,
}

/// Health check outcome (`GET /api/v1/health`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointHealthResult {
    pub is_reachable: bool,
    /// Older dual-purpose relays do not advertise a capability flag.
    pub supports_logs: Option<bool>,
    pub supports_feedback: Option<bool>,
    pub service_name: Option<String>,
    pub service_version: Option<String>,
    pub max_upload_bytes: Option<u64>,
    pub message: String,
}

/// JSON request body for `POST /api/v1/feedback` (camelCase wire contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectFeedbackPayload {
    pub submission_id: String,
    pub category: String,
    pub category_label: String,
    pub labels: Vec<String>,
    pub title: String,
    pub description: String,
    pub expected_outcome: String,
    pub include_environment_info: bool,
    pub app_version: String,
    pub os_version: String,
    pub markdown: String,
}

/// Multipart `metadata` JSON part for `POST /api/v1/logs` (camelCase wire contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectLogMetadataPayload {
    pub submission_id: String,
    pub title: String,
    pub problem_description: String,
    pub reproduction_steps: String,
    pub app_version: String,
    pub os_version: String,
    pub redacted: bool,
    pub redaction_count: usize,
    pub packaged_file_count: usize,
    pub bundle_file_name: String,
    pub markdown: String,
}

pub struct DirectSubmissionProtocol;

impl DirectSubmissionProtocol {
    pub const HEALTH_PATH: &'static str = "/api/v1/health";
    pub const FEEDBACK_PATH: &'static str = "/api/v1/feedback";
    pub const LOGS_PATH: &'static str = "/api/v1/logs";

    pub const APP_VERSION_HEADER: &'static str = "X-SerialTool-Version";
    pub const APP_KEY_HEADER: &'static str = "X-SerialTool-App-Key";

    const MAX_ERROR_DETAIL_LENGTH: usize = 240;
    const MAX_SERVER_MESSAGE_LENGTH: usize = 320;

    /// Generate a readable low-collision submission ID (`LOG-20261210-A1B2C3`).
    #[must_use]
    pub fn generate_submission_id(prefix: &str, utc_year: i32, utc_month: u32, utc_day: u32) -> String {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let clean_prefix = sanitize_prefix(prefix);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let rs = RandomState::new();
        let mut h = rs.build_hasher();
        h.write_u64(seq);
        h.write(clean_prefix.as_bytes());
        let val = h.finish() ^ (seq.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let suffix = (val & 0xFF_FFFF) as u32;
        format!("{clean_prefix}-{utc_year:04}{utc_month:02}{utc_day:02}-{suffix:06X}")
    }

    /// Parse HTTP response from `POST /api/v1/logs` or `POST /api/v1/feedback`.
    #[must_use]
    pub fn parse_submission_response(
        status_code: u16,
        response_body: Option<&str>,
        fallback_submission_id: &str,
    ) -> DirectSubmissionResult {
        let is_2xx = (200..=299).contains(&status_code);
        let parsed = parse_submission_json(response_body);

        let resolved_id = parsed
            .submission_id
            .clone()
            .or_else(|| {
                let f = fallback_submission_id.trim();
                if f.is_empty() { None } else { Some(f.to_owned()) }
            });

        if is_2xx {
            if parsed.has_json && parsed.ok == Some(true)
                && fallback_submission_id.starts_with("LOG-") && parsed.bundle_uploaded == Some(false) {
                return DirectSubmissionResult {
                    success: false, submission_id: resolved_id, issue_number: parsed.issue_number,
                    bundle_uploaded: false, http_status_code: status_code,
                    message: "服务器只接收了摘要，未保存诊断包。草稿已保留，请核对后再提交。".into(),
                    error_detail: Some("bundle_not_saved".into()),
                };
            }
            if parsed.has_json && parsed.ok == Some(false) {
                let fail_msg = parsed
                    .server_message
                    .unwrap_or_else(|| "服务器拒绝了本次提交，请稍后重试。".to_owned());
                return DirectSubmissionResult {
                    success: false,
                    submission_id: resolved_id,
                    issue_number: parsed.issue_number,
                    bundle_uploaded: parsed.bundle_uploaded.unwrap_or(false),
                    http_status_code: status_code,
                    message: fail_msg,
                    error_detail: combine_error_detail(
                        parsed.error_code.as_deref(),
                        parsed.error_detail.as_deref(),
                    ),
                };
            }

            if parsed.has_json
                && (parsed.ok == Some(true)
                    || (parsed.error_code.is_none()
                        && (parsed.submission_id.is_some()
                            || parsed.issue_number.is_some())))
            {
                let success_msg = parsed
                    .server_message
                    .unwrap_or_else(|| "提交成功！".to_owned());
                return DirectSubmissionResult {
                    success: true,
                    submission_id: resolved_id,
                    issue_number: parsed.issue_number,
                    bundle_uploaded: parsed.bundle_uploaded.unwrap_or(false),
                    http_status_code: status_code,
                    message: success_msg,
                    error_detail: None,
                };
            }

            return DirectSubmissionResult {
                success: false,
                submission_id: resolved_id,
                issue_number: None,
                bundle_uploaded: false,
                http_status_code: status_code,
                message: "服务器返回了非预期的响应格式，请确认提交服务器地址是否正确。".to_owned(),
                error_detail: truncate_snippet(response_body, Self::MAX_ERROR_DETAIL_LENGTH),
            };
        }

        let message = parsed
            .server_message
            .unwrap_or_else(|| map_submission_http_status_message(status_code));
        let detail = if parsed.has_json {
            combine_error_detail(
                parsed.error_code.as_deref(),
                parsed.error_detail.as_deref(),
            )
        } else {
            truncate_snippet(response_body, Self::MAX_ERROR_DETAIL_LENGTH)
        };

        DirectSubmissionResult {
            success: false,
            submission_id: resolved_id,
            issue_number: parsed.issue_number,
            bundle_uploaded: parsed.bundle_uploaded.unwrap_or(false),
            http_status_code: status_code,
            message,
            error_detail: detail,
        }
    }

    /// Parse HTTP response from `GET /api/v1/health`.
    #[must_use]
    pub fn parse_health_response(status_code: u16, response_body: Option<&str>) -> EndpointHealthResult {
        let is_2xx = (200..=299).contains(&status_code);
        let mut ok: Option<bool> = None;
        let mut service_name: Option<String> = None;
        let mut service_version: Option<String> = None;
        let mut max_upload_bytes: Option<u64> = None;
        let mut issues_enabled: Option<bool> = None;
        let mut supports_logs = None;
        let mut supports_feedback = None;
        let mut server_message: Option<String> = None;
        let mut has_json = false;

        if let Some(body) = response_body
            && !body.trim().is_empty()
            && let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(body)
        {
            has_json = true;
            for (k, v) in map {
                if k.eq_ignore_ascii_case("ok") {
                    ok = v.as_bool();
                } else if k.eq_ignore_ascii_case("service") {
                    service_name = v.as_str().and_then(|s| trim_or_null(s, 80));
                } else if k.eq_ignore_ascii_case("version") {
                    service_version = v.as_str().and_then(|s| trim_or_null(s, 40));
                } else if k.eq_ignore_ascii_case("maxUploadBytes") {
                    if let Some(limit) = v.as_i64()
                        && limit > 0
                    {
                        max_upload_bytes = Some(limit as u64);
                    }
                } else if k.eq_ignore_ascii_case("issuesEnabled") {
                    issues_enabled = v.as_bool();
                } else if k.eq_ignore_ascii_case("supportsLogs") {
                    supports_logs = v.as_bool();
                } else if k.eq_ignore_ascii_case("supportsFeedback") {
                    supports_feedback = v.as_bool();
                } else if k.eq_ignore_ascii_case("message") {
                    server_message = v
                        .as_str()
                        .and_then(|s| trim_or_null(s, Self::MAX_SERVER_MESSAGE_LENGTH));
                }
            }
        }

        // The first version of the private receiver only exposed its name.
        if service_name
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("serialtool-feedback"))
        {
            supports_logs = Some(false);
        }
        if !is_2xx {
            let err_msg = server_message.unwrap_or_else(|| map_health_http_status_message(status_code));
            return EndpointHealthResult {
                is_reachable: false,
                supports_feedback,
                supports_logs,
                service_name,
                service_version,
                max_upload_bytes,
                message: err_msg,
            };
        }

        if !has_json || ok == Some(false) || (ok.is_none() && service_name.is_none()) {
            let msg = if ok == Some(false) {
                server_message.unwrap_or_else(|| {
                    "服务器返回了非预期的健康检查响应，请确认地址是否为 Serial Tool 接收服务。"
                        .to_owned()
                })
            } else {
                "服务器返回了非预期的健康检查响应，请确认地址是否为 Serial Tool 接收服务。"
                    .to_owned()
            };
            return EndpointHealthResult {
                is_reachable: false,
                supports_feedback,
                supports_logs,
                service_name,
                service_version,
                max_upload_bytes,
                message: msg,
            };
        }

        let mut sb = String::from("连接成功");
        if let Some(ref svc) = service_name {
            sb.push('（');
            sb.push_str(svc);
            if let Some(ref ver) = service_version {
                sb.push_str(" v");
                sb.push_str(ver);
            }
            sb.push('）');
        } else if let Some(ref ver) = service_version {
            sb.push_str("（v");
            sb.push_str(ver);
            sb.push('）');
        }

        if let Some(limit) = max_upload_bytes {
            sb.push_str("，单包上限 ");
            sb.push_str(&DiagnosticReportBuilder::format_file_size(limit as i64));
        }

        if issues_enabled == Some(false) {
            sb.push_str("；服务端尚未配置 GitHub Token");
        }

        EndpointHealthResult {
            is_reachable: true,
            supports_feedback,
            supports_logs,
            service_name,
            service_version,
            max_upload_bytes,
            message: sb,
        }
    }
}

#[derive(Default)]
struct ParsedSubmissionJson {
    has_json: bool,
    ok: Option<bool>,
    submission_id: Option<String>,
    issue_number: Option<i32>,
    bundle_uploaded: Option<bool>,
    server_message: Option<String>,
    error_code: Option<String>,
    error_detail: Option<String>,
}

fn parse_submission_json(response_body: Option<&str>) -> ParsedSubmissionJson {
    let mut out = ParsedSubmissionJson::default();
    let Some(body) = response_body else {
        return out;
    };
    if body.trim().is_empty() {
        return out;
    }
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(body) else {
        return out;
    };
    out.has_json = true;
    for (k, v) in map {
        if k.eq_ignore_ascii_case("ok") {
            out.ok = v.as_bool();
        } else if k.eq_ignore_ascii_case("submissionId") {
            out.submission_id = v.as_str().and_then(|s| trim_or_null(s, 80));
        } else if k.eq_ignore_ascii_case("issueNumber") {
            if let Some(n) = v.as_i64()
                && n > 0
                && n <= i64::from(i32::MAX)
            {
                out.issue_number = Some(n as i32);
            }
        } else if k.eq_ignore_ascii_case("bundleUploaded") {
            out.bundle_uploaded = v.as_bool();
        } else if k.eq_ignore_ascii_case("message") {
            out.server_message = v
                .as_str()
                .and_then(|s| trim_or_null(s, DirectSubmissionProtocol::MAX_SERVER_MESSAGE_LENGTH));
        } else if k.eq_ignore_ascii_case("error") {
            out.error_code = v.as_str().and_then(|s| trim_or_null(s, 80));
        } else if k.eq_ignore_ascii_case("errorDetail") || k.eq_ignore_ascii_case("detail") {
            out.error_detail = v
                .as_str()
                .and_then(|s| trim_or_null(s, DirectSubmissionProtocol::MAX_ERROR_DETAIL_LENGTH));
        }
    }
    out
}

fn map_submission_http_status_message(status_code: u16) -> String {
    match status_code {
        301 | 302 | 307 | 308 => {
            format!("服务器返回了重定向（HTTP {status_code}），请填写最终的 HTTPS 接口地址。")
        }
        400 => "提交内容格式无效（HTTP 400），请检查填写内容后重试。".to_owned(),
        401 | 403 => format!("客户端密钥校验失败或服务器拒绝访问（HTTP {status_code}）。"),
        404 => "未找到提交接口（HTTP 404），请检查提交服务器地址是否正确。".to_owned(),
        405 => "服务器不支持当前请求方式（HTTP 405），请检查服务器地址。".to_owned(),
        413 => "提交内容体积超出服务器限制（HTTP 413），请取消勾选内存转储 (.dmp) 或改用离线导出。"
            .to_owned(),
        429 => "提交过于频繁（HTTP 429），请稍后再试。".to_owned(),
        503 => "提交服务暂不可用或尚未完成服务端配置（HTTP 503），请稍后再试或使用离线导出。"
            .to_owned(),
        500..=599 => {
            format!("服务器处理异常（HTTP {status_code}），请稍后再试或使用离线导出。")
        }
        _ => format!("提交失败（HTTP {status_code}）。"),
    }
}

fn map_health_http_status_message(status_code: u16) -> String {
    match status_code {
        301 | 302 | 307 | 308 => {
            format!("服务器返回了重定向（HTTP {status_code}），请填写最终的 HTTPS 接口地址。")
        }
        401 | 403 => format!("服务器拒绝访问（HTTP {status_code}）。"),
        404 => "未找到健康检查接口（/api/v1/health，HTTP 404），请确认服务器地址是否正确。"
            .to_owned(),
        500..=599 => format!("服务器暂不可用（HTTP {status_code}）。"),
        _ => format!("连接失败（HTTP {status_code}）。"),
    }
}

fn sanitize_prefix(prefix: &str) -> String {
    let mut sb = String::with_capacity(prefix.len().min(12));
    for ch in prefix.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            sb.push(ch.to_ascii_uppercase());
            if sb.len() >= 12 {
                break;
            }
        }
    }
    if sb.is_empty() {
        "SUB".to_owned()
    } else {
        sb
    }
}

fn combine_error_detail(error_code: Option<&str>, error_detail: Option<&str>) -> Option<String> {
    match (
        error_code.filter(|s| !s.trim().is_empty()),
        error_detail.filter(|s| !s.trim().is_empty()),
    ) {
        (None, None) => None,
        (None, Some(d)) => Some(d.to_owned()),
        (Some(c), None) => Some(c.to_owned()),
        (Some(c), Some(d)) => Some(format!("{c}: {d}")),
    }
}

fn trim_or_null(value: &str, max_len: usize) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= max_len {
        Some(trimmed.to_owned())
    } else {
        let mut s: String = trimmed.chars().take(max_len).collect();
        s.push('…');
        Some(s)
    }
}

fn truncate_snippet(value: Option<&str>, max_len: usize) -> Option<String> {
    let raw = value?;
    let single = raw.replace(['\r', '\n'], " ");
    let trimmed = single.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= max_len {
        Some(trimmed.to_owned())
    } else {
        let mut s: String = trimmed.chars().take(max_len).collect();
        s.push('…');
        Some(s)
    }
}
