using System.ComponentModel;
using System.Globalization;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using SerialTool.App.Services;
using SerialTool.Core.Updating;

namespace SerialTool.App.Controls;

/// <summary>
/// 主窗内嵌顶层在线自更新浮层（纯 WPF 硬件合成，无独立 HWND_TOPMOST 跨应用遮挡）：
/// 展示版本状态、轻量原生 Markdown 更新说明、实时下载进度条、活跃会话重启二次确认与三项更新偏好开关。
/// </summary>
public partial class UpdateFlyout : UserControl
{
    private static readonly CubicEase EaseOut = CreateFrozenEase();

    private static CubicEase CreateFrozenEase()
    {
        var e = new CubicEase { EasingMode = EasingMode.EaseOut };
        e.Freeze();
        return e;
    }

    private bool _syncingSwitches;
    private bool _isOpen;
    private string? _renderedNotesKey;

    public bool IsOpen => _isOpen;

    public event EventHandler<bool>? OpenStateChanged;

    public UpdateFlyout()
    {
        InitializeComponent();
        CurrentVerBadge.Text = $"v{UpdateService.Instance.CurrentVersionText}";

        Loaded += OnLoaded;
        Unloaded += OnUnloaded;
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        UpdateService.Instance.PropertyChanged -= OnUpdateServicePropertyChanged;
        UpdateService.Instance.PropertyChanged += OnUpdateServicePropertyChanged;
    }

    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        UpdateService.Instance.PropertyChanged -= OnUpdateServicePropertyChanged;
    }

    public void Toggle(FrameworkElement? anchor = null)
    {
        if (_isOpen)
            Close();
        else
            Open(anchor);
    }

    public void Open(FrameworkElement? anchor = null)
    {
        if (_isOpen)
            return;

        UpdateCardAnchorMargin(anchor);
        RestartConfirmBanner.Visibility = Visibility.Collapsed;
        SyncSwitchesImmediate();
        RefreshUi();

        _isOpen = true;
        Visibility = Visibility.Visible;

        CardWrap.BeginAnimation(OpacityProperty, null);
        CardSlideTransform.BeginAnimation(TranslateTransform.YProperty, null);
        CardWrap.Opacity = 0.0;
        CardSlideTransform.Y = -6.0;

        CardWrap.BeginAnimation(OpacityProperty,
            new DoubleAnimation(1.0, TimeSpan.FromMilliseconds(140)) { EasingFunction = EaseOut });
        CardSlideTransform.BeginAnimation(TranslateTransform.YProperty,
            new DoubleAnimation(0.0, TimeSpan.FromMilliseconds(160)) { EasingFunction = EaseOut });

        OpenStateChanged?.Invoke(this, true);
    }

    public void Close()
    {
        if (!_isOpen)
            return;

        _isOpen = false;
        RestartConfirmBanner.Visibility = Visibility.Collapsed;
        CardWrap.BeginAnimation(OpacityProperty, null);
        CardSlideTransform.BeginAnimation(TranslateTransform.YProperty, null);
        Visibility = Visibility.Collapsed;
        OpenStateChanged?.Invoke(this, false);
    }

    private void UpdateCardAnchorMargin(FrameworkElement? anchor)
    {
        if (anchor is null)
            return;

        try
        {
            var win = Window.GetWindow(this);
            if (win is null || win.ActualWidth <= 1.0)
                return;

            var anchorBottomRight = anchor.TranslatePoint(new Point(anchor.ActualWidth, anchor.ActualHeight), win);
            var rightGap = Math.Clamp(win.ActualWidth - anchorBottomRight.X, 12.0, Math.Max(12.0, win.ActualWidth - 412.0));
            var topGap = Math.Max(40.0, anchorBottomRight.Y + 4.0);
            CardWrap.Margin = new Thickness(12, topGap, rightGap, 12);
        }
        catch { }
    }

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

    private void SyncSwitchesImmediate()
    {
        _syncingSwitches = true;
        try
        {
            var s = UpdateService.Instance.Settings;
            ToggleSwitchBehavior.SetCheckedImmediate(AutoCheckSwitch, s.AutoCheckOnStartup);
            ToggleSwitchBehavior.SetCheckedImmediate(AutoDownloadSwitch, s.AutoDownloadInBackground);
            ToggleSwitchBehavior.SetCheckedImmediate(PreviewSwitch, s.IncludePrerelease);
            SelectSourceModeInCombo(s.SourceMode);
        }
        finally
        {
            _syncingSwitches = false;
        }
    }

    private void SelectSourceModeInCombo(UpdateSourceMode mode)
    {
        var tag = mode.ToString();
        foreach (var item in UpdateSourceCombo.Items)
        {
            if (item is ComboBoxItem cbi && string.Equals(cbi.Tag as string, tag, StringComparison.OrdinalIgnoreCase))
            {
                UpdateSourceCombo.SelectedItem = cbi;
                return;
            }
        }
        UpdateSourceCombo.SelectedIndex = 0;
    }

    private void OnUpdateServicePropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (!_isOpen)
            return;

        if (e.PropertyName is nameof(UpdateService.DownloadProgress)
            or nameof(UpdateService.DownloadedBytes)
            or nameof(UpdateService.TotalBytes)
            or nameof(UpdateService.DownloadSpeedBps))
        {
            RefreshProgressOnly();
            return;
        }

        RefreshUi();
    }

    private void RefreshUi()
    {
        var svc = UpdateService.Instance;
        var rel = svc.AvailableRelease;
        CurrentVerBadge.Text = $"v{svc.CurrentVersionText}";

        CheckingBar.Visibility = svc.Phase == UpdatePhase.Checking ? Visibility.Visible : Visibility.Collapsed;
        DownloadProgressPanel.Visibility = svc.Phase == UpdatePhase.Downloading ? Visibility.Visible : Visibility.Collapsed;

        if (!string.IsNullOrWhiteSpace(svc.ErrorDetail))
        {
            ErrorBannerText.Text = svc.ErrorDetail;
            ErrorBanner.Visibility = Visibility.Visible;
        }
        else
        {
            ErrorBanner.Visibility = Visibility.Collapsed;
        }

        UpdateSourceCombo.IsEnabled = !svc.IsDownloading;

        switch (svc.Phase)
        {
            case UpdatePhase.Checking:
                StateIcon.Data = TryFindResource("IcoRefresh") as Geometry;
                StateIcon.SetResourceReference(ForegroundProperty, "AccentBrush");
                HeadlineText.Text = "正在检查更新…";
                SubStatusText.Text = $"正在向 {UpdateSourceEndpoints.GetDisplayName(svc.Settings.SourceMode)} 查询最新版本信息";
                break;

            case UpdatePhase.UpdateAvailable:
                StateIcon.Data = TryFindResource("IcoUpdate") as Geometry;
                StateIcon.SetResourceReference(ForegroundProperty, "AccentBrush");
                HeadlineText.Text = $"发现新版本 {rel?.Version.ToTagString()}";
                SubStatusText.Text = !string.IsNullOrWhiteSpace(rel?.SourceName)
                    ? $"来源：{rel.SourceName} · 查看下方说明后可一键下载并替换"
                    : "可查看下方更新内容后一键下载并完成替换";
                break;

            case UpdatePhase.Downloading:
                StateIcon.Data = TryFindResource("IcoDownload") as Geometry;
                StateIcon.SetResourceReference(ForegroundProperty, "AccentBrush");
                HeadlineText.Text = $"正在下载 {rel?.Version.ToTagString()}…";
                SubStatusText.Text = !string.IsNullOrWhiteSpace(rel?.SourceName)
                    ? $"正从 {rel.SourceName} 流式下载并进行单遍 SHA-256 完整性校验"
                    : "后台流式下载并进行单遍 SHA-256 完整性校验";
                break;

            case UpdatePhase.ReadyToRestart:
                StateIcon.Data = TryFindResource("IcoCheckCircle") as Geometry;
                StateIcon.SetResourceReference(ForegroundProperty, "OkBrush");
                HeadlineText.Text = $"新版本 {rel?.Version.ToTagString()} 已校验就绪";
                SubStatusText.Text = "已通过 SHA-256 与 PE64 完整性核验，点击下方按钮重启即刻生效";
                break;

            case UpdatePhase.Error:
                StateIcon.Data = TryFindResource("IcoWarn") as Geometry;
                StateIcon.SetResourceReference(ForegroundProperty, "DangerBrush");
                HeadlineText.Text = svc.StatusMessage;
                SubStatusText.Text = FormatLastCheckedHint(svc);
                break;

            default:
                StateIcon.Data = TryFindResource("IcoCheckCircle") as Geometry;
                StateIcon.SetResourceReference(ForegroundProperty, "OkBrush");
                HeadlineText.Text = $"当前已是最新版本（v{svc.CurrentVersionText}）";
                SubStatusText.Text = FormatLastCheckedHint(svc);
                break;
        }

        if (rel is not null)
        {
            ReleaseDetailPanel.Visibility = Visibility.Visible;
            FromVerChipText.Text = $"v{svc.CurrentVersionText}";
            ToVerChipText.Text = rel.Version.ToTagString();
            PrereleaseBadge.Visibility = rel.IsPrerelease ? Visibility.Visible : Visibility.Collapsed;

            var sizePart = rel.AssetSize > 0
                ? $"{rel.AssetSize / (1024.0 * 1024.0):F1} MB"
                : "单文件版";
            var datePart = rel.PublishedAt.HasValue
                ? $"{rel.PublishedAt.Value.ToLocalTime():yyyy-MM-dd}"
                : null;
            var shaPart = !string.IsNullOrEmpty(rel.Sha256Hex) ? "SHA-256 校验" : "PE64 校验";
            var sourcePart = !string.IsNullOrWhiteSpace(rel.SourceName) ? $" · {rel.SourceName}" : string.Empty;
            ReleaseMetaText.Text = datePart is not null
                ? $"{datePart} · {sizePart} · {shaPart}{sourcePart}"
                : $"{sizePart} · {shaPart}{sourcePart}";

            ReleaseTitleText.Text = rel.Title;
            EnsureReleaseNotesRendered(rel);
        }
        else
        {
            ReleaseDetailPanel.Visibility = Visibility.Collapsed;
            _renderedNotesKey = null;
        }

        SkipVersionBtn.Visibility = (rel is not null && svc.Phase is UpdatePhase.UpdateAvailable or UpdatePhase.Error)
            ? Visibility.Visible
            : Visibility.Collapsed;

        SecondaryCheckBtn.Visibility = (rel is not null && svc.Phase is UpdatePhase.UpdateAvailable or UpdatePhase.ReadyToRestart)
            ? Visibility.Visible
            : Visibility.Collapsed;

        switch (svc.Phase)
        {
            case UpdatePhase.Checking:
                PrimaryActionBtn.IsEnabled = false;
                PrimaryActionBtn.Style = (Style)FindResource("PrimaryButton");
                PrimaryActionIcon.Data = TryFindResource("IcoRefresh") as Geometry;
                PrimaryActionText.Text = "检查中…";
                break;

            case UpdatePhase.UpdateAvailable:
                PrimaryActionBtn.IsEnabled = true;
                PrimaryActionBtn.Style = (Style)FindResource("PrimaryButton");
                PrimaryActionIcon.Data = TryFindResource("IcoDownload") as Geometry;
                PrimaryActionText.Text = "下载更新";
                break;

            case UpdatePhase.Downloading:
                PrimaryActionBtn.IsEnabled = true;
                PrimaryActionBtn.Style = (Style)FindResource("SubtleRoundedButton");
                PrimaryActionIcon.Data = TryFindResource("IcoXmark") as Geometry;
                PrimaryActionText.Text = "取消下载";
                break;

            case UpdatePhase.ReadyToRestart:
                PrimaryActionBtn.IsEnabled = true;
                PrimaryActionBtn.Style = (Style)FindResource("PrimaryButton");
                PrimaryActionIcon.Data = TryFindResource("IcoUpdate") as Geometry;
                PrimaryActionText.Text = "立即重启并更新";
                break;

            case UpdatePhase.Error when rel is not null:
                PrimaryActionBtn.IsEnabled = true;
                PrimaryActionBtn.Style = (Style)FindResource("PrimaryButton");
                PrimaryActionIcon.Data = TryFindResource("IcoDownload") as Geometry;
                PrimaryActionText.Text = "重试下载";
                break;

            default:
                PrimaryActionBtn.IsEnabled = true;
                PrimaryActionBtn.Style = (Style)FindResource("TintedButton");
                PrimaryActionIcon.Data = TryFindResource("IcoRefresh") as Geometry;
                PrimaryActionText.Text = "检查更新";
                break;
        }

        if (svc.Phase == UpdatePhase.Downloading)
            RefreshProgressOnly();
    }

    private void RefreshProgressOnly()
    {
        var svc = UpdateService.Instance;
        var trackW = ProgressTrack.ActualWidth;
        var ratio = Math.Clamp(svc.DownloadProgress / 100.0, 0.0, 1.0);
        ProgressFill.Width = trackW > 1.0 ? trackW * ratio : 0.0;

        var dlMb = svc.DownloadedBytes / (1024.0 * 1024.0);
        if (svc.TotalBytes > 0)
        {
            var totalMb = svc.TotalBytes / (1024.0 * 1024.0);
            ProgressBytesText.Text = string.Create(
                CultureInfo.InvariantCulture,
                $"{dlMb:F1} / {totalMb:F1} MB ({svc.DownloadProgress:F0}%)");
        }
        else
        {
            ProgressBytesText.Text = string.Create(CultureInfo.InvariantCulture, $"已下载 {dlMb:F1} MB");
        }

        if (svc.DownloadSpeedBps >= 1024 * 1024)
        {
            ProgressSpeedText.Text = string.Create(
                CultureInfo.InvariantCulture,
                $"{svc.DownloadSpeedBps / (1024.0 * 1024.0):F1} MB/s");
        }
        else if (svc.DownloadSpeedBps >= 1024)
        {
            ProgressSpeedText.Text = string.Create(
                CultureInfo.InvariantCulture,
                $"{svc.DownloadSpeedBps / 1024.0:F0} KB/s");
        }
        else
        {
            ProgressSpeedText.Text = string.Empty;
        }
    }

    private void ProgressTrack_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (UpdateService.Instance.Phase == UpdatePhase.Downloading)
            RefreshProgressOnly();
    }

    private static string FormatLastCheckedHint(UpdateService svc)
    {
        var source = UpdateSourceEndpoints.GetShortDisplayName(svc.Settings.SourceMode);
        var channel = svc.Settings.IncludePrerelease ? "正式版 + 预览版" : "正式版";
        if (svc.Settings.LastCheckedUtc is not { } lastUtc)
            return $"更新源：{source}（{channel}）";

        var elapsed = DateTimeOffset.UtcNow - lastUtc;
        string timeDesc;
        if (elapsed.TotalSeconds < 60)
            timeDesc = "刚刚";
        else if (elapsed.TotalMinutes < 60)
            timeDesc = $"{(int)elapsed.TotalMinutes} 分钟前";
        else if (elapsed.TotalHours < 24)
            timeDesc = $"{(int)elapsed.TotalHours} 小时前";
        else
            timeDesc = lastUtc.ToLocalTime().ToString("MM-dd HH:mm", CultureInfo.InvariantCulture);

        return $"上次检查：{timeDesc} · {source} · {channel}";
    }

    private void EnsureReleaseNotesRendered(ReleaseCandidate rel)
    {
        var key = $"{rel.TagName}|{rel.ReleaseNotes.Length}";
        if (string.Equals(_renderedNotesKey, key, StringComparison.Ordinal))
            return;

        _renderedNotesKey = key;
        ReleaseNotesStack.Children.Clear();

        var raw = string.IsNullOrWhiteSpace(rel.ReleaseNotes)
            ? "暂无详细更新说明。"
            : rel.ReleaseNotes;

        var lines = raw.Replace("\r\n", "\n").Split('\n');
        foreach (var rawLine in lines)
        {
            var line = rawLine.TrimEnd();
            if (string.IsNullOrWhiteSpace(line))
                continue;

            var trimmed = line.TrimStart();
            if (trimmed is "---" or "***" or "___")
                continue;

            if (trimmed.StartsWith('#'))
            {
                var heading = trimmed.TrimStart('#').Trim();
                if (string.IsNullOrEmpty(heading)) continue;
                var hTb = new TextBlock
                {
                    FontSize = 11.8,
                    FontWeight = FontWeights.SemiBold,
                    TextWrapping = TextWrapping.Wrap,
                    Margin = new Thickness(0, ReleaseNotesStack.Children.Count == 0 ? 0 : 6, 0, 2),
                };
                hTb.SetResourceReference(ForegroundProperty, "TextBrush");
                AppendFormattedInlines(hTb, heading);
                ReleaseNotesStack.Children.Add(hTb);
                continue;
            }

            if (trimmed.StartsWith("- ", StringComparison.Ordinal) || trimmed.StartsWith("* ", StringComparison.Ordinal))
            {
                var content = trimmed[2..].Trim();
                var indent = (line.Length - trimmed.Length) >= 2 ? 10.0 : 0.0;
                var row = new Grid { Margin = new Thickness(indent, 1.5, 0, 1.5) };
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

                var dot = new TextBlock
                {
                    Text = "•",
                    FontSize = 11.5,
                    Margin = new Thickness(0, 0, 5, 0),
                    VerticalAlignment = VerticalAlignment.Top,
                };
                dot.SetResourceReference(ForegroundProperty, "TintTextBrush");
                Grid.SetColumn(dot, 0);

                var bodyTb = new TextBlock
                {
                    FontSize = 11.5,
                    LineHeight = 16.5,
                    TextWrapping = TextWrapping.Wrap,
                };
                bodyTb.SetResourceReference(ForegroundProperty, "TextBrush");
                AppendFormattedInlines(bodyTb, content);
                Grid.SetColumn(bodyTb, 1);

                row.Children.Add(dot);
                row.Children.Add(bodyTb);
                ReleaseNotesStack.Children.Add(row);
                continue;
            }

            var pTb = new TextBlock
            {
                FontSize = 11.5,
                LineHeight = 16.5,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(0, 1.5, 0, 1.5),
            };
            pTb.SetResourceReference(ForegroundProperty, "MutedBrush");
            AppendFormattedInlines(pTb, trimmed);
            ReleaseNotesStack.Children.Add(pTb);
        }
    }

    private void AppendFormattedInlines(TextBlock tb, string text)
    {
        var monoFont = TryFindResource("MonoFont") as FontFamily;
        var i = 0;
        while (i < text.Length)
        {
            if (text[i] == '`')
            {
                var endTick = text.IndexOf('`', i + 1);
                if (endTick > i + 1)
                {
                    var codeRun = new Run(text[(i + 1)..endTick])
                    {
                        FontSize = 11,
                    };
                    if (monoFont is not null)
                        codeRun.FontFamily = monoFont;
                    codeRun.SetResourceReference(TextElement.ForegroundProperty, "TintTextBrush");
                    tb.Inlines.Add(codeRun);
                    i = endTick + 1;
                    continue;
                }
            }

            if (i + 1 < text.Length && text[i] == '*' && text[i + 1] == '*')
            {
                var endBold = text.IndexOf("**", i + 2, StringComparison.Ordinal);
                if (endBold > i + 2)
                {
                    var boldRun = new Run(text[(i + 2)..endBold])
                    {
                        FontWeight = FontWeights.SemiBold,
                    };
                    boldRun.SetResourceReference(TextElement.ForegroundProperty, "TextBrush");
                    tb.Inlines.Add(boldRun);
                    i = endBold + 2;
                    continue;
                }
            }

            var nextSpecial = text.Length;
            var nextTick = text.IndexOf('`', i);
            if (nextTick >= 0 && nextTick < nextSpecial) nextSpecial = nextTick;
            var nextBold = text.IndexOf("**", i, StringComparison.Ordinal);
            if (nextBold >= 0 && nextBold < nextSpecial) nextSpecial = nextBold;

            if (nextSpecial == i)
            {
                tb.Inlines.Add(new Run(text[i].ToString()));
                i++;
            }
            else
            {
                tb.Inlines.Add(new Run(text[i..nextSpecial]));
                i = nextSpecial;
            }
        }
    }

    // ==================== 交互事件 ====================

    private async void PrimaryAction_Click(object sender, RoutedEventArgs e)
    {
        var svc = UpdateService.Instance;
        switch (svc.Phase)
        {
            case UpdatePhase.Checking:
                break;

            case UpdatePhase.UpdateAvailable:
            case UpdatePhase.Error when svc.AvailableRelease is not null:
                RestartConfirmBanner.Visibility = Visibility.Collapsed;
                await svc.StartDownloadAsync();
                break;

            case UpdatePhase.Downloading:
                svc.CancelDownload();
                break;

            case UpdatePhase.ReadyToRestart:
                TryRequestRestart();
                break;

            default:
                RestartConfirmBanner.Visibility = Visibility.Collapsed;
                await svc.CheckForUpdatesAsync(isManual: true);
                break;
        }
    }

    private async void ManualCheck_Click(object sender, RoutedEventArgs e)
    {
        RestartConfirmBanner.Visibility = Visibility.Collapsed;
        await UpdateService.Instance.CheckForUpdatesAsync(isManual: true);
    }

    private void SkipVersion_Click(object sender, RoutedEventArgs e)
    {
        RestartConfirmBanner.Visibility = Visibility.Collapsed;
        UpdateService.Instance.SkipAvailableVersion();
    }

    private void OpenGitHub_Click(object sender, RoutedEventArgs e)
    {
        UpdateService.Instance.OpenReleasePageInBrowser();
    }

    private void TryRequestRestart()
    {
        var hostWin = Window.GetWindow(this) as MainWindow;
        var activeWork = hostWin?.GetActiveWorkSummaryForRestart();
        if (!string.IsNullOrEmpty(activeWork))
        {
            RestartConfirmText.Text = $"检测到当前正在运行：{activeWork}。\n重启更新将自动刷盘配置、保存日志并断开当前会话，是否立即重启？";
            RestartConfirmBanner.Visibility = Visibility.Visible;
            return;
        }

        ExecuteRestartNow();
    }

    private void CancelRestartConfirm_Click(object sender, RoutedEventArgs e)
    {
        RestartConfirmBanner.Visibility = Visibility.Collapsed;
    }

    private void ConfirmRestartNow_Click(object sender, RoutedEventArgs e)
    {
        RestartConfirmBanner.Visibility = Visibility.Collapsed;
        ExecuteRestartNow();
    }

    private void ExecuteRestartNow()
    {
        var (ok, notice) = UpdateService.Instance.ApplyReadyUpdateAndShutdown();
        if (ok && !string.IsNullOrWhiteSpace(notice))
        {
            SubStatusText.Text = notice;
        }
        else if (!ok)
        {
            RefreshUi();
        }
    }

    private void AutoCheckSwitch_Changed(object sender, RoutedEventArgs e)
    {
        if (_syncingSwitches) return;
        UpdateService.Instance.Settings.AutoCheckOnStartup = AutoCheckSwitch.IsChecked == true;
    }

    private void AutoDownloadSwitch_Changed(object sender, RoutedEventArgs e)
    {
        if (_syncingSwitches) return;
        var enabled = AutoDownloadSwitch.IsChecked == true;
        UpdateService.Instance.Settings.AutoDownloadInBackground = enabled;
        if (enabled && UpdateService.Instance.Phase == UpdatePhase.UpdateAvailable)
        {
            _ = UpdateService.Instance.StartDownloadAsync();
        }
    }

    private async void PreviewSwitch_Changed(object sender, RoutedEventArgs e)
    {
        if (_syncingSwitches) return;
        UpdateService.Instance.Settings.IncludePrerelease = PreviewSwitch.IsChecked == true;
        RefreshUi();
        await UpdateService.Instance.OnChannelPreferenceChangedAsync();
    }

    private async void UpdateSourceCombo_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_syncingSwitches) return;
        if (UpdateSourceCombo.SelectedItem is not ComboBoxItem cbi || cbi.Tag is not string rawTag)
            return;
        if (!Enum.TryParse<UpdateSourceMode>(rawTag, ignoreCase: true, out var mode))
            return;
        if (UpdateService.Instance.Settings.SourceMode == mode)
            return;

        UpdateService.Instance.Settings.SourceMode = mode;
        RefreshUi();
        await UpdateService.Instance.OnSourcePreferenceChangedAsync();
    }

    private void Close_Click(object sender, RoutedEventArgs e) => Close();
}
