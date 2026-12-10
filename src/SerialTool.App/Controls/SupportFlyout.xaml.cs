using System.Globalization;
using System.IO;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;
using Microsoft.Win32;
using SerialTool.App.Services;
using SerialTool.Core.Diagnostics;

namespace SerialTool.App.Controls;

/// <summary>
/// 主窗内嵌顶层「反馈与诊断日志」浮层（纯 WPF GPU 硬件合成，无独立 HWND_TOPMOST 跨应用遮挡）：
/// 包含「提交日志」（未读崩溃提醒、范围勾选、自动隐私脱敏、实时脱敏预览、免登录一键直传与离线 .zip 导出兜底）、
/// 「意见反馈」（分类芯片、草稿保活、脱敏环境开关、免登录直接提交与 Markdown 离线复制）双页签，
/// 以及顶栏可折叠提交服务器地址配置抽屉。
/// </summary>
public partial class SupportFlyout : UserControl
{
    private const double DefaultCardWidth = 456.0;
    private const int PreviewDebounceMs = 180;

    private static readonly CubicEase EaseOut = CreateFrozenEase();

    private static CubicEase CreateFrozenEase()
    {
        var e = new CubicEase { EasingMode = EasingMode.EaseOut };
        e.Freeze();
        return e;
    }

    private enum BannerTone
    {
        Success,
        Warning,
        Error,
    }

    private readonly HashSet<string> _selectedSessionLogPaths = new(StringComparer.OrdinalIgnoreCase);
    private readonly DispatcherTimer _previewDebounceTimer;

    private Func<(string ActiveViewName, string ConnectionSummary)>? _contextProvider;
    private FrameworkElement? _lastAnchor;
    private DiagnosticLogInventory? _inventory;
    private UnreadCrashSummary? _unreadCrash;
    private string? _exportedZipPath;
    private string? _exportedZipFileName;
    private FeedbackCategory _selectedCategory = FeedbackCategory.FeatureSuggestion;
    private bool _isOpen;
    private bool _isPreviewExpanded;
    private bool _isServerConfigExpanded;
    private bool _endpointInputDirty;
    private bool _isTestingEndpoint;
    private bool _isExporting;
    private bool _isSubmittingLog;
    private bool _isSubmittingFeedback;
    private bool _syncingUi = true;
    private CancellationTokenSource? _submitLogCts;
    private CancellationTokenSource? _submitFeedbackCts;
    private CancellationTokenSource? _testEndpointCts;
    private int _scanVersion;
    private int _ackVersion;
    private int _previewVersion;
    private int _copyLogHintVersion;
    private int _copyFeedbackHintVersion;

    public bool IsOpen => _isOpen;

    public event EventHandler<bool>? OpenStateChanged;

    public event EventHandler? UnreadCrashAcknowledged;

    public SupportFlyout()
    {
        try
        {
            InitializeComponent();

            VersionBadgeText.Text = $"v{UpdateService.Instance.CurrentVersionText}";

            SupportTabSeg.ItemsSource = new[]
            {
                new SegmentItem("提交日志", TryFindResource("IcoLog") as Geometry, "收集并脱敏运行/崩溃日志，免登录一键直传或离线导出诊断包", "log"),
                new SegmentItem("意见反馈", TryFindResource("IcoPaperPlane") as Geometry, "提交功能建议、缺陷反馈或体验优化意见", "feedback"),
            };
            ApplyTabAutomationIds();
            SupportTabSeg.SetSelectedIndexImmediate(0);
            SupportTabSeg.SelectionChanged += OnTabSelectionChanged;

            _previewDebounceTimer = new DispatcherTimer(DispatcherPriority.Background)
            {
                Interval = TimeSpan.FromMilliseconds(PreviewDebounceMs),
            };
            _previewDebounceTimer.Tick += (_, _) =>
            {
                _previewDebounceTimer.Stop();
                _ = RefreshPreviewAsync();
            };

            ToggleSwitchBehavior.SetCheckedImmediate(
                RedactPrivacySwitch,
                DiagnosticSupportService.Default.GetPreferredRedactPrivacy());
            ToggleSwitchBehavior.SetCheckedImmediate(FeedbackIncludeEnvSwitch, true);
            RefreshServerConfigUi(syncInputBox: true);
        }
        finally
        {
            _syncingUi = false;
        }

        UpdateResetButtonVisibility();

        Loaded += (_, _) => ApplyTabAutomationIds();
        Unloaded += (_, _) =>
        {
            _previewDebounceTimer.Stop();
            CancelPendingOperations();
        };
    }

    /// <summary>注入当前视图名与连接摘要提供器，供生成环境信息时读取实时状态。</summary>
    public void SetContextProvider(Func<(string ActiveViewName, string ConnectionSummary)> provider)
        => _contextProvider = provider;

    /// <summary>由宿主主窗启动异步检测后注入未读崩溃/卡顿摘要，用于浮层打开时展示横幅。</summary>
    public void SetUnreadCrashSummary(UnreadCrashSummary? summary)
    {
        _unreadCrash = summary;
        RefreshUnreadCrashBanner();
    }

    public void Toggle(FrameworkElement? anchor = null)
    {
        if (_isOpen)
            Close();
        else
            Open(anchor);
    }

    public void Open(FrameworkElement? anchor = null, int? initialTabIndex = null)
    {
        if (anchor is not null)
            _lastAnchor = anchor;

        if (initialTabIndex is int tabIdx && tabIdx is 0 or 1)
            SupportTabSeg.SetSelectedIndexImmediate(tabIdx);

        if (_isOpen)
        {
            ApplyTabVisibility(SupportTabSeg.SelectedIndex);
            RefreshServerConfigUi(syncInputBox: !_endpointInputDirty);
            UpdateCardBoundsAndAnchor(_lastAnchor);
            return;
        }

        ApplyTabAutomationIds();
        ApplyTabVisibility(SupportTabSeg.SelectedIndex);
        SyncSwitchesImmediate();
        RefreshUnreadCrashBanner();
        RefreshServerConfigUi(syncInputBox: !_endpointInputDirty);
        UpdateResetButtonVisibility();
        UpdateCardBoundsAndAnchor(_lastAnchor);

        _isOpen = true;
        Visibility = Visibility.Visible;

        CardWrap.BeginAnimation(OpacityProperty, null);
        CardSlideTransform.BeginAnimation(TranslateTransform.YProperty, null);

        if (PerformanceProfile.Instance.AnimationsEnabled)
        {
            CardWrap.Opacity = 0.0;
            CardSlideTransform.Y = -6.0;
            CardWrap.BeginAnimation(OpacityProperty,
                new DoubleAnimation(1.0, TimeSpan.FromMilliseconds(140)) { EasingFunction = EaseOut });
            CardSlideTransform.BeginAnimation(TranslateTransform.YProperty,
                new DoubleAnimation(0.0, TimeSpan.FromMilliseconds(160)) { EasingFunction = EaseOut });
        }
        else
        {
            CardWrap.Opacity = 1.0;
            CardSlideTransform.Y = 0.0;
        }

        _ = RefreshLogsAndPreviewAsync();
        OpenStateChanged?.Invoke(this, true);
        Dispatcher.BeginInvoke(() =>
        {
            if (_isOpen && !IsKeyboardFocusWithin)
                Focus();
        }, DispatcherPriority.Input);
    }

