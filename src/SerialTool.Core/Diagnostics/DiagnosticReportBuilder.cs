using System.Globalization;
using System.Text;
using SerialTool.Core.Updating;

namespace SerialTool.Core.Diagnostics;

/// <summary>
/// 诊断报告与用户意见反馈 Markdown 构建器、日志尾部截取、GitHub Issue 安全预填 URL 组装及未读崩溃判定。
/// 纯 C# 零外部依赖逻辑，供桌面服务与单元测试复用。
/// </summary>
public static class DiagnosticReportBuilder
{
    public const string DefaultRepoOwner = "murakami-yu";
    public const string DefaultRepoName = "Serial_Tool";
    public const int MaxGitHubIssueUrlLength = 7200;

    private const int MaxIssueTitleLength = 256;
    private const string TruncationNotice =
        "\n\n---\n> ⚠️ 摘要内容因浏览器 URL 长度限制已自动截断。完整内容请直接粘贴已复制的 Markdown，或将导出的诊断包（.zip）拖拽至此正文区域上传。";

    public static string GetCategoryDisplayName(FeedbackCategory category) => category switch
    {
        FeedbackCategory.FeatureSuggestion => "功能建议",
        FeedbackCategory.BugReport => "缺陷反馈",
        FeedbackCategory.UiUxImprovement => "界面与体验",
        FeedbackCategory.PerformanceIssue => "性能优化",
        _ => "其他",
    };

    public static IReadOnlyList<string> GetCategoryGitHubLabels(FeedbackCategory category) => category switch
    {
        FeedbackCategory.FeatureSuggestion => ["enhancement", "feedback"],
        FeedbackCategory.BugReport => ["bug", "feedback"],
        FeedbackCategory.UiUxImprovement => ["ui/ux", "feedback"],
        FeedbackCategory.PerformanceIssue => ["performance", "feedback"],
        _ => ["feedback"],
    };

    public static string FormatFileSize(long bytes)
    {
        if (bytes <= 0)
            return "0 B";
        if (bytes < 1024)
            return $"{bytes} B";
        if (bytes < 1024L * 1024)
            return string.Create(CultureInfo.InvariantCulture, $"{bytes / 1024.0:F1} KB");
        if (bytes < 1024L * 1024 * 1024)
            return string.Create(CultureInfo.InvariantCulture, $"{bytes / (1024.0 * 1024.0):F2} MB");
        return string.Create(CultureInfo.InvariantCulture, $"{bytes / (1024.0 * 1024.0 * 1024.0):F2} GB");
    }

    public static string ExtractLogTail(string? content, int maxLines = 120, int maxChars = 12000)
    {
        if (string.IsNullOrEmpty(content) || maxLines <= 0 || maxChars <= 0)
            return string.Empty;

        var normalized = content.Replace("\r\n", "\n").Replace('\r', '\n');
        var rawLines = normalized.Split('\n');

        // 去除末尾因换行符结束而产生的单个空行，保留正文内容
        var endExclusive = rawLines.Length;
        while (endExclusive > 0 && rawLines[endExclusive - 1].Length == 0)
            endExclusive--;

        if (endExclusive == 0)
            return string.Empty;

        var startIndex = Math.Max(0, endExclusive - maxLines);
        var sb = new StringBuilder();
        for (var i = startIndex; i < endExclusive; i++)
        {
            if (sb.Length > 0)
                sb.Append('\n');
            sb.Append(rawLines[i]);
        }

        if (sb.Length <= maxChars)
            return sb.ToString();

        // 超出字符上限时保留尾部 maxChars 字符，优先对齐到换行边界并避免截断 UTF-16 代理对
        var joined = sb.ToString();
        var cutIndex = joined.Length - maxChars;
        if (cutIndex < joined.Length && char.IsLowSurrogate(joined[cutIndex]))
            cutIndex++;

        var nextNewline = joined.IndexOf('\n', cutIndex);
        if (nextNewline >= cutIndex && nextNewline + 1 < joined.Length)
            return joined[(nextNewline + 1)..];

        return joined[cutIndex..];
    }

