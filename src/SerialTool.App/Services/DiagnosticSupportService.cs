using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.IO.Compression;
using System.Runtime.InteropServices;
using System.Text;
using SerialTool.Core.Diagnostics;
using SerialTool.Core.Updating;

namespace SerialTool.App.Services;

/// <summary>本地扫描到的各类诊断日志文件清单。</summary>
public sealed record DiagnosticLogInventory(
    IReadOnlyList<DiagnosticLogFileItem> AppLogs,
    IReadOnlyList<DiagnosticLogFileItem> CrashLogs,
    IReadOnlyList<DiagnosticLogFileItem> CrashDumps,
    IReadOnlyList<DiagnosticLogFileItem> SessionLogs);

/// <summary>尚未被用户确认的近期崩溃/卡顿日志摘要。</summary>
public sealed record UnreadCrashSummary(
    int CrashCount,
    string LatestCrashFileName,
    DateTime LatestCrashUtc);

/// <summary>日志提交摘要实时预览结果。</summary>
public sealed record DiagnosticPreviewResult(
    string Markdown,
    int RedactionCount,
    int IncludedFileCount,
    long EstimatedRawBytes);

/// <summary>离线诊断压缩包（.zip）导出结果。</summary>
public sealed record DiagnosticExportResult(
    bool Success,
    string? ZipPath,
    int PackagedFileCount,
    long ZipSizeBytes,
    int RedactionCount,
    string? ErrorMessage);

/// <summary>
/// 桌面端诊断日志扫描、未读崩溃提醒、离线脱敏压缩包（.zip）导出及 GitHub Issue 预填跳转服务。
/// 内部构造函数支持注入隔离目录与配置读写委托，便于单元测试在不触碰真实 Config/ 与 Logs/ 的前提下全链路验证。
/// </summary>
public sealed class DiagnosticSupportService
{
    private const int MaxAppLogFiles = 10;
    private const int MaxCrashLogFiles = 10;
    private const int MaxCrashDumpFiles = 5;
    private const int MaxSessionLogFiles = 20;
    private const int MaxTailReadBytes = 262_144;
    private const int FirstRunCrashLookbackDays = 7;

    private static readonly UTF8Encoding Utf8NoBom = new(encoderShouldEmitUTF8Identifier: false);
    private static readonly FeedbackSettingsStore DefaultSettingsStore = new();

    public static DiagnosticSupportService Default { get; } = new();

    private readonly Func<string> _getAppLogDir;
    private readonly Func<string> _getCrashLogDir;
    private readonly Func<IReadOnlyList<string>> _getSessionLogDirs;
    private readonly Func<string> _getLogsRootDir;
    private readonly Func<string> _getDefaultExportDir;
    private readonly Func<FeedbackSettingsData> _loadSettings;
    private readonly Action<FeedbackSettingsData> _saveSettings;
    private readonly Func<DateTime> _utcNow;
    private readonly Action _flushAppLog;
    private readonly Func<PrivacyRedactionOptions> _getRedactionOptions;
    private readonly Action<string> _logInfo;
    private readonly Action<string, Exception?> _logWarn;

    private DiagnosticSupportService()
    {
        _getAppLogDir = static () => AppLog.Dir;
        _getCrashLogDir = static () => CrashLogger.Dir;
        _getSessionLogDirs = static () =>
        [
            ConfigStorage.DefaultLogsDir,
            Path.Combine(ConfigStorage.DefaultLogsDir, "terminal"),
        ];
        _getLogsRootDir = static () => ConfigStorage.DefaultLogsDir;
        _getDefaultExportDir = static () => Path.Combine(ConfigStorage.DefaultLogsDir, "diagnostics");
        _loadSettings = static () => DefaultSettingsStore.Load();
        _saveSettings = static s => DefaultSettingsStore.Save(s);
        _utcNow = static () => DateTime.UtcNow;
        _flushAppLog = static () => AppLog.Flush();
        _getRedactionOptions = static () => new PrivacyRedactionOptions(
            MachineName: Environment.MachineName,
            UserName: Environment.UserName,
            BaseDirectory: AppContext.BaseDirectory);
        _logInfo = static msg => AppLog.Info(msg);
        _logWarn = static (msg, ex) => AppLog.Warn(msg, ex);
    }