    public void Close()
    {
        if (!_isOpen)
            return;

        _isOpen = false;
        _previewDebounceTimer.Stop();
        CardWrap.BeginAnimation(OpacityProperty, null);
        CardSlideTransform.BeginAnimation(TranslateTransform.YProperty, null);
        Visibility = Visibility.Collapsed;
        OpenStateChanged?.Invoke(this, false);
    }

    /// <summary>宿主窗口尺寸变化时实时更新浮层锚点与自适应最大高度。</summary>
    public void RefreshLayoutForHostResize()
    {
        if (_isOpen)
            UpdateCardBoundsAndAnchor(_lastAnchor);
    }

    private void ApplyTabAutomationIds()
    {
        if (SupportTabSeg.GetSegmentElement(0) is { } tab0)
            AutomationProperties.SetAutomationId(tab0, "SupportTabLog");
        if (SupportTabSeg.GetSegmentElement(1) is { } tab1)
            AutomationProperties.SetAutomationId(tab1, "SupportTabFeedback");
    }

    private void UpdateCardBoundsAndAnchor(FrameworkElement? anchor)
    {
        try
        {
            var win = Window.GetWindow(this);
            if (win is null || win.ActualWidth <= 1.0)
                return;

            var cardW = Math.Min(DefaultCardWidth, Math.Max(340.0, win.ActualWidth - 24.0));
            CardWrap.Width = cardW;

            var topGap = 42.0;
            var rightGap = 66.0;
            if (anchor is not null && anchor.IsVisible && anchor.ActualWidth > 0)
            {
                var anchorBottomRight = anchor.TranslatePoint(new Point(anchor.ActualWidth, anchor.ActualHeight), win);
                rightGap = Math.Clamp(win.ActualWidth - anchorBottomRight.X, 12.0, Math.Max(12.0, win.ActualWidth - cardW - 12.0));
                topGap = Math.Max(40.0, anchorBottomRight.Y + 4.0);
            }
            else
            {
                rightGap = Math.Clamp(rightGap, 12.0, Math.Max(12.0, win.ActualWidth - cardW - 12.0));
            }

            CardWrap.Margin = new Thickness(12, topGap, rightGap, 12);

            if (win.ActualHeight > 1.0)
            {
                var availableH = Math.Max(300.0, win.ActualHeight - topGap - 16.0);
                CardWrap.MaxHeight = availableH;
            }
        }
        catch { }
    }

    private void SyncSwitchesImmediate()
    {
        _syncingUi = true;
        try
        {
            ToggleSwitchBehavior.SetCheckedImmediate(
                RedactPrivacySwitch,
                DiagnosticSupportService.Default.GetPreferredRedactPrivacy());
            ToggleSwitchBehavior.SetCheckedImmediate(
                FeedbackIncludeEnvSwitch,
                FeedbackIncludeEnvSwitch.IsChecked == true);
        }
        finally
        {
            _syncingUi = false;
        }
    }

    private void RefreshUnreadCrashBanner()
    {
        if (_unreadCrash is { CrashCount: > 0 } crash)
        {
            var localTime = crash.LatestCrashUtc.Kind == DateTimeKind.Utc
                ? crash.LatestCrashUtc.ToLocalTime()
                : crash.LatestCrashUtc;
            UnreadCrashTitleText.Text = $"检测到上次异常/卡顿日志（{crash.CrashCount} 份）";
            UnreadCrashDetailText.Text = $"最近记录：{crash.LatestCrashFileName} · {localTime.ToString("MM-dd HH:mm", CultureInfo.InvariantCulture)}，已默认勾选崩溃日志便于排查";
            UnreadCrashBanner.Visibility = Visibility.Visible;
        }
        else
        {
            UnreadCrashBanner.Visibility = Visibility.Collapsed;
        }
    }

    private void OnTabSelectionChanged(object? sender, int index)
    {
        ApplyTabVisibility(index);
        HideStatusBanner();
        UpdateResetButtonVisibility();
        BodyScroll.ScrollToTop();
    }

    private void ApplyTabVisibility(int index)
    {
        var isLogTab = index == 0;
        LogTabPanel.Visibility = isLogTab ? Visibility.Visible : Visibility.Collapsed;
        LogFooterPanel.Visibility = isLogTab ? Visibility.Visible : Visibility.Collapsed;
        FeedbackTabPanel.Visibility = isLogTab ? Visibility.Collapsed : Visibility.Visible;
        FeedbackFooterPanel.Visibility = isLogTab ? Visibility.Collapsed : Visibility.Visible;
    }

    private DiagnosticEnvironmentInfo CollectCurrentEnvironment()
    {
        var (viewName, connSummary) = _contextProvider?.Invoke() ?? ("调试", "未连接");
        return DiagnosticSupportService.Default.CollectEnvironmentInfo(viewName, connSummary);
    }

    private LogSubmissionDraft BuildLogDraft()
    {
        var title = LogTitleBox.Text.Trim();
        var desc = LogDescBox.Text.Trim();
        var includeSession = IncludeSessionLogsCheck.IsChecked == true;
        var selectedSessions = includeSession
            ? _selectedSessionLogPaths.ToArray()
            : Array.Empty<string>();

        return new LogSubmissionDraft(
            Title: title,
            ProblemDescription: desc,
            ReproductionSteps: string.Empty,
            RedactPrivacy: RedactPrivacySwitch.IsChecked == true,
            IncludeAppLogs: IncludeAppLogsCheck.IsChecked == true,
            IncludeCrashLogs: IncludeCrashLogsCheck.IsChecked == true,
            IncludeCrashDumps: IncludeCrashDumpsCheck.IsChecked == true && IncludeCrashDumpsCheck.IsEnabled,
            IncludeSessionLogs: includeSession,
            SelectedSessionLogPaths: selectedSessions);
    }

