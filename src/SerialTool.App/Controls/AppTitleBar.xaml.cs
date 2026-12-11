using System.ComponentModel;
using System.Globalization;
using System.Reflection;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shell;
using SerialTool.App.Services;
using SerialTool.App.ViewModels;

namespace SerialTool.App.Controls;

/// <summary>单窗统一自定义标题栏（44px）：
/// 左侧 S1 单线条图标 + 恒定「Serial Tool」品牌名；正中 50% 固定五视图对称两字滑块切换器（调试/终端/图表/模板/工具）；
/// 右侧可选扩展内容（仅调试视图显示「发送工具」）+ 常驻调色盘（打开 PaletteFlyout）+ 极简窗口控制按钮。</summary>
public partial class AppTitleBar : UserControl
{
    public static readonly DependencyProperty CurrentWindowProperty =
        DependencyProperty.Register(nameof(CurrentWindow), typeof(AppWindowKind), typeof(AppTitleBar),
            new FrameworkPropertyMetadata(AppWindowKind.Debug, OnCurrentWindowChanged));

    public static readonly DependencyProperty ExtraContentProperty =
        DependencyProperty.Register(nameof(ExtraContent), typeof(object), typeof(AppTitleBar),
            new FrameworkPropertyMetadata(null, OnLayoutRelevantPropertyChanged));

    public static readonly DependencyProperty ShowExtraContentProperty =
        DependencyProperty.Register(nameof(ShowExtraContent), typeof(bool), typeof(AppTitleBar),
            new FrameworkPropertyMetadata(true, OnLayoutRelevantPropertyChanged));

    public static readonly DependencyProperty ShowSubtitleProperty =
        DependencyProperty.Register(nameof(ShowSubtitle), typeof(bool), typeof(AppTitleBar),
            new FrameworkPropertyMetadata(true, OnLayoutRelevantPropertyChanged));

    public static readonly DependencyProperty IsNotDebugViewProperty =
        DependencyProperty.Register(nameof(IsNotDebugView), typeof(bool), typeof(AppTitleBar),
            new FrameworkPropertyMetadata(false, OnLayoutRelevantPropertyChanged));

    public static readonly DependencyProperty IsCrossViewCompactProperty =
        DependencyProperty.Register(nameof(IsCrossViewCompact), typeof(bool), typeof(AppTitleBar),
            new FrameworkPropertyMetadata(false));

    public AppWindowKind CurrentWindow
    {
        get => (AppWindowKind)GetValue(CurrentWindowProperty);
        set => SetValue(CurrentWindowProperty, value);
    }

    public bool IsNotDebugView
    {
        get => (bool)GetValue(IsNotDebugViewProperty);
        private set => SetValue(IsNotDebugViewProperty, value);
    }

    public bool IsCrossViewCompact
    {
        get => (bool)GetValue(IsCrossViewCompactProperty);
        private set => SetValue(IsCrossViewCompactProperty, value);
    }

    public object? ExtraContent
    {
        get => GetValue(ExtraContentProperty);
        set => SetValue(ExtraContentProperty, value);
    }

    public bool ShowExtraContent
    {
        get => (bool)GetValue(ShowExtraContentProperty);
        set => SetValue(ShowExtraContentProperty, value);
    }

    public bool ShowSubtitle
    {
        get => (bool)GetValue(ShowSubtitleProperty);
        set => SetValue(ShowSubtitleProperty, value);
    }

    private const double TitleBarLeftMargin = 12.0;
    private const double TitleBarRightMargin = 10.0;
    private const double TitleBarHorizontalMargins = TitleBarLeftMargin + TitleBarRightMargin;
    private const double SwitcherSideClearance = 12.0;
    private const double SubtitleCollapseClearance = 16.0;
    private const double SubtitleExpandClearance = 20.0;
    private const double PillCompactHysteresis = 4.0;
    private const double DefaultSwitcherFallbackWidth = 347.0; // 五视图对称分段：5 × 68px + 6.5px 外框内边距
    private const double FixedTrailingButtonsWidth = 201.0; // Feedback(34) + Update(34) + Palette(30) + Sep(15) + Min(28) + Max(32) + Close(28)

    private Window? _hostWindow;
    private UpdateFlyout? _updateFlyout;
    private SupportFlyout? _supportFlyout;
    private bool _hasUnreadCrash;
    private INotifyPropertyChanged? _subscribedVm;
    private bool _syncingSwitcher;
    private bool _updatingLayout;
    private double _cachedBaseBrandWidth;
    private double _cachedFullBrandWidth;
    private double _cachedSubtitleWidth;
    private string _cachedFullPillKey = string.Empty;
    private double _cachedFullPillWidth;
    private Rect _cachedMaxBtnScreenRect = Rect.Empty;
    private bool _maxBtnRectValid;

