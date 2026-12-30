//! Diagnostic report & feedback Markdown builder, log tail extractor,
//! safe GitHub Issue URL builder, and unread crash detection.
//!
//! 1:1 port of `SerialTool.Core/Diagnostics/DiagnosticReportBuilder.cs`.

use crate::diagnostics::models::{
    DiagnosticEnvironmentInfo, DiagnosticLogFileItem, DiagnosticLogKind, FeedbackCategory,
    FeedbackDraft, GitHubIssueUrlResult, LogSubmissionDraft, PrivacyRedactionOptions,
};
use crate::diagnostics::redactor::PrivacyRedactor;
use crate::updating::github::{GitHubReleaseParser, percent_encode_component};

pub struct DiagnosticReportBuilder;

impl DiagnosticReportBuilder {
    pub const DEFAULT_REPO_OWNER: &'static str = "murakami-yu";
    pub const DEFAULT_REPO_NAME: &'static str = "Serial_Tool";
    pub const MAX_GITHUB_ISSUE_URL_LENGTH: usize = 7200;

    const MAX_ISSUE_TITLE_LENGTH: usize = 256;
    const TRUNCATION_NOTICE: &'static str = "\n\n---\n> ⚠️ 摘要内容因浏览器 URL 长度限制已自动截断。完整内容请直接粘贴已复制的 Markdown，或将导出的诊断包（.zip）拖拽至此正文区域上传。";

