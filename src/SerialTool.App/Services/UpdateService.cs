using System.Buffers;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Windows;
using SerialTool.Core.Updating;

namespace SerialTool.App.Services;

public enum UpdatePhase
{
    Idle = 0,
    Checking = 1,
    UpdateAvailable = 2,
    Downloading = 3,
    ReadyToRestart = 4,
    Error = 5,
}

/// <summary>
/// 全局在线自更新状态机与后台协调服务：
/// 1. 支持启动延迟 4s 静默检查（30 分钟冷却期）与手动随时检查；
/// 2. 请求 GitHub Releases API 全程附带 ETag（304 免扣配额），遇 403/429 自动降级走 /releases/latest 302 重定向；
/// 3. 零 LOH 64KB 池化流式下载 + 单遍 IncrementalHash SHA-256 实时计算 + 三重门禁校验；
/// 4. 与 <see cref="UpdateInstaller"/> 协同执行无黑框 NTFS 原子替换重启。
/// </summary>
public sealed class UpdateService : INotifyPropertyChanged
{
    public const string RepoOwner = "murakami-yu";
    public const string RepoName = "Serial_Tool";

    private static readonly TimeSpan AutoCheckCooldown = TimeSpan.FromMinutes(30);
    private static readonly TimeSpan CheckTimeout = TimeSpan.FromSeconds(12);

    public static UpdateService Instance { get; } = new();

    private readonly SemaphoreSlim _checkGate = new(1, 1);
    private readonly HttpClient _apiClient;
    private readonly HttpClient _mirrorClient;
    private readonly HttpClient _noRedirectClient;
    private readonly HttpClient _downloadClient;

    private CancellationTokenSource? _downloadCts;
    private bool _startupScheduled;
    private string? _loopbackTestBaseUrl;
    private string? _loopbackMirrorManifestUrl;
    private bool _allowDevUpdate;
    private (string VerifiedFilePath, ReleaseCandidate Candidate)? _pendingExitSwap;

    private UpdatePhase _phase = UpdatePhase.Idle;
    private ReleaseCandidate? _availableRelease;
    private string? _verifiedPackagePath;
    private double _downloadProgress;
    private long _downloadedBytes;
    private long _totalBytes;
    private double _downloadSpeedBps;
    private string _statusMessage = "尚未检查更新";
    private string? _errorDetail;

    public event PropertyChangedEventHandler? PropertyChanged;

    public UpdateSettingsStore Settings { get; } = new();

    public AppSemVer CurrentVersion { get; }
    public string CurrentVersionText => CurrentVersion.ToNormalizedString();

    public UpdatePhase Phase
    {
        get => _phase;
        private set
        {
            if (_phase == value) return;
            _phase = value;
            Notify(nameof(Phase));
            Notify(nameof(IsChecking));
            Notify(nameof(IsDownloading));
            Notify(nameof(HasUpdateBadge));
            Notify(nameof(IsReadyToRestart));
        }
    }

    public ReleaseCandidate? AvailableRelease
    {
        get => _availableRelease;
        private set
        {
            if (Equals(_availableRelease, value)) return;
            _availableRelease = value;
            Notify();
            Notify(nameof(HasUpdateBadge));
        }
    }

    public string? VerifiedPackagePath
    {
        get => _verifiedPackagePath;
        private set
        {
            if (string.Equals(_verifiedPackagePath, value, StringComparison.Ordinal)) return;
            _verifiedPackagePath = value;
            Notify();
        }
    }

    public double DownloadProgress
    {
        get => _downloadProgress;
        private set
        {
            if (Math.Abs(_downloadProgress - value) < 0.05) return;
            _downloadProgress = value;
            Notify();
        }
    }

    public long DownloadedBytes
    {
        get => _downloadedBytes;
        private set
        {
            if (_downloadedBytes == value) return;
            _downloadedBytes = value;
            Notify();
        }
    }

    public long TotalBytes
    {
        get => _totalBytes;
        private set
        {
            if (_totalBytes == value) return;
            _totalBytes = value;
            Notify();
        }
    }

    public double DownloadSpeedBps
    {
        get => _downloadSpeedBps;
        private set
        {
            if (Math.Abs(_downloadSpeedBps - value) < 1024) return;
            _downloadSpeedBps = value;
            Notify();
        }
    }

    public string StatusMessage
    {
        get => _statusMessage;
        private set
        {
            if (string.Equals(_statusMessage, value, StringComparison.Ordinal)) return;
            _statusMessage = value;
            Notify();
        }
    }

    public string? ErrorDetail
    {
        get => _errorDetail;
        private set
        {
            if (string.Equals(_errorDetail, value, StringComparison.Ordinal)) return;
            _errorDetail = value;
            Notify();
        }
    }

    public bool IsChecking => _phase == UpdatePhase.Checking;
    public bool IsDownloading => _phase == UpdatePhase.Downloading;
    public bool IsReadyToRestart => _phase == UpdatePhase.ReadyToRestart;
    public bool HasUpdateBadge => _phase is UpdatePhase.UpdateAvailable or UpdatePhase.ReadyToRestart;