    public static string BuildEnvironmentMarkdown(
        DiagnosticEnvironmentInfo env,
        bool redact,
        PrivacyRedactionOptions? redactionOptions = null)
    {
        ArgumentNullException.ThrowIfNull(env);

        var raw = FormatEnvironmentMarkdownRaw(env);
        return redact ? PrivacyRedactor.Redact(raw, redactionOptions) : raw;
    }

    public static (string Markdown, int RedactionCount) BuildLogSubmissionMarkdown(
        LogSubmissionDraft draft,
        DiagnosticEnvironmentInfo env,
        string? appLogTail,
        string? crashLogTail,
        string? exportedZipFileName = null,
        PrivacyRedactionOptions? redactionOptions = null)
    {
        ArgumentNullException.ThrowIfNull(draft);
        ArgumentNullException.ThrowIfNull(env);

        var sb = new StringBuilder(2048);

        sb.AppendLine("## 问题描述");
        sb.AppendLine(string.IsNullOrWhiteSpace(draft.ProblemDescription)
            ? "（请补充问题现象与发生时机）"
            : draft.ProblemDescription.Trim());
        sb.AppendLine();

        if (!string.IsNullOrWhiteSpace(draft.ReproductionSteps))
        {
            sb.AppendLine("## 复现步骤");
            sb.AppendLine(draft.ReproductionSteps.Trim());
            sb.AppendLine();
        }

        sb.AppendLine("## 运行环境");
        sb.AppendLine(FormatEnvironmentMarkdownRaw(env));
        sb.AppendLine();

        sb.AppendLine("## 日志附件范围");
        sb.AppendLine($"- [{(draft.IncludeAppLogs ? 'x' : ' ')}] 运行日志 (AppLog)");
        sb.AppendLine($"- [{(draft.IncludeCrashLogs ? 'x' : ' ')}] 崩溃与卡顿日志 (CrashLogger)");
        sb.AppendLine($"- [{(draft.IncludeCrashDumps ? 'x' : ' ')}] 内存转储 (.dmp)");
        var selectedSessionCount = draft.IncludeSessionLogs && draft.SelectedSessionLogPaths is not null
            ? draft.SelectedSessionLogPaths.Count
            : 0;
        sb.AppendLine($"- [{(selectedSessionCount > 0 ? 'x' : ' ')}] 串口/终端收发日志（已选 {selectedSessionCount} 份）");
        sb.AppendLine($"- **自动隐私脱敏**: {(draft.RedactPrivacy ? "已开启" : "已关闭")}");

        if (!string.IsNullOrWhiteSpace(exportedZipFileName))
        {
            var safeZipName = Path.GetFileName(exportedZipFileName.Trim());
            if (!string.IsNullOrEmpty(safeZipName))
                sb.AppendLine($"- **诊断压缩包**: `{safeZipName}`（请在 GitHub Issue 编辑框中直接拖拽上传该附件）");
        }

        if (draft.IncludeCrashLogs && !string.IsNullOrWhiteSpace(crashLogTail))
        {
            sb.AppendLine();
            sb.AppendLine("## 最近崩溃 / 卡顿日志摘要");
            AppendFencedBlock(sb, crashLogTail.TrimEnd());
        }

        if (draft.IncludeAppLogs && !string.IsNullOrWhiteSpace(appLogTail))
        {
            sb.AppendLine();
            sb.AppendLine("## 最近运行日志摘要 (AppLog)");
            AppendFencedBlock(sb, appLogTail.TrimEnd());
        }

        var raw = sb.ToString().TrimEnd();
        if (!draft.RedactPrivacy)
            return (raw, 0);

        var redacted = PrivacyRedactor.RedactWithStats(raw, redactionOptions);
        return (redacted.Text, redacted.ReplacementCount);
    }