    public AppTitleBar()
    {
        InitializeComponent();

        var infoVer = typeof(AppTitleBar).Assembly
            .GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion;
        var cleanVer = !string.IsNullOrWhiteSpace(infoVer) ? infoVer.Split('+')[0].Trim() : null;
        if (!string.IsNullOrEmpty(cleanVer))
        {
            SubtitleText.Text = $"通用串口调试工具 · v{cleanVer}";
        }
        else
        {
            var v = typeof(AppTitleBar).Assembly.GetName().Version
                 ?? Assembly.GetEntryAssembly()?.GetName().Version;
            if (v is not null)
            {
                var verStr = v.Build >= 0 ? $"v{v.Major}.{v.Minor}.{v.Build}" : $"v{v.Major}.{v.Minor}";
                SubtitleText.Text = $"通用串口调试工具 · {verStr}";
            }
        }

        WinSwitcher.ItemsSource = new[]
        {
            new SegmentItem("调试", TryFindResource("IcoDebug") as Geometry, "调试 · 收发与会话控制 (Alt+1)", "main"),
            new SegmentItem("终端", TryFindResource("IcoTerminal") as Geometry, "终端 · SSH / Telnet / 本地 / RTT (Alt+2)", "term"),
            new SegmentItem("图表", TryFindResource("IcoWaveform") as Geometry, "图表 · 时序图与字段曲线 (Alt+3)", "chart"),
            new SegmentItem("模板", TryFindResource("IcoTemplate") as Geometry, "模板 · 协议帧模板编辑器 (Alt+4)", "tpl"),
            new SegmentItem("工具", TryFindResource("IcoTools") as Geometry, "工具 · 嵌入式开发小工具箱 (Alt+5)", "tools"),
        };
        WinSwitcher.OpenedMask = 0; // 单窗多视图模式：无多窗口蓝色圆点
        WinSwitcher.SelectedIndex = (int)WindowCoordinator.Instance.ActiveView;
        WinSwitcher.SelectionChanged += OnSwitcherSelectionChanged;

        PaletteStudio.OpenStateChanged += (_, isOpen) =>
        {
            if (isOpen)
            {
                _updateFlyout?.Close();
                _supportFlyout?.Close();
                PaletteBtn.SetResourceReference(ForegroundProperty, "TintTextBrush");
                PaletteBtn.SetResourceReference(BackgroundProperty, "TintBgBrush");
            }
            else
            {
                PaletteBtn.SetResourceReference(ForegroundProperty, "MutedBrush");
                PaletteBtn.ClearValue(BackgroundProperty);
            }
        };

        MaxRestoreBtn.SizeChanged += (_, _) => InvalidateMaxBtnBounds();
        MaxRestoreBtn.IsVisibleChanged += (_, _) => InvalidateMaxBtnBounds();

        DataContextChanged += OnTitleBarDataContextChanged;
        Loaded += OnLoaded;
        Unloaded += OnUnloaded;
    }