    private UpdateService()
    {
        var rawVer = CrashLogger.GetAppVersionString();
        var cleanVer = !string.IsNullOrWhiteSpace(rawVer) ? rawVer.Split('+')[0].Trim() : "1.0.0";
        CurrentVersion = AppSemVer.TryParse(cleanVer, out var parsed) ? parsed : new AppSemVer(1, 0, 0);

        var ua = new ProductInfoHeaderValue("SerialTool", CurrentVersion.ToNormalizedString());

        _apiClient = new HttpClient(new SocketsHttpHandler
        {
            AutomaticDecompression = DecompressionMethods.GZip | DecompressionMethods.Deflate,
            PooledConnectionLifetime = TimeSpan.FromMinutes(5),
            UseProxy = true,
        })
        {
            Timeout = CheckTimeout,
        };
        _apiClient.DefaultRequestHeaders.UserAgent.Add(ua);
        _apiClient.DefaultRequestHeaders.Accept.Add(new MediaTypeWithQualityHeaderValue("application/vnd.github+json"));
        _apiClient.DefaultRequestHeaders.TryAddWithoutValidation("X-GitHub-Api-Version", "2022-11-28");

        _mirrorClient = new HttpClient(new SocketsHttpHandler
        {
            AutomaticDecompression = DecompressionMethods.GZip | DecompressionMethods.Deflate,
            PooledConnectionLifetime = TimeSpan.FromMinutes(5),
            UseProxy = true,
        })
        {
            Timeout = CheckTimeout,
        };
        _mirrorClient.DefaultRequestHeaders.UserAgent.Add(ua);
        _mirrorClient.DefaultRequestHeaders.Accept.Add(new MediaTypeWithQualityHeaderValue("application/json"));

        _noRedirectClient = new HttpClient(new SocketsHttpHandler
        {
            AllowAutoRedirect = false,
            PooledConnectionLifetime = TimeSpan.FromMinutes(5),
            UseProxy = true,
        })
        {
            Timeout = CheckTimeout,
        };
        _noRedirectClient.DefaultRequestHeaders.UserAgent.Add(ua);

        _downloadClient = new HttpClient(new SocketsHttpHandler
        {
            AutomaticDecompression = DecompressionMethods.None,
            PooledConnectionLifetime = TimeSpan.FromMinutes(10),
            ConnectTimeout = TimeSpan.FromSeconds(15),
            UseProxy = true,
        })
        {
            Timeout = Timeout.InfiniteTimeSpan, // 流式下载使用单次读块超时控制，避免慢网整包限时中断
        };
        _downloadClient.DefaultRequestHeaders.UserAgent.Add(ua);
    }

    /// <summary>解析自更新相关的命令行测试门控参数（仅本地实机自动化演练时传入生效）。</summary>
    public void ConfigureCommandLineArgs(string[] args)
    {
        for (var i = 0; i < args.Length; i++)
        {
            if (string.Equals(args[i], "--allow-dev-update", StringComparison.OrdinalIgnoreCase))
            {
                _allowDevUpdate = true;
            }
            else if (string.Equals(args[i], "--test-update-api", StringComparison.OrdinalIgnoreCase) && i + 1 < args.Length)
            {
                var candidateUrl = args[++i].Trim().TrimEnd('/');
                if (Uri.TryCreate(candidateUrl, UriKind.Absolute, out var uri) && uri.IsLoopback)
                {
                    _loopbackTestBaseUrl = candidateUrl;
                    _allowDevUpdate = true;
                    AppLog.Info($"[自更新] 已启用本地回环测试更新源: {_loopbackTestBaseUrl}");
                }
            }
            else if (string.Equals(args[i], "--test-mirror-url", StringComparison.OrdinalIgnoreCase) && i + 1 < args.Length)
            {
                var candidateUrl = args[++i].Trim();
                if (Uri.TryCreate(candidateUrl, UriKind.Absolute, out var uri) && uri.IsLoopback)
                {
                    _loopbackMirrorManifestUrl = candidateUrl;
                    _allowDevUpdate = true;
                    AppLog.Info($"[自更新] 已启用本地回环镜像测试源: {_loopbackMirrorManifestUrl}");
                }
            }
        }
    }

    /// <summary>主窗口加载完成后调用：若开启启动检查则延迟 4s 后台静默探测，零阻塞冷启动渲染。</summary>
    public void ScheduleStartupCheck()
    {
        if (_startupScheduled)
            return;
        _startupScheduled = true;

        // 先从本地已有缓存快速恢复提醒状态（离线或冷却期内同样准确显示已知新版）
        _ = Task.Run(async () =>
        {
            await RefreshFromCachedMetadataAsync(ignoreSkipped: false).ConfigureAwait(false);

            if (!Settings.AutoCheckOnStartup && !HasLoopbackTestSource)
                return;

            var delayMs = HasLoopbackTestSource ? 600 : 4000;
            await Task.Delay(delayMs).ConfigureAwait(false);

            if (!Settings.AutoCheckOnStartup && !HasLoopbackTestSource)
                return;

            // 30 分钟冷却门控（回环测试源不受冷却限制）
            if (!HasLoopbackTestSource
                && Settings.LastCheckedUtc is { } lastUtc
                && (DateTimeOffset.UtcNow - lastUtc) < AutoCheckCooldown)
            {
                return;
            }

            await CheckForUpdatesAsync(isManual: false).ConfigureAwait(false);
        });
    }

