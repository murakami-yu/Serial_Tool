//! Privacy redaction engine, diagnostic report builder, endpoint validator,
//! and Cloudflare Worker direct-submission protocol models.

pub mod models;
pub mod protocol;
pub mod redactor;
pub mod report_builder;

pub use models::{
    DiagnosticEnvironmentInfo, DiagnosticLogFileItem, DiagnosticLogKind, FeedbackCategory,
    FeedbackDraft, GitHubIssueUrlResult, LogSubmissionDraft, PrivacyRedactionOptions,
    RedactionResult,
};
pub use protocol::{
    DiagnosticEndpointValidator, DirectFeedbackPayload, DirectLogMetadataPayload,
    DirectSubmissionProtocol, DirectSubmissionResult, EndpointHealthResult,
    SubmissionUploadLimits,
};
pub use redactor::PrivacyRedactor;
pub use report_builder::DiagnosticReportBuilder;
