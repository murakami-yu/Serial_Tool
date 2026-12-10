using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.IO.Compression;
using System.Net;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Net.Sockets;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Authentication;
using System.Text;
using System.Text.Json;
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
/// 桌面端诊断日志扫描、未读崩溃提醒、离线脱敏压缩包（.zip）导出及免登录 HTTP 直传提交服务。
/// 内部构造函数支持注入隔离目录、配置读写委托与 Mock <see cref="HttpMessageHandler"/>，
/// 便于单元测试在不触碰真实 Config/、Logs/ 与外网的前提下全链路验证。
/// </summary>
public sealed class DiagnosticSupportService
{
    private const int MaxAppLogFiles = 10;
    private const int MaxCrashLogFiles = 10;
    private const int MaxCrashDumpFiles = 5;
    private const int MaxSessionLogFiles = 20;
    private const int MaxTailReadBytes = 262_144;
    private const int FirstRunCrashLookbackDays = 7;

    private const string EndpointMetadataKey = "FeedbackEndpointUrl";
    private const string AppKeyMetadataKey = "FeedbackAppKey";
    private const string EndpointEnvVarName = "SERIALTOOL_FEEDBACK_ENDPOINT";
    private const string AppKeyEnvVarName = "SERIALTOOL_FEEDBACK_APP_KEY";
    private const int MaxResponseBodyBytes = 64 * 1024;

    private static readonly TimeSpan DefaultHealthTimeout = TimeSpan.FromSeconds(10);
    private static readonly TimeSpan DefaultFeedbackSubmitTimeout = TimeSpan.FromSeconds(20);
    private static readonly TimeSpan DefaultLogSubmitTimeout = TimeSpan.FromSeconds(60);