    private bool HasLoopbackTestSource =>
        !string.IsNullOrEmpty(_loopbackTestBaseUrl) || !string.IsNullOrEmpty(_loopbackMirrorManifestUrl);

    /// <summary>当用户切换「包含预览版」开关时，立即重新评估缓存并在需要时联网刷新。</summary>
    public async Task OnChannelPreferenceChangedAsync()
    {
        if (IsDownloading)
            return;

        await CheckForUpdatesAsync(isManual: true).ConfigureAwait(false);
    }

    /// <summary>当用户切换更新下载源时，清空旧源候选状态并立即按新源重新检查。</summary>
    public async Task OnSourcePreferenceChangedAsync()
    {
        if (IsDownloading)
            return;

        RunOnUi(() =>
        {
            AvailableRelease = null;
            VerifiedPackagePath = null;
            ErrorDetail = null;
        });

        await CheckForUpdatesAsync(isManual: true).ConfigureAwait(false);
    }

    /// <summary>执行一次在线版本检查。</summary>
    public async Task CheckForUpdatesAsync(bool isManual)
    {
        if (IsDownloading)
            return;

        if (!await _checkGate.WaitAsync(0).ConfigureAwait(false))
            return;

        try
        {
            var sourceMode = Settings.SourceMode;
            RunOnUi(() =>
            {
                ErrorDetail = null;
                Phase = UpdatePhase.Checking;
                StatusMessage = $"正在通过 {UpdateSourceEndpoints.GetDisplayName(sourceMode)} 检查最新版本…";
            });

            var includePreview = Settings.IncludePrerelease;
            var candidates = await FetchCandidatesAsync(includePreview, sourceMode).ConfigureAwait(false);
            var best = UpdatePlanResolver.SelectAvailableUpdate(
                CurrentVersion,
                candidates,
                includePreview,
                Settings.SkippedVersion,
                ignoreSkippedVersion: isManual);

            if (best is null)
            {
                RunOnUi(() =>
                {
                    AvailableRelease = null;
                    VerifiedPackagePath = null;
                    Phase = UpdatePhase.Idle;
                    StatusMessage = $"当前已是最新版本（v{CurrentVersionText}）";
                });
                if (isManual)
                    AppLog.Info($"[自更新] 手动检查完成：当前已是最新版 v{CurrentVersionText}");
                return;
            }

            AppLog.Info($"[自更新] 发现可用更新: v{CurrentVersionText} -> {best.Version.ToTagString()} ({best.AssetName}, 来源={best.SourceName})");

            // 检查本地暂存区是否已有通过完整校验的同版本安装包（免重复跑 73MB 流量）
            var (stagingDir, _) = UpdateInstaller.ResolveStagingDirectory();
            var cachedExe = UpdateInstaller.GetVerifiedCacheFilePath(stagingDir, best.Version);
            if (File.Exists(cachedExe))
            {
                var (ok, _) = await UpdateInstaller.VerifyStagedExecutableAsync(
                    cachedExe, best.AssetSize, best.Sha256Hex).ConfigureAwait(false);
                if (ok)
                {
                    RunOnUi(() =>
                    {
                        AvailableRelease = best;
                        VerifiedPackagePath = cachedExe;
                        DownloadProgress = 100;
                        DownloadedBytes = best.AssetSize > 0 ? best.AssetSize : new FileInfo(cachedExe).Length;
                        TotalBytes = DownloadedBytes;
                        Phase = UpdatePhase.ReadyToRestart;
                        StatusMessage = $"新版本 {best.Version.ToTagString()} 已校验就绪，重启即可生效";
                    });
                    return;
                }
            }

            RunOnUi(() =>
            {
                AvailableRelease = best;
                VerifiedPackagePath = null;
                DownloadProgress = 0;
                DownloadedBytes = 0;
                TotalBytes = best.AssetSize;
                Phase = UpdatePhase.UpdateAvailable;
                StatusMessage = $"发现新版本 {best.Version.ToTagString()}";
            });

            if (Settings.AutoDownloadInBackground)
            {
                _ = StartDownloadAsync();
            }
        }
        catch (Exception ex)
        {
            AppLog.Warn($"[自更新] 检查更新失败 (manual={isManual}): {ex.Message}");
            if (isManual)
            {
                RunOnUi(() =>
                {
                    Phase = AvailableRelease is not null ? UpdatePhase.UpdateAvailable : UpdatePhase.Error;
                    ErrorDetail = FriendlyNetworkError(ex, Settings.SourceMode);
                    StatusMessage = "检查更新失败，请检查网络连接或稍后重试";
                });
            }
            else
            {
                // 启动静默检查遇断网不弹红错打扰用户，静默回退缓存或空闲态
                await RefreshFromCachedMetadataAsync(ignoreSkipped: false).ConfigureAwait(false);
            }
        }
        finally
        {
            _checkGate.Release();
        }
    }