    internal DiagnosticSupportService(
        string appLogDir,
        string crashLogDir,
        IReadOnlyList<string> sessionLogDirs,
        Func<FeedbackSettingsData> loadSettings,
        Action<FeedbackSettingsData> saveSettings,
        Func<DateTime>? utcNow = null,
        Action? flushAppLog = null,
        PrivacyRedactionOptions? redactionOptions = null,
        string? defaultExportDir = null)
    {
        ArgumentNullException.ThrowIfNull(appLogDir);
        ArgumentNullException.ThrowIfNull(crashLogDir);
        ArgumentNullException.ThrowIfNull(sessionLogDirs);
        ArgumentNullException.ThrowIfNull(loadSettings);
        ArgumentNullException.ThrowIfNull(saveSettings);

        var sessionDirCopy = sessionLogDirs.ToArray();
        var resolvedExportDir = string.IsNullOrWhiteSpace(defaultExportDir)
            ? Path.Combine(appLogDir, "diagnostics")
            : defaultExportDir;
        var resolvedLogsRoot = Path.GetDirectoryName(appLogDir) ?? appLogDir;

        _getAppLogDir = () => appLogDir;
        _getCrashLogDir = () => crashLogDir;
        _getSessionLogDirs = () => sessionDirCopy;
        _getLogsRootDir = () => resolvedLogsRoot;
        _getDefaultExportDir = () => resolvedExportDir;
        _loadSettings = loadSettings;
        _saveSettings = saveSettings;
        _utcNow = utcNow ?? (static () => DateTime.UtcNow);
        _flushAppLog = flushAppLog ?? (static () => { });
        _getRedactionOptions = () => redactionOptions ?? new PrivacyRedactionOptions(
            MachineName: Environment.MachineName,
            UserName: Environment.UserName,
            BaseDirectory: AppContext.BaseDirectory);
        _logInfo = static _ => { };
        _logWarn = static (_, _) => { };
    }

    public DiagnosticLogInventory ScanLogs()
    {
        var appLogDir = _getAppLogDir();
        var crashLogDir = _getCrashLogDir();
        var sessionLogDirs = _getSessionLogDirs();

        var appLogs = ScanMatchingFiles(
            appLogDir,
            "app_*.log",
            DiagnosticLogKind.AppLog,
            archiveFolder: "app_logs",
            isIncludedByDefault: true,
            maxCount: MaxAppLogFiles);

        var crashLogs = new List<DiagnosticLogFileItem>(MaxCrashLogFiles + 1);
        crashLogs.AddRange(ScanMatchingFiles(
            crashLogDir,
            "crash_*.log",
            DiagnosticLogKind.CrashLog,
            archiveFolder: "crash_logs",
            isIncludedByDefault: true,
            maxCount: MaxCrashLogFiles));

        var sessionMarkerPath = Path.Combine(crashLogDir, "session.log");
        if (TryCreateLogItem(
                sessionMarkerPath,
                "crash_logs/session.log",
                DiagnosticLogKind.SessionMarker,
                isIncludedByDefault: true,
                out var markerItem)
            && markerItem is not null)
        {
            crashLogs.Add(markerItem);
        }

        var crashDumps = ScanMatchingFiles(
            crashLogDir,
            "crash_*.dmp",
            DiagnosticLogKind.CrashDump,
            archiveFolder: "crash_dumps",
            isIncludedByDefault: false,
            maxCount: MaxCrashDumpFiles);

        var excludedPaths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var item in appLogs) excludedPaths.Add(Path.GetFullPath(item.FilePath));
        foreach (var item in crashLogs) excludedPaths.Add(Path.GetFullPath(item.FilePath));
        foreach (var item in crashDumps) excludedPaths.Add(Path.GetFullPath(item.FilePath));

        var sessionLogs = ScanSessionLogFiles(sessionLogDirs, excludedPaths, MaxSessionLogFiles);

