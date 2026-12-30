//! Diagnostic models shared between report builder, redactor, and submission protocol.
//!
//! 1:1 port of `SerialTool.Core/Diagnostics/DiagnosticModels.cs`.

/// Context options for privacy redaction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrivacyRedactionOptions {
    pub machine_name: Option<String>,
    pub user_name: Option<String>,
    pub base_directory: Option<String>,
}

/// Redaction result: redacted text + replacement count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactionResult {
    pub text: String,
    pub replacement_count: usize,
}

/// Diagnostic log file classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticLogKind {
    AppLog,
    CrashLog,
    SessionMarker,
    CrashDump,
    SerialSessionLog,
}

/// Single diagnostic log file item (timestamp stored as UTC Unix seconds for zero-dep portability).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticLogFileItem {
    pub file_path: String,
    pub file_name: String,
    pub archive_entry_path: String,
    pub kind: DiagnosticLogKind,
    pub size_bytes: u64,
    pub last_write_utc_secs: i64,
    pub is_included_by_default: bool,
}

/// Runtime environment snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticEnvironmentInfo {
    pub app_version: String,
    pub os_version: String,
    pub dot_net_version: String,
    pub os_architecture: String,
    pub process_architecture: String,
    pub performance_mode: String,
    pub is_low_power: bool,
    pub low_power_reason: String,
    pub active_view_name: String,
    pub connection_summary: String,
}

/// User feedback category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FeedbackCategory {
    FeatureSuggestion,
    BugReport,
    UiUxImprovement,
    PerformanceIssue,
    Other,
}

/// Log submission draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogSubmissionDraft {
    pub title: String,
    pub problem_description: String,
    pub reproduction_steps: String,
    pub redact_privacy: bool,
    pub include_app_logs: bool,
    pub include_crash_logs: bool,
    pub include_crash_dumps: bool,
    pub include_session_logs: bool,
    pub selected_session_log_paths: Vec<String>,
}

/// Feedback form draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedbackDraft {
    pub category: FeedbackCategory,
    pub title: String,
    pub description: String,
    pub expected_outcome: String,
    pub include_environment_info: bool,
}

/// Pre-filled GitHub Issue URL result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubIssueUrlResult {
    pub url: String,
    pub was_body_truncated: bool,
}