    /// <summary>流式下载当前发现的新版本单文件包并执行单遍 SHA-256 + PE64 完整性校验。</summary>
    public async Task StartDownloadAsync()
    {
        var target = AvailableRelease;
        if (target is null || IsDownloading)
            return;

        _downloadCts?.Cancel();
        _downloadCts?.Dispose();
        var cts = new CancellationTokenSource();
        _downloadCts = cts;
        var ct = cts.Token;

        var (stagingDir, _) = UpdateInstaller.ResolveStagingDirectory();
        var partPath = UpdateInstaller.GetPartDownloadFilePath(stagingDir, target.Version);
        var verifiedPath = UpdateInstaller.GetVerifiedCacheFilePath(stagingDir, target.Version);

        RunOnUi(() =>
        {
            ErrorDetail = null;
            DownloadProgress = 0;
            DownloadedBytes = 0;
            TotalBytes = target.AssetSize;
            DownloadSpeedBps = 0;
            Phase = UpdatePhase.Downloading;
            StatusMessage = $"正在下载 {target.Version.ToTagString()}…";
        });

        AppLog.Info($"[自更新] 开始下载更新包: {target.DownloadUrl}");

        try
        {
            using var req = new HttpRequestMessage(HttpMethod.Get, target.DownloadUrl);
            using var resp = await _downloadClient.SendAsync(
                req, HttpCompletionOption.ResponseHeadersRead, ct).ConfigureAwait(false);
            resp.EnsureSuccessStatusCode();

            var contentLen = resp.Content.Headers.ContentLength ?? target.AssetSize;
            var expectedSize = target.AssetSize > 0 ? target.AssetSize : contentLen;

            var dir = Path.GetDirectoryName(partPath);
            if (!string.IsNullOrEmpty(dir))
                Directory.CreateDirectory(dir);

            var actualSha256Hex = string.Empty;
            var headerSample = new byte[4096];
            var headerSampleFilled = 0;
            long totalRead = 0;

            await using (var netStream = await resp.Content.ReadAsStreamAsync(ct).ConfigureAwait(false))
            await using (var fileStream = new FileStream(
                partPath,
                FileMode.Create,
                FileAccess.Write,
                FileShare.None,
                bufferSize: 65536,
                useAsync: true))
            using (var sha = IncrementalHash.CreateHash(HashAlgorithmName.SHA256))
            {
                // 租用 64KB 缓冲（严格低于 85KB LOH 阈值，全程零大对象堆分配）
                var buffer = ArrayPool<byte>.Shared.Rent(65536);
                try
                {
                    var sw = Stopwatch.StartNew();
                    var lastReportMs = 0L;
                    var lastSpeedBytes = 0L;
                    var lastSpeedMs = 0L;
                    double smoothedBps = 0;

                    while (true)
                    {
                        using var readTimeoutCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
                        readTimeoutCts.CancelAfter(TimeSpan.FromSeconds(30));

                        var read = await netStream.ReadAsync(buffer.AsMemory(0, 65536), readTimeoutCts.Token).ConfigureAwait(false);
                        if (read == 0)
                            break;

                        if (headerSampleFilled < headerSample.Length)
                        {
                            var copyCount = Math.Min(read, headerSample.Length - headerSampleFilled);
                            Buffer.BlockCopy(buffer, 0, headerSample, headerSampleFilled, copyCount);
                            headerSampleFilled += copyCount;
                        }

                        sha.AppendData(buffer, 0, read);
                        await fileStream.WriteAsync(buffer.AsMemory(0, read), ct).ConfigureAwait(false);
                        totalRead += read;

                        var nowMs = sw.ElapsedMilliseconds;
                        if (nowMs - lastReportMs >= 100)
                        {
                            var dtSec = (nowMs - lastSpeedMs) / 1000.0;
                            if (dtSec >= 0.25)
                            {
                                var instBps = (totalRead - lastSpeedBytes) / dtSec;
                                smoothedBps = smoothedBps <= 1 ? instBps : (smoothedBps * 0.65 + instBps * 0.35);
                                lastSpeedBytes = totalRead;
                                lastSpeedMs = nowMs;
                            }
                            lastReportMs = nowMs;

                            var pct = expectedSize > 0
                                ? Math.Clamp(totalRead * 100.0 / expectedSize, 0, 99.9)
                                : 0;
                            var snapRead = totalRead;
                            var snapTotal = expectedSize;
                            var snapSpeed = smoothedBps;

                            RunOnUi(() =>
                            {
                                DownloadedBytes = snapRead;
                                TotalBytes = snapTotal;
                                DownloadProgress = pct;
                                DownloadSpeedBps = snapSpeed;
                            });
                        }
                    }

                    await fileStream.FlushAsync(ct).ConfigureAwait(false);
                }
                finally
                {
                    ArrayPool<byte>.Shared.Return(buffer);
                }

                Span<byte> digestBytes = stackalloc byte[32];
                sha.GetHashAndReset(digestBytes);
                actualSha256Hex = Convert.ToHexStringLower(digestBytes);
            }

            // 三重门禁一次性核验（零二次 73MB 磁盘重读）
            if (target.AssetSize > 0 && totalRead != target.AssetSize)
                throw new InvalidDataException($"下载体积不完整（预期 {target.AssetSize:N0} B，实际 {totalRead:N0} B）。");

            if (!UpdatePlanResolver.IsValidWindowsExecutableHeader(headerSample.AsSpan(0, headerSampleFilled)))
                throw new InvalidDataException("下载的文件不是合法的 Windows 64 位可执行程序（可能被网关拦截）。");

            if (!string.IsNullOrWhiteSpace(target.Sha256Hex)
                && !string.Equals(actualSha256Hex, target.Sha256Hex, StringComparison.OrdinalIgnoreCase))
            {
                throw new InvalidDataException(
                    $"SHA-256 摘要校验不匹配（预期 {target.Sha256Hex[..12]}…，实际 {actualSha256Hex[..12]}…）。");
            }

            File.Move(partPath, verifiedPath, overwrite: true);
            AppLog.Info($"[自更新] 下载并通过完整性校验 ({totalRead:N0} B, sha256={actualSha256Hex[..16]}…): {verifiedPath}");

            RunOnUi(() =>
            {
                DownloadedBytes = totalRead;
                TotalBytes = totalRead;
                DownloadProgress = 100;
                DownloadSpeedBps = 0;
                VerifiedPackagePath = verifiedPath;
                Phase = UpdatePhase.ReadyToRestart;
                StatusMessage = $"新版本 {target.Version.ToTagString()} 已下载校验完成";
            });
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested)
        {
            SafeDeleteFile(partPath);
            AppLog.Info("[自更新] 用户取消了更新包下载");
            RunOnUi(() =>
            {
                DownloadProgress = 0;
                DownloadSpeedBps = 0;
                Phase = AvailableRelease is not null ? UpdatePhase.UpdateAvailable : UpdatePhase.Idle;
                StatusMessage = AvailableRelease is not null
                    ? $"已取消下载（{AvailableRelease.Version.ToTagString()} 可随时重新下载）"
                    : "已取消下载";
            });
        }
        catch (Exception ex)
        {
            SafeDeleteFile(partPath);
            AppLog.Warn("[自更新] 下载或校验失败", ex);
            RunOnUi(() =>
            {
                DownloadSpeedBps = 0;
                Phase = UpdatePhase.Error;
                ErrorDetail = FriendlyNetworkError(ex, Settings.SourceMode);
                StatusMessage = "下载或校验更新包失败";
            });
        }
    }