        return new DiagnosticLogInventory(appLogs, crashLogs, crashDumps, sessionLogs);
    }

    public UnreadCrashSummary? DetectUnreadCrash()
    {
        var inventory = ScanLogs();
        var settings = SafeLoadSettings();
        var nowUtc = NormalizeToUtc(_utcNow());

        if (!DiagnosticReportBuilder.HasNewCrashSince(
                inventory.CrashLogs,
                settings.LastAcknowledgedCrashUtc,
                nowUtc,
                FirstRunCrashLookbackDays))
        {
            return null;
        }

        var ackUtc = settings.LastAcknowledgedCrashUtc is { } ack ? NormalizeToUtc(ack) : (DateTime?)null;
        var cutoff = nowUtc.AddDays(-FirstRunCrashLookbackDays);

        var unread = new List<DiagnosticLogFileItem>();
        foreach (var item in inventory.CrashLogs)
        {
            if (item.Kind != DiagnosticLogKind.CrashLog)
                continue;

            var itemUtc = NormalizeToUtc(item.LastWriteUtc);
            var isNew = ackUtc.HasValue ? itemUtc > ackUtc.Value : itemUtc >= cutoff;
            if (isNew)
                unread.Add(item);
        }

        if (unread.Count == 0)
            return null;

        unread.Sort(static (a, b) => NormalizeToUtc(b.LastWriteUtc).CompareTo(NormalizeToUtc(a.LastWriteUtc)));
        var latest = unread[0];
        return new UnreadCrashSummary(unread.Count, latest.FileName, NormalizeToUtc(latest.LastWriteUtc));
    }

    public void AcknowledgeCrashes(DateTime? upToUtc = null)
    {
        var settings = SafeLoadSettings();
        DateTime targetUtc;

        if (upToUtc is { } explicitUtc)
        {
            targetUtc = NormalizeToUtc(explicitUtc);
        }
        else
        {
            targetUtc = NormalizeToUtc(_utcNow());
            var inventory = ScanLogs();
            foreach (var item in inventory.CrashLogs)
            {
                if (item.Kind != DiagnosticLogKind.CrashLog)
                    continue;
                var itemUtc = NormalizeToUtc(item.LastWriteUtc);
                if (itemUtc > targetUtc)
                    targetUtc = itemUtc;
            }
        }

        settings.LastAcknowledgedCrashUtc = targetUtc;
        SafeSaveSettings(settings);
    }

    public bool GetPreferredRedactPrivacy() => SafeLoadSettings().PreferRedactPrivacy;

    public void SetPreferredRedactPrivacy(bool redactPrivacy)
    {
        var settings = SafeLoadSettings();
        if (settings.PreferRedactPrivacy == redactPrivacy)
            return;

        settings.PreferRedactPrivacy = redactPrivacy;
        SafeSaveSettings(settings);
    }

    public DiagnosticEnvironmentInfo CollectEnvironmentInfo(string activeViewName, string connectionSummary)
    {
        var profile = PerformanceProfile.Instance;
        var modeText = profile.Mode switch
        {
            PerformanceMode.Standard => "标准 (Standard)",
            PerformanceMode.LowPower => "省电 (LowPower)",
            _ => "自动 (Auto)",
        };

        return new DiagnosticEnvironmentInfo(
            AppVersion: CrashLogger.GetAppVersionString(),
            OsVersion: Environment.OSVersion.ToString(),
            DotNetVersion: RuntimeInformation.FrameworkDescription,
            OsArchitecture: RuntimeInformation.OSArchitecture.ToString(),
            ProcessArchitecture: RuntimeInformation.ProcessArchitecture.ToString(),
            PerformanceMode: modeText,
            IsLowPower: profile.IsLowPower,
            LowPowerReason: profile.AutoDetectedReason,
            ActiveViewName: string.IsNullOrWhiteSpace(activeViewName) ? "调试" : activeViewName.Trim(),
            ConnectionSummary: string.IsNullOrWhiteSpace(connectionSummary) ? "未连接" : connectionSummary.Trim());
    }

    public DiagnosticPreviewResult BuildLogPreview(
        LogSubmissionDraft draft,
        DiagnosticEnvironmentInfo env,
        string? exportedZipFileName = null)
    {
        ArgumentNullException.ThrowIfNull(draft);
        ArgumentNullException.ThrowIfNull(env);

        SafeFlushAppLog();
        var inventory = ScanLogs();
        var selectedFiles = ResolveSelectedFiles(draft, inventory);

        string? appLogTail = null;
        if (draft.IncludeAppLogs && inventory.AppLogs.Count > 0)
            appLogTail = ReadLogTailSafe(inventory.AppLogs[0].FilePath);

        string? crashLogTail = null;
        if (draft.IncludeCrashLogs)
        {
            var latestCrash = inventory.CrashLogs.FirstOrDefault(static f => f.Kind == DiagnosticLogKind.CrashLog);
            if (latestCrash is not null)
                crashLogTail = ReadLogTailSafe(latestCrash.FilePath);
        }

        var (markdown, redactionCount) = DiagnosticReportBuilder.BuildLogSubmissionMarkdown(
            draft,
            env,
            appLogTail,
            crashLogTail,
            exportedZipFileName,
            _getRedactionOptions());

        long estimatedBytes = 0;
        for (var i = 0; i < selectedFiles.Count; i++)
            estimatedBytes += Math.Max(0, selectedFiles[i].SizeBytes);

        return new DiagnosticPreviewResult(markdown, redactionCount, selectedFiles.Count, estimatedBytes);
    }

    public (string Markdown, int RedactionCount) BuildFeedbackReport(
        FeedbackDraft draft,
        DiagnosticEnvironmentInfo env)
    {
        ArgumentNullException.ThrowIfNull(draft);
        ArgumentNullException.ThrowIfNull(env);

        return DiagnosticReportBuilder.BuildFeedbackMarkdown(draft, env, _getRedactionOptions());
    }

    public GitHubIssueUrlResult BuildLogSubmissionIssueUrl(
        LogSubmissionDraft draft,
        DiagnosticEnvironmentInfo env,
        string? exportedZipFileName = null)
    {
        ArgumentNullException.ThrowIfNull(draft);
        ArgumentNullException.ThrowIfNull(env);

        var preview = BuildLogPreview(draft, env, exportedZipFileName);
        var title = string.IsNullOrWhiteSpace(draft.Title)
            ? $"[日志诊断] Serial Tool v{ExtractCleanVersion(env.AppVersion)} 问题反馈"
            : draft.Title.Trim();

        // GitHub YAML 表单模板在携带 template=*.yml 时会忽略 body 查询参数，故此处显式传 template: null 以确保正文预填生效
        return DiagnosticReportBuilder.BuildGitHubIssueUrl(
            title: title,
            body: preview.Markdown,
            labels: ["bug", "diagnostics"],
            template: null);
    }

    public GitHubIssueUrlResult BuildFeedbackIssueUrl(
        FeedbackDraft draft,
        DiagnosticEnvironmentInfo env)
    {
        ArgumentNullException.ThrowIfNull(draft);
        ArgumentNullException.ThrowIfNull(env);

        var (markdown, _) = BuildFeedbackReport(draft, env);
        var title = string.IsNullOrWhiteSpace(draft.Title)
            ? $"[意见反馈] {DiagnosticReportBuilder.GetCategoryDisplayName(draft.Category)}"
            : draft.Title.Trim();

        return DiagnosticReportBuilder.BuildGitHubIssueUrl(
            title: title,
            body: markdown,
            labels: DiagnosticReportBuilder.GetCategoryGitHubLabels(draft.Category),
            template: null);
    }

    public Task<DiagnosticExportResult> ExportDiagnosticBundleAsync(
        LogSubmissionDraft draft,
        DiagnosticEnvironmentInfo env,
        string destinationZipPath,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(draft);
        ArgumentNullException.ThrowIfNull(env);

        return Task.Run(() => ExportDiagnosticBundleCore(draft, env, destinationZipPath, cancellationToken), cancellationToken);
    }

    public string SuggestDefaultExportFileName()
    {
        var ver = ExtractCleanVersion(CrashLogger.GetAppVersionString());
        var localNow = NormalizeToUtc(_utcNow()).ToLocalTime();
        var stamp = localNow.ToString("yyyyMMdd_HHmmss", CultureInfo.InvariantCulture);
        return $"SerialTool_Diag_v{ver}_{stamp}.zip";
    }

    public string GetDefaultExportDirectory() => _getDefaultExportDir();

    public bool TryOpenGitHubIssue(string url, out string? errorMessage)
    {
        errorMessage = null;
        if (!GitHubReleaseParser.IsSafeHttpsGitHubUrl(url))
        {
            errorMessage = "仅允许打开安全的 GitHub HTTPS 链接。";
            return false;
        }

        try
        {
            Process.Start(new ProcessStartInfo(url) { UseShellExecute = true });
            return true;
        }
        catch (Exception ex)
        {
            errorMessage = $"无法启动浏览器打开 GitHub 页面：{ex.Message}";
            _logWarn("打开 GitHub Issue 页面失败", ex);
            return false;
        }
    }

    public bool TryRevealInExplorer(string filePath, out string? errorMessage)
    {
        errorMessage = null;
        if (string.IsNullOrWhiteSpace(filePath))
        {
            errorMessage = "文件路径为空。";
            return false;
        }

        try
        {
            var fullPath = Path.GetFullPath(filePath);
            if (File.Exists(fullPath))
            {
                Process.Start(new ProcessStartInfo("explorer.exe", $"/select,\"{fullPath}\"") { UseShellExecute = true });
                return true;
            }

            if (Directory.Exists(fullPath))
            {
                Process.Start(new ProcessStartInfo(fullPath) { UseShellExecute = true });
                return true;
            }

            errorMessage = "目标文件或目录不存在。";
            return false;
        }
        catch (Exception ex)
        {
            errorMessage = $"无法在资源管理器中定位文件：{ex.Message}";
            _logWarn($"在资源管理器中定位路径失败：{filePath}", ex);
            return false;
        }
    }

    public bool TryOpenLogsDirectory(out string? errorMessage)
    {
        errorMessage = null;
        try
        {
            var dir = _getLogsRootDir();
            Directory.CreateDirectory(dir);
            Process.Start(new ProcessStartInfo(dir) { UseShellExecute = true });
            return true;
        }
        catch (Exception ex)
        {
            errorMessage = $"打开日志目录失败：{ex.Message}";
            _logWarn("打开日志目录失败", ex);
            return false;
        }
    }

    private DiagnosticExportResult ExportDiagnosticBundleCore(
        LogSubmissionDraft draft,
        DiagnosticEnvironmentInfo env,
        string destinationZipPath,
        CancellationToken cancellationToken)
    {
        if (string.IsNullOrWhiteSpace(destinationZipPath))
        {
            return new DiagnosticExportResult(
                Success: false,
                ZipPath: null,
                PackagedFileCount: 0,
                ZipSizeBytes: 0,
                RedactionCount: 0,
                ErrorMessage: "导出路径不能为空。");
        }

        string fullDestPath;
        try
        {
            fullDestPath = Path.GetFullPath(destinationZipPath);
        }
        catch (Exception ex)
        {
            return new DiagnosticExportResult(false, null, 0, 0, 0, $"导出路径无效：{ex.Message}");
        }

        var tmpPath = $"{fullDestPath}.{Guid.NewGuid():N}.tmp";

        try
        {
            cancellationToken.ThrowIfCancellationRequested();

            SafeFlushAppLog();
            var inventory = ScanLogs();
            var selectedFiles = ResolveSelectedFiles(draft, inventory);
            var redactionOpts = _getRedactionOptions();

            var destDir = Path.GetDirectoryName(fullDestPath);
            if (!string.IsNullOrEmpty(destDir))
                Directory.CreateDirectory(destDir);

            string? appTail = draft.IncludeAppLogs && inventory.AppLogs.Count > 0
                ? ReadLogTailSafe(inventory.AppLogs[0].FilePath)
                : null;

            string? crashTail = null;
            if (draft.IncludeCrashLogs)
            {
                var latestCrash = inventory.CrashLogs.FirstOrDefault(static f => f.Kind == DiagnosticLogKind.CrashLog);
                if (latestCrash is not null)
                    crashTail = ReadLogTailSafe(latestCrash.FilePath);
            }

            var (summaryMd, summaryRedactions) = DiagnosticReportBuilder.BuildLogSubmissionMarkdown(
                draft,
                env,
                appTail,
                crashTail,
                exportedZipFileName: Path.GetFileName(fullDestPath),
                redactionOptions: redactionOpts);

            var nowUtc = NormalizeToUtc(_utcNow());
            var envRawText = new StringBuilder(512)
                .AppendLine($"GeneratedUtc: {nowUtc:yyyy-MM-dd HH:mm:ss}Z")
                .AppendLine($"GeneratedLocal: {nowUtc.ToLocalTime():yyyy-MM-dd HH:mm:ss}")
                .AppendLine($"RedactPrivacy: {draft.RedactPrivacy}")
                .AppendLine()
                .AppendLine(DiagnosticReportBuilder.BuildEnvironmentMarkdown(env, redact: false))
                .ToString();

            var envRedaction = draft.RedactPrivacy
                ? PrivacyRedactor.RedactWithStats(envRawText, redactionOpts)
                : new RedactionResult(envRawText, 0);

            var totalRedactions = summaryRedactions + envRedaction.ReplacementCount;
            var packagedCount = 0;
            var usedEntryPaths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

            using (var zipFs = new FileStream(tmpPath, FileMode.Create, FileAccess.Write, FileShare.None, bufferSize: 65536))
            using (var archive = new ZipArchive(zipFs, ZipArchiveMode.Create, leaveOpen: false, entryNameEncoding: Utf8NoBom))
            {
                WriteTextEntry(archive, "README_SUMMARY.md", summaryMd);
                usedEntryPaths.Add("README_SUMMARY.md");
                packagedCount++;

                WriteTextEntry(archive, "environment.txt", envRedaction.Text);
                usedEntryPaths.Add("environment.txt");
                packagedCount++;

                foreach (var item in selectedFiles)
                {
                    cancellationToken.ThrowIfCancellationRequested();

                    if (!File.Exists(item.FilePath))
                        continue;

                    var entryPath = EnsureUniqueEntryPath(item.ArchiveEntryPath, usedEntryPaths);
                    var shouldRedactText = draft.RedactPrivacy && item.Kind != DiagnosticLogKind.CrashDump;

                    if (shouldRedactText)
                    {
                        var fileRedactions = WriteRedactedTextFileEntry(
                            archive,
                            entryPath,
                            item.FilePath,
                            redactionOpts,
                            cancellationToken);
                        totalRedactions += fileRedactions;
                    }
                    else
                    {
                        WriteRawBinaryFileEntry(archive, entryPath, item.FilePath, cancellationToken);
                    }

                    packagedCount++;
                }
            }

            cancellationToken.ThrowIfCancellationRequested();
            File.Move(tmpPath, fullDestPath, overwrite: true);

            var zipSize = new FileInfo(fullDestPath).Length;
            _logInfo($"[诊断] 已导出诊断包（{packagedCount} 个文件，{DiagnosticReportBuilder.FormatFileSize(zipSize)}，脱敏 {totalRedactions} 处）：{fullDestPath}");

            return new DiagnosticExportResult(
                Success: true,
                ZipPath: fullDestPath,
                PackagedFileCount: packagedCount,
                ZipSizeBytes: zipSize,
                RedactionCount: totalRedactions,
                ErrorMessage: null);
        }
        catch (OperationCanceledException)
        {
            TryDeleteFile(tmpPath);
            return new DiagnosticExportResult(false, null, 0, 0, 0, "已取消导出诊断包。");
        }
        catch (Exception ex)
        {
            TryDeleteFile(tmpPath);
            _logWarn($"[诊断] 导出诊断包失败：{fullDestPath}", ex);
            return new DiagnosticExportResult(false, null, 0, 0, 0, $"导出诊断包失败：{ex.Message}");
        }
    }

    private static List<DiagnosticLogFileItem> ResolveSelectedFiles(
        LogSubmissionDraft draft,
        DiagnosticLogInventory inventory)
    {
        var list = new List<DiagnosticLogFileItem>();
        var addedPaths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        void AddRangeUnique(IEnumerable<DiagnosticLogFileItem> items)
        {
            foreach (var item in items)
            {
                var full = SafeGetFullPath(item.FilePath);
                if (addedPaths.Add(full))
                    list.Add(item);
            }
        }

        if (draft.IncludeAppLogs)
            AddRangeUnique(inventory.AppLogs);

        if (draft.IncludeCrashLogs)
            AddRangeUnique(inventory.CrashLogs);

        if (draft.IncludeCrashDumps)
            AddRangeUnique(inventory.CrashDumps);

        if (draft.IncludeSessionLogs && draft.SelectedSessionLogPaths is { Count: > 0 })
        {
            var inventoryMap = new Dictionary<string, DiagnosticLogFileItem>(StringComparer.OrdinalIgnoreCase);
            foreach (var s in inventory.SessionLogs)
                inventoryMap[SafeGetFullPath(s.FilePath)] = s;

            foreach (var rawPath in draft.SelectedSessionLogPaths)
            {
                if (string.IsNullOrWhiteSpace(rawPath))
                    continue;

                var full = SafeGetFullPath(rawPath);
                if (!addedPaths.Add(full))
                    continue;

                if (inventoryMap.TryGetValue(full, out var matched))
                {
                    list.Add(matched);
                }
                else if (TryCreateLogItem(
                    full,
                    $"session_logs/{Path.GetFileName(full)}",
                    DiagnosticLogKind.SerialSessionLog,
                    isIncludedByDefault: false,
                    out var customItem)
                    && customItem is not null)
                {
                    list.Add(customItem);
                }
            }
        }

        return list;
    }

    private static List<DiagnosticLogFileItem> ScanMatchingFiles(
        string dir,
        string searchPattern,
        DiagnosticLogKind kind,
        string archiveFolder,
        bool isIncludedByDefault,
        int maxCount)
    {
        var items = new List<DiagnosticLogFileItem>();
        if (string.IsNullOrWhiteSpace(dir) || !Directory.Exists(dir))
            return items;

        try
        {
            var dirInfo = new DirectoryInfo(dir);
            foreach (var file in dirInfo.EnumerateFiles(searchPattern, SearchOption.TopDirectoryOnly))
            {
                try
                {
                    items.Add(new DiagnosticLogFileItem(
                        FilePath: file.FullName,
                        FileName: file.Name,
                        ArchiveEntryPath: $"{archiveFolder}/{file.Name}",
                        Kind: kind,
                        SizeBytes: file.Length,
                        LastWriteUtc: NormalizeToUtc(file.LastWriteTimeUtc),
                        IsIncludedByDefault: isIncludedByDefault));
                }
                catch
                {
                    // 单个文件并发消失或不可读时跳过
                }
            }
        }
        catch
        {
            return items;
        }

        items.Sort(static (a, b) => b.LastWriteUtc.CompareTo(a.LastWriteUtc));
        if (items.Count > maxCount)
            items.RemoveRange(maxCount, items.Count - maxCount);

        return items;
    }

    private static List<DiagnosticLogFileItem> ScanSessionLogFiles(
        IReadOnlyList<string> dirs,
        HashSet<string> excludedFullPaths,
        int maxCount)
    {
        var items = new List<DiagnosticLogFileItem>();
        var seenPaths = new HashSet<string>(excludedFullPaths, StringComparer.OrdinalIgnoreCase);

        for (var i = 0; i < dirs.Count; i++)
        {
            var dir = dirs[i];
            if (string.IsNullOrWhiteSpace(dir) || !Directory.Exists(dir))
                continue;

            var dirName = Path.GetFileName(dir.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar));
            var isTerminalSubdir = string.Equals(dirName, "terminal", StringComparison.OrdinalIgnoreCase);

            try
            {
                var dirInfo = new DirectoryInfo(dir);
                foreach (var file in dirInfo.EnumerateFiles("*", SearchOption.TopDirectoryOnly))
                {
                    var ext = file.Extension;
                    if (!string.Equals(ext, ".log", StringComparison.OrdinalIgnoreCase)
                        && !string.Equals(ext, ".txt", StringComparison.OrdinalIgnoreCase))
                    {
                        continue;
                    }

                    var fullPath = file.FullName;
                    if (!seenPaths.Add(fullPath))
                        continue;

                    try
                    {
                        var archiveEntry = isTerminalSubdir
                            ? $"session_logs/terminal/{file.Name}"
                            : $"session_logs/{file.Name}";

                        items.Add(new DiagnosticLogFileItem(
                            FilePath: fullPath,
                            FileName: file.Name,
                            ArchiveEntryPath: archiveEntry,
                            Kind: DiagnosticLogKind.SerialSessionLog,
                            SizeBytes: file.Length,
                            LastWriteUtc: NormalizeToUtc(file.LastWriteTimeUtc),
                            IsIncludedByDefault: false));
                    }
                    catch
                    {
                        // 单个文件异常跳过
                    }
                }
            }
            catch
            {
                // 目录不可读时跳过
            }
        }

        items.Sort(static (a, b) => b.LastWriteUtc.CompareTo(a.LastWriteUtc));
        if (items.Count > maxCount)
            items.RemoveRange(maxCount, items.Count - maxCount);

        return items;
    }

    private static bool TryCreateLogItem(
        string filePath,
        string archiveEntryPath,
        DiagnosticLogKind kind,
        bool isIncludedByDefault,
        out DiagnosticLogFileItem? item)
    {
        item = null;
        try
        {
            var fi = new FileInfo(filePath);
            if (!fi.Exists)
                return false;

            item = new DiagnosticLogFileItem(
                FilePath: fi.FullName,
                FileName: fi.Name,
                ArchiveEntryPath: archiveEntryPath,
                Kind: kind,
                SizeBytes: fi.Length,
                LastWriteUtc: NormalizeToUtc(fi.LastWriteTimeUtc),
                IsIncludedByDefault: isIncludedByDefault);
            return true;
        }
        catch
        {
            return false;
        }
    }

    private static string? ReadLogTailSafe(string filePath)
    {
        try
        {
            using var fs = new FileStream(
                filePath,
                FileMode.Open,
                FileAccess.Read,
                FileShare.ReadWrite | FileShare.Delete,
                bufferSize: 16384);

            var skippedPrefix = false;
            if (fs.Length > MaxTailReadBytes)
            {
                fs.Seek(-MaxTailReadBytes, SeekOrigin.End);
                // 跳过可能落在 UTF-8 多字节字符中间的续字节（10xxxxxx）
                for (var i = 0; i < 3; i++)
                {
                    var b = fs.ReadByte();
                    if (b < 0)
                        break;
                    if ((b & 0xC0) != 0x80)
                    {
                        fs.Seek(-1, SeekOrigin.Current);
                        break;
                    }
                }
                skippedPrefix = true;
            }

            using var reader = new StreamReader(fs, Encoding.UTF8, detectEncodingFromByteOrderMarks: true);
            var text = reader.ReadToEnd();
            if (skippedPrefix)
            {
                // 仅当存在换行时舍弃从半行开始的残缺首行，避免超长单行（无 \n）被整段清空
                var firstNewline = text.IndexOf('\n');
                if (firstNewline >= 0 && firstNewline + 1 < text.Length)
                    text = text[(firstNewline + 1)..];
            }

            return DiagnosticReportBuilder.ExtractLogTail(text);
        }
        catch
        {
            return null;
        }
    }

    private static void WriteTextEntry(ZipArchive archive, string entryPath, string content)
    {
        var entry = archive.CreateEntry(entryPath, CompressionLevel.Optimal);
        using var stream = entry.Open();
        using var writer = new StreamWriter(stream, Utf8NoBom, bufferSize: 8192, leaveOpen: false);
        writer.Write(content);
    }

    private static int WriteRedactedTextFileEntry(
        ZipArchive archive,
        string entryPath,
        string sourceFilePath,
        PrivacyRedactionOptions redactionOpts,
        CancellationToken cancellationToken)
    {
        var entry = archive.CreateEntry(entryPath, CompressionLevel.Optimal);
        using var srcStream = new FileStream(
            sourceFilePath,
            FileMode.Open,
            FileAccess.Read,
            FileShare.ReadWrite | FileShare.Delete,
            bufferSize: 16384);
        using var reader = new StreamReader(srcStream, Encoding.UTF8, detectEncodingFromByteOrderMarks: true, bufferSize: 16384);
        using var dstStream = entry.Open();
        using var writer = new StreamWriter(dstStream, Utf8NoBom, bufferSize: 16384, leaveOpen: false);

        var totalRedactions = 0;
        var lineBuffer = new StringBuilder(256);

        while (true)
        {
            cancellationToken.ThrowIfCancellationRequested();
            lineBuffer.Clear();
            string lineEnding = string.Empty;

            while (true)
            {
                var chInt = reader.Read();
                if (chInt < 0)
                    break;

                var ch = (char)chInt;
                if (ch == '\r')
                {
                    if (reader.Peek() == '\n')
                    {
                        reader.Read();
                        lineEnding = "\r\n";
                    }
                    else
                    {
                        lineEnding = "\r";
                    }
                    break;
                }
                if (ch == '\n')
                {
                    lineEnding = "\n";
                    break;
                }
                lineBuffer.Append(ch);
            }

            if (lineBuffer.Length == 0 && lineEnding.Length == 0)
                break;

            if (lineBuffer.Length > 0)
            {
                var redacted = PrivacyRedactor.RedactWithStats(lineBuffer.ToString(), redactionOpts);
                totalRedactions += redacted.ReplacementCount;
                writer.Write(redacted.Text);
            }

            if (lineEnding.Length > 0)
                writer.Write(lineEnding);
        }

        return totalRedactions;
    }

    private static void WriteRawBinaryFileEntry(
        ZipArchive archive,
        string entryPath,
        string sourceFilePath,
        CancellationToken cancellationToken)
    {
        var entry = archive.CreateEntry(entryPath, CompressionLevel.Optimal);
        using var srcStream = new FileStream(
            sourceFilePath,
            FileMode.Open,
            FileAccess.Read,
            FileShare.ReadWrite | FileShare.Delete,
            bufferSize: 65536);
        using var dstStream = entry.Open();

        var buffer = new byte[65536];
        int read;
        while ((read = srcStream.Read(buffer, 0, buffer.Length)) > 0)
        {
            cancellationToken.ThrowIfCancellationRequested();
            dstStream.Write(buffer, 0, read);
        }
    }

    private static string EnsureUniqueEntryPath(string candidate, HashSet<string> usedPaths)
    {
        var normalized = candidate.Replace('\\', '/');
        if (usedPaths.Add(normalized))
            return normalized;

        var dir = Path.GetDirectoryName(normalized)?.Replace('\\', '/') ?? string.Empty;
        var stem = Path.GetFileNameWithoutExtension(normalized);
        var ext = Path.GetExtension(normalized);

        for (var i = 2; i < 10_000; i++)
        {
            var next = string.IsNullOrEmpty(dir)
                ? $"{stem}_{i}{ext}"
                : $"{dir}/{stem}_{i}{ext}";
            if (usedPaths.Add(next))
                return next;
        }

        var fallback = $"{normalized}_{Guid.NewGuid():N}";
        usedPaths.Add(fallback);
        return fallback;
    }

    private FeedbackSettingsData SafeLoadSettings()
    {
        try
        {
            return _loadSettings() ?? new FeedbackSettingsData();
        }
        catch
        {
            return new FeedbackSettingsData();
        }
    }

    private void SafeSaveSettings(FeedbackSettingsData settings)
    {
        try
        {
            _saveSettings(settings);
        }
        catch (Exception ex)
        {
            _logWarn("[诊断] 保存反馈偏好失败", ex);
        }
    }

    private void SafeFlushAppLog()
    {
        try
        {
            _flushAppLog();
        }
        catch
        {
            // 日志刷盘异常不影响诊断收集
        }
    }

    private static string ExtractCleanVersion(string? rawVersion)
    {
        if (string.IsNullOrWhiteSpace(rawVersion))
            return "unknown";

        var v = rawVersion.Split('+')[0].Trim();
        if (v.StartsWith('v') || v.StartsWith('V'))
            v = v[1..];

        var sb = new StringBuilder(v.Length);
        var invalid = Path.GetInvalidFileNameChars();
        foreach (var ch in v)
        {
            if (Array.IndexOf(invalid, ch) >= 0 || char.IsWhiteSpace(ch))
                sb.Append('_');
            else
                sb.Append(ch);
        }
        return sb.Length > 0 ? sb.ToString() : "unknown";
    }

    private static string SafeGetFullPath(string path)
    {
        try { return Path.GetFullPath(path); }
        catch { return path; }
    }

    private static DateTime NormalizeToUtc(DateTime dt) => dt.Kind switch
    {
        DateTimeKind.Utc => dt,
        DateTimeKind.Local => dt.ToUniversalTime(),
        _ => DateTime.SpecifyKind(dt, DateTimeKind.Utc),
    };

    private static void TryDeleteFile(string path)
    {
        try
        {
            if (File.Exists(path))
                File.Delete(path);
        }
        catch
        {
            // 清理临时文件失败忽略
        }
    }
}