    private FeedbackDraft BuildFeedbackDraft()
    {
        return new FeedbackDraft(
            Category: _selectedCategory,
            Title: FeedbackTitleBox.Text.Trim(),
            Description: FeedbackDescBox.Text.Trim(),
            ExpectedOutcome: FeedbackExpectedBox.Text.Trim(),
            IncludeEnvironmentInfo: FeedbackIncludeEnvSwitch.IsChecked == true);
    }

    private async Task RefreshLogsAndPreviewAsync()
    {
        var version = ++_scanVersion;
        var ackVersion = _ackVersion;
        DiagnosticLogInventory inventory;
        UnreadCrashSummary? unread;
        try
        {
            (inventory, unread) = await Task.Run(() =>
            {
                var svc = DiagnosticSupportService.Default;
                return (svc.ScanLogs(), svc.DetectUnreadCrash());
            });
        }
        catch (Exception ex)
        {
            AppLog.Warn("扫描本地诊断日志失败", ex);
            return;
        }

        if (version != _scanVersion)
            return;

        _inventory = inventory;
        if (ackVersion == _ackVersion)
        {
            _unreadCrash = unread;
            RefreshUnreadCrashBanner();
        }
        ApplyInventoryToUi(inventory);
        await RefreshPreviewAsync();
    }

    private void ApplyInventoryToUi(DiagnosticLogInventory inv)
    {
        _syncingUi = true;
        try
        {
            AppLogsMetaText.Text = FormatBucketMeta(inv.AppLogs, "暂无运行日志");
            CrashLogsMetaText.Text = FormatBucketMeta(inv.CrashLogs, "暂无崩溃记录");

            var hasDumps = inv.CrashDumps.Count > 0;
            IncludeCrashDumpsCheck.IsEnabled = hasDumps;
            if (!hasDumps)
                IncludeCrashDumpsCheck.IsChecked = false;
            CrashDumpsMetaText.Text = FormatBucketMeta(inv.CrashDumps, "暂无转储");

            var validPaths = new HashSet<string>(inv.SessionLogs.Select(f => f.FilePath), StringComparer.OrdinalIgnoreCase);
            _selectedSessionLogPaths.RemoveWhere(p => !validPaths.Contains(p));

            SessionLogsMetaText.Text = inv.SessionLogs.Count > 0
                ? $"{inv.SessionLogs.Count} 份可选"
                : "暂无收发日志";

            RebuildSessionLogsList(inv.SessionLogs);
            SessionLogsSection.Visibility = IncludeSessionLogsCheck.IsChecked == true
                ? Visibility.Visible
                : Visibility.Collapsed;
        }
        finally
        {
            _syncingUi = false;
        }

        UpdateResetButtonVisibility();
    }

    private static string FormatBucketMeta(IReadOnlyList<DiagnosticLogFileItem> items, string emptyLabel)
    {
        if (items.Count == 0)
            return emptyLabel;
        long totalBytes = 0;
        for (var i = 0; i < items.Count; i++)
            totalBytes += Math.Max(0, items[i].SizeBytes);
        return $"{items.Count} 份 · {DiagnosticReportBuilder.FormatFileSize(totalBytes)}";
    }

    private void RebuildSessionLogsList(IReadOnlyList<DiagnosticLogFileItem> sessionLogs)
    {
        SessionLogsListStack.Children.Clear();

        if (sessionLogs.Count == 0)
        {
            SessionLogsEmptyText.Visibility = Visibility.Visible;
            SessionLogsScroll.Visibility = Visibility.Collapsed;
            return;
        }

        SessionLogsEmptyText.Visibility = Visibility.Collapsed;
        SessionLogsScroll.Visibility = Visibility.Visible;

        var monoFont = TryFindResource("MonoFont") as FontFamily;
        var checkStyle = TryFindResource("RoundedCheckBoxStyle") as Style;

        foreach (var item in sessionLogs)
        {
            var row = new Grid { Margin = new Thickness(0, 1.5, 0, 1.5) };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var cb = new CheckBox
            {
                Style = checkStyle,
                IsChecked = _selectedSessionLogPaths.Contains(item.FilePath),
                FontSize = 11.5,
                VerticalAlignment = VerticalAlignment.Center,
                ToolTip = item.FilePath,
                Content = new TextBlock
                {
                    Text = item.FileName,
                    TextTrimming = TextTrimming.CharacterEllipsis,
                    FontSize = 11.5,
                },
            };

            var filePath = item.FilePath;
            cb.Checked += (_, _) =>
            {
                _selectedSessionLogPaths.Add(filePath);
                UpdateResetButtonVisibility();
                SchedulePreviewRefresh();
            };
            cb.Unchecked += (_, _) =>
            {
                _selectedSessionLogPaths.Remove(filePath);
                UpdateResetButtonVisibility();
                SchedulePreviewRefresh();
            };

            var localTime = item.LastWriteUtc.Kind == DateTimeKind.Utc
                ? item.LastWriteUtc.ToLocalTime()
                : item.LastWriteUtc;
            var meta = new TextBlock
            {
                Text = $"{localTime.ToString("MM-dd HH:mm", CultureInfo.InvariantCulture)} · {DiagnosticReportBuilder.FormatFileSize(item.SizeBytes)}",
                FontSize = 10.2,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(6, 0, 0, 0),
            };
            if (monoFont is not null)
                meta.FontFamily = monoFont;
            meta.SetResourceReference(ForegroundProperty, "MutedBrush");

            Grid.SetColumn(cb, 0);
            Grid.SetColumn(meta, 1);
            row.Children.Add(cb);
            row.Children.Add(meta);
            SessionLogsListStack.Children.Add(row);
        }
    }

    private void SchedulePreviewRefresh()
    {
        if (!_isOpen)
            return;
        _previewDebounceTimer.Stop();
        _previewDebounceTimer.Start();
    }