    private static void OnCurrentWindowChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is AppTitleBar bar && e.NewValue is AppWindowKind kind)
        {
            bar.IsNotDebugView = kind != AppWindowKind.Debug;
            if (!bar._syncingSwitcher)
            {
                bar._syncingSwitcher = true;
                try { bar.WinSwitcher.SelectedIndex = (int)kind; }
                finally { bar._syncingSwitcher = false; }
            }
            bar.UpdateTitleBarLayout();
        }
    }

    private static void OnLayoutRelevantPropertyChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is AppTitleBar bar)
            bar.UpdateTitleBarLayout();
    }

    protected override void OnPropertyChanged(DependencyPropertyChangedEventArgs e)
    {
        base.OnPropertyChanged(e);
        if (e.Property == FontSizeProperty || e.Property == FontFamilyProperty)
        {
            InvalidateTextMeasureCaches();
            UpdateTitleBarLayout();
        }
    }

    private void OnTitleBarDataContextChanged(object sender, DependencyPropertyChangedEventArgs e)
    {
        RebindViewModel(e.NewValue as INotifyPropertyChanged);
        InvalidateFullPillCache();
        UpdateTitleBarLayout();
    }

    private void RebindViewModel(INotifyPropertyChanged? vm)
    {
        if (ReferenceEquals(_subscribedVm, vm)) return;
        if (_subscribedVm is not null)
            _subscribedVm.PropertyChanged -= OnVmPropertyChanged;
        _subscribedVm = vm;
        if (_subscribedVm is not null)
            _subscribedVm.PropertyChanged += OnVmPropertyChanged;
    }

    private void OnVmPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName is nameof(MainViewModel.IsPortOpen)
            or nameof(MainViewModel.LogEnabled)
            or nameof(MainViewModel.MainLinkBadgeText))
        {
            InvalidateFullPillCache();
            InvalidateCrossViewPillMeasure();
            UpdateTitleBarLayout();
        }
        else if (e.PropertyName is nameof(MainViewModel.ShowFramesPanel)
            or nameof(MainViewModel.HasBackgroundActivity))
        {
            UpdateTitleBarLayout();
        }
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        SyncToView(WindowCoordinator.Instance.ActiveView);
        WindowCoordinator.Instance.ActiveViewChanged += OnActiveViewChanged;
        Appearance.Instance.PropertyChanged += OnAppearancePropertyChanged;
        UpdateService.Instance.PropertyChanged += OnUpdateServicePropertyChanged;
        RebindViewModel(DataContext as INotifyPropertyChanged);
        RefreshUpdateIndicator();

        _hostWindow = Window.GetWindow(this);
        if (_hostWindow is not null)
        {
            _hostWindow.StateChanged += OnHostStateChanged;
            _hostWindow.LocationChanged += OnHostGeometryChanged;
            _hostWindow.SizeChanged += OnHostSizeChanged;
            _hostWindow.DpiChanged += OnHostDpiChanged;
            UpdateMaxRestoreIcon();
        }

        InvalidateMaxBtnBounds();
        UpdateTitleBarLayout();
    }

    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        WindowCoordinator.Instance.ActiveViewChanged -= OnActiveViewChanged;
        Appearance.Instance.PropertyChanged -= OnAppearancePropertyChanged;
        UpdateService.Instance.PropertyChanged -= OnUpdateServicePropertyChanged;
        RebindViewModel(null);
        if (_hostWindow is not null)
        {
            _hostWindow.StateChanged -= OnHostStateChanged;
            _hostWindow.LocationChanged -= OnHostGeometryChanged;
            _hostWindow.SizeChanged -= OnHostSizeChanged;
            _hostWindow.DpiChanged -= OnHostDpiChanged;
            _hostWindow = null;
        }
        InvalidateMaxBtnBounds();
    }

    private void OnAppearancePropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (string.IsNullOrEmpty(e.PropertyName)
            || e.PropertyName is nameof(Appearance.UiFontSize) or nameof(Appearance.UiFontFamily))
        {
            InvalidateTextMeasureCaches();
            UpdateTitleBarLayout();
            Dispatcher.InvokeAsync(UpdateTitleBarLayout);
        }
    }

    private void InvalidateTextMeasureCaches()
    {
        _cachedBaseBrandWidth = 0;
        _cachedFullBrandWidth = 0;
        _cachedSubtitleWidth = 0;
        InvalidateFullPillCache();
    }

    private void InvalidateFullPillCache()
    {
        _cachedFullPillKey = string.Empty;
        _cachedFullPillWidth = 0;
    }

    private void TitleBar_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        InvalidateMaxBtnBounds();
        if (e.WidthChanged)
            UpdateTitleBarLayout();
    }

    private void TitleBarElement_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (e.WidthChanged)
            UpdateTitleBarLayout();
    }

    private void RightCommandsStack_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        InvalidateMaxBtnBounds();
        if (e.WidthChanged)
            UpdateTitleBarLayout();
    }

    private void CrossViewLinkBtn_IsVisibleChanged(object sender, DependencyPropertyChangedEventArgs e)
    {
        InvalidateMaxBtnBounds();
        InvalidateCrossViewPillMeasure();
        UpdateTitleBarLayout();
    }

    private void InvalidateCrossViewPillMeasure()
    {
        if (CrossViewContentStack is null || CrossViewLinkBtn is null) return;
        DependencyObject? cur = CrossViewContentStack;
        while (cur is not null)
        {
            if (cur is UIElement ue)
                ue.InvalidateMeasure();
            if (ReferenceEquals(cur, CrossViewLinkBtn))
                break;
            cur = VisualTreeHelper.GetParent(cur);
        }
        RightCommandsStack?.InvalidateMeasure();
    }

    /// <summary>绑定主窗口内嵌的 <see cref="UpdateFlyout"/> 实例，实现顶栏按钮与浮层的双向状态同步及调色盘/反馈浮层互斥。</summary>
    public void BindUpdateFlyout(UpdateFlyout flyout)
    {
        if (ReferenceEquals(_updateFlyout, flyout))
            return;
        if (_updateFlyout is not null)
            _updateFlyout.OpenStateChanged -= OnUpdateFlyoutOpenStateChanged;
        _updateFlyout = flyout;
        _updateFlyout.OpenStateChanged += OnUpdateFlyoutOpenStateChanged;
        RefreshUpdateButtonVisual(_updateFlyout.IsOpen);
    }

    private void OnUpdateFlyoutOpenStateChanged(object? sender, bool isOpen)
    {
        if (isOpen)
            _supportFlyout?.Close();
        RefreshUpdateButtonVisual(isOpen);
    }

    /// <summary>绑定主窗口内嵌的 <see cref="SupportFlyout"/> 实例，实现顶栏「反馈与日志」按钮与浮层的双向同步及互斥。</summary>
    public void BindSupportFlyout(SupportFlyout flyout)
    {
        if (ReferenceEquals(_supportFlyout, flyout))
            return;
        if (_supportFlyout is not null)
            _supportFlyout.OpenStateChanged -= OnSupportFlyoutOpenStateChanged;
        _supportFlyout = flyout;
        _supportFlyout.OpenStateChanged += OnSupportFlyoutOpenStateChanged;
        RefreshFeedbackButtonVisual(_supportFlyout.IsOpen);
    }

    private void OnSupportFlyoutOpenStateChanged(object? sender, bool isOpen)
    {
        if (isOpen)
        {
            PaletteStudio.Close();
            _updateFlyout?.Close();
        }
        RefreshFeedbackButtonVisual(isOpen);
    }

    /// <summary>更新顶栏「反馈与日志」按钮上的未读异常/卡顿日志指示点及悬停说明。</summary>
    public void SetUnreadCrashIndicator(bool hasCrash, string? tooltip = null)
    {
        _hasUnreadCrash = hasCrash;
        FeedbackCrashDot.Visibility = hasCrash ? Visibility.Visible : Visibility.Collapsed;
        FeedbackBtn.ToolTip = !string.IsNullOrWhiteSpace(tooltip)
            ? tooltip
            : (hasCrash ? "反馈与日志（检测到上次异常/卡顿日志）" : "反馈与日志");
        RefreshFeedbackButtonVisual(_supportFlyout?.IsOpen == true);
    }

    /// <summary>供宿主主窗在视图切换或字号变更后主动刷新标题栏自适应防碰撞布局。</summary>
    public void RefreshLayout() => UpdateTitleBarLayout();

    /// <summary>返回隐藏副标题及紧凑跨窗胶囊态下标题栏所需的最小宽度（含左右边距与两侧 12 DIP 安全留白），
    /// 供主窗口动态 MinWidth 在极端字号下兜底托底。</summary>
    public double GetMinimumRequiredWidth()
    {
        var baseBrandW = MeasureBaseBrandWidth();
        var switcherW = MeasureControlWidth(WinSwitcher, DefaultSwitcherFallbackWidth);
        var minRightW = MeasureMinimumRightCommandsWidth();
        return Math.Ceiling(
            TitleBarHorizontalMargins
            + baseBrandW
            + SwitcherSideClearance
            + switcherW
            + SwitcherSideClearance
            + minRightW);
    }

    private void UpdateTitleBarLayout()
    {
        if (_updatingLayout || TitleBarRootGrid is null || BrandStack is null || WinSwitcher is null || RightCommandsStack is null)
            return;

        _updatingLayout = true;
        try
        {
            UpdateCrossViewTooltip();

            var barW = ActualWidth;
            if (barW <= 1.0)
            {
                var initSubVis = ShowSubtitle ? Visibility.Visible : Visibility.Collapsed;
                if (SubtitleText.Visibility != initSubVis)
                    SubtitleText.Visibility = initSubVis;
                if (IsCrossViewCompact)
                    IsCrossViewCompact = false;
                if (Math.Abs(WinSwitcherTranslate.X) >= 0.005)
                    WinSwitcherTranslate.X = 0.0;
                return;
            }

            var gridW = TitleBarRootGrid.ActualWidth > 1.0
                ? TitleBarRootGrid.ActualWidth
                : Math.Max(0.0, barW - TitleBarHorizontalMargins);

            var switcherW = MeasureControlWidth(WinSwitcher, DefaultSwitcherFallbackWidth);
            var baseBrandW = MeasureBaseBrandWidth();
            var subtitleW = MeasureSubtitleWidth();
            if (SubtitleText.Visibility == Visibility.Visible && BrandStack.ActualWidth > 1.0)
                _cachedFullBrandWidth = BrandStack.ActualWidth;
            var fullBrandW = _cachedFullBrandWidth > 1.0
                ? _cachedFullBrandWidth
                : (baseBrandW + 9.0 + subtitleW);

            ComputeRightCommandsWidths(out var uncompressedRightW, out var compactRightW, out var hasCollapsibleBadge);

            // 第 1 级（副标题退让）：宽屏保持 50% 居中且左右净空充足时显示副标题，否则折叠（带 4 DIP 迟滞带根绝临界像素振荡）
            var naturalCenterLeft = (gridW - switcherW) * 0.5;
            var uncompressedRightLimit = gridW - uncompressedRightW - SwitcherSideClearance;
            var projectedLeftUncompressed = Math.Min(naturalCenterLeft, uncompressedRightLimit - switcherW);
            var wasSubVisible = SubtitleText.Visibility == Visibility.Visible;
            var subThreshold = wasSubVisible ? SubtitleCollapseClearance : SubtitleExpandClearance;
            var showSub = ShowSubtitle && (projectedLeftUncompressed - fullBrandW) >= subThreshold;
            var targetSubVis = showSub ? Visibility.Visible : Visibility.Collapsed;
            var brandVisChanged = SubtitleText.Visibility != targetSubVis;
            if (brandVisChanged)
                SubtitleText.Visibility = targetSubVis;

            var effectiveBrandW = !brandVisChanged && BrandStack.ActualWidth > 1.0
                ? BrandStack.ActualWidth
                : (showSub ? fullBrandW : baseBrandW);

            // 第 2 级（非调试视图跨窗胶囊紧凑退让）：净空不足 WinSwitcher + 24px 时折叠端口文本，仅保留圆点 + REC（带 4 DIP 迟滞带防抖）
            var shouldCompactPill = false;
            if (hasCollapsibleBadge)
            {
                var uncompressedNetGap = gridW - effectiveBrandW - uncompressedRightW;
                var requiredGap = switcherW + SwitcherSideClearance * 2.0 + (IsCrossViewCompact ? PillCompactHysteresis : 0.0);
                shouldCompactPill = uncompressedNetGap < requiredGap;
            }

            var pillCompactChanged = IsCrossViewCompact != shouldCompactPill;
            if (pillCompactChanged)
            {
                IsCrossViewCompact = shouldCompactPill;
                InvalidateCrossViewPillMeasure();
            }

            var effectiveRightW = !pillCompactChanged && RightCommandsStack.ActualWidth > 1.0
                ? RightCommandsStack.ActualWidth
                : (shouldCompactPill ? compactRightW : uncompressedRightW);

            // 第 3 级（非对称空隙自适应平滑避让）：常规宽窗严格 X = 0（50.0% 正中），窄窗平滑左移落入安全空档
            var leftLimit = effectiveBrandW + SwitcherSideClearance;
            var rightLimit = gridW - effectiveRightW - SwitcherSideClearance;

            var naturalLeft = TitleBarRootGrid.ActualWidth > 1.0
                              && WinSwitcher.ActualWidth > 1.0
                              && Math.Abs(TitleBarRootGrid.ActualWidth - gridW) < 0.5
                ? VisualTreeHelper.GetOffset(WinSwitcher).X
                : naturalCenterLeft;
            var naturalRight = naturalLeft + switcherW;

            double offsetX;
            if (naturalLeft >= leftLimit && naturalRight <= rightLimit)
            {
                offsetX = 0.0;
            }
            else if (rightLimit - leftLimit >= switcherW)
            {
                var minOffset = leftLimit - naturalLeft;
                var maxOffset = rightLimit - naturalRight;
                offsetX = Math.Clamp(0.0, minOffset, maxOffset);
                offsetX = SnapOffsetToDevicePixels(offsetX, minOffset, maxOffset);
            }
            else
            {
                offsetX = SnapToDevicePixels((leftLimit + rightLimit - switcherW) * 0.5 - naturalLeft);
            }

            if (Math.Abs(WinSwitcherTranslate.X - offsetX) >= 0.005)
                WinSwitcherTranslate.X = offsetX;
        }
        finally
        {
            _updatingLayout = false;
        }
    }

    private void UpdateCrossViewTooltip()
    {
        if (CrossViewLinkBtn is null) return;
        const string baseTip = "点击切回「调试」主视图查看连接与日志状态";
        if (DataContext is MainViewModel vm)
        {
            var badge = vm.MainLinkBadgeText?.Trim();
            if (!string.IsNullOrEmpty(badge))
            {
                var fullDesc = vm.IsPortOpen && vm.LogEnabled
                    ? $"{badge} · 日志录制中 — 点击切回「调试」主视图"
                    : $"{badge} — 点击切回「调试」主视图";
                if (!Equals(CrossViewLinkBtn.ToolTip, fullDesc))
                    CrossViewLinkBtn.ToolTip = fullDesc;
                return;
            }
        }

        if (!Equals(CrossViewLinkBtn.ToolTip, baseTip))
            CrossViewLinkBtn.ToolTip = baseTip;
    }

    private double MeasureBaseBrandWidth()
    {
        if (SubtitleText.Visibility == Visibility.Collapsed && BrandStack.ActualWidth > 1.0)
        {
            _cachedBaseBrandWidth = BrandStack.ActualWidth;
            return _cachedBaseBrandWidth;
        }
        if (_cachedBaseBrandWidth > 1.0)
            return _cachedBaseBrandWidth;
        var titleW = MeasureTextBlockWidth(BrandTitleText, BrandTitleText.Text, double.PositiveInfinity, 72.0);
        return 31.0 + titleW; // 23px 图标 + 8px 右边距 + "Serial Tool"
    }

    private double MeasureSubtitleWidth()
    {
        if (SubtitleText.Visibility == Visibility.Visible && SubtitleText.ActualWidth > 1.0)
        {
            _cachedSubtitleWidth = SubtitleText.ActualWidth;
            return _cachedSubtitleWidth;
        }

        if (_cachedSubtitleWidth <= 1.0)
            _cachedSubtitleWidth = MeasureTextBlockWidth(SubtitleText, SubtitleText.Text, double.PositiveInfinity, 156.0);

        return _cachedSubtitleWidth;
    }

    private void ComputeRightCommandsWidths(
        out double uncompressedRightW,
        out double compactRightW,
        out bool hasCollapsibleBadge)
    {
        var crossVisible = CrossViewLinkBtn.Visibility == Visibility.Visible;
        if (!crossVisible)
        {
            hasCollapsibleBadge = false;
            var w = RightCommandsStack.ActualWidth > 1.0
                ? RightCommandsStack.ActualWidth
                : MeasureMinimumRightCommandsWidth();
            uncompressedRightW = w;
            compactRightW = w;
            return;
        }

        var vm = DataContext as MainViewModel;
        var isPortOpen = vm?.IsPortOpen ?? (CrossViewPortDot.Visibility == Visibility.Visible);
        var logEnabled = vm?.LogEnabled ?? (CrossViewRecBadge.Visibility == Visibility.Visible);
        var badgeText = vm?.MainLinkBadgeText ?? CrossViewBadgeText.Text ?? string.Empty;
        hasCollapsibleBadge = !string.IsNullOrEmpty(badgeText);

        var baseWithoutPill = RightCommandsStack.ActualWidth > 1.0 && CrossViewLinkBtn.ActualWidth > 1.0
            ? Math.Max(FixedTrailingButtonsWidth, RightCommandsStack.ActualWidth - CrossViewLinkBtn.ActualWidth - 6.0)
            : (ShowExtraContent ? MeasureExtraSectionWidth() : 0.0) + FixedTrailingButtonsWidth;

        var recW = logEnabled
            ? (CrossViewRecBadge.ActualWidth > 1.0
                ? CrossViewRecBadge.ActualWidth
                : 9.5 + MeasureTextBlockWidth(CrossViewRecText, "REC", double.PositiveInfinity, 20.0))
            : 0.0;

        var compactInnerW = (isPortOpen, logEnabled) switch
        {
            (true, true) => 7.0 + 5.0 + recW,
            (true, false) => 7.0,
            (false, true) => recW,
            _ => 0.0,
        };
        var computedCompactPillW = Math.Clamp(20.0 + compactInnerW, 32.0, 196.0);
        var compactPillW = IsCrossViewCompact && CrossViewLinkBtn.ActualWidth > 1.0
            ? CrossViewLinkBtn.ActualWidth
            : computedCompactPillW;

        double fullPillW;
        if (!hasCollapsibleBadge)
        {
            fullPillW = compactPillW;
        }
        else
        {
            var pillKey = $"{isPortOpen}|{logEnabled}|{badgeText}";
            if (!IsCrossViewCompact
                && CrossViewBadgeText.Visibility == Visibility.Visible
                && CrossViewLinkBtn.ActualWidth > 1.0)
            {
                _cachedFullPillKey = pillKey;
                _cachedFullPillWidth = CrossViewLinkBtn.ActualWidth;
                fullPillW = _cachedFullPillWidth;
            }
            else if (_cachedFullPillWidth > 1.0 && string.Equals(_cachedFullPillKey, pillKey, StringComparison.Ordinal))
            {
                fullPillW = _cachedFullPillWidth;
            }
            else
            {
                var badgeW = MeasureTextBlockWidth(CrossViewBadgeText, badgeText, 128.0, 84.0);
                var fullInnerW = (isPortOpen ? 12.0 : 0.0) + badgeW + (logEnabled ? 6.0 + recW : 0.0);
                fullPillW = Math.Clamp(20.0 + fullInnerW, compactPillW, 196.0);
            }
        }

        uncompressedRightW = baseWithoutPill + 6.0 + fullPillW;
        compactRightW = baseWithoutPill + 6.0 + compactPillW;
    }

    private double MeasureMinimumRightCommandsWidth()
    {
        var extraW = ShowExtraContent ? MeasureExtraSectionWidth() : 0.0;
        var pillW = 0.0;
        if (CrossViewLinkBtn.Visibility == Visibility.Visible)
        {
            var vm = DataContext as MainViewModel;
            var isPortOpen = vm?.IsPortOpen ?? (CrossViewPortDot.Visibility == Visibility.Visible);
            var logEnabled = vm?.LogEnabled ?? (CrossViewRecBadge.Visibility == Visibility.Visible);
            var recW = logEnabled
                ? (CrossViewRecBadge.ActualWidth > 1.0
                    ? CrossViewRecBadge.ActualWidth
                    : 9.5 + MeasureTextBlockWidth(CrossViewRecText, "REC", double.PositiveInfinity, 20.0))
                : 0.0;
            var compactInnerW = (isPortOpen, logEnabled) switch
            {
                (true, true) => 7.0 + 5.0 + recW,
                (true, false) => 7.0,
                (false, true) => recW,
                _ => 0.0,
            };
            pillW = Math.Clamp(20.0 + compactInnerW, 32.0, 196.0) + 6.0;
        }

        return extraW + pillW + FixedTrailingButtonsWidth;
    }

    private double MeasureExtraSectionWidth()
    {
        if (ExtraHostGrid.Visibility == Visibility.Visible && ExtraHostGrid.ActualWidth > 1.0)
            return ExtraHostGrid.ActualWidth + 6.0;
        var contentW = MeasureControlWidth(ExtraHost, 84.0);
        return contentW + 6.0;
    }

    private static double MeasureControlWidth(FrameworkElement element, double fallback)
    {
        if (element.ActualWidth > 1.0)
            return element.ActualWidth;
        if (element.DesiredSize.Width > 1.0)
            return element.DesiredSize.Width;
        element.Measure(new Size(double.PositiveInfinity, 44.0));
        return element.DesiredSize.Width > 1.0 ? element.DesiredSize.Width : fallback;
    }

    private double MeasureTextBlockWidth(TextBlock tb, string? text, double maxWidth, double fallback)
    {
        if (string.IsNullOrEmpty(text))
            return 0.0;
        if (tb.Visibility == Visibility.Visible
            && tb.ActualWidth > 1.0
            && string.Equals(tb.Text, text, StringComparison.Ordinal))
        {
            return Math.Min(maxWidth, tb.ActualWidth);
        }

        try
        {
            var dpi = VisualTreeHelper.GetDpi(this);
            var ppd = dpi.PixelsPerDip > 0 ? dpi.PixelsPerDip : 1.0;
            var fontSize = tb.FontSize > 0 ? tb.FontSize : 12.0;
            var ft = new FormattedText(
                text,
                CultureInfo.CurrentUICulture,
                FlowDirection.LeftToRight,
                new Typeface(tb.FontFamily, tb.FontStyle, tb.FontWeight, tb.FontStretch),
                fontSize,
                Brushes.Black,
                ppd);
            return Math.Min(maxWidth, Math.Ceiling(ft.WidthIncludingTrailingWhitespace));
        }
        catch
        {
            return Math.Min(maxWidth, fallback);
        }
    }

    private double GetDpiScaleX()
    {
        try
        {
            var dpi = VisualTreeHelper.GetDpi(this);
            if (dpi.DpiScaleX > 0)
                return dpi.DpiScaleX;
        }
        catch { }
        return 1.0;
    }

    private double SnapToDevicePixels(double dip)
    {
        var s = GetDpiScaleX();
        return Math.Round(dip * s) / s;
    }

    private double SnapOffsetToDevicePixels(double offsetX, double minOffset, double maxOffset)
    {
        var snapped = SnapToDevicePixels(offsetX);
        return minOffset <= maxOffset ? Math.Clamp(snapped, minOffset, maxOffset) : snapped;
    }

    private void OnHostGeometryChanged(object? sender, EventArgs e) => InvalidateMaxBtnBounds();
    private void OnHostSizeChanged(object sender, SizeChangedEventArgs e) => InvalidateMaxBtnBounds();
    private void OnHostDpiChanged(object sender, DpiChangedEventArgs e) => InvalidateMaxBtnBounds();
    private void InvalidateMaxBtnBounds() => _maxBtnRectValid = false;

    private void OnActiveViewChanged(AppWindowKind view)
        => Dispatcher.InvokeAsync(() => SyncToView(view));

    private void SyncToView(AppWindowKind view)
    {
        if (_syncingSwitcher) return;
        _syncingSwitcher = true;
        try
        {
            CurrentWindow = view;
            WinSwitcher.SelectedIndex = (int)view;
            WinSwitcher.OpenedMask = 0;
        }
        finally
        {
            _syncingSwitcher = false;
        }
    }

    private void OnSwitcherSelectionChanged(object? sender, int index)
    {
        if (_syncingSwitcher) return;
        var target = (AppWindowKind)Math.Clamp(index, 0, 4);
        PaletteStudio.Close();
        _updateFlyout?.Close();
        _supportFlyout?.Close();
        _syncingSwitcher = true;
        try
        {
            CurrentWindow = target;
            WindowCoordinator.Instance.NavigateTo(target);
        }
        finally
        {
            _syncingSwitcher = false;
        }
    }

    private void OnHostStateChanged(object? sender, EventArgs e)
    {
        InvalidateMaxBtnBounds();
        UpdateMaxRestoreIcon();
    }

    private void UpdateMaxRestoreIcon()
    {
        if (_hostWindow is null) return;
        var max = _hostWindow.WindowState == WindowState.Maximized;
        UiProps.SetIconData(MaxRestoreBtn, TryFindResource(max ? "IcoWinRestore" : "IcoWinMax") as Geometry);
        MaxRestoreBtn.ToolTip = max ? "还原" : "最大化";
    }

    private void TitleBar_MouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (_hostWindow is null) return;
        // WindowChrome 已启用原生 CaptionHeight="44" 时由 Win32 接管标题栏拖拽 / 双击 / Aero Snap
        if (WindowChrome.GetWindowChrome(_hostWindow)?.CaptionHeight > 0)
            return;
        if (e.ClickCount == 2)
        {
            ToggleMaximize();
            return;
        }
        if (e.LeftButton == MouseButtonState.Pressed)
        {
            try { _hostWindow.DragMove(); } catch { }
        }
    }

    private bool _maxNcHover;
    private bool _maxNcPressed;

    /// <summary>获取最大化按钮在屏幕物理像素坐标系下的矩形（供主窗 WM_NCHITTEST 返回 HTMAXBUTTON 触发 Win11 Snap Layouts）。
    /// 屏幕矩形按窗口移动/缩放/DPI/最大化状态缓存，消除全窗鼠标移动每秒上千次 PointToScreen 视觉树变换与 P/Invoke。</summary>
    public bool TryGetMaxButtonScreenBounds(out Rect screenRect)
    {
        if (!IsLoaded || !MaxRestoreBtn.IsVisible || MaxRestoreBtn.ActualWidth <= 0 || MaxRestoreBtn.ActualHeight <= 0)
        {
            screenRect = Rect.Empty;
            return false;
        }

        if (_maxBtnRectValid)
        {
            screenRect = _cachedMaxBtnScreenRect;
            return !screenRect.IsEmpty;
        }

        try
        {
            var tl = MaxRestoreBtn.PointToScreen(new Point(0, 0));
            var br = MaxRestoreBtn.PointToScreen(new Point(MaxRestoreBtn.ActualWidth, MaxRestoreBtn.ActualHeight));
            _cachedMaxBtnScreenRect = new Rect(tl, br);
            _maxBtnRectValid = true;
            screenRect = _cachedMaxBtnScreenRect;
            return true;
        }
        catch
        {
            screenRect = Rect.Empty;
            return false;
        }
    }

    /// <summary>同步非客户区 HTMAXBUTTON 悬停/按压视觉反馈（因返回 HTMAXBUTTON 后 WPF 客户端 IsMouseOver 不触发）。</summary>
    public void SetMaxButtonNcState(bool hovered, bool pressed)
    {
        if (_maxNcHover == hovered && _maxNcPressed == pressed) return;
        _maxNcHover = hovered;
        _maxNcPressed = pressed;
        if (pressed)
        {
            MaxRestoreBtn.SetResourceReference(BackgroundProperty, "Fill2Brush");
            MaxRestoreBtn.SetResourceReference(ForegroundProperty, "TextBrush");
        }
        else if (hovered)
        {
            MaxRestoreBtn.SetResourceReference(BackgroundProperty, "FillBrush");
            MaxRestoreBtn.SetResourceReference(ForegroundProperty, "TextBrush");
        }
        else
        {
            MaxRestoreBtn.ClearValue(BackgroundProperty);
            MaxRestoreBtn.ClearValue(ForegroundProperty);
        }
    }

    /// <summary>供宿主主窗在 WM_NCLBUTTONUP(HTMAXBUTTON) 时切换最大化 / 还原。</summary>
    public void ToggleMaximizeFromHost() => ToggleMaximize();

    private void ToggleMaximize()
    {
        if (_hostWindow is null) return;
        _hostWindow.WindowState = _hostWindow.WindowState == WindowState.Maximized
            ? WindowState.Normal
            : WindowState.Maximized;
    }

    private void FeedbackBtn_Click(object sender, RoutedEventArgs e)
    {
        PaletteStudio.Close();
        _updateFlyout?.Close();
        _supportFlyout?.Toggle(FeedbackBtn);
    }

    private void UpdateBtn_Click(object sender, RoutedEventArgs e)
    {
        PaletteStudio.Close();
        _supportFlyout?.Close();
        _updateFlyout?.Toggle(UpdateBtn);
    }

    private void PaletteBtn_Click(object sender, RoutedEventArgs e)
    {
        _updateFlyout?.Close();
        _supportFlyout?.Close();
        PaletteStudio.Toggle(PaletteBtn);
    }

    private void CrossViewLinkBtn_Click(object sender, RoutedEventArgs e)
    {
        PaletteStudio.Close();
        _updateFlyout?.Close();
        _supportFlyout?.Close();
        WindowCoordinator.Instance.NavigateTo(AppWindowKind.Debug);
    }

    private void OnUpdateServicePropertyChanged(object? sender, PropertyChangedEventArgs e)
        => RefreshUpdateIndicator();

    private void RefreshUpdateIndicator()
    {
        var svc = UpdateService.Instance;
        var rel = svc.AvailableRelease;

        switch (svc.Phase)
        {
            case UpdatePhase.ReadyToRestart:
                UpdateStatusDot.SetResourceReference(Border.BackgroundProperty, "OkBrush");
                UpdateStatusDot.Visibility = Visibility.Visible;
                UpdateProgressArc.Visibility = Visibility.Collapsed;
                UpdateBtn.ToolTip = rel is not null
                    ? $"新版本 {rel.Version.ToTagString()} 已校验就绪 — 点击重启生效"
                    : "新版本已就绪 — 点击重启生效";
                break;

            case UpdatePhase.UpdateAvailable:
                UpdateStatusDot.SetResourceReference(Border.BackgroundProperty, "AccentBrush");
                UpdateStatusDot.Visibility = Visibility.Visible;
                UpdateProgressArc.Visibility = Visibility.Collapsed;
                UpdateBtn.ToolTip = rel is not null
                    ? $"发现新版本 {rel.Version.ToTagString()} — 点击查看与下载"
                    : "发现新版本 — 点击查看";
                break;

            case UpdatePhase.Downloading:
                UpdateStatusDot.Visibility = Visibility.Collapsed;
                UpdateProgressArc.Data = BuildCircularProgressArc(15.0, 15.0, 12.2, svc.DownloadProgress);
                UpdateProgressArc.Visibility = Visibility.Visible;
                UpdateBtn.ToolTip = rel is not null
                    ? $"正在下载 {rel.Version.ToTagString()} ({svc.DownloadProgress:F0}%)"
                    : $"正在下载更新 ({svc.DownloadProgress:F0}%)";
                break;

            default:
                UpdateStatusDot.Visibility = Visibility.Collapsed;
                UpdateProgressArc.Visibility = Visibility.Collapsed;
                UpdateBtn.ToolTip = $"版本与在线更新（当前 v{svc.CurrentVersionText}）";
                break;
        }

        RefreshUpdateButtonVisual(_updateFlyout?.IsOpen == true);
    }

    private void RefreshFeedbackButtonVisual(bool isOpen)
    {
        if (isOpen)
        {
            FeedbackBtn.SetResourceReference(ForegroundProperty, "TintTextBrush");
            FeedbackBtn.SetResourceReference(BackgroundProperty, "TintBgBrush");
        }
        else if (_hasUnreadCrash)
        {
            FeedbackBtn.SetResourceReference(ForegroundProperty, "TextBrush");
            FeedbackBtn.ClearValue(BackgroundProperty);
        }
        else
        {
            FeedbackBtn.SetResourceReference(ForegroundProperty, "MutedBrush");
            FeedbackBtn.ClearValue(BackgroundProperty);
        }
    }

    private void RefreshUpdateButtonVisual(bool isOpen)
    {
        if (isOpen)
        {
            UpdateBtn.SetResourceReference(ForegroundProperty, "TintTextBrush");
            UpdateBtn.SetResourceReference(BackgroundProperty, "TintBgBrush");
        }
        else if (UpdateService.Instance.HasUpdateBadge || UpdateService.Instance.IsDownloading)
        {
            UpdateBtn.SetResourceReference(ForegroundProperty, "TintTextBrush");
            UpdateBtn.ClearValue(BackgroundProperty);
        }
        else
        {
            UpdateBtn.SetResourceReference(ForegroundProperty, "MutedBrush");
            UpdateBtn.ClearValue(BackgroundProperty);
        }
    }

    private static Geometry BuildCircularProgressArc(double cx, double cy, double radius, double percent)
    {
        var clamped = Math.Clamp(percent, 4.0, 99.6);
        var sweepRad = clamped / 100.0 * Math.PI * 2.0;
        const double startRad = -Math.PI / 2.0;
        var endRad = startRad + sweepRad;

        var startPt = new Point(cx + radius * Math.Cos(startRad), cy + radius * Math.Sin(startRad));
        var endPt = new Point(cx + radius * Math.Cos(endRad), cy + radius * Math.Sin(endRad));
        var isLargeArc = sweepRad > Math.PI;

        var geom = new StreamGeometry();
        using (var ctx = geom.Open())
        {
            ctx.BeginFigure(startPt, isFilled: false, isClosed: false);
            ctx.ArcTo(endPt, new Size(radius, radius), 0, isLargeArc, SweepDirection.Clockwise, isStroked: true, isSmoothJoin: true);
        }
        geom.Freeze();
        return geom;
    }

    private void BgActivityBadge_MouseLeftButtonUp(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        if (DataContext is MainViewModel vm)
            vm.ShowFramesPanel = true;
    }

    private void MinBtn_Click(object sender, RoutedEventArgs e)
    {
        if (_hostWindow is not null) _hostWindow.WindowState = WindowState.Minimized;
    }

    private void MaxBtn_Click(object sender, RoutedEventArgs e) => ToggleMaximize();

    private void CloseBtn_Click(object sender, RoutedEventArgs e) => _hostWindow?.Close();
}