    public void CancelDownload()
    {
        try { _downloadCts?.Cancel(); } catch { }
    }

    public void SkipAvailableVersion()
    {
        var rel = AvailableRelease;
        if (rel is null)
            return;

        CancelDownload();
        Settings.SkippedVersion = rel.Version.ToNormalizedString();
        RunOnUi(() =>
        {
            AvailableRelease = null;
            VerifiedPackagePath = null;
            ErrorDetail = null;
            Phase = UpdatePhase.Idle;
            StatusMessage = $"已跳过 {rel.Version.ToTagString()}，有更高版本时将再次提醒";
        });
    }

    /// <summary>校验就绪包并安排在主窗口及全部托管资源安全释放后执行原子替换并拉起新版。</summary>
    public (bool Ok, string? NoticeOrError) ApplyReadyUpdateAndShutdown()
    {
        if (AvailableRelease is null || string.IsNullOrWhiteSpace(VerifiedPackagePath))
            return (false, "更新包尚未准备就绪。");

        var (ok, shouldScheduleSwap, msg) = UpdateInstaller.PrepareUpdateForShutdown(
            VerifiedPackagePath,
            AvailableRelease,
            allowDevUpdate: _allowDevUpdate);

        if (!ok)
        {
            RunOnUi(() =>
            {
                ErrorDetail = msg;
                StatusMessage = "应用更新未完成";
            });
            return (false, msg);
        }

        if (shouldScheduleSwap)
        {
            _pendingExitSwap = (VerifiedPackagePath, AvailableRelease);
            Application.Current?.Dispatcher.BeginInvoke(() => Application.Current.Shutdown());
        }
        return (true, msg);
    }

    /// <summary>由 <see cref="App"/> 在全部窗口关闭与配置刷盘完成后调用，安全执行最终文件替换与新进程启动。</summary>
    public void CommitPendingUpdateOnProcessExit()
    {
        if (_pendingExitSwap is not { } pending)
            return;
        _pendingExitSwap = null;
        UpdateInstaller.ExecuteExitSwapAndLaunch(pending.VerifiedFilePath, pending.Candidate, CurrentVersion);
    }

    public void OpenReleasePageInBrowser()
    {
        var url = AvailableRelease?.HtmlUrl ?? $"https://github.com/{RepoOwner}/{RepoName}/releases";
        if (!MirrorManifestParser.IsSafeReleasePageUrl(url))
            url = $"https://github.com/{RepoOwner}/{RepoName}/releases";

        try
        {
            Process.Start(new ProcessStartInfo(url) { UseShellExecute = true });
        }
        catch (Exception ex)
        {
            AppLog.Warn("打开版本发布页面失败", ex);
        }
    }