    private async Task RefreshPreviewAsync()
    {
        if (!_isOpen)
            return;

        var version = ++_previewVersion;
        var draft = BuildLogDraft();
        var env = CollectCurrentEnvironment();
        var zipName = _exportedZipFileName;

        DiagnosticPreviewResult preview;
        try
        {
            preview = await Task.Run(() =>
                DiagnosticSupportService.Default.BuildLogPreview(draft, env, zipName));
        }
        catch (Exception ex)
        {
            AppLog.Warn("生成诊断摘要预览失败", ex);
            return;
        }

        if (version != _previewVersion || !_isOpen)
            return;

        if (draft.RedactPrivacy)
        {
            RedactionCountText.Text = $"已脱敏 {preview.RedactionCount} 处";
            RedactionCountPill.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");
            RedactionCountText.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
        }
        else
        {
            RedactionCountText.Text = "未脱敏";
            RedactionCountPill.SetResourceReference(Border.BackgroundProperty, "WarnBgBrush");
            RedactionCountText.SetResourceReference(TextBlock.ForegroundProperty, "WarnTextBrush");
        }

        PreviewStatsText.Text = preview.IncludedFileCount > 0
            ? $"{preview.IncludedFileCount} 份 · {DiagnosticReportBuilder.FormatFileSize(preview.EstimatedRawBytes)}"
            : "仅环境摘要";
        PreviewTextBox.Text = preview.Markdown;
    }

    private void UpdateResetButtonVisibility()
    {
        if (ResetDraftBtn is null || SupportTabSeg is null || LogTitleBox is null || FeedbackTitleBox is null)
            return;

        bool dirty;
        if (SupportTabSeg.SelectedIndex == 0)
        {
            dirty = !string.IsNullOrEmpty(LogTitleBox.Text)
                    || !string.IsNullOrEmpty(LogDescBox.Text)
                    || IncludeAppLogsCheck.IsChecked != true
                    || IncludeCrashLogsCheck.IsChecked != true
                    || IncludeCrashDumpsCheck.IsChecked == true
                    || IncludeSessionLogsCheck.IsChecked == true
                    || _selectedSessionLogPaths.Count > 0
                    || !string.IsNullOrEmpty(_exportedZipPath);
        }
        else
        {
            dirty = !string.IsNullOrEmpty(FeedbackTitleBox.Text)
                    || !string.IsNullOrEmpty(FeedbackDescBox.Text)
                    || !string.IsNullOrEmpty(FeedbackExpectedBox.Text)
                    || _selectedCategory != FeedbackCategory.FeatureSuggestion
                    || FeedbackIncludeEnvSwitch.IsChecked != true;
        }

        ResetDraftBtn.Visibility = dirty ? Visibility.Visible : Visibility.Collapsed;
    }

    private void ShowStatusBanner(BannerTone tone, string message, bool showRevealExportButton = false)
    {
        StatusBannerText.Text = message;
        StatusBannerActionBtn.Visibility = showRevealExportButton && !string.IsNullOrEmpty(_exportedZipPath)
            ? Visibility.Visible
            : Visibility.Collapsed;

        switch (tone)
        {
            case BannerTone.Success:
                StatusBanner.SetResourceReference(Border.BackgroundProperty, "OkBgBrush");
                StatusBannerIcon.Data = TryFindResource("IcoCheckCircle") as Geometry;
                StatusBannerIcon.SetResourceReference(ForegroundProperty, "OkBrush");
                StatusBannerText.SetResourceReference(TextBlock.ForegroundProperty, "OkTextBrush");
                break;

            case BannerTone.Warning:
                StatusBanner.SetResourceReference(Border.BackgroundProperty, "WarnBgBrush");
                StatusBannerIcon.Data = TryFindResource("IcoInfo") as Geometry;
                StatusBannerIcon.SetResourceReference(ForegroundProperty, "WarnBrush");
                StatusBannerText.SetResourceReference(TextBlock.ForegroundProperty, "WarnTextBrush");
                break;

            default:
                StatusBanner.SetResourceReference(Border.BackgroundProperty, "DangerBgBrush");
                StatusBannerIcon.Data = TryFindResource("IcoWarn") as Geometry;
                StatusBannerIcon.SetResourceReference(ForegroundProperty, "DangerBrush");
                StatusBannerText.SetResourceReference(TextBlock.ForegroundProperty, "DangerBrush");
                break;
        }

        StatusBanner.Visibility = Visibility.Visible;
    }

    private void HideStatusBanner()
    {
        StatusBanner.Visibility = Visibility.Collapsed;
        StatusBannerActionBtn.Visibility = Visibility.Collapsed;
    }

    private void CancelPendingOperations()
    {
        SafeCancel(_submitLogCts);
        SafeCancel(_submitFeedbackCts);
        SafeCancel(_testEndpointCts);
    }

    private static void SafeCancel(CancellationTokenSource? cts)
    {
        if (cts is null)
            return;
        try
        {
            cts.Cancel();
        }
        catch (ObjectDisposedException)
        {
            // 已释放时忽略
        }
    }

    private void SetServerConfigExpanded(bool expanded)
    {
        _isServerConfigExpanded = expanded;
        ServerConfigPanel.Visibility = expanded ? Visibility.Visible : Visibility.Collapsed;

        if (expanded)
        {
            ServerConfigBtn.SetResourceReference(BackgroundProperty, "TintBgBrush");
            ServerConfigBtn.SetResourceReference(ForegroundProperty, "TintTextBrush");
        }
        else
        {
            ServerConfigBtn.ClearValue(BackgroundProperty);
            ServerConfigBtn.ClearValue(ForegroundProperty);
        }
    }

    private void RefreshServerConfigUi(bool syncInputBox)
    {
        var svc = DiagnosticSupportService.Default;
        var customUrl = svc.GetCustomEndpointUrl();
        var effectiveUrl = svc.GetEffectiveEndpointUrl();
        var hasCustom = !string.IsNullOrWhiteSpace(customUrl);
        var hasConfigured = svc.HasConfiguredEndpoint();

        if (hasCustom)
        {
            EndpointStatusText.Text = "自定义服务器";
            EndpointStatusDot.SetResourceReference(System.Windows.Shapes.Shape.FillProperty, "AccentBrush");
            EndpointStatusPill.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");
            EndpointStatusText.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
        }
        else if (hasConfigured)
        {
            EndpointStatusText.Text = "默认服务器已就绪";
            EndpointStatusDot.SetResourceReference(System.Windows.Shapes.Shape.FillProperty, "OkBrush");
            EndpointStatusPill.SetResourceReference(Border.BackgroundProperty, "OkBgBrush");
            EndpointStatusText.SetResourceReference(TextBlock.ForegroundProperty, "OkTextBrush");
        }
        else
        {
            EndpointStatusText.Text = "未配置提交服务器";
            EndpointStatusDot.SetResourceReference(System.Windows.Shapes.Shape.FillProperty, "WarnBrush");
            EndpointStatusPill.SetResourceReference(Border.BackgroundProperty, "WarnBgBrush");
            EndpointStatusText.SetResourceReference(TextBlock.ForegroundProperty, "WarnTextBrush");
        }

        ResetEndpointBtn.IsEnabled = hasCustom;

        if (syncInputBox)
        {
            var prevSync = _syncingUi;
            _syncingUi = true;
            try
            {
                EndpointUrlBox.Text = customUrl ?? effectiveUrl ?? string.Empty;
            }
            finally
            {
                _syncingUi = prevSync;
            }
        }
    }