    public static (string Markdown, int RedactionCount) BuildFeedbackMarkdown(
        FeedbackDraft draft,
        DiagnosticEnvironmentInfo env,
        PrivacyRedactionOptions? redactionOptions = null)
    {
        ArgumentNullException.ThrowIfNull(draft);
        ArgumentNullException.ThrowIfNull(env);

        var sb = new StringBuilder(1024);
        sb.AppendLine("## 反馈类别");
        sb.AppendLine(GetCategoryDisplayName(draft.Category));
        sb.AppendLine();

        sb.AppendLine("## 详细说明");
        sb.AppendLine(string.IsNullOrWhiteSpace(draft.Description)
            ? "（请补充具体建议或使用中遇到的问题）"
            : draft.Description.Trim());

        if (!string.IsNullOrWhiteSpace(draft.ExpectedOutcome))
        {
            sb.AppendLine();
            sb.AppendLine("## 期望效果 / 使用场景");
            sb.AppendLine(draft.ExpectedOutcome.Trim());
        }

        if (draft.IncludeEnvironmentInfo)
        {
            sb.AppendLine();
            sb.AppendLine("## 运行环境（已脱敏）");
            sb.AppendLine(FormatEnvironmentMarkdownRaw(env));
        }

        var raw = sb.ToString().TrimEnd();
        var redacted = PrivacyRedactor.RedactWithStats(raw, redactionOptions);
        return (redacted.Text, redacted.ReplacementCount);
    }

    public static GitHubIssueUrlResult BuildGitHubIssueUrl(
        string title,
        string body,
        IReadOnlyList<string>? labels = null,
        string? template = null,
        string repoOwner = DefaultRepoOwner,
        string repoName = DefaultRepoName)
    {
        var owner = SanitizeRepoSegment(repoOwner, DefaultRepoOwner);
        var repo = SanitizeRepoSegment(repoName, DefaultRepoName);

        var cleanTitle = NormalizeTitle(title);
        var cleanBody = body ?? string.Empty;
        var cleanLabels = NormalizeLabels(labels);
        var cleanTemplate = string.IsNullOrWhiteSpace(template) ? null : template.Trim();

        var prefixUrl = BuildIssueUrlPrefix(owner, repo, cleanTitle, cleanLabels, cleanTemplate);
        var fullUrl = AppendBodyParam(prefixUrl, cleanBody);

        if (fullUrl.Length <= MaxGitHubIssueUrlLength)
        {
            EnsureSafeGitHubUrl(fullUrl);
            return new GitHubIssueUrlResult(fullUrl, WasBodyTruncated: false);
        }

        // 二分搜索可放进 MaxGitHubIssueUrlLength 预算内的最长正文前缀
        var lo = 0;
        var hi = cleanBody.Length;
        var bestUrl = AppendBodyParam(prefixUrl, TruncationNotice.TrimStart());

        while (lo <= hi)
        {
            var mid = lo + ((hi - lo) / 2);
            var candidateBody = ComposeTruncatedBody(cleanBody, mid);
            var candidateUrl = AppendBodyParam(prefixUrl, candidateBody);
            if (candidateUrl.Length <= MaxGitHubIssueUrlLength)
            {
                bestUrl = candidateUrl;
                lo = mid + 1;
            }
            else
            {
                hi = mid - 1;
            }
        }

        // 兜底：若前缀本身较长导致附带提示仍超限，则退回到不含正文的截断提示或仅前缀
        if (bestUrl.Length > MaxGitHubIssueUrlLength)
        {
            var minimalNotice = "内容过长已截断，请直接粘贴已复制的完整摘要。";
            var minimalUrl = AppendBodyParam(prefixUrl, minimalNotice);
            bestUrl = minimalUrl.Length <= MaxGitHubIssueUrlLength ? minimalUrl : prefixUrl;
        }

        EnsureSafeGitHubUrl(bestUrl);
        return new GitHubIssueUrlResult(bestUrl, WasBodyTruncated: true);
    }