    private async Task<IReadOnlyList<ReleaseCandidate>> FetchCandidatesAsync(bool includePreview, UpdateSourceMode sourceMode)
    {
        var arch = RuntimeInformation.OSArchitecture;

        // 仅显式传入旧测试参数 --test-update-api（且未同时传入 --test-mirror-url）时保持既有回环测试行为
        if (!string.IsNullOrEmpty(_loopbackTestBaseUrl) && string.IsNullOrEmpty(_loopbackMirrorManifestUrl))
        {
            return await FetchLoopbackGitHubCandidatesAsync(includePreview, arch).ConfigureAwait(false);
        }

        switch (sourceMode)
        {
            case UpdateSourceMode.OfficialMirror:
                return await FetchMirrorCandidatesAsync(arch).ConfigureAwait(false);

            case UpdateSourceMode.GitHub:
                return !string.IsNullOrEmpty(_loopbackTestBaseUrl)
                    ? await FetchLoopbackGitHubCandidatesAsync(includePreview, arch).ConfigureAwait(false)
                    : await FetchGitHubCandidatesAsync(includePreview, arch).ConfigureAwait(false);

            default: // Auto: 优先官方镜像，失败自动回退 GitHub；预览版通道下额外合并 GitHub 预览版
            {
                IReadOnlyList<ReleaseCandidate>? mirrorCandidates = null;
                Exception? mirrorError = null;
                try
                {
                    mirrorCandidates = await FetchMirrorCandidatesAsync(arch).ConfigureAwait(false);
                }
                catch (Exception ex)
                {
                    mirrorError = ex;
                    AppLog.Warn($"[自更新] 官方镜像检查失败，自动回退 GitHub Releases: {ex.Message}");
                }

                if (mirrorCandidates is not null && mirrorCandidates.Count > 0 && !includePreview)
                {
                    return mirrorCandidates;
                }

                IReadOnlyList<ReleaseCandidate>? githubCandidates = null;
                Exception? githubError = null;
                try
                {
                    githubCandidates = !string.IsNullOrEmpty(_loopbackTestBaseUrl)
                        ? await FetchLoopbackGitHubCandidatesAsync(includePreview, arch).ConfigureAwait(false)
                        : await FetchGitHubCandidatesAsync(includePreview, arch).ConfigureAwait(false);
                }
                catch (Exception ex)
                {
                    githubError = ex;
                    AppLog.Warn($"[自更新] GitHub Releases 检查失败: {ex.Message}");
                }

                var combined = new List<ReleaseCandidate>();
                // 官方镜像排在前面：同一版本号时优先走官方镜像高速下载
                if (mirrorCandidates is not null)
                    combined.AddRange(mirrorCandidates);
                if (githubCandidates is not null)
                    combined.AddRange(githubCandidates);

                if (combined.Count > 0 || (mirrorError is null && githubError is null))
                    return combined;

                if (mirrorError is null)
                    return mirrorCandidates ?? Array.Empty<ReleaseCandidate>();

                throw githubError ?? mirrorError;
            }
        }
    }

    private async Task<IReadOnlyList<ReleaseCandidate>> FetchMirrorCandidatesAsync(Architecture arch)
    {
        var allowLoopback = !string.IsNullOrEmpty(_loopbackMirrorManifestUrl);
        var manifestUrl = allowLoopback
            ? _loopbackMirrorManifestUrl!
            : UpdateSourceEndpoints.DefaultMirrorManifestUrl;
        var manifestUri = new Uri(manifestUrl, UriKind.Absolute);

        var (cachedETag, cachedJson) = allowLoopback ? (string.Empty, string.Empty) : Settings.GetMirrorHttpCache();

        using var req = new HttpRequestMessage(HttpMethod.Get, manifestUri);
        if (!string.IsNullOrWhiteSpace(cachedETag) && !string.IsNullOrWhiteSpace(cachedJson))
            req.Headers.TryAddWithoutValidation("If-None-Match", cachedETag);

        using var resp = await _mirrorClient.SendAsync(req, HttpCompletionOption.ResponseContentRead).ConfigureAwait(false);

        if (resp.StatusCode == HttpStatusCode.NotModified && !string.IsNullOrWhiteSpace(cachedJson))
        {
            Settings.UpdateMirrorCheckResult(DateTimeOffset.UtcNow);
            return ParseMirrorCandidates(cachedJson, manifestUri, arch, allowLoopback);
        }

        resp.EnsureSuccessStatusCode();
        var body = await resp.Content.ReadAsStringAsync().ConfigureAwait(false);
        var candidates = ParseMirrorCandidates(body, manifestUri, arch, allowLoopback);
        if (candidates.Count == 0)
            throw new InvalidDataException("官方镜像站返回的 manifest.json 格式无效或缺少兼容的安装包。");

        if (!allowLoopback)
        {
            var newETag = resp.Headers.ETag?.ToString();
            Settings.UpdateMirrorCheckResult(DateTimeOffset.UtcNow, newETag, body);
        }

        return candidates;
    }

    private async Task<IReadOnlyList<ReleaseCandidate>> FetchLoopbackGitHubCandidatesAsync(bool includePreview, Architecture arch)
    {
        var testEndpoint = includePreview
            ? $"{_loopbackTestBaseUrl}/releases"
            : $"{_loopbackTestBaseUrl}/releases/latest";
        var rawTestJson = await _apiClient.GetStringAsync(testEndpoint).ConfigureAwait(false);
        return ParseLoopbackCandidates(rawTestJson, includePreview, arch);
    }