    private void ShowServerConfigFeedback(BannerTone tone, string message)
    {
        ServerConfigFeedbackText.Text = message;
        switch (tone)
        {
            case BannerTone.Success:
                ServerConfigFeedbackBorder.SetResourceReference(Border.BackgroundProperty, "OkBgBrush");
                ServerConfigFeedbackIcon.Data = TryFindResource("IcoCheckCircle") as Geometry;
                ServerConfigFeedbackIcon.SetResourceReference(ForegroundProperty, "OkBrush");
                ServerConfigFeedbackText.SetResourceReference(TextBlock.ForegroundProperty, "OkTextBrush");
                break;

            case BannerTone.Warning:
                ServerConfigFeedbackBorder.SetResourceReference(Border.BackgroundProperty, "WarnBgBrush");
                ServerConfigFeedbackIcon.Data = TryFindResource("IcoInfo") as Geometry;
                ServerConfigFeedbackIcon.SetResourceReference(ForegroundProperty, "WarnBrush");
                ServerConfigFeedbackText.SetResourceReference(TextBlock.ForegroundProperty, "WarnTextBrush");
                break;

            default:
                ServerConfigFeedbackBorder.SetResourceReference(Border.BackgroundProperty, "DangerBgBrush");
                ServerConfigFeedbackIcon.Data = TryFindResource("IcoWarn") as Geometry;
                ServerConfigFeedbackIcon.SetResourceReference(ForegroundProperty, "DangerBrush");
                ServerConfigFeedbackText.SetResourceReference(TextBlock.ForegroundProperty, "DangerBrush");
                break;
        }

        ServerConfigFeedbackBorder.Visibility = Visibility.Visible;
    }

    private void HideServerConfigFeedback()
    {
        ServerConfigFeedbackBorder.Visibility = Visibility.Collapsed;
    }

    private void ExpandServerConfigForMissingEndpoint(string bannerMessage)
    {
        SetServerConfigExpanded(true);
        RefreshServerConfigUi(syncInputBox: !_endpointInputDirty);
        ShowServerConfigFeedback(BannerTone.Warning, "请先填写并保存提交服务器地址后再一键直传");
        ShowStatusBanner(BannerTone.Warning, bannerMessage);
        EndpointUrlBox.Focus();
        EndpointUrlBox.CaretIndex = EndpointUrlBox.Text.Length;
    }

    private static string FormatSubmissionSuccessMessage(DirectSubmissionResult result, string defaultFallback)
    {
        var baseMsg = string.IsNullOrWhiteSpace(result.Message) ? defaultFallback : result.Message.Trim();
        var metaParts = new List<string>(3);

        if (!string.IsNullOrWhiteSpace(result.SubmissionId)
            && !baseMsg.Contains(result.SubmissionId, StringComparison.OrdinalIgnoreCase))
        {
            metaParts.Add($"编号 {result.SubmissionId}");
        }

        if (result.IssueNumber is int issueNum && issueNum > 0
            && !baseMsg.Contains($"#{issueNum}", StringComparison.Ordinal))
        {
            metaParts.Add($"Issue #{issueNum}");
        }

        if (result.BundleUploaded
            && !baseMsg.Contains("诊断包", StringComparison.Ordinal))
        {
            metaParts.Add("已上传诊断包");
        }

        return metaParts.Count > 0
            ? $"{baseMsg}（{string.Join(" · ", metaParts)}）"
            : baseMsg;
    }

    private static string FormatSubmissionErrorMessage(DirectSubmissionResult result, string defaultFallback)
    {
        var msg = string.IsNullOrWhiteSpace(result.Message) ? defaultFallback : result.Message.Trim();
        if (!string.IsNullOrWhiteSpace(result.ErrorDetail)
            && !msg.Contains(result.ErrorDetail, StringComparison.Ordinal))
        {
            return $"{msg}（{result.ErrorDetail.Trim()}）";
        }
        return msg;
    }

    private static string FormatHealthSuccessMessage(EndpointHealthResult health)
    {
        var baseMsg = string.IsNullOrWhiteSpace(health.Message) ? "服务器连接正常" : health.Message.Trim();
        var details = new List<string>(2);

        if (!string.IsNullOrWhiteSpace(health.ServiceVersion)
            && !baseMsg.Contains(health.ServiceVersion, StringComparison.OrdinalIgnoreCase))
        {
            details.Add($"v{health.ServiceVersion.TrimStart('v', 'V')}");
        }

        var maxBytes = health.MaxUploadBytes is > 0
            ? health.MaxUploadBytes.Value
            : SubmissionUploadLimits.DefaultMaxUploadBytes;
        var limitText = DiagnosticReportBuilder.FormatFileSize(maxBytes);
        if (!baseMsg.Contains("MB", StringComparison.OrdinalIgnoreCase)
            && !baseMsg.Contains(limitText, StringComparison.OrdinalIgnoreCase))
        {
            details.Add($"上传上限 {limitText}");
        }

        return details.Count > 0
            ? $"{baseMsg}（{string.Join(" · ", details)}）"
            : baseMsg;
    }

    private static bool TryCopyTextToClipboard(string text)
    {
        for (var attempt = 0; attempt < 3; attempt++)
        {
            try
            {
                Clipboard.SetText(text);
                return true;
            }
            catch (Exception) when (attempt < 2)
            {
                Thread.Sleep(20);
            }
            catch (Exception ex)
            {
                AppLog.Warn("复制文本到剪贴板失败", ex);
            }
        }
        return false;
    }

    // ==================== 交互事件 ====================

    private void DismissBackdrop_MouseDown(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        Close();
    }