    public static bool HasNewCrashSince(
        IReadOnlyList<DiagnosticLogFileItem> crashFiles,
        DateTime? lastAcknowledgedCrashUtc,
        DateTime utcNow,
        int firstRunLookbackDays = 7)
    {
        if (crashFiles is null || crashFiles.Count == 0)
            return false;

        var nowUtc = NormalizeToUtc(utcNow);
        var ackUtc = lastAcknowledgedCrashUtc is { } ack ? NormalizeToUtc(ack) : (DateTime?)null;
        var lookbackCutoff = nowUtc.AddDays(-Math.Max(0, firstRunLookbackDays));

        for (var i = 0; i < crashFiles.Count; i++)
        {
            var item = crashFiles[i];
            if (item.Kind != DiagnosticLogKind.CrashLog)
                continue;

            var itemUtc = NormalizeToUtc(item.LastWriteUtc);
            if (ackUtc.HasValue)
            {
                if (itemUtc > ackUtc.Value)
                    return true;
            }
            else
            {
                if (itemUtc >= lookbackCutoff)
                    return true;
            }
        }

        return false;
    }

    private static string FormatEnvironmentMarkdownRaw(DiagnosticEnvironmentInfo env)
    {
        var appVer = string.IsNullOrWhiteSpace(env.AppVersion) ? "unknown" : env.AppVersion.Trim();
        var osVer = string.IsNullOrWhiteSpace(env.OsVersion) ? "unknown" : env.OsVersion.Trim();
        var dotNet = string.IsNullOrWhiteSpace(env.DotNetVersion) ? "unknown" : env.DotNetVersion.Trim();
        var osArch = string.IsNullOrWhiteSpace(env.OsArchitecture) ? "unknown" : env.OsArchitecture.Trim();
        var procArch = string.IsNullOrWhiteSpace(env.ProcessArchitecture) ? "unknown" : env.ProcessArchitecture.Trim();
        var perfMode = string.IsNullOrWhiteSpace(env.PerformanceMode) ? "auto" : env.PerformanceMode.Trim();
        var activeView = string.IsNullOrWhiteSpace(env.ActiveViewName) ? "调试" : env.ActiveViewName.Trim();
        var connSummary = string.IsNullOrWhiteSpace(env.ConnectionSummary) ? "未连接" : env.ConnectionSummary.Trim();

        var tierText = env.IsLowPower ? "省电档" : "标准档";
        var perfDetail = string.IsNullOrWhiteSpace(env.LowPowerReason)
            ? tierText
            : $"{tierText} / {env.LowPowerReason.Trim()}";

        var sb = new StringBuilder(320);
        sb.AppendLine($"- **软件版本**: `{appVer}`");
        sb.AppendLine($"- **操作系统**: `{osVer}` ({osArch} / 进程 {procArch})");
        sb.AppendLine($"- **.NET 运行时**: `{dotNet}`");
        sb.AppendLine($"- **性能模式**: `{perfMode}`（{perfDetail}）");
        sb.AppendLine($"- **当前视图**: `{activeView}`");
        sb.Append($"- **连接状态**: `{connSummary}`");
        return sb.ToString();
    }

    private static void AppendFencedBlock(StringBuilder sb, string content)
    {
        var fence = content.Contains("```", StringComparison.Ordinal) ? "````" : "```";
        sb.Append(fence).AppendLine("text");
        sb.AppendLine(content);
        sb.Append(fence);
    }

    private static string ComposeTruncatedBody(string fullBody, int prefixLen)
    {
        var safeLen = Math.Clamp(prefixLen, 0, fullBody.Length);
        if (safeLen > 0 && safeLen < fullBody.Length && char.IsHighSurrogate(fullBody[safeLen - 1]))
            safeLen--;

        // 尽量回退到近期换行处，避免把一行日志或 Markdown 语法截成半截
        if (safeLen > 0 && safeLen < fullBody.Length)
        {
            var lastNewline = fullBody.LastIndexOf('\n', safeLen - 1);
            if (lastNewline > 0 && safeLen - lastNewline <= 96)
                safeLen = lastNewline;
        }

        var head = fullBody[..safeLen].TrimEnd();
        var unclosedFence = DetectUnclosedFence(head);
        if (unclosedFence is not null)
            return $"{head}\n{unclosedFence}{TruncationNotice}";

        return head.Length > 0 ? $"{head}{TruncationNotice}" : TruncationNotice.TrimStart();
    }