    #[must_use]
    pub const fn category_display_name(category: FeedbackCategory) -> &'static str {
        match category {
            FeedbackCategory::FeatureSuggestion => "功能建议",
            FeedbackCategory::BugReport => "缺陷反馈",
            FeedbackCategory::UiUxImprovement => "界面与体验",
            FeedbackCategory::PerformanceIssue => "性能优化",
            FeedbackCategory::Other => "其他",
        }
    }

    #[must_use]
    pub const fn category_github_labels(category: FeedbackCategory) -> &'static [&'static str] {
        match category {
            FeedbackCategory::FeatureSuggestion => &["enhancement", "feedback"],
            FeedbackCategory::BugReport => &["bug", "feedback"],
            FeedbackCategory::UiUxImprovement => &["ui/ux", "feedback"],
            FeedbackCategory::PerformanceIssue => &["performance", "feedback"],
            FeedbackCategory::Other => &["feedback"],
        }
    }

    #[must_use]
    pub fn format_file_size(bytes: i64) -> String {
        if bytes <= 0 {
            return "0 字节".to_owned();
        }
        if bytes < 1024 {
            return format!("{bytes} 字节");
        }
        if bytes < 1024 * 1024 {
            return format!("{:.1} KB", (bytes as f64) / 1024.0);
        }
        if bytes < 1024 * 1024 * 1024 {
            return format!("{:.2} MB", (bytes as f64) / (1024.0 * 1024.0));
        }
        format!("{:.2} GB", (bytes as f64) / (1024.0 * 1024.0 * 1024.0))
    }

    #[must_use]
    pub fn extract_log_tail(content: Option<&str>, max_lines: usize, max_chars: usize) -> String {
        let Some(content) = content else {
            return String::new();
        };
        if content.is_empty() || max_lines == 0 || max_chars == 0 {
            return String::new();
        }

        let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
        let raw_lines: Vec<&str> = normalized.split('\n').collect();
        let mut end_exclusive = raw_lines.len();
        while end_exclusive > 0 && raw_lines[end_exclusive - 1].is_empty() {
            end_exclusive -= 1;
        }
        if end_exclusive == 0 {
            return String::new();
        }

        let start_index = end_exclusive.saturating_sub(max_lines);
        let joined = raw_lines[start_index..end_exclusive].join("\n");
        let char_count = joined.chars().count();
        if char_count <= max_chars {
            return joined;
        }

        let skip_chars = char_count - max_chars;
        let cut_byte = joined
            .char_indices()
            .nth(skip_chars)
            .map_or(joined.len(), |(bi, _)| bi);
        let tail = &joined[cut_byte..];
        if let Some(nl_rel) = tail.find('\n')
            && nl_rel + 1 < tail.len()
        {
            return tail[nl_rel + 1..].to_owned();
        }
        tail.to_owned()
    }

    #[must_use]
    pub fn build_environment_markdown(
        env: &DiagnosticEnvironmentInfo,
        redact: bool,
        redaction_options: Option<&PrivacyRedactionOptions>,
    ) -> String {
        let raw = format_environment_markdown_raw(env);
        if redact {
            PrivacyRedactor::redact(Some(&raw), redaction_options)
        } else {
            raw
        }
    }

    #[must_use]
    pub fn build_log_submission_markdown(
        draft: &LogSubmissionDraft,
        env: &DiagnosticEnvironmentInfo,
        app_log_tail: Option<&str>,
        crash_log_tail: Option<&str>,
        exported_zip_file_name: Option<&str>,
        redaction_options: Option<&PrivacyRedactionOptions>,
    ) -> (String, usize) {
        let mut sb = String::with_capacity(2048);

        append_title(&mut sb, &draft.title);
        sb.push_str("## 问题描述\n");
        if draft.problem_description.trim().is_empty() {
            sb.push_str("（请补充问题现象与发生时机）\n\n");
        } else {
            sb.push_str(draft.problem_description.trim());
            sb.push_str("\n\n");
        }

        if !draft.reproduction_steps.trim().is_empty() {
            sb.push_str("## 复现步骤\n");
            sb.push_str(draft.reproduction_steps.trim());
            sb.push_str("\n\n");
        }

        sb.push_str("## 运行环境\n");
        sb.push_str(&format_environment_markdown_raw(env));
        sb.push_str("\n\n");

        sb.push_str("## 日志附件范围\n");
        sb.push_str(&format!(
            "- [{}] 运行日志 (AppLog)\n",
            if draft.include_app_logs { 'x' } else { ' ' }
        ));
        sb.push_str(&format!(
            "- [{}] 崩溃与卡顿日志 (CrashLogger)\n",
            if draft.include_crash_logs { 'x' } else { ' ' }
        ));
        sb.push_str(&format!(
            "- [{}] 内存转储 (.dmp)\n",
            if draft.include_crash_dumps { 'x' } else { ' ' }
        ));
        let selected_session_count = if draft.include_session_logs {
            draft.selected_session_log_paths.len()
        } else {
            0
        };
        sb.push_str(&format!(
            "- [{}] 串口/终端收发日志（已选 {} 份）\n",
            if selected_session_count > 0 { 'x' } else { ' ' },
            selected_session_count
        ));
        sb.push_str(&format!(
            "- **自动隐私脱敏**: {}\n",
            if draft.redact_privacy { "已开启" } else { "已关闭" }
        ));

        if let Some(zip) = exported_zip_file_name.map(str::trim).filter(|s| !s.is_empty()) {
            let safe_zip_name = zip.rsplit(['/', '\\']).next().unwrap_or(zip);
            if !safe_zip_name.is_empty() {
                sb.push_str(&format!(
                    "- **诊断压缩包**: `{safe_zip_name}`\n"
                ));
            }
        }

        if draft.include_crash_logs
            && let Some(tail) = crash_log_tail
            && !tail.trim().is_empty()
        {
            sb.push_str("\n## 最近崩溃 / 卡顿日志摘要\n");
            append_fenced_block(&mut sb, tail.trim_end());
        }

        if draft.include_app_logs
            && let Some(tail) = app_log_tail
            && !tail.trim().is_empty()
        {
            sb.push_str("\n## 最近运行日志摘要 (AppLog)\n");
            append_fenced_block(&mut sb, tail.trim_end());
        }

        let raw = sb.trim_end().to_owned();
        if !draft.redact_privacy {
            return (raw, 0);
        }

        let res = PrivacyRedactor::redact_with_stats(Some(&raw), redaction_options);
        (res.text, res.replacement_count)
    }

    #[must_use]
    pub fn build_feedback_markdown(
        draft: &FeedbackDraft,
        env: &DiagnosticEnvironmentInfo,
        redaction_options: Option<&PrivacyRedactionOptions>,
    ) -> (String, usize) {
        let mut sb = String::with_capacity(1024);
        append_title(&mut sb, &draft.title);
        sb.push_str("## 反馈类别\n");
        sb.push_str(Self::category_display_name(draft.category));
        sb.push_str("\n\n");

        sb.push_str("## 详细说明\n");
        if draft.description.trim().is_empty() {
            sb.push_str("（请补充具体建议或使用中遇到的问题）");
        } else {
            sb.push_str(draft.description.trim());
        }

        if !draft.expected_outcome.trim().is_empty() {
            sb.push_str("\n\n## 期望效果 / 使用场景\n");
            sb.push_str(draft.expected_outcome.trim());
        }

        if draft.include_environment_info {
            sb.push_str("\n\n## 运行环境（已脱敏）\n");
            sb.push_str(&format_environment_markdown_raw(env));
        }

        let raw = sb.trim_end().to_owned();
        let res = PrivacyRedactor::redact_with_stats(Some(&raw), redaction_options);
        (res.text, res.replacement_count)
    }

    #[must_use]
    pub fn build_github_issue_url(
        title: &str,
        body: &str,
        labels: Option<&[&str]>,
        template: Option<&str>,
        repo_owner: Option<&str>,
        repo_name: Option<&str>,
    ) -> GitHubIssueUrlResult {
        let owner = sanitize_repo_segment(repo_owner, Self::DEFAULT_REPO_OWNER);
        let repo = sanitize_repo_segment(repo_name, Self::DEFAULT_REPO_NAME);

        let clean_title = normalize_title(title);
        let clean_labels = normalize_labels(labels);
        let clean_template = template.map(str::trim).filter(|s| !s.is_empty());

        let prefix_url = build_issue_url_prefix(
            &owner,
            &repo,
            &clean_title,
            clean_labels.as_deref(),
            clean_template,
        );
        let full_url = append_body_param(&prefix_url, body);

        if full_url.len() <= Self::MAX_GITHUB_ISSUE_URL_LENGTH {
            debug_assert!(GitHubReleaseParser::is_safe_https_github_url(Some(&full_url)));
            return GitHubIssueUrlResult {
                url: full_url,
                was_body_truncated: false,
            };
        }

        let char_offsets: Vec<usize> = body.char_indices().map(|(bi, _)| bi).collect();
        let total_chars = char_offsets.len();
        let mut lo = 0usize;
        let mut hi = total_chars;
        let mut best_url = append_body_param(&prefix_url, Self::TRUNCATION_NOTICE.trim_start());

        while lo <= hi {
            let mid = lo + ((hi - lo) / 2);
            let byte_cut = if mid >= total_chars {
                body.len()
            } else {
                char_offsets[mid]
            };
            let candidate_body = compose_truncated_body(body, byte_cut);
            let candidate_url = append_body_param(&prefix_url, &candidate_body);
            if candidate_url.len() <= Self::MAX_GITHUB_ISSUE_URL_LENGTH {
                best_url = candidate_url;
                lo = mid + 1;
            } else {
                if mid == 0 {
                    break;
                }
                hi = mid - 1;
            }
        }

        if best_url.len() > Self::MAX_GITHUB_ISSUE_URL_LENGTH {
            let minimal_notice = "内容过长已截断，请直接粘贴已复制的完整摘要。";
            let minimal_url = append_body_param(&prefix_url, minimal_notice);
            best_url = if minimal_url.len() <= Self::MAX_GITHUB_ISSUE_URL_LENGTH {
                minimal_url
            } else {
                prefix_url
            };
        }

        debug_assert!(GitHubReleaseParser::is_safe_https_github_url(Some(&best_url)));
        GitHubIssueUrlResult {
            url: best_url,
            was_body_truncated: true,
        }
    }

    #[must_use]
    pub fn has_new_crash_since(
        crash_files: &[DiagnosticLogFileItem],
        last_acknowledged_crash_utc_secs: Option<i64>,
        utc_now_secs: i64,
        first_run_lookback_days: i64,
    ) -> bool {
        if crash_files.is_empty() {
            return false;
        }
        let lookback_cutoff = utc_now_secs - first_run_lookback_days.max(0) * 86_400;
        for item in crash_files {
            if item.kind != DiagnosticLogKind::CrashLog {
                continue;
            }
            match last_acknowledged_crash_utc_secs {
                Some(ack) => {
                    if item.last_write_utc_secs > ack {
                        return true;
                    }
                }
                None => {
                    if item.last_write_utc_secs >= lookback_cutoff {
                        return true;
                    }
                }
            }
        }
        false
    }
}