    private void Flyout_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Escape && _isOpen)
        {
            e.Handled = true;
            Close();
        }
    }

    private void Close_Click(object sender, RoutedEventArgs e) => Close();

    private void ServerConfigToggle_Click(object sender, RoutedEventArgs e)
    {
        var nextExpanded = !_isServerConfigExpanded;
        SetServerConfigExpanded(nextExpanded);
        if (nextExpanded)
        {
            RefreshServerConfigUi(syncInputBox: !_endpointInputDirty);
            EndpointUrlBox.Focus();
            EndpointUrlBox.CaretIndex = EndpointUrlBox.Text.Length;
        }
    }

    private void EndpointUrlBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncingUi) return;
        _endpointInputDirty = true;
        HideServerConfigFeedback();
    }

    private void EndpointUrlBox_KeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter)
        {
            e.Handled = true;
            SaveEndpoint_Click(sender, e);
        }
    }

    private void SaveEndpoint_Click(object sender, RoutedEventArgs e)
    {
        var svc = DiagnosticSupportService.Default;
        var raw = EndpointUrlBox.Text?.Trim();

        if (!svc.TrySetCustomEndpointUrl(raw, out var err))
        {
            ShowServerConfigFeedback(BannerTone.Error, err ?? "服务器地址格式无效，请检查后重试");
            EndpointUrlBox.Focus();
            return;
        }

        _endpointInputDirty = false;
        RefreshServerConfigUi(syncInputBox: true);
        HideStatusBanner();

        if (string.IsNullOrWhiteSpace(raw))
        {
            if (svc.HasConfiguredEndpoint())
                ShowServerConfigFeedback(BannerTone.Success, "已清除自定义覆盖，当前使用默认提交服务器");
            else
                ShowServerConfigFeedback(BannerTone.Warning, "已清空自定义服务器地址");
        }
        else
        {
            var effective = svc.GetEffectiveEndpointUrl() ?? raw;
            ShowServerConfigFeedback(BannerTone.Success, $"已保存提交服务器：{effective}");
        }
    }

    private async void TestEndpoint_Click(object sender, RoutedEventArgs e)
    {
        if (_isTestingEndpoint)
            return;

        var svc = DiagnosticSupportService.Default;
        var rawInput = EndpointUrlBox.Text?.Trim();
        string? candidate = null;

        if (string.IsNullOrWhiteSpace(rawInput))
        {
            if (!svc.HasConfiguredEndpoint())
            {
                ShowServerConfigFeedback(BannerTone.Warning, "请先输入提交服务器地址后再测试连接");
                EndpointUrlBox.Focus();
                return;
            }
        }
        else
        {
            if (!DiagnosticEndpointValidator.TryNormalize(rawInput, out var normalized, out var valErr))
            {
                ShowServerConfigFeedback(BannerTone.Error, valErr ?? "服务器地址格式无效，请检查后重试");
                EndpointUrlBox.Focus();
                return;
            }
            candidate = normalized;
        }

        _isTestingEndpoint = true;
        TestEndpointBtn.IsEnabled = false;
        TestEndpointLabel.Text = "测试中...";
        HideServerConfigFeedback();

        var cts = new CancellationTokenSource();
        _testEndpointCts = cts;

        var wasCancelled = false;
        EndpointHealthResult health;
        try
        {
            health = await svc.TestEndpointAsync(candidate, cts.Token);
        }
        catch (OperationCanceledException)
        {
            wasCancelled = true;
            return;
        }
        catch (Exception ex)
        {
            AppLog.Warn("测试提交服务器连通性异常", ex);
            health = new EndpointHealthResult(false, null, null, null, $"连接测试异常：{ex.Message}");
        }
        finally
        {
            wasCancelled |= cts.IsCancellationRequested;
            if (ReferenceEquals(_testEndpointCts, cts))
                _testEndpointCts = null;
            cts.Dispose();
            _isTestingEndpoint = false;
            TestEndpointBtn.IsEnabled = true;
            TestEndpointLabel.Text = "测试连接";
        }

        if (!IsLoaded || wasCancelled)
            return;

        if (health.IsReachable)
            ShowServerConfigFeedback(BannerTone.Success, FormatHealthSuccessMessage(health));
        else
            ShowServerConfigFeedback(BannerTone.Error, string.IsNullOrWhiteSpace(health.Message) ? "无法连接到提交服务器，请检查地址或网络" : health.Message.Trim());
    }

    private void ResetEndpoint_Click(object sender, RoutedEventArgs e)
    {
        var svc = DiagnosticSupportService.Default;
        if (!svc.TrySetCustomEndpointUrl(null, out var err))
        {
            ShowServerConfigFeedback(BannerTone.Error, err ?? "恢复默认提交服务器失败");
            return;
        }

        _endpointInputDirty = false;
        RefreshServerConfigUi(syncInputBox: true);
        HideStatusBanner();

        if (svc.HasConfiguredEndpoint())
            ShowServerConfigFeedback(BannerTone.Success, "已恢复内置默认提交服务器");
        else
            ShowServerConfigFeedback(BannerTone.Warning, "已清除自定义地址（当前未配置默认服务器）");
    }

    private void ResetDraft_Click(object sender, RoutedEventArgs e)
    {
        HideStatusBanner();

        if (SupportTabSeg.SelectedIndex == 0)
        {
            _syncingUi = true;
            try
            {
                LogTitleBox.Text = string.Empty;
                LogDescBox.Text = string.Empty;
                IncludeAppLogsCheck.IsChecked = true;
                IncludeCrashLogsCheck.IsChecked = true;
                IncludeCrashDumpsCheck.IsChecked = false;
                IncludeSessionLogsCheck.IsChecked = false;
                SessionLogsSection.Visibility = Visibility.Collapsed;
                _selectedSessionLogPaths.Clear();
                _exportedZipPath = null;
                _exportedZipFileName = null;
                ExportedZipBadge.Visibility = Visibility.Collapsed;
                if (_inventory is not null)
                    RebuildSessionLogsList(_inventory.SessionLogs);
            }
            finally
            {
                _syncingUi = false;
            }

            UpdateResetButtonVisibility();
            _ = RefreshPreviewAsync();
        }
        else
        {
            _syncingUi = true;
            try
            {
                FeedbackCatFeatureBtn.IsChecked = true;
                _selectedCategory = FeedbackCategory.FeatureSuggestion;
                FeedbackTitleBox.Text = string.Empty;
                FeedbackDescBox.Text = string.Empty;
                FeedbackExpectedBox.Text = string.Empty;
                ToggleSwitchBehavior.SetCheckedImmediate(FeedbackIncludeEnvSwitch, true);
            }
            finally
            {
                _syncingUi = false;
            }

            UpdateResetButtonVisibility();
        }
    }

    private void AckCrash_Click(object sender, RoutedEventArgs e)
    {
        _ackVersion++;
        DiagnosticSupportService.Default.AcknowledgeCrashes(_unreadCrash?.LatestCrashUtc);
        _unreadCrash = null;
        UnreadCrashBanner.Visibility = Visibility.Collapsed;
        UnreadCrashAcknowledged?.Invoke(this, EventArgs.Empty);
    }

    private void RescanLogs_Click(object sender, RoutedEventArgs e)
    {
        _ = RefreshLogsAndPreviewAsync();
    }

    private void LogForm_Changed(object sender, TextChangedEventArgs e)
    {
        if (_syncingUi) return;
        UpdateResetButtonVisibility();
        SchedulePreviewRefresh();
    }

    private void LogScopeCheck_Changed(object sender, RoutedEventArgs e)
    {
        if (_syncingUi) return;
        UpdateResetButtonVisibility();
        SchedulePreviewRefresh();
    }

    private void IncludeSessionLogsCheck_Changed(object sender, RoutedEventArgs e)
    {
        if (_syncingUi) return;
        var expanded = IncludeSessionLogsCheck.IsChecked == true;
        SessionLogsSection.Visibility = expanded ? Visibility.Visible : Visibility.Collapsed;
        UpdateResetButtonVisibility();
        SchedulePreviewRefresh();
    }

    private void RedactPrivacySwitch_Changed(object sender, RoutedEventArgs e)
    {
        if (_syncingUi) return;
        DiagnosticSupportService.Default.SetPreferredRedactPrivacy(RedactPrivacySwitch.IsChecked == true);
        SchedulePreviewRefresh();
    }

    private void PreviewToggle_Click(object sender, RoutedEventArgs e)
    {
        _isPreviewExpanded = !_isPreviewExpanded;
        PreviewPanel.Visibility = _isPreviewExpanded ? Visibility.Visible : Visibility.Collapsed;
        PreviewChevronIcon.Data = TryFindResource(_isPreviewExpanded ? "IcoChevronDown" : "IcoChevronRight") as Geometry;
        if (_isPreviewExpanded)
        {
            _previewDebounceTimer.Stop();
            _ = RefreshPreviewAsync();
        }
    }

    private async void CopyLogSummary_Click(object sender, RoutedEventArgs e)
    {
        var draft = BuildLogDraft();
        var env = CollectCurrentEnvironment();
        var zipName = _exportedZipFileName;

        string markdown;
        try
        {
            var preview = await Task.Run(() =>
                DiagnosticSupportService.Default.BuildLogPreview(draft, env, zipName));
            markdown = preview.Markdown;
        }
        catch (Exception ex)
        {
            AppLog.Warn("构建日志摘要失败", ex);
            ShowStatusBanner(BannerTone.Error, $"生成诊断摘要失败：{ex.Message}");
            return;
        }

        var copied = TryCopyTextToClipboard(markdown);
        var ver = ++_copyLogHintVersion;
        CopyLogSummaryLabel.Text = copied ? "已复制" : "复制失败";
        await Task.Delay(1600);
        if (IsLoaded && ver == _copyLogHintVersion)
            CopyLogSummaryLabel.Text = "复制摘要";
    }

    private void OpenLogsDir_Click(object sender, RoutedEventArgs e)
    {
        if (!DiagnosticSupportService.Default.TryOpenLogsDirectory(out var err))
            ShowStatusBanner(BannerTone.Error, err ?? "无法打开本地日志目录");
    }

    private async void ExportZip_Click(object sender, RoutedEventArgs e)
    {
        if (_isExporting)
            return;

        var svc = DiagnosticSupportService.Default;
        var defaultDir = svc.GetDefaultExportDirectory();
        try { Directory.CreateDirectory(defaultDir); } catch { }

        var dlg = new SaveFileDialog
        {
            Title = "导出诊断日志包",
            Filter = "ZIP 诊断包 (*.zip)|*.zip",
            DefaultExt = ".zip",
            FileName = svc.SuggestDefaultExportFileName(),
            InitialDirectory = Directory.Exists(defaultDir) ? defaultDir : Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
        };

        var owner = Window.GetWindow(this);
        if (dlg.ShowDialog(owner) != true || string.IsNullOrWhiteSpace(dlg.FileName))
            return;

        _isExporting = true;
        ExportZipBtn.IsEnabled = false;
        ExportZipLabel.Text = "正在打包…";
        HideStatusBanner();

        var draft = BuildLogDraft();
        var env = CollectCurrentEnvironment();

        DiagnosticExportResult result;
        try
        {
            result = await svc.ExportDiagnosticBundleAsync(draft, env, dlg.FileName);
        }
        catch (Exception ex)
        {
            AppLog.Warn("导出诊断包异常", ex);
            result = new DiagnosticExportResult(false, null, 0, 0, 0, ex.Message);
        }
        finally
        {
            _isExporting = false;
            ExportZipBtn.IsEnabled = true;
            ExportZipLabel.Text = "导出诊断包 (.zip)";
        }

        if (result.Success && !string.IsNullOrEmpty(result.ZipPath))
        {
            _exportedZipPath = result.ZipPath;
            _exportedZipFileName = Path.GetFileName(result.ZipPath);
            ExportedZipBadgeText.Text = "已导出 .zip";
            ExportedZipBadge.ToolTip = $"已导出离线诊断包：{_exportedZipFileName}";
            ExportedZipBadge.Visibility = Visibility.Visible;
            UpdateResetButtonVisibility();

            var sizeText = DiagnosticReportBuilder.FormatFileSize(result.ZipSizeBytes);
            var redactNote = draft.RedactPrivacy ? $"，已脱敏 {result.RedactionCount} 处" : "（未开启脱敏）";
            ShowStatusBanner(
                BannerTone.Success,
                $"诊断包已导出（{result.PackagedFileCount} 份文件，{sizeText}{redactNote}）",
                showRevealExportButton: true);

            _ = RefreshPreviewAsync();
        }
        else
        {
            ShowStatusBanner(BannerTone.Error, result.ErrorMessage ?? "导出诊断包失败，请重试");
        }
    }

    private async void SubmitLogDirect_Click(object sender, RoutedEventArgs e)
    {
        if (_isSubmittingLog)
            return;

        var svc = DiagnosticSupportService.Default;
        if (!svc.HasConfiguredEndpoint())
        {
            ExpandServerConfigForMissingEndpoint("尚未配置提交服务器地址，请先在上方填写并保存服务器地址，或使用「导出诊断包 (.zip)」离线提交");
            return;
        }

        _isSubmittingLog = true;
        SubmitLogDirectBtn.IsEnabled = false;
        SubmitLogDirectLabel.Text = "正在打包并提交...";
        HideStatusBanner();

        var draft = BuildLogDraft();
        var env = CollectCurrentEnvironment();

        var cts = new CancellationTokenSource();
        _submitLogCts = cts;

        var wasCancelled = false;
        DirectSubmissionResult result;
        try
        {
            result = await svc.SubmitLogsDirectAsync(draft, env, cts.Token);
        }
        catch (OperationCanceledException)
        {
            wasCancelled = true;
            return;
        }
        catch (Exception ex)
        {
            AppLog.Warn("免登录直传诊断日志异常", ex);
            result = new DirectSubmissionResult(false, null, null, false, 0, $"提交诊断日志失败：{ex.Message}");
        }
        finally
        {
            wasCancelled |= cts.IsCancellationRequested;
            if (ReferenceEquals(_submitLogCts, cts))
                _submitLogCts = null;
            cts.Dispose();
            _isSubmittingLog = false;
            SubmitLogDirectBtn.IsEnabled = true;
            SubmitLogDirectLabel.Text = "一键提交日志";
        }

        if (!IsLoaded || wasCancelled)
            return;

        if (result.Success)
        {
            ShowStatusBanner(BannerTone.Success, FormatSubmissionSuccessMessage(result, "诊断日志已提交成功，开发者将尽快排查！"));
        }
        else if (result.HttpStatusCode == 0 && !svc.HasConfiguredEndpoint())
        {
            ExpandServerConfigForMissingEndpoint(FormatSubmissionErrorMessage(result, "尚未配置提交服务器地址，请先配置后再提交"));
        }
        else
        {
            ShowStatusBanner(BannerTone.Error, FormatSubmissionErrorMessage(result, "提交日志失败，请稍后重试或改用「导出诊断包 (.zip)」离线保存"));
        }
    }

    private void StatusBannerAction_Click(object sender, RoutedEventArgs e)
    {
        if (string.IsNullOrEmpty(_exportedZipPath))
            return;
        if (!DiagnosticSupportService.Default.TryRevealInExplorer(_exportedZipPath, out var err))
            ShowStatusBanner(BannerTone.Error, err ?? "无法在文件资源管理器中定位该诊断包");
    }

    private void FeedbackCategory_Checked(object sender, RoutedEventArgs e)
    {
        if (_syncingUi) return;
        if (sender is RadioButton { Tag: string tag } && Enum.TryParse<FeedbackCategory>(tag, out var cat))
            _selectedCategory = cat;
        UpdateResetButtonVisibility();
    }

    private void FeedbackForm_Changed(object sender, TextChangedEventArgs e)
    {
        if (_syncingUi) return;
        if (StatusBanner.Visibility == Visibility.Visible)
            HideStatusBanner();
        UpdateResetButtonVisibility();
    }

    private void FeedbackIncludeEnvSwitch_Changed(object sender, RoutedEventArgs e)
    {
        if (_syncingUi) return;
        UpdateResetButtonVisibility();
    }

    private async void CopyFeedback_Click(object sender, RoutedEventArgs e)
    {
        var draft = BuildFeedbackDraft();
        var env = CollectCurrentEnvironment();

        string markdown;
        try
        {
            var (md, _) = DiagnosticSupportService.Default.BuildFeedbackReport(draft, env);
            markdown = md;
        }
        catch (Exception ex)
        {
            AppLog.Warn("生成反馈 Markdown 失败", ex);
            ShowStatusBanner(BannerTone.Error, $"生成反馈内容失败：{ex.Message}");
            return;
        }

        var copied = TryCopyTextToClipboard(markdown);
        var ver = ++_copyFeedbackHintVersion;
        CopyFeedbackLabel.Text = copied ? "已复制" : "复制失败";
        await Task.Delay(1600);
        if (IsLoaded && ver == _copyFeedbackHintVersion)
            CopyFeedbackLabel.Text = "复制 Markdown";
    }

    private async void SubmitFeedbackDirect_Click(object sender, RoutedEventArgs e)
    {
        if (_isSubmittingFeedback)
            return;

        var draft = BuildFeedbackDraft();
        if (string.IsNullOrWhiteSpace(draft.Title) && string.IsNullOrWhiteSpace(draft.Description))
        {
            ShowStatusBanner(BannerTone.Error, "请至少填写反馈标题或详细描述后再提交");
            FeedbackTitleBox.Focus();
            return;
        }

        var svc = DiagnosticSupportService.Default;
        if (!svc.HasConfiguredEndpoint())
        {
            ExpandServerConfigForMissingEndpoint("尚未配置提交服务器地址，请先在上方填写并保存服务器地址，或点击「复制 Markdown」离线保存");
            return;
        }

        _isSubmittingFeedback = true;
        SubmitFeedbackDirectBtn.IsEnabled = false;
        SubmitFeedbackDirectLabel.Text = "正在提交...";
        HideStatusBanner();

        var env = CollectCurrentEnvironment();
        var cts = new CancellationTokenSource();
        _submitFeedbackCts = cts;

        var wasCancelled = false;
        DirectSubmissionResult result;
        try
        {
            result = await svc.SubmitFeedbackDirectAsync(draft, env, cts.Token);
        }
        catch (OperationCanceledException)
        {
            wasCancelled = true;
            return;
        }
        catch (Exception ex)
        {
            AppLog.Warn("免登录直传意见反馈异常", ex);
            result = new DirectSubmissionResult(false, null, null, false, 0, $"提交反馈失败：{ex.Message}");
        }
        finally
        {
            wasCancelled |= cts.IsCancellationRequested;
            if (ReferenceEquals(_submitFeedbackCts, cts))
                _submitFeedbackCts = null;
            cts.Dispose();
            _isSubmittingFeedback = false;
            SubmitFeedbackDirectBtn.IsEnabled = true;
            SubmitFeedbackDirectLabel.Text = "提交反馈";
        }

        if (!IsLoaded || wasCancelled)
            return;

        if (result.Success)
        {
            ShowStatusBanner(BannerTone.Success, FormatSubmissionSuccessMessage(result, "意见反馈已提交成功，感谢您的建议！"));
        }
        else if (result.HttpStatusCode == 0 && !svc.HasConfiguredEndpoint())
        {
            ExpandServerConfigForMissingEndpoint(FormatSubmissionErrorMessage(result, "尚未配置提交服务器地址，请先配置后再提交"));
        }
        else
        {
            ShowStatusBanner(BannerTone.Error, FormatSubmissionErrorMessage(result, "提交反馈失败，请稍后重试或点击「复制 Markdown」离线保存"));
        }
    }
}
