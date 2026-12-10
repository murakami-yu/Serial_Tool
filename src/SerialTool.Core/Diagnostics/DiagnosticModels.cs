namespace SerialTool.Core.Diagnostics;

/// <summary>隐私脱敏上下文选项（调用方传入本机信息以增强路径/主机名/用户名脱敏准确度）。</summary>
public sealed record PrivacyRedactionOptions(
    string? MachineName = null,
    string? UserName = null,
    string? BaseDirectory = null);

/// <summary>隐私脱敏结果：脱敏后文本及替换命中次数。</summary>
public sealed record RedactionResult(
    string Text,
    int ReplacementCount);

/// <summary>诊断日志文件分类。</summary>
public enum DiagnosticLogKind
{
    AppLog,
    CrashLog,
    SessionMarker,
    CrashDump,
    SerialSessionLog,
}

/// <summary>可纳入诊断包或摘要预览的单个日志文件条目。</summary>
public sealed record DiagnosticLogFileItem(
    string FilePath,
    string FileName,
    string ArchiveEntryPath,
    DiagnosticLogKind Kind,
    long SizeBytes,
    DateTime LastWriteUtc,
    bool IsIncludedByDefault);

/// <summary>运行环境快照信息（纯数据模型，供 Core 报告构建与单测使用）。</summary>
public sealed record DiagnosticEnvironmentInfo(
    string AppVersion,
    string OsVersion,
    string DotNetVersion,
    string OsArchitecture,
    string ProcessArchitecture,
    string PerformanceMode,
    bool IsLowPower,
    string LowPowerReason,
    string ActiveViewName,
    string ConnectionSummary);

/// <summary>用户意见反馈类别。</summary>
public enum FeedbackCategory
{
    FeatureSuggestion,
    BugReport,
    UiUxImprovement,
    PerformanceIssue,
    Other,
}

/// <summary>提交日志表单草稿。</summary>
public sealed record LogSubmissionDraft(
    string Title,
    string ProblemDescription,
    string ReproductionSteps,
    bool RedactPrivacy,
    bool IncludeAppLogs,
    bool IncludeCrashLogs,
    bool IncludeCrashDumps,
    bool IncludeSessionLogs,
    IReadOnlyList<string> SelectedSessionLogPaths);

/// <summary>意见反馈表单草稿。</summary>
public sealed record FeedbackDraft(
    FeedbackCategory Category,
    string Title,
    string Description,
    string ExpectedOutcome,
    bool IncludeEnvironmentInfo);

/// <summary>GitHub Issue 预填链接构建结果。</summary>
public sealed record GitHubIssueUrlResult(
    string Url,
    bool WasBodyTruncated);