fn append_title(sb: &mut String, title: &str) {
    if !title.trim().is_empty() {
        sb.push_str("# ");
        sb.push_str(title.trim());
        sb.push_str("\n\n");
    }
}

fn format_environment_markdown_raw(env: &DiagnosticEnvironmentInfo) -> String {
    fn field<'a>(s: &'a str, fallback: &'a str) -> &'a str {
        let t = s.trim();
        if t.is_empty() { fallback } else { t }
    }
    let app_ver = field(&env.app_version, "unknown");
    let os_ver = field(&env.os_version, "unknown");
    let dot_net = field(&env.dot_net_version, "unknown");
    let os_arch = field(&env.os_architecture, "unknown");
    let proc_arch = field(&env.process_architecture, "unknown");
    let perf_mode = field(&env.performance_mode, "auto");
    let active_view = field(&env.active_view_name, "调试");
    let conn_summary = field(&env.connection_summary, "未连接");

    let tier_text = if env.is_low_power { "省电档" } else { "标准档" };
    let perf_detail = if env.low_power_reason.trim().is_empty() {
        tier_text.to_owned()
    } else {
        format!("{tier_text} / {}", env.low_power_reason.trim())
    };

    format!(
        "- **软件版本**: `{app_ver}`\n- **操作系统**: `{os_ver}` ({os_arch} / 进程 {proc_arch})\n- **.NET 运行时**: `{dot_net}`\n- **性能模式**: `{perf_mode}`（{perf_detail}）\n- **当前视图**: `{active_view}`\n- **连接状态**: `{conn_summary}`"
    )
}