    private static readonly UTF8Encoding Utf8NoBom = new(encoderShouldEmitUTF8Identifier: false);
    private static readonly FeedbackSettingsStore DefaultSettingsStore = new();
    private static readonly HttpClient SharedHttpClient = CreateDefaultHttpClient();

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
    private readonly HttpClient _httpClient;
    private readonly string? _builtInEndpointUrl;
    private readonly string? _builtInAppKey;
    private readonly Func<string, string?> _getEnvironmentVariable;
    private readonly TimeSpan _healthTimeout;
    private readonly TimeSpan _feedbackSubmitTimeout;
    private readonly TimeSpan _logSubmitTimeout;
    private readonly long _maxUploadBytes;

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
        _httpClient = SharedHttpClient;
        _builtInEndpointUrl = NormalizeEndpointOrNull(ReadAssemblyMetadata(EndpointMetadataKey));
        _builtInAppKey = TrimOrNull(ReadAssemblyMetadata(AppKeyMetadataKey));
        _getEnvironmentVariable = static name => Environment.GetEnvironmentVariable(name);
        _healthTimeout = DefaultHealthTimeout;
        _feedbackSubmitTimeout = DefaultFeedbackSubmitTimeout;
        _logSubmitTimeout = DefaultLogSubmitTimeout;
        _maxUploadBytes = SubmissionUploadLimits.DefaultMaxUploadBytes;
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
        string? defaultExportDir = null,
        HttpMessageHandler? httpMessageHandler = null,
        string? builtInEndpointUrl = null,
        string? builtInAppKey = null,
        Func<string, string?>? getEnvironmentVariable = null,
        TimeSpan? healthTimeout = null,
        TimeSpan? feedbackSubmitTimeout = null,
        TimeSpan? logSubmitTimeout = null,
        long? maxUploadBytes = null)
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
        _httpClient = httpMessageHandler is not null
            ? new HttpClient(httpMessageHandler, disposeHandler: false) { Timeout = Timeout.InfiniteTimeSpan }
            : SharedHttpClient;
        _builtInEndpointUrl = NormalizeEndpointOrNull(builtInEndpointUrl);
        _builtInAppKey = TrimOrNull(builtInAppKey);
        _getEnvironmentVariable = getEnvironmentVariable ?? (static _ => null);
        _healthTimeout = healthTimeout ?? DefaultHealthTimeout;
        _feedbackSubmitTimeout = feedbackSubmitTimeout ?? DefaultFeedbackSubmitTimeout;
        _logSubmitTimeout = logSubmitTimeout ?? DefaultLogSubmitTimeout;
        _maxUploadBytes = maxUploadBytes is > 0 ? maxUploadBytes.Value : SubmissionUploadLimits.DefaultMaxUploadBytes;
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

    /// <summary>返回发布时内置于程序集元数据中的默认提交服务器基础地址（若未内置则为 <c>null</c>）。</summary>
    public string? GetBuiltInEndpointUrl() => _builtInEndpointUrl;

    /// <summary>返回用户在本地配置中保存的自定义提交服务器基础地址（若未设置或无效则为 <c>null</c>）。</summary>
    public string? GetCustomEndpointUrl() => NormalizeEndpointOrNull(SafeLoadSettings().SubmissionEndpointUrl);

    /// <summary>
    /// 返回当前实际生效的提交服务器基础地址：
    /// 优先使用自定义配置，其次回退发布内置地址，最后尝试环境变量 <c>SERIALTOOL_FEEDBACK_ENDPOINT</c>。
    /// </summary>
    public string? GetEffectiveEndpointUrl()
    {
        var custom = GetCustomEndpointUrl();
        if (custom is not null)
            return custom;

        if (_builtInEndpointUrl is not null)
            return _builtInEndpointUrl;

        return NormalizeEndpointOrNull(SafeGetEnvironmentVariable(EndpointEnvVarName));
    }

    /// <summary>指示当前是否已配置有效的直传提交服务器地址。</summary>
    public bool HasConfiguredEndpoint() => !string.IsNullOrEmpty(GetEffectiveEndpointUrl());

    /// <summary>
    /// 设置或清除本地自定义提交服务器地址。
    /// 传入 <c>null</c> 或空白字符串时清除自定义覆盖并恢复默认；非空地址经 <see cref="DiagnosticEndpointValidator.TryNormalize"/> 校验后持久化。
    /// </summary>
    public bool TrySetCustomEndpointUrl(string? rawUrl, out string? errorMessage)
    {
        errorMessage = null;
        var settings = SafeLoadSettings();

        if (string.IsNullOrWhiteSpace(rawUrl))
        {
            settings.SubmissionEndpointUrl = null;
            SafeSaveSettings(settings);
            return true;
        }

        if (!DiagnosticEndpointValidator.TryNormalize(rawUrl, out var normalized, out errorMessage))
            return false;

        settings.SubmissionEndpointUrl = normalized;
        SafeSaveSettings(settings);
        return true;
    }

    /// <summary>
    /// 探测提交服务器健康接口（<c>GET /api/v1/health</c>），超时时间默认 10 秒。
    /// 未指定 <paramref name="candidateUrl"/> 时测试当前生效地址。
    /// </summary>
    public async Task<EndpointHealthResult> TestEndpointAsync(
        string? candidateUrl = null,
        CancellationToken cancellationToken = default)
    {
        string? targetBaseUrl;
        if (!string.IsNullOrWhiteSpace(candidateUrl))
        {
            if (!DiagnosticEndpointValidator.TryNormalize(candidateUrl, out targetBaseUrl, out var validationError))
            {
                return new EndpointHealthResult(
                    IsReachable: false,
                    ServiceName: null,
                    ServiceVersion: null,
                    MaxUploadBytes: null,
                    Message: validationError ?? "服务器地址格式无效。");
            }
        }
        else
        {
            targetBaseUrl = GetEffectiveEndpointUrl();
            if (string.IsNullOrEmpty(targetBaseUrl))
            {
                return new EndpointHealthResult(
                    IsReachable: false,
                    ServiceName: null,
                    ServiceVersion: null,
                    MaxUploadBytes: null,
                    Message: "尚未配置提交服务器地址。");
            }
        }

        var healthUrl = targetBaseUrl + DirectSubmissionProtocol.HealthPath;
        using var request = new HttpRequestMessage(HttpMethod.Get, healthUrl);
        ApplyCommonHeaders(request, ExtractCleanVersion(CrashLogger.GetAppVersionString()), appKey: null);

        using var linkedCts = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        linkedCts.CancelAfter(_healthTimeout);

        try
        {
            using var response = await _httpClient
                .SendAsync(request, HttpCompletionOption.ResponseHeadersRead, linkedCts.Token)
                .ConfigureAwait(false);

            var body = await ReadResponseBodyCappedAsync(response.Content, MaxResponseBodyBytes, linkedCts.Token)
                .ConfigureAwait(false);
            return DirectSubmissionProtocol.ParseHealthResponse((int)response.StatusCode, body);
        }
        catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested)
        {
            return new EndpointHealthResult(false, null, null, null, "已取消连接测试。");
        }
        catch (OperationCanceledException)
        {
            return new EndpointHealthResult(false, null, null, null, "连接服务器超时，请检查网络或服务器地址。");
        }
        catch (HttpRequestException ex)
        {
            return new EndpointHealthResult(false, null, null, null, MapHttpRequestExceptionMessage(ex));
        }
        catch (Exception ex)
        {
            _logWarn($"[诊断] 测试提交服务器连接失败：{healthUrl}", ex);
            return new EndpointHealthResult(false, null, null, null, $"连接测试失败：{ex.Message}");
        }
    }

    /// <summary>
    /// 免登录一键打包并直传诊断日志压缩包（<c>POST /api/v1/logs</c>，<c>multipart/form-data</c>）。
    /// 上传完成后无论成功或失败均自动清理临时压缩包。
    /// </summary>
    public async Task<DirectSubmissionResult> SubmitLogsDirectAsync(
        LogSubmissionDraft draft,
        DiagnosticEnvironmentInfo env,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(draft);
        ArgumentNullException.ThrowIfNull(env);

        var baseUrl = GetEffectiveEndpointUrl();
        if (string.IsNullOrEmpty(baseUrl))
        {
            return new DirectSubmissionResult(
                Success: false,
                SubmissionId: null,
                IssueNumber: null,
                BundleUploaded: false,
                HttpStatusCode: 0,
                Message: "尚未配置提交服务器地址，请先填写服务器地址或使用离线导出诊断包");
        }

        var submissionId = DirectSubmissionProtocol.GenerateSubmissionId("LOG", _utcNow());
        var bundleFileName = SuggestDefaultExportFileName();
        var tempDir = Path.Combine(Path.GetTempPath(), $"SerialTool_Upload_{Guid.NewGuid():N}");
        var tempZipPath = Path.Combine(tempDir, bundleFileName);

        try
        {
            var export = await Task.Run(
                () => ExportDiagnosticBundleCore(draft, env, tempZipPath, cancellationToken, includeManualUploadHint: false),
                cancellationToken).ConfigureAwait(false);

            if (!export.Success || string.IsNullOrEmpty(export.ZipPath) || !File.Exists(export.ZipPath))
            {
                var errMsg = cancellationToken.IsCancellationRequested
                    ? "已取消提交诊断日志。"
                    : (export.ErrorMessage ?? "打包诊断日志失败。");
                return new DirectSubmissionResult(
                    Success: false,
                    SubmissionId: submissionId,
                    IssueNumber: null,
                    BundleUploaded: false,
                    HttpStatusCode: 0,
                    Message: errMsg);
            }

            if (export.ZipSizeBytes > _maxUploadBytes)
            {
                var limitText = DiagnosticReportBuilder.FormatFileSize(_maxUploadBytes);
                var actualText = DiagnosticReportBuilder.FormatFileSize(export.ZipSizeBytes);
                return new DirectSubmissionResult(
                    Success: false,
                    SubmissionId: submissionId,
                    IssueNumber: null,
                    BundleUploaded: false,
                    HttpStatusCode: 0,
                    Message: $"诊断包体积（{actualText}）超过直传上限（{limitText}），请取消勾选内存转储 (.dmp) 或改用离线导出诊断包 (.zip)。");
            }

            cancellationToken.ThrowIfCancellationRequested();

            var cleanVersion = ExtractCleanVersion(env.AppVersion);
            var redactionOpts = _getRedactionOptions();

            var rawTitle = string.IsNullOrWhiteSpace(draft.Title)
                ? $"[日志诊断] Serial Tool v{cleanVersion} 问题反馈"
                : draft.Title.Trim();
            var rawDesc = (draft.ProblemDescription ?? string.Empty).Trim();
            var rawSteps = (draft.ReproductionSteps ?? string.Empty).Trim();
            var rawOs = string.IsNullOrWhiteSpace(env.OsVersion) ? "unknown" : env.OsVersion.Trim();

            var safeTitle = draft.RedactPrivacy ? PrivacyRedactor.Redact(rawTitle, redactionOpts) : rawTitle;
            var safeDesc = draft.RedactPrivacy ? PrivacyRedactor.Redact(rawDesc, redactionOpts) : rawDesc;
            var safeSteps = draft.RedactPrivacy ? PrivacyRedactor.Redact(rawSteps, redactionOpts) : rawSteps;
            var safeOs = draft.RedactPrivacy ? PrivacyRedactor.Redact(rawOs, redactionOpts) : rawOs;

            var summaryMarkdown = TryReadSummaryFromZip(export.ZipPath)
                ?? BuildLogPreview(draft, env, exportedZipFileName: null).Markdown;

            var metadata = new DirectLogMetadataPayload(
                SubmissionId: submissionId,
                Title: safeTitle,
                ProblemDescription: safeDesc,
                ReproductionSteps: safeSteps,
                AppVersion: string.IsNullOrWhiteSpace(env.AppVersion) ? "unknown" : env.AppVersion.Trim(),
                OsVersion: safeOs,
                Redacted: draft.RedactPrivacy,
                RedactionCount: export.RedactionCount,
                PackagedFileCount: export.PackagedFileCount,
                BundleFileName: bundleFileName,
                Markdown: summaryMarkdown);

            var metadataJson = JsonSerializer.Serialize(metadata, DirectSubmissionProtocol.JsonOptions);
            var endpointUrl = baseUrl + DirectSubmissionProtocol.LogsPath;
            var appKey = ResolveEffectiveAppKey(baseUrl);

            using var linkedCts = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
            linkedCts.CancelAfter(_logSubmitTimeout);

            using var zipStream = new FileStream(
                export.ZipPath,
                FileMode.Open,
                FileAccess.Read,
                FileShare.Read,
                bufferSize: 65536,
                useAsync: true);
            using var multipart = new MultipartFormDataContent();
            using var metadataContent = new StringContent(metadataJson, Utf8NoBom, "application/json");
            using var bundleContent = new StreamContent(zipStream, 65536);
            bundleContent.Headers.ContentType = new MediaTypeHeaderValue("application/zip");

            multipart.Add(metadataContent, "metadata");
            multipart.Add(bundleContent, "bundle", bundleFileName);

            using var request = new HttpRequestMessage(HttpMethod.Post, endpointUrl)
            {
                Content = multipart,
            };
            ApplyCommonHeaders(request, cleanVersion, appKey);

            using var response = await _httpClient
                .SendAsync(request, HttpCompletionOption.ResponseHeadersRead, linkedCts.Token)
                .ConfigureAwait(false);

            var body = await ReadResponseBodyCappedAsync(response.Content, MaxResponseBodyBytes, linkedCts.Token)
                .ConfigureAwait(false);
            var result = DirectSubmissionProtocol.ParseSubmissionResponse((int)response.StatusCode, body, submissionId);

            if (result.Success)
                _logInfo($"[诊断] 直传诊断日志成功：submissionId={result.SubmissionId}, issue=#{result.IssueNumber}, bundleUploaded={result.BundleUploaded}");
            else
                _logWarn($"[诊断] 直传诊断日志失败（HTTP {result.HttpStatusCode}）：{result.Message}", null);

            return result;
        }
        catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested)
        {
            return new DirectSubmissionResult(false, submissionId, null, false, 0, "已取消提交诊断日志。");
        }
        catch (OperationCanceledException)
        {
            return new DirectSubmissionResult(false, submissionId, null, false, 0, "上传诊断日志超时，请检查网络连接或改用离线导出诊断包 (.zip)。", "timeout");
        }
        catch (HttpRequestException ex)
        {
            _logWarn($"[诊断] 直传诊断日志网络异常：{baseUrl}", ex);
            return new DirectSubmissionResult(false, submissionId, null, false, 0, MapHttpRequestExceptionMessage(ex), ex.Message);
        }
        catch (Exception ex)
        {
            _logWarn($"[诊断] 直传诊断日志发生未预期异常：{baseUrl}", ex);
            return new DirectSubmissionResult(false, submissionId, null, false, 0, $"提交诊断日志失败：{ex.Message}", ex.GetType().Name);
        }
        finally
        {
            TryDeleteFile(tempZipPath);
            TryDeleteDirectory(tempDir);
        }
    }

    /// <summary>
    /// 免登录一键直传用户意见反馈（<c>POST /api/v1/feedback</c>，<c>application/json</c>）。
    /// </summary>
    public async Task<DirectSubmissionResult> SubmitFeedbackDirectAsync(
        FeedbackDraft draft,
        DiagnosticEnvironmentInfo env,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(draft);
        ArgumentNullException.ThrowIfNull(env);

        var baseUrl = GetEffectiveEndpointUrl();
        if (string.IsNullOrEmpty(baseUrl))
        {
            return new DirectSubmissionResult(
                Success: false,
                SubmissionId: null,
                IssueNumber: null,
                BundleUploaded: false,
                HttpStatusCode: 0,
                Message: "尚未配置提交服务器地址，请先填写服务器地址或使用离线导出诊断包");
        }

        if (string.IsNullOrWhiteSpace(draft.Title) && string.IsNullOrWhiteSpace(draft.Description))
        {
            return new DirectSubmissionResult(
                Success: false,
                SubmissionId: null,
                IssueNumber: null,
                BundleUploaded: false,
                HttpStatusCode: 0,
                Message: "请至少填写反馈标题或详细说明后再提交。");
        }

        var submissionId = DirectSubmissionProtocol.GenerateSubmissionId("FB", _utcNow());
        var redactionOpts = _getRedactionOptions();
        var (markdown, _) = BuildFeedbackReport(draft, env);

        var categoryLabel = DiagnosticReportBuilder.GetCategoryDisplayName(draft.Category);
        var labels = DiagnosticReportBuilder.GetCategoryGitHubLabels(draft.Category);
        var rawTitle = string.IsNullOrWhiteSpace(draft.Title)
            ? $"[意见反馈] {categoryLabel}"
            : draft.Title.Trim();
        var rawDesc = (draft.Description ?? string.Empty).Trim();
        var rawExpected = (draft.ExpectedOutcome ?? string.Empty).Trim();
        var rawOs = string.IsNullOrWhiteSpace(env.OsVersion) ? "unknown" : env.OsVersion.Trim();
        var wireOsVersion = draft.IncludeEnvironmentInfo
            ? PrivacyRedactor.Redact(rawOs, redactionOpts)
            : string.Empty;

        var payload = new DirectFeedbackPayload(
            SubmissionId: submissionId,
            Category: draft.Category.ToString(),
            CategoryLabel: categoryLabel,
            Labels: labels,
            Title: PrivacyRedactor.Redact(rawTitle, redactionOpts),
            Description: PrivacyRedactor.Redact(rawDesc, redactionOpts),
            ExpectedOutcome: PrivacyRedactor.Redact(rawExpected, redactionOpts),
            IncludeEnvironmentInfo: draft.IncludeEnvironmentInfo,
            AppVersion: string.IsNullOrWhiteSpace(env.AppVersion) ? "unknown" : env.AppVersion.Trim(),
            OsVersion: wireOsVersion,
            Markdown: markdown);

        var jsonBody = JsonSerializer.Serialize(payload, DirectSubmissionProtocol.JsonOptions);
        if (Utf8NoBom.GetByteCount(jsonBody) > SubmissionUploadLimits.MaxFeedbackPayloadBytes)
        {
            return new DirectSubmissionResult(
                Success: false,
                SubmissionId: submissionId,
                IssueNumber: null,
                BundleUploaded: false,
                HttpStatusCode: 0,
                Message: "反馈内容超出单次提交上限（128 KB），请精简描述后再试。");
        }

        var endpointUrl = baseUrl + DirectSubmissionProtocol.FeedbackPath;
        var cleanVersion = ExtractCleanVersion(env.AppVersion);
        var appKey = ResolveEffectiveAppKey(baseUrl);

        using var linkedCts = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        linkedCts.CancelAfter(_feedbackSubmitTimeout);

        try
        {
            using var content = new StringContent(jsonBody, Utf8NoBom, "application/json");
            using var request = new HttpRequestMessage(HttpMethod.Post, endpointUrl)
            {
                Content = content,
            };
            ApplyCommonHeaders(request, cleanVersion, appKey);

            using var response = await _httpClient
                .SendAsync(request, HttpCompletionOption.ResponseHeadersRead, linkedCts.Token)
                .ConfigureAwait(false);

            var body = await ReadResponseBodyCappedAsync(response.Content, MaxResponseBodyBytes, linkedCts.Token)
                .ConfigureAwait(false);
            var result = DirectSubmissionProtocol.ParseSubmissionResponse((int)response.StatusCode, body, submissionId);

            if (result.Success)
                _logInfo($"[诊断] 直传意见反馈成功：submissionId={result.SubmissionId}, issue=#{result.IssueNumber}");
            else
                _logWarn($"[诊断] 直传意见反馈失败（HTTP {result.HttpStatusCode}）：{result.Message}", null);

            return result;
        }
        catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested)
        {
            return new DirectSubmissionResult(false, submissionId, null, false, 0, "已取消提交意见反馈。");
        }
        catch (OperationCanceledException)
        {
            return new DirectSubmissionResult(false, submissionId, null, false, 0, "提交意见反馈超时，请检查网络连接或先复制 Markdown 保存。", "timeout");
        }
        catch (HttpRequestException ex)
        {
            _logWarn($"[诊断] 直传意见反馈网络异常：{endpointUrl}", ex);
            return new DirectSubmissionResult(false, submissionId, null, false, 0, MapHttpRequestExceptionMessage(ex), ex.Message);
        }
        catch (Exception ex)
        {
            _logWarn($"[诊断] 直传意见反馈发生未预期异常：{endpointUrl}", ex);
            return new DirectSubmissionResult(false, submissionId, null, false, 0, $"提交意见反馈失败：{ex.Message}", ex.GetType().Name);
        }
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
        CancellationToken cancellationToken,
        bool includeManualUploadHint = true)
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
                exportedZipFileName: includeManualUploadHint ? Path.GetFileName(fullDestPath) : null,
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

    private static void TryDeleteDirectory(string path)
    {
        try
        {
            if (Directory.Exists(path))
                Directory.Delete(path, recursive: true);
        }
        catch
        {
            // 清理临时目录失败忽略
        }
    }

    private static HttpClient CreateDefaultHttpClient()
    {
        var handler = new SocketsHttpHandler
        {
            PooledConnectionLifetime = TimeSpan.FromMinutes(2),
            AutomaticDecompression = DecompressionMethods.GZip | DecompressionMethods.Deflate,
            AllowAutoRedirect = false,
            ConnectTimeout = TimeSpan.FromSeconds(10),
        };
        return new HttpClient(handler, disposeHandler: true)
        {
            Timeout = Timeout.InfiniteTimeSpan,
        };
    }

    private static string? ReadAssemblyMetadata(string key)
    {
        try
        {
            foreach (var attr in typeof(DiagnosticSupportService).Assembly.GetCustomAttributes<AssemblyMetadataAttribute>())
            {
                if (string.Equals(attr.Key, key, StringComparison.Ordinal))
                    return attr.Value;
            }
        }
        catch
        {
            // 读取程序集元数据异常时安全回退
        }

        return null;
    }

    private string? SafeGetEnvironmentVariable(string name)
    {
        try
        {
            return _getEnvironmentVariable(name);
        }
        catch
        {
            return null;
        }
    }

    private string? ResolveEffectiveAppKey(string targetBaseUrl)
    {
        var settings = SafeLoadSettings();
        var customKey = TrimOrNull(settings.SubmissionAppKey);
        if (customKey is not null)
            return customKey;

        // 仅当目标地址匹配内置默认服务器时才附带内置密钥，防止将内置密钥发送至自定义第三方服务器
        if (_builtInAppKey is not null
            && _builtInEndpointUrl is not null
            && string.Equals(targetBaseUrl, _builtInEndpointUrl, StringComparison.OrdinalIgnoreCase))
        {
            return _builtInAppKey;
        }

        var envKey = TrimOrNull(SafeGetEnvironmentVariable(AppKeyEnvVarName));
        if (envKey is not null)
        {
            var envEndpoint = NormalizeEndpointOrNull(SafeGetEnvironmentVariable(EndpointEnvVarName));
            if (envEndpoint is null || string.Equals(targetBaseUrl, envEndpoint, StringComparison.OrdinalIgnoreCase))
                return envKey;
        }

        return null;
    }

    private static void ApplyCommonHeaders(HttpRequestMessage request, string cleanVersion, string? appKey)
    {
        request.Headers.Accept.Add(new MediaTypeWithQualityHeaderValue("application/json"));
        var safeVersion = SanitizeHeaderValue(cleanVersion);
        if (!string.IsNullOrEmpty(safeVersion))
        {
            request.Headers.TryAddWithoutValidation(DirectSubmissionProtocol.AppVersionHeader, safeVersion);
            request.Headers.TryAddWithoutValidation("User-Agent", $"SerialTool/{safeVersion}");
        }
        else
        {
            request.Headers.TryAddWithoutValidation("User-Agent", "SerialTool");
        }

        var safeKey = SanitizeHeaderValue(appKey);
        if (!string.IsNullOrEmpty(safeKey))
            request.Headers.TryAddWithoutValidation(DirectSubmissionProtocol.AppKeyHeader, safeKey);
    }

    private static string SanitizeHeaderValue(string? value)
    {
        if (string.IsNullOrWhiteSpace(value))
            return string.Empty;

        var trimmed = value.Trim();
        var sb = new StringBuilder(trimmed.Length);
        for (var i = 0; i < trimmed.Length; i++)
        {
            var ch = trimmed[i];
            if (ch is '\r' or '\n' || char.IsControl(ch))
                continue;
            sb.Append(ch);
        }
        return sb.ToString();
    }

    private static async Task<string> ReadResponseBodyCappedAsync(
        HttpContent content,
        int maxBytes,
        CancellationToken cancellationToken)
    {
        await using var stream = await content.ReadAsStreamAsync(cancellationToken).ConfigureAwait(false);
        using var ms = new MemoryStream(Math.Min(maxBytes, 4096));
        var buffer = new byte[4096];
        var remaining = maxBytes;

        while (remaining > 0)
        {
            var toRead = Math.Min(buffer.Length, remaining);
            var read = await stream.ReadAsync(buffer.AsMemory(0, toRead), cancellationToken).ConfigureAwait(false);
            if (read <= 0)
                break;

            ms.Write(buffer, 0, read);
            remaining -= read;
        }

        return Encoding.UTF8.GetString(ms.GetBuffer(), 0, (int)ms.Length);
    }

    private static string? TryReadSummaryFromZip(string zipPath)
    {
        try
        {
            using var archive = ZipFile.OpenRead(zipPath);
            var entry = archive.GetEntry("README_SUMMARY.md");
            if (entry is null)
                return null;

            using var stream = entry.Open();
            using var reader = new StreamReader(stream, Encoding.UTF8, detectEncodingFromByteOrderMarks: true);
            return reader.ReadToEnd();
        }
        catch
        {
            return null;
        }
    }

    private static string MapHttpRequestExceptionMessage(HttpRequestException ex)
    {
        if (ex.HttpRequestError == HttpRequestError.NameResolutionError)
            return "无法解析提交服务器域名，请检查服务器地址或网络连接。";

        if (ex.HttpRequestError == HttpRequestError.SecureConnectionError
            || ContainsInnerException<AuthenticationException>(ex))
        {
            return "HTTPS 证书校验失败，请确认提交服务器的 TLS 证书有效。";
        }

        if (ex.HttpRequestError == HttpRequestError.ConnectionError
            || ContainsInnerException<SocketException>(ex))
        {
            return "无法连接到提交服务器，请确认地址正确且服务可访问。";
        }

        return $"网络请求失败：{ex.Message}";
    }

    private static bool ContainsInnerException<TException>(Exception ex) where TException : Exception
    {
        var current = ex.InnerException;
        while (current is not null)
        {
            if (current is TException)
                return true;
            current = current.InnerException;
        }
        return false;
    }

    private static string? NormalizeEndpointOrNull(string? rawUrl)
    {
        if (string.IsNullOrWhiteSpace(rawUrl))
            return null;

        return DiagnosticEndpointValidator.TryNormalize(rawUrl, out var normalized, out _)
            ? normalized
            : null;
    }

    private static string? TrimOrNull(string? value) =>
        string.IsNullOrWhiteSpace(value) ? null : value.Trim();
}