    private async Task<IReadOnlyList<ReleaseCandidate>> FetchGitHubCandidatesAsync(bool includePreview, Architecture arch)
    {
        var apiUrl = includePreview
            ? $"https://api.github.com/repos/{RepoOwner}/{RepoName}/releases?per_page=8"
            : $"https://api.github.com/repos/{RepoOwner}/{RepoName}/releases/latest";

        var (cachedETag, cachedJson) = Settings.GetHttpCache(includePreview);

        using var req = new HttpRequestMessage(HttpMethod.Get, apiUrl);
        if (!string.IsNullOrWhiteSpace(cachedETag) && !string.IsNullOrWhiteSpace(cachedJson))
            req.Headers.TryAddWithoutValidation("If-None-Match", cachedETag);

        using var resp = await _apiClient.SendAsync(req, HttpCompletionOption.ResponseContentRead).ConfigureAwait(false);

        if (resp.StatusCode == HttpStatusCode.NotModified && !string.IsNullOrWhiteSpace(cachedJson))
        {
            Settings.UpdateCheckResult(includePreview, DateTimeOffset.UtcNow);
            return ParseGitHubCandidates(cachedJson, includePreview, arch);
        }

        if (resp.StatusCode is HttpStatusCode.Forbidden or HttpStatusCode.TooManyRequests)
        {
            AppLog.Warn($"[自更新] GitHub API 触发匿名限流 (HTTP {(int)resp.StatusCode})，切换 302 重定向降级探测");
            var fallback = await TryProbeLatestViaRedirectAsync(arch).ConfigureAwait(false);
            if (fallback is not null)
            {
                Settings.UpdateCheckResult(isPreviewChannel: false, DateTimeOffset.UtcNow);
                return [fallback];
            }
        }

        resp.EnsureSuccessStatusCode();
        var body = await resp.Content.ReadAsStringAsync().ConfigureAwait(false);
        var newETag = resp.Headers.ETag?.ToString();
        Settings.UpdateCheckResult(includePreview, DateTimeOffset.UtcNow, newETag, body);

        return ParseGitHubCandidates(body, includePreview, arch);
    }

    private async Task<ReleaseCandidate?> TryProbeLatestViaRedirectAsync(Architecture arch)
    {
        try
        {
            var latestWebUrl = $"https://github.com/{RepoOwner}/{RepoName}/releases/latest";
            using var req = new HttpRequestMessage(HttpMethod.Head, latestWebUrl);
            using var resp = await _noRedirectClient.SendAsync(req, HttpCompletionOption.ResponseHeadersRead).ConfigureAwait(false);

            if ((int)resp.StatusCode is >= 300 and < 400 && resp.Headers.Location is { } loc)
            {
                if (GitHubReleaseParser.TryCreateFromLatestRedirectLocation(loc, RepoOwner, RepoName, arch, out var candidate))
                    return candidate;
            }
        }
        catch (Exception ex)
        {
            AppLog.Warn("[自更新] 302 重定向降级探测失败", ex);
        }
        return null;
    }

    private async Task RefreshFromCachedMetadataAsync(bool ignoreSkipped)
    {
        try
        {
            var includePreview = Settings.IncludePrerelease;
            var sourceMode = Settings.SourceMode;
            var arch = RuntimeInformation.OSArchitecture;
            var candidates = new List<ReleaseCandidate>();

            if (sourceMode is UpdateSourceMode.Auto or UpdateSourceMode.OfficialMirror)
            {
                var (_, cachedMirrorJson) = Settings.GetMirrorHttpCache();
                if (!string.IsNullOrWhiteSpace(cachedMirrorJson))
                {
                    candidates.AddRange(ParseMirrorCandidates(
                        cachedMirrorJson,
                        new Uri(UpdateSourceEndpoints.DefaultMirrorManifestUrl, UriKind.Absolute),
                        arch,
                        allowLoopback: false));
                }
            }

            if (sourceMode is UpdateSourceMode.Auto or UpdateSourceMode.GitHub)
            {
                var (_, cachedGhJson) = Settings.GetHttpCache(includePreview);
                if (!string.IsNullOrWhiteSpace(cachedGhJson))
                {
                    candidates.AddRange(ParseGitHubCandidates(cachedGhJson, includePreview, arch));
                }
            }

            if (candidates.Count == 0)
            {
                RunOnUi(() =>
                {
                    if (Phase == UpdatePhase.Checking)
                        Phase = UpdatePhase.Idle;
                    StatusMessage = $"当前版本 v{CurrentVersionText}";
                });
                return;
            }

            var best = UpdatePlanResolver.SelectAvailableUpdate(
                CurrentVersion, candidates, includePreview, Settings.SkippedVersion, ignoreSkipped);

            if (best is null)
            {
                RunOnUi(() =>
                {
                    AvailableRelease = null;
                    Phase = UpdatePhase.Idle;
                    StatusMessage = $"当前已是最新版本（v{CurrentVersionText}）";
                });
                return;
            }

            var (stagingDir, _) = UpdateInstaller.ResolveStagingDirectory();
            var cachedExe = UpdateInstaller.GetVerifiedCacheFilePath(stagingDir, best.Version);
            if (File.Exists(cachedExe))
            {
                var (ok, _) = await UpdateInstaller.VerifyStagedExecutableAsync(
                    cachedExe, best.AssetSize, best.Sha256Hex).ConfigureAwait(false);
                if (ok)
                {
                    RunOnUi(() =>
                    {
                        AvailableRelease = best;
                        VerifiedPackagePath = cachedExe;
                        DownloadProgress = 100;
                        Phase = UpdatePhase.ReadyToRestart;
                        StatusMessage = $"新版本 {best.Version.ToTagString()} 已校验就绪";
                    });
                    return;
                }
            }

            RunOnUi(() =>
            {
                AvailableRelease = best;
                Phase = UpdatePhase.UpdateAvailable;
                StatusMessage = $"发现新版本 {best.Version.ToTagString()}";
            });
        }
        catch { }
    }