fn append_fenced_block(sb: &mut String, content: &str) {
    let fence = if content.contains("```") { "````" } else { "```" };
    sb.push_str(fence);
    sb.push_str("text\n");
    sb.push_str(content);
    sb.push('\n');
    sb.push_str(fence);
}

fn compose_truncated_body(full_body: &str, byte_cut: usize) -> String {
    let mut safe_cut = byte_cut.min(full_body.len());
    while safe_cut > 0 && !full_body.is_char_boundary(safe_cut) {
        safe_cut -= 1;
    }

    if safe_cut > 0 && safe_cut < full_body.len() {
        if let Some(last_nl) = full_body[..safe_cut].rfind('\n')
            && last_nl > 0
            && safe_cut - last_nl <= 96
        {
            safe_cut = last_nl;
        }
    }

    let head = full_body[..safe_cut].trim_end();
    if let Some(unclosed) = detect_unclosed_fence(head) {
        return format!("{head}\n{unclosed}{}", DiagnosticReportBuilder::TRUNCATION_NOTICE);
    }
    if head.is_empty() {
        DiagnosticReportBuilder::TRUNCATION_NOTICE.trim_start().to_owned()
    } else {
        format!("{head}{}", DiagnosticReportBuilder::TRUNCATION_NOTICE)
    }
}

fn detect_unclosed_fence(markdown: &str) -> Option<&'static str> {
    let mut open_fence: Option<&'static str> = None;
    for line in markdown.split('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("````") {
            open_fence = if open_fence == Some("````") {
                None
            } else {
                open_fence.or(Some("````"))
            };
        } else if trimmed.starts_with("```") {
            open_fence = if open_fence == Some("```") {
                None
            } else {
                open_fence.or(Some("```"))
            };
        }
    }
    open_fence
}

fn build_issue_url_prefix(
    owner: &str,
    repo: &str,
    title: &str,
    labels_csv: Option<&str>,
    template: Option<&str>,
) -> String {
    let mut sb = format!(
        "https://github.com/{}/{}/issues/new",
        percent_encode_component(owner),
        percent_encode_component(repo)
    );
    let mut has_query = false;
    let mut append = |k: &str, v: &str| {
        sb.push(if has_query { '&' } else { '?' });
        has_query = true;
        sb.push_str(k);
        sb.push('=');
        sb.push_str(&percent_encode_component(v));
    };
    if !title.is_empty() {
        append("title", title);
    }
    if let Some(l) = labels_csv {
        append("labels", l);
    }
    if let Some(t) = template {
        append("template", t);
    }
    sb
}

fn append_body_param(prefix_url: &str, body: &str) -> String {
    if body.is_empty() {
        return prefix_url.to_owned();
    }
    let sep = if prefix_url.contains('?') { '&' } else { '?' };
    format!("{prefix_url}{sep}body={}", percent_encode_component(body))
}

fn normalize_title(title: &str) -> String {
    let single = title.replace(['\r', '\n'], " ");
    let trimmed = single.trim();
    if trimmed.chars().count() <= DiagnosticReportBuilder::MAX_ISSUE_TITLE_LENGTH {
        return trimmed.to_owned();
    }
    let mut out: String = trimmed
        .chars()
        .take(DiagnosticReportBuilder::MAX_ISSUE_TITLE_LENGTH - 1)
        .collect();
    out.push('…');
    out
}

fn normalize_labels(labels: Option<&[&str]>) -> Option<String> {
    let labels = labels?;
    let mut unique: Vec<String> = Vec::with_capacity(labels.len());
    for raw in labels {
        let item = raw.trim();
        if !item.is_empty() && !unique.iter().any(|u| u.eq_ignore_ascii_case(item)) {
            unique.push(item.to_owned());
        }
    }
    if unique.is_empty() {
        None
    } else {
        Some(unique.join(","))
    }
}

fn sanitize_repo_segment(value: Option<&str>, fallback: &str) -> String {
    let Some(raw) = value.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback.to_owned();
    };
    if raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        raw.to_owned()
    } else {
        fallback.to_owned()
    }
}