    private static string? DetectUnclosedFence(string markdown)
    {
        string? openFence = null;
        var lines = markdown.Split('\n');
        for (var i = 0; i < lines.Length; i++)
        {
            var trimmed = lines[i].TrimStart();
            if (trimmed.StartsWith("````", StringComparison.Ordinal))
            {
                openFence = openFence == "````" ? null : (openFence ?? "````");
            }
            else if (trimmed.StartsWith("```", StringComparison.Ordinal))
            {
                openFence = openFence == "```" ? null : (openFence ?? "```");
            }
        }
        return openFence;
    }

    private static string BuildIssueUrlPrefix(
        string owner,
        string repo,
        string title,
        string? labelsCsv,
        string? template)
    {
        var sb = new StringBuilder(256);
        sb.Append("https://github.com/")
          .Append(Uri.EscapeDataString(owner))
          .Append('/')
          .Append(Uri.EscapeDataString(repo))
          .Append("/issues/new");

        var hasQuery = false;
        void AppendParam(string key, string value)
        {
            sb.Append(hasQuery ? '&' : '?');
            hasQuery = true;
            sb.Append(key).Append('=').Append(Uri.EscapeDataString(value));
        }

        if (!string.IsNullOrEmpty(title))
            AppendParam("title", title);

        if (!string.IsNullOrEmpty(labelsCsv))
            AppendParam("labels", labelsCsv);

        if (!string.IsNullOrEmpty(template))
            AppendParam("template", template);

        return sb.ToString();
    }

    private static string AppendBodyParam(string prefixUrl, string body)
    {
        if (string.IsNullOrEmpty(body))
            return prefixUrl;

        var sep = prefixUrl.Contains('?', StringComparison.Ordinal) ? '&' : '?';
        return $"{prefixUrl}{sep}body={Uri.EscapeDataString(body)}";
    }

    private static string NormalizeTitle(string? title)
    {
        if (string.IsNullOrWhiteSpace(title))
            return string.Empty;

        var singleLine = title.Replace("\r", " ").Replace("\n", " ").Trim();
        if (singleLine.Length <= MaxIssueTitleLength)
            return singleLine;

        var cut = MaxIssueTitleLength - 1;
        if (char.IsHighSurrogate(singleLine[cut - 1]))
            cut--;
        return singleLine[..cut] + "…";
    }

    private static string? NormalizeLabels(IReadOnlyList<string>? labels)
    {
        if (labels is null || labels.Count == 0)
            return null;

        var unique = new List<string>(labels.Count);
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        for (var i = 0; i < labels.Count; i++)
        {
            var item = labels[i]?.Trim();
            if (!string.IsNullOrEmpty(item) && seen.Add(item))
                unique.Add(item);
        }

        return unique.Count == 0 ? null : string.Join(",", unique);
    }

    private static string SanitizeRepoSegment(string? value, string fallback)
    {
        if (string.IsNullOrWhiteSpace(value))
            return fallback;

        var trimmed = value.Trim();
        for (var i = 0; i < trimmed.Length; i++)
        {
            var ch = trimmed[i];
            var ok = char.IsAsciiLetterOrDigit(ch) || ch is '-' or '_' or '.';
            if (!ok)
                return fallback;
        }
        return trimmed;
    }

    private static void EnsureSafeGitHubUrl(string url)
    {
        if (!GitHubReleaseParser.IsSafeHttpsGitHubUrl(url))
            throw new InvalidOperationException("生成的 GitHub Issue 链接未通过安全域名校验。");
    }

    private static DateTime NormalizeToUtc(DateTime dt) => dt.Kind switch
    {
        DateTimeKind.Utc => dt,
        DateTimeKind.Local => dt.ToUniversalTime(),
        _ => DateTime.SpecifyKind(dt, DateTimeKind.Utc),
    };
}