    private static IReadOnlyList<ReleaseCandidate> ParseMirrorCandidates(
        string json,
        Uri manifestUri,
        Architecture arch,
        bool allowLoopback)
    {
        return MirrorManifestParser.TryParseManifestJson(json, manifestUri, arch, out var single, allowLoopback) && single is not null
            ? [single]
            : Array.Empty<ReleaseCandidate>();
    }

    private static IReadOnlyList<ReleaseCandidate> ParseGitHubCandidates(
        string json,
        bool isListResponse,
        Architecture arch)
    {
        if (isListResponse)
            return GitHubReleaseParser.ParseReleaseListJson(json, arch);

        return GitHubReleaseParser.TryParseSingleReleaseJson(json, arch, out var single) && single is not null
            ? [single]
            : Array.Empty<ReleaseCandidate>();
    }

    private static IReadOnlyList<ReleaseCandidate> ParseLoopbackCandidates(
        string json,
        bool isListResponse,
        Architecture arch)
    {
        var opts = new System.Text.Json.JsonSerializerOptions { PropertyNameCaseInsensitive = true };
        var dtos = isListResponse
            ? System.Text.Json.JsonSerializer.Deserialize<List<GitHubReleaseDto>>(json, opts) ?? []
            : (System.Text.Json.JsonSerializer.Deserialize<GitHubReleaseDto>(json, opts) is { } single ? [single] : []);

        var list = new List<ReleaseCandidate>();
        foreach (var dto in dtos)
        {
            if (dto.Draft || string.IsNullOrWhiteSpace(dto.TagName) || !AppSemVer.TryParse(dto.TagName, out var ver))
                continue;
            var asset = GitHubReleaseParser.SelectBestExeAsset(dto.Assets, arch);
            if (asset is null || string.IsNullOrWhiteSpace(asset.Name) || string.IsNullOrWhiteSpace(asset.BrowserDownloadUrl))
                continue;
            if (!Uri.TryCreate(asset.BrowserDownloadUrl, UriKind.Absolute, out var dlUri) || !dlUri.IsLoopback)
                continue;

            var sha = GitHubReleaseParser.TryExtractSha256Hex(asset.Digest, out var hex) ? hex : null;
            list.Add(new ReleaseCandidate
            {
                Version = ver,
                TagName = dto.TagName.Trim(),
                Title = dto.Name ?? $"Serial Tool {ver.ToTagString()}",
                ReleaseNotes = dto.Body ?? string.Empty,
                IsPrerelease = dto.Prerelease || ver.IsPrerelease,
                PublishedAt = dto.PublishedAt,
                HtmlUrl = dto.HtmlUrl ?? "https://github.com/murakami-yu/Serial_Tool/releases",
                AssetName = asset.Name.Trim(),
                AssetSize = Math.Max(0, asset.Size),
                DownloadUrl = asset.BrowserDownloadUrl.Trim(),
                Sha256Hex = sha,
            });
        }
        return list;
    }

    private static string FriendlyNetworkError(Exception ex, UpdateSourceMode sourceMode)
    {
        if (ex is InvalidDataException ide)
            return ide.Message;

        var sourceLabel = UpdateSourceEndpoints.GetDisplayName(sourceMode);
        if (ex is TaskCanceledException)
            return $"连接 {sourceLabel} 超时，请检查网络、代理设置或切换其他更新源后重试。";
        if (ex is HttpRequestException hre)
        {
            return hre.StatusCode switch
            {
                HttpStatusCode.Forbidden or HttpStatusCode.TooManyRequests
                    => sourceMode == UpdateSourceMode.GitHub
                        ? "当前网络出口触发 GitHub 访问限流，建议切换至「官方镜像 (app.cor2m4tes.com)」或稍后再试。"
                        : $"访问 {sourceLabel} 被限流或拒绝 (HTTP {(int)hre.StatusCode})，请稍后重试。",
                HttpStatusCode.NotFound
                    => $"未在 {sourceLabel} 找到对应的发布清单或更新包（HTTP 404）。",
                _ => $"连接 {sourceLabel} 失败：{hre.Message}",
            };
        }
        return ex.Message;
    }

    private static void SafeDeleteFile(string path)
    {
        try
        {
            if (File.Exists(path))
                File.Delete(path);
        }
        catch { }
    }

    private static void RunOnUi(Action action)
    {
        var disp = Application.Current?.Dispatcher;
        if (disp is null || disp.CheckAccess())
            action();
        else
            disp.BeginInvoke(action);
    }

    private void Notify([CallerMemberName] string? propertyName = null)
        => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(propertyName));
}
