using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using System.Windows.Threading;
using SerialTool.App.Controls;
using SerialTool.App.Services;
using SerialTool.App.ViewModels;
using SerialTool.Backends.Ssh;

namespace SerialTool.App.Views;

/// <summary>终端主视图面板（嵌于单窗 MainWindow 内部原位切换）：
/// 浮起圆角卡片工具栏（已保存会话 / 快速连接 / 保存会话 / 日志·时间戳·导出）
/// + Windows Terminal 风格一体式终端容器（顶部一体标签栏与主体视口同底无缝融合，激活标签带外扩内凹底角）+ 30px 底部状态栏。</summary>
public partial class TerminalViewPanel : UserControl, IDisposable
{
    private const double TabTopRadius = 8.0;
    private const double TabBottomFlareRadius = 6.0;

    private enum SessionKind { Main, Ssh, Telnet, Local, Rtt }

    private sealed class SessionTab
    {
        public required TerminalSession Session { get; init; }
        public required SessionKind Kind { get; init; }
        public required Func<string> InfoProvider { get; init; }
        public required Grid TabRoot { get; init; }
        public required System.Windows.Shapes.Path ActiveShape { get; init; }
        public required Border HoverBg { get; init; }
        public required Border LeftDivider { get; init; }
        public required Border Badge { get; init; }
        public required TextBlock HeaderText { get; init; }
        public required Border RecBadge { get; init; }
        public required Grid ContentRoot { get; init; }
        public LineIcon? LockIcon { get; init; }
        public Button? CloseButton { get; init; }
        public SavedSession? SaveTemplate { get; init; }
        public bool IsHovered { get; set; }
    }

    private readonly MainViewModel _vm;
    private readonly TerminalView _mainView;
    private readonly SavedSessionsStore _saved;
    private readonly List<SessionTab> _tabs = new();

    private SessionTab? _activeTab;
    private Border? _mainOverlay;
    private Border? _mainOverlayIconBox;
    private TextBlock? _mainOverlayHint;

    private bool _disposed;
    private bool _telnetConnecting;
    private UIElement? _popupTarget;
    private long _popupClosedTick;
    private long _savePopupClosedTick;
    private SavedSession? _pendingSaveTemplate;

    private Window? OwnerWindow => Window.GetWindow(this);

    public TerminalViewPanel(MainViewModel vm)
    {
        InitializeComponent();
        _vm = vm;
        _saved = new SavedSessionsStore(System.IO.Path.Combine(AppContext.BaseDirectory, "Config", "terminal_sessions.json"));

        // 主连接固定标签：字节流经 MainViewModel.RawRxTap 旁路，输入回写 SendTerminalBytes
        _mainView = new TerminalView();
        var mainSession = TerminalSession.ForMain(_mainView, "主连接（未连接）");
        var mainTab = AddTab(mainSession, SessionKind.Main, closable: false, BuildMainInfoText);

        _mainView.InputEmitted += bytes => _vm.SendTerminalBytes(bytes);
        _mainView.Resized += (cols, rows) => _vm.NotifyTerminalResized(cols, rows);

        _vm.RawRxTap += OnRawRx;
        _vm.PropertyChanged += OnVmPropertyChanged;
        Appearance.Instance.PropertyChanged += OnAppearanceChanged;

        UpdateMainTitle();
        RefreshSavedCombo();
        ApplyDerivedFontSizes();

        // 开箱即用：主连接未建立时自动开一个本地终端标签（用户可直接输命令，
        // 不必先连串口/TCP/SSH）；用户主动关掉后不重开
        if (!_vm.IsPortOpen)
            StartLocalSession();
        else
            SelectTab(mainTab);

        Loaded += (_, _) =>
        {
            UpdateToolbarAndStatus();
            if (IsVisible)
                Dispatcher.BeginInvoke(FocusActiveView, DispatcherPriority.Input);
        };
        IsVisibleChanged += (_, _) =>
        {
            if (IsVisible)
            {
                UpdateToolbarAndStatus();
                Dispatcher.BeginInvoke(FocusActiveView, DispatcherPriority.Input);
            }
            else
            {
                NewSessPopup.IsOpen = false;
                SaveSessPopup.IsOpen = false;
            }
        };

        UpdateToolbarAndStatus();
    }

    /// <summary>读取线程回调：仅入队（线程安全），UI 泵统一消费。</summary>
    private void OnRawRx(object? sender, byte[] bytes) => _mainView.EnqueueBytes(bytes);

    private void ShowMessage(string text, string caption, MessageBoxImage icon)
    {
        if (OwnerWindow is { } w)
            MessageBox.Show(w, text, caption, MessageBoxButton.OK, icon);
        else
            MessageBox.Show(text, caption, MessageBoxButton.OK, icon);
    }

    // ---------- 标签栏 + 按钮：新建会话浮层菜单 ----------

    private void TabPlusBtn_Click(object sender, RoutedEventArgs e)
        => ToggleNewSessionMenu(TabPlusBtn);

    private void ToggleNewSessionMenu(UIElement anchor)
    {
        if (NewSessPopup.IsOpen && ReferenceEquals(_popupTarget, anchor))
        {
            NewSessPopup.IsOpen = false;
            return;
        }
        // StaysOpen=False 在点击按钮按下瞬间刚收起菜单时，防止 Click 立即重新弹开
        if (ReferenceEquals(_popupTarget, anchor) && Environment.TickCount64 - _popupClosedTick < 180)
            return;

        SaveSessPopup.IsOpen = false;
        _popupTarget = anchor;
        NewSessPopup.PlacementTarget = anchor;
        NewSessPopup.IsOpen = true;
        UiProps.SetIsLive(TabPlusBtn, true);
    }

    private void NewSessPopup_Closed(object? sender, EventArgs e)
    {
        _popupClosedTick = Environment.TickCount64;
        UiProps.SetIsLive(TabPlusBtn, false);
    }

    private void TabsScroll_PreviewMouseWheel(object sender, MouseWheelEventArgs e)
    {
        if (TabsScroll.ScrollableWidth <= 0) return;
        TabsScroll.ScrollToHorizontalOffset(TabsScroll.HorizontalOffset - e.Delta * 0.6);
        e.Handled = true;
    }

    private void TabsScroll_ScrollChanged(object sender, ScrollChangedEventArgs e)
        => RefreshTabPlusDivider();

    private void TermTabBarHost_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        // 为尾部「留白 + 分隔线 + 新建按钮」预留 50px，标签未溢出时紧贴末标签、溢出时按钮钉在右缘
        TabsScroll.MaxWidth = Math.Max(60.0, e.NewSize.Width - 50.0);
        RefreshTabPlusDivider();
    }

    // ---------- 会话日志 / 时间戳 / 导出 ----------

    private TerminalSession? ActiveSession => _activeTab?.Session;

    private void UpdateToolbarAndStatus()
    {
        var tab = _activeTab;
        var s = tab?.Session;

        // 实时日志胶囊开关
        var logging = s is { Logging: true };
        LogToggleBtn.IsEnabled = s is { IsMain: false };
        UiProps.SetIsLive(LogToggleBtn, logging);
        LogToggleBtn.ToolTip = s is null || s.IsMain
            ? "选择一个独立会话标签（SSH / Telnet / 本地 / RTT）后开启实时日志"
            : logging
                ? $"实时记录中 → {s.LogPath}（点击停止）"
                : "开启当前标签的实时日志（接收数据落盘 Logs/terminal/，开启即倾倒当前全部内容含滚回）";

        // 时间戳胶囊开关
        var ts = s is { TimestampsEnabled: true };
        TsToggleBtn.IsEnabled = s is { IsMain: false };
        UiProps.SetIsLive(TsToggleBtn, ts);
        TsToggleBtn.ToolTip = s is null || s.IsMain
            ? "选择一个独立会话标签（SSH / Telnet / 本地 / RTT）后可开启时间戳"
            : ts
                ? "时间戳已开启：每行行首 [HH:mm:ss.fff]（点击关闭）"
                : "开启时间戳：每行行首注入 [HH:mm:ss.fff]（显示/日志/导出一致）";

        ExportBtn.IsEnabled = s is not null;

        var saveTpl = ResolveActiveSaveTemplate();
        SaveCurrentBtn.IsEnabled = saveTpl is not null;
        SaveCurrentBtn.ToolTip = saveTpl is not null
            ? "将当前活动会话保存到已保存列表（便于下次一键快速连接，凭据不落盘）"
            : "请切换到独立终端会话（SSH / Telnet / 本地终端 / RTT），或在调试视图配置 SSH 主连接后再保存";

        // 刷新所有标签上的 REC 红色徽章
        foreach (var item in _tabs)
            item.RecBadge.Visibility = item.Session.Logging ? Visibility.Visible : Visibility.Collapsed;

        // 底部状态栏
        if (tab is null || s is null)
        {
            StatusLedGlow.Visibility = Visibility.Collapsed;
            StatusLedDot.SetResourceReference(Shape.FillProperty, "MutedBrush");
            StatusLedDot.Opacity = 0.42;
            StatusConnText.Text = "无活动会话";
            StatusSizeText.Text = "—";
            StatusLogText.Text = "关";
            StatusLogText.ToolTip = null;
            return;
        }

        var live = s.IsMain
            ? _vm.IsPortOpen
            : !s.IsDisconnected && s.Backend is { IsOpen: true } && string.IsNullOrEmpty(s.Status);

        StatusLedGlow.Visibility = live ? Visibility.Visible : Visibility.Collapsed;
        StatusLedDot.SetResourceReference(Shape.FillProperty, live ? "OkBrush" : "MutedBrush");
        StatusLedDot.Opacity = live ? 1.0 : 0.42;

        var desc = tab.InfoProvider();
        StatusConnText.Text = string.IsNullOrEmpty(s.Status) ? desc : $"{desc} · {s.Status}";
        StatusSizeText.Text = $"{s.View.Terminal.Cols}×{s.View.Terminal.Rows}";

        if (s.Logging && !string.IsNullOrEmpty(s.LogPath))
        {
            StatusLogText.Text = FormatRelativeLogPath(s.LogPath);
            StatusLogText.ToolTip = s.LogPath;
        }
        else
        {
            StatusLogText.Text = "关";
            StatusLogText.ToolTip = null;
        }
    }

    private static string FormatRelativeLogPath(string fullPath)
    {
        var baseDir = AppContext.BaseDirectory;
        if (fullPath.StartsWith(baseDir, StringComparison.OrdinalIgnoreCase))
            return fullPath[baseDir.Length..].TrimStart('\\', '/');
        return System.IO.Path.GetFileName(fullPath);
    }

    private void TsToggle_Click(object sender, RoutedEventArgs e)
    {
        var s = ActiveSession;
        if (s is null || s.IsMain) return;
        s.TimestampsEnabled = !s.TimestampsEnabled;
        AppLog.Info($"终端会话时间戳{(s.TimestampsEnabled ? "开启" : "关闭")}：{s.Title}");
        UpdateToolbarAndStatus();
    }

    private void LogToggle_Click(object sender, RoutedEventArgs e)
    {
        var s = ActiveSession;
        if (s is null || s.IsMain) return;
        if (s.Logging)
        {
            var path = s.LogPath;
            s.StopLogging();
            AppLog.Info($"终端会话日志停止：{s.Title}（{path}）");
        }
        else
        {
            var safe = string.Join("_", s.Title.Split(System.IO.Path.GetInvalidFileNameChars())).Trim();
            if (string.IsNullOrEmpty(safe)) safe = "session";
            var path = System.IO.Path.Combine(AppContext.BaseDirectory, "Logs", "terminal",
                $"{safe}_{DateTime.Now:yyyyMMdd_HHmmss}.log");
            try
            {
                s.StartLogging(path);
                AppLog.Info($"终端会话日志开启：{s.Title} → {path}");
            }
            catch (Exception ex)
            {
                AppLog.Warn($"终端会话日志开启失败：{s.Title}", ex);
                ShowMessage($"无法开启实时日志：{ex.Message}", "实时日志", MessageBoxImage.Warning);
            }
        }
        UpdateToolbarAndStatus();
    }

    private void ExportActive_Click(object sender, RoutedEventArgs e)
    {
        var s = ActiveSession;
        if (s is null) return;
        var safeName = string.Join("_",
            s.Title.Split(System.IO.Path.GetInvalidFileNameChars(), StringSplitOptions.RemoveEmptyEntries));
        if (string.IsNullOrEmpty(safeName)) safeName = "terminal";

        var dlg = new Microsoft.Win32.SaveFileDialog
        {
            Title = $"导出终端内容（含滚回）——{s.Title}",
            Filter = "文本文件 (*.txt)|*.txt|所有文件 (*.*)|*.*",
            FileName = $"{safeName}_{DateTime.Now:yyyyMMdd_HHmmss}.txt",
        };
        var ok = OwnerWindow is { } owner ? dlg.ShowDialog(owner) : dlg.ShowDialog();
        if (ok != true) return;
        try
        {
            File.WriteAllText(dlg.FileName, s.View.ExportAllText());
            AppLog.Info($"终端内容导出：{s.Title} → {dlg.FileName}（{System.IO.Path.GetFileName(dlg.FileName)}）");
        }
        catch (Exception ex)
        {
            ShowMessage($"导出失败：{ex.Message}", "导出终端内容", MessageBoxImage.Warning);
        }
    }

    // ---------- 主连接状态同步 ----------

    private void OnVmPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(MainViewModel.IsPortOpen))
        {
            if (_mainOverlay is not null)
                _mainOverlay.Visibility = _vm.IsPortOpen ? Visibility.Collapsed : Visibility.Visible;
            if (_vm.IsPortOpen && IsVisible && _activeTab?.Session.IsMain == true)
                FocusActiveView();
        }

        if (e.PropertyName is nameof(MainViewModel.IsPortOpen)
            or nameof(MainViewModel.ConnTypeIndex)
            or nameof(MainViewModel.BaudRate)
            or nameof(MainViewModel.BaudText)
            or nameof(MainViewModel.SelectedDataBits)
            or nameof(MainViewModel.SelectedParityIndex)
            or nameof(MainViewModel.SelectedStopBitsIndex)
            or nameof(MainViewModel.TcpHost)
            or nameof(MainViewModel.TcpPort)
            or nameof(MainViewModel.SshHost)
            or nameof(MainViewModel.SshPort)
            or nameof(MainViewModel.SshUser)
            or nameof(MainViewModel.SshAuthIndex)
            or nameof(MainViewModel.SshKeyPath)
            or nameof(MainViewModel.SelectedDevice))
        {
            UpdateMainTitle();
            UpdateToolbarAndStatus();
        }
    }

    private void UpdateMainTitle()
    {
        var tab = _tabs.Find(t => t.Session.IsMain);
        if (tab is null) return;

        var title = _vm.IsPortOpen
            ? _vm.ConnTypeIndex switch
            {
                0 => $"主连接 · {_vm.SelectedDevice?.Id}",
                1 => $"主连接 · TCP {_vm.TcpHost}:{_vm.TcpPort}",
                _ => $"主连接 · SSH {_vm.SshUser}@{_vm.SshHost}:{_vm.SshPort}",
            }
            : "主连接（未连接）";

        tab.Session.Title = title;
        tab.HeaderText.Text = title;
    }

    private string BuildMainInfoText()
    {
        if (!_vm.IsPortOpen)
            return "主连接未打开（来自调试视图）";

        return _vm.ConnTypeIndex switch
        {
            0 => FormatSerialMainInfo(),
            1 => $"TCP {_vm.TcpHost.Trim()}:{_vm.TcpPort}（来自调试视图）",
            _ => $"SSH {_vm.SshUser.Trim()}@{_vm.SshHost.Trim()}:{_vm.SshPort}（来自调试视图）",
        };
    }

    private string FormatSerialMainInfo()
    {
        var parity = _vm.SelectedParityIndex switch { 1 => "E", 2 => "O", 3 => "M", 4 => "S", _ => "N" };
        var stop = _vm.SelectedStopBitsIndex switch { 1 => "1.5", 2 => "2", _ => "1" };
        var port = _vm.SelectedDevice?.Id ?? "串口";
        return $"{port} · {_vm.BaudText.Trim()} {_vm.SelectedDataBits}{parity}{stop}（来自调试视图）";
    }

    // ---------- 会话标签构建与切换 ----------

    private SessionTab AddTab(
        TerminalSession session,
        SessionKind kind,
        bool closable,
        Func<string> infoProvider,
        SavedSession? saveTemplate = null)
    {
        var (badgeText, badgeBrushKey) = GetBadgeInfo(kind);

        var badgeTextBlock = new TextBlock
        {
            Text = badgeText,
            FontSize = 10,
            FontWeight = FontWeights.Bold,
            VerticalAlignment = VerticalAlignment.Center,
        };
        badgeTextBlock.SetResourceReference(TextBlock.ForegroundProperty, "AccentFgBrush");

        var badge = new Border
        {
            CornerRadius = new CornerRadius(5),
            Padding = new Thickness(5, 1, 5, 1),
            VerticalAlignment = VerticalAlignment.Center,
            Child = badgeTextBlock,
            SnapsToDevicePixels = true,
        };
        badge.SetResourceReference(Border.BackgroundProperty, badgeBrushKey);

        var headText = new TextBlock
        {
            Text = session.Title,
            MaxWidth = 172,
            TextTrimming = TextTrimming.CharacterEllipsis,
            FontWeight = FontWeights.Normal,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(7, 0, 6, 0),
        };

        var recText = new TextBlock
        {
            Text = "REC",
            FontSize = 10,
            FontWeight = FontWeights.Bold,
            VerticalAlignment = VerticalAlignment.Center,
        };
        recText.SetResourceReference(TextBlock.ForegroundProperty, "DangerBrush");

        var recBadge = new Border
        {
            CornerRadius = new CornerRadius(5),
            Padding = new Thickness(5, 1, 5, 1),
            Margin = new Thickness(0, 0, 5, 0),
            VerticalAlignment = VerticalAlignment.Center,
            Visibility = Visibility.Collapsed,
            Child = recText,
            SnapsToDevicePixels = true,
        };
        recBadge.SetResourceReference(Border.BackgroundProperty, "DangerBgBrush");

        var headerGrid = new Grid
        {
            Margin = new Thickness(11, 5, 7, 6),
            VerticalAlignment = VerticalAlignment.Center,
        };
        headerGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        headerGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        headerGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        headerGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        Grid.SetColumn(badge, 0);
        Grid.SetColumn(headText, 1);
        Grid.SetColumn(recBadge, 2);
        headerGrid.Children.Add(badge);
        headerGrid.Children.Add(headText);
        headerGrid.Children.Add(recBadge);

        LineIcon? lockIcon = null;
        Button? closeButton = null;

        if (closable)
        {
            closeButton = new Button
            {
                Style = (Style)FindResource("TabCloseButtonStyle"),
                VerticalAlignment = VerticalAlignment.Center,
                ToolTip = "关闭并断开该会话",
            };
            closeButton.Click += (_, e) =>
            {
                e.Handled = true;
                CloseTab(session);
            };
            Grid.SetColumn(closeButton, 3);
            headerGrid.Children.Add(closeButton);
        }
        else
        {
            lockIcon = new LineIcon
            {
                Data = (Geometry)FindResource("IcoLock"),
                Size = 11.5,
                StrokeThickness = 1.7,
                Opacity = 0.65,
            };
            var lockWrap = new Border
            {
                Background = Brushes.Transparent,
                Width = 20,
                Height = 22,
                VerticalAlignment = VerticalAlignment.Center,
                ToolTip = "主连接请回「调试」视图断开",
                Child = lockIcon,
            };
            Grid.SetColumn(lockWrap, 3);
            headerGrid.Children.Add(lockWrap);
        }

        // 激活态单闭合路径（顶 8px 圆角 + 底左右 6px 外扩内凹弧 + 底缘下延 1px 与视口零缝合一）；
        // 置于零度量 Canvas 内以免旧路径宽度反向钳制标签缩小
        var activeShape = new System.Windows.Shapes.Path
        {
            Stretch = Stretch.None,
            IsHitTestVisible = false,
            SnapsToDevicePixels = false,
            Visibility = Visibility.Collapsed,
        };
        activeShape.SetResourceReference(System.Windows.Shapes.Path.FillProperty, "TermBgBrush");
        Canvas.SetLeft(activeShape, -TabBottomFlareRadius);
        Canvas.SetTop(activeShape, 0);
        var activeShapeHost = new Canvas
        {
            IsHitTestVisible = false,
            ClipToBounds = false,
        };
        activeShapeHost.Children.Add(activeShape);

        // 非激活态悬停高亮块（Windows 11 Terminal 柔和浮起圆角芯片，与相邻激活标签内凹脚零碰撞）
        var hoverBg = new Border
        {
            CornerRadius = new CornerRadius(6),
            Margin = new Thickness(3, 3, 3, 5),
            IsHitTestVisible = false,
            SnapsToDevicePixels = true,
            Visibility = Visibility.Collapsed,
        };
        hoverBg.SetResourceReference(Border.BackgroundProperty, "TermTabHoverBrush");

        // 相邻非激活标签左侧竖向细分隔线（遇激活或悬停标签自动隐去）
        var leftDivider = new Border
        {
            Width = 1,
            Height = 15,
            CornerRadius = new CornerRadius(0.5),
            HorizontalAlignment = HorizontalAlignment.Left,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(0, 0, 0, 1),
            IsHitTestVisible = false,
            SnapsToDevicePixels = true,
            Visibility = Visibility.Collapsed,
        };
        leftDivider.SetResourceReference(Border.BackgroundProperty, "TermTabDividerBrush");

        var tabRoot = new Grid
        {
            MinWidth = 120,
            MinHeight = 33,
            VerticalAlignment = VerticalAlignment.Bottom,
            Background = Brushes.Transparent,
            Cursor = Cursors.Hand,
        };
        tabRoot.Children.Add(activeShapeHost);
        tabRoot.Children.Add(hoverBg);
        tabRoot.Children.Add(leftDivider);
        tabRoot.Children.Add(headerGrid);
        tabRoot.SizeChanged += (_, e) => activeShape.Data = BuildActiveTabGeometry(e.NewSize.Width, e.NewSize.Height);

        // 终端画布 + 右缘叠加现代细滚动条（四周留足内边距避免贴近顶接缝与底 12px 圆角）
        var view = session.View;
        view.Margin = new Thickness(10, 8, 12, 8);

        var bar = new ScrollBar
        {
            Orientation = Orientation.Vertical,
            Width = 8,
            HorizontalAlignment = HorizontalAlignment.Right,
            Margin = new Thickness(0, 6, 2, 6),
            Minimum = 0,
            Maximum = 0,
            ViewportSize = 1,
            Visibility = Visibility.Collapsed,
        };
        Panel.SetZIndex(bar, 2);
        bar.Scroll += (_, e) => view.ScrollViewport((int)e.NewValue);

        void SyncScrollBar()
        {
            if (_disposed) return;
            var max = view.MaxViewportY;
            if (view.IsAltBuffer || max <= 0)
            {
                bar.Visibility = Visibility.Collapsed;
                return;
            }
            bar.Visibility = Visibility.Visible;
            if (Math.Abs(bar.Maximum - max) > 0.5) bar.Maximum = max;
            bar.ViewportSize = Math.Max(1, view.ViewportRows);
            if (Math.Abs(bar.Value - view.ViewportY) > 0.5) bar.Value = view.ViewportY;
        }

        view.ViewportChanged += SyncScrollBar;
        view.Resized += (cols, rows) =>
        {
            if (_disposed) return;
            SyncScrollBar();
            if (ReferenceEquals(_activeTab?.Session, session))
                StatusSizeText.Text = $"{cols}×{rows}";
        };

        session.StatusChanged += () =>
        {
            if (!_disposed)
                Dispatcher.BeginInvoke(UpdateToolbarAndStatus);
        };

        var contentRoot = new Grid
        {
            Visibility = Visibility.Collapsed,
            Background = Brushes.Transparent,
        };
        contentRoot.Children.Add(view);
        contentRoot.Children.Add(bar);

        if (session.IsMain)
            contentRoot.Children.Add(BuildMainOverlay());

        var tab = new SessionTab
        {
            Session = session,
            Kind = kind,
            InfoProvider = infoProvider,
            TabRoot = tabRoot,
            ActiveShape = activeShape,
            HoverBg = hoverBg,
            LeftDivider = leftDivider,
            Badge = badge,
            HeaderText = headText,
            RecBadge = recBadge,
            ContentRoot = contentRoot,
            LockIcon = lockIcon,
            CloseButton = closeButton,
            SaveTemplate = saveTemplate,
        };

        tabRoot.MouseLeftButtonDown += (_, e) =>
        {
            e.Handled = true;
            SelectTab(tab);
        };
        if (closable)
        {
            tabRoot.MouseDown += (_, e) =>
            {
                if (e.ChangedButton == MouseButton.Middle)
                {
                    e.Handled = true;
                    CloseTab(session);
                }
            };
        }
        tabRoot.MouseEnter += (_, _) => { tab.IsHovered = true; RefreshAllTabVisuals(); };
        tabRoot.MouseLeave += (_, _) => { tab.IsHovered = false; RefreshAllTabVisuals(); };

        _tabs.Add(tab);
        TabStrip.Children.Add(tabRoot);
        TermViewsHost.Children.Add(contentRoot);
        RefreshAllTabVisuals();

        return tab;
    }

    private Border BuildMainOverlay()
    {
        var bg = TerminalView.ThemeBackground;
        var fg = TerminalView.ThemeForeground;

        var plugIcon = new LineIcon
        {
            Data = (Geometry)FindResource("IcoPlug"),
            Size = 28,
            StrokeThickness = 1.6,
        };
        plugIcon.SetResourceReference(Control.ForegroundProperty, "TermMutedBrush");

        var iconBox = new Border
        {
            Width = 54,
            Height = 54,
            CornerRadius = new CornerRadius(16),
            Background = CreateFrozenBrush(Color.FromArgb(22, fg.R, fg.G, fg.B)),
            Margin = new Thickness(0, 0, 0, 12),
            HorizontalAlignment = HorizontalAlignment.Center,
            SnapsToDevicePixels = true,
            Child = plugIcon,
        };

        var title = new TextBlock
        {
            Text = "主连接未打开",
            FontSize = 15,
            FontWeight = FontWeights.Bold,
            HorizontalAlignment = HorizontalAlignment.Center,
        };
        title.SetResourceReference(TextBlock.ForegroundProperty, "TermTextBrush");

        var hint = new TextBlock
        {
            Text = "在「调试」左侧「连接」打开串口 / TCP / SSH 后，字节流将以终端方式在此渲染；\n键盘输入直接发往对端。",
            FontSize = Math.Max(10.0, Appearance.Instance.EffectiveFontSize - 1.0),
            LineHeight = 19,
            Margin = new Thickness(16, 7, 16, 16),
            TextWrapping = TextWrapping.Wrap,
            TextAlignment = TextAlignment.Center,
            MaxWidth = 420,
        };
        hint.SetResourceReference(TextBlock.ForegroundProperty, "TermMutedBrush");

        var gotoBtn = new Button
        {
            Style = (Style)FindResource("PrimaryButton"),
            Content = "前往调试",
            Height = 32,
            Padding = new Thickness(18, 0, 18, 0),
            HorizontalAlignment = HorizontalAlignment.Center,
        };
        UiProps.SetCornerRadius(gotoBtn, new CornerRadius(16));
        gotoBtn.Click += (_, _) => WindowCoordinator.Instance.NavigateTo(AppWindowKind.Debug);

        var stack = new StackPanel
        {
            VerticalAlignment = VerticalAlignment.Center,
            HorizontalAlignment = HorizontalAlignment.Center,
        };
        stack.Children.Add(iconBox);
        stack.Children.Add(title);
        stack.Children.Add(hint);
        stack.Children.Add(gotoBtn);

        var overlay = new Border
        {
            Background = CreateFrozenBrush(Color.FromArgb(228, bg.R, bg.G, bg.B)),
            IsHitTestVisible = true,
            Visibility = _vm.IsPortOpen ? Visibility.Collapsed : Visibility.Visible,
            Child = stack,
        };
        Panel.SetZIndex(overlay, 5);

        _mainOverlay = overlay;
        _mainOverlayIconBox = iconBox;
        _mainOverlayHint = hint;
        return overlay;
    }

    private static (string text, string brushKey) GetBadgeInfo(SessionKind kind) => kind switch
    {
        SessionKind.Main => ("MAIN", "MutedBrush"),
        SessionKind.Ssh => ("SSH", "OkBrush"),
        SessionKind.Telnet => ("TELNET", "WarnBrush"),
        SessionKind.Local => ("PS", "AccentBrush"),
        SessionKind.Rtt => ("RTT", "CmdBrush"),
        _ => ("TERM", "MutedBrush"),
    };

    private void SelectTab(SessionTab tab)
    {
        if (ReferenceEquals(_activeTab, tab))
        {
            FocusActiveView();
            return;
        }

        var prev = _activeTab;
        _activeTab = tab;

        if (prev is not null)
            prev.ContentRoot.Visibility = Visibility.Collapsed;

        tab.ContentRoot.Visibility = Visibility.Visible;
        RefreshAllTabVisuals();
        BringTabIntoView(tab);

        FocusActiveView();
        UpdateToolbarAndStatus();
    }

    private void BringTabIntoView(SessionTab tab)
    {
        var w = tab.TabRoot.ActualWidth;
        var h = tab.TabRoot.ActualHeight;
        if (w > 0 && h > 0)
        {
            if (_tabs.Count > 0 && ReferenceEquals(tab, _tabs[^1]) && TabsScroll.ScrollableWidth > 0)
            {
                // 末标签激活时滚到最右端，完整保留尾部 8px 留白与右侧内凹底角
                TabsScroll.ScrollToRightEnd();
                return;
            }

            tab.TabRoot.BringIntoView(new Rect(
                -TabBottomFlareRadius - 4,
                0,
                w + (TabBottomFlareRadius + 4) * 2,
                h));
        }
        else
        {
            // 新建标签首次尚未完成布局，延后到布局完成再滚动以完整露出左右内凹底角
            Dispatcher.BeginInvoke(() =>
            {
                if (!_disposed && ReferenceEquals(_activeTab, tab))
                    BringTabIntoView(tab);
            }, DispatcherPriority.Loaded);
        }
    }

    private void RefreshAllTabVisuals()
    {
        for (int i = 0; i < _tabs.Count; i++)
        {
            var tab = _tabs[i];
            var active = ReferenceEquals(tab, _activeTab);
            var hovered = !active && tab.IsHovered;

            Panel.SetZIndex(tab.TabRoot, active ? 10 : hovered ? 3 : 1);
            tab.ActiveShape.Visibility = active ? Visibility.Visible : Visibility.Collapsed;
            tab.HoverBg.Visibility = hovered ? Visibility.Visible : Visibility.Collapsed;
            tab.Badge.Opacity = (active || hovered) ? 1.0 : 0.78;

            var fgKey = (active || hovered) ? "TermTextBrush" : "TermTabMutedBrush";
            tab.HeaderText.FontWeight = active ? FontWeights.SemiBold : FontWeights.Normal;
            tab.HeaderText.SetResourceReference(TextBlock.ForegroundProperty, fgKey);
            tab.LockIcon?.SetResourceReference(Control.ForegroundProperty, active ? "TermMutedBrush" : fgKey);
            tab.CloseButton?.SetResourceReference(Control.ForegroundProperty, fgKey);

            // 左侧分隔线：首标签不显示；当前或前一个标签处于激活/悬停态时隐去
            var hideLeftDivider = i == 0
                || active
                || hovered
                || ReferenceEquals(_tabs[i - 1], _activeTab)
                || _tabs[i - 1].IsHovered;
            tab.LeftDivider.Visibility = hideLeftDivider ? Visibility.Collapsed : Visibility.Visible;
        }

        RefreshTabPlusDivider();
    }

    private void RefreshTabPlusDivider()
    {
        if (_tabs.Count == 0)
        {
            TabPlusDivider.Visibility = Visibility.Collapsed;
            return;
        }

        var last = _tabs[^1];
        var lastHighlight = ReferenceEquals(last, _activeTab) || last.IsHovered;
        if (TabsScroll.ScrollableWidth > 1.0)
        {
            var atRightEnd = TabsScroll.HorizontalOffset >= TabsScroll.ScrollableWidth - 2.0;
            TabPlusDivider.Visibility = (atRightEnd && lastHighlight)
                ? Visibility.Collapsed
                : Visibility.Visible;
            return;
        }

        TabPlusDivider.Visibility = lastHighlight ? Visibility.Collapsed : Visibility.Visible;
    }

    /// <summary>生成 Windows Terminal 风格激活标签单闭合轮廓：顶 8px 圆角 + 底左右 6px 外扩内凹弧 + 底缘下延 1px 密封接缝。</summary>
    private static StreamGeometry BuildActiveTabGeometry(double width, double height)
    {
        var geo = new StreamGeometry();
        if (width <= 2 || height <= 4)
        {
            geo.Freeze();
            return geo;
        }

        var rb = TabBottomFlareRadius;
        var seamY = Math.Max(2.0, height - 1.0);
        var rt = Math.Min(TabTopRadius, Math.Min(width / 2.0, seamY / 2.0));
        var flareR = Math.Min(rb, Math.Max(0.0, seamY - rt));
        var xL = rb;
        var xR = rb + width;

        using (var ctx = geo.Open())
        {
            ctx.BeginFigure(new Point(0, height), isFilled: true, isClosed: true);
            ctx.LineTo(new Point(0, seamY), isStroked: false, isSmoothJoin: false);

            if (flareR > 0.1)
            {
                if (flareR < rb)
                    ctx.LineTo(new Point(rb - flareR, seamY), isStroked: false, isSmoothJoin: false);
                ctx.ArcTo(new Point(xL, seamY - flareR), new Size(flareR, flareR), 0,
                    isLargeArc: false, SweepDirection.Counterclockwise, isStroked: false, isSmoothJoin: false);
            }
            else
            {
                ctx.LineTo(new Point(xL, seamY), isStroked: false, isSmoothJoin: false);
            }

            ctx.LineTo(new Point(xL, rt), isStroked: false, isSmoothJoin: false);
            ctx.ArcTo(new Point(xL + rt, 0), new Size(rt, rt), 0,
                isLargeArc: false, SweepDirection.Clockwise, isStroked: false, isSmoothJoin: false);

            ctx.LineTo(new Point(xR - rt, 0), isStroked: false, isSmoothJoin: false);
            ctx.ArcTo(new Point(xR, rt), new Size(rt, rt), 0,
                isLargeArc: false, SweepDirection.Clockwise, isStroked: false, isSmoothJoin: false);

            ctx.LineTo(new Point(xR, seamY - flareR), isStroked: false, isSmoothJoin: false);
            if (flareR > 0.1)
            {
                ctx.ArcTo(new Point(xR + flareR, seamY), new Size(flareR, flareR), 0,
                    isLargeArc: false, SweepDirection.Counterclockwise, isStroked: false, isSmoothJoin: false);
                if (flareR < rb)
                    ctx.LineTo(new Point(xR + rb, seamY), isStroked: false, isSmoothJoin: false);
            }
            else
            {
                ctx.LineTo(new Point(xR + rb, seamY), isStroked: false, isSmoothJoin: false);
            }

            ctx.LineTo(new Point(xR + rb, height), isStroked: false, isSmoothJoin: false);
        }

        geo.Freeze();
        return geo;
    }

    private void TermWindowInner_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        var w = e.NewSize.Width;
        var h = e.NewSize.Height;
        if (w <= 0 || h <= 0) return;

        // 与 TermWindowCard 外框 CornerRadius="12" 精确贴合（扣除 1px 边框取 11px 内圆角），同步裁切顶标签条与底视口四角
        var r = Math.Min(11.0, Math.Min(w / 2.0, h / 2.0));
        var geo = new RectangleGeometry(new Rect(0, 0, w, h), r, r);
        geo.Freeze();
        TermWindowInner.Clip = geo;
    }

    public void FocusActiveView()
    {
        if (_disposed || !IsVisible || _activeTab is null) return;
        if (_activeTab.Session.IsMain && !_vm.IsPortOpen) return;
        _activeTab.Session.View.Focus();
    }

    // ---------- 外观实时换肤联动 ----------

    private void OnAppearanceChanged(object? sender, PropertyChangedEventArgs e)
    {
        switch (e.PropertyName)
        {
            case nameof(Appearance.UiFontFamily):
            case nameof(Appearance.UiFontSize):
            {
                var (family, size) = TerminalView.ResolveFont();
                foreach (var t in _tabs)
                    t.Session.View.SetFont(family, size);
                ApplyDerivedFontSizes();
                break;
            }
            case nameof(Appearance.TermContentBgHex):
            {
                var bg = TerminalView.ThemeBackground;
                foreach (var t in _tabs)
                    t.Session.View.SetContentBackground(bg);
                if (_mainOverlay is not null)
                    _mainOverlay.Background = CreateFrozenBrush(Color.FromArgb(228, bg.R, bg.G, bg.B));
                break;
            }
            case nameof(Appearance.TermTextHex):
            {
                var fg = TerminalView.ThemeForeground;
                foreach (var t in _tabs)
                    t.Session.View.SetContentForeground(fg);
                if (_mainOverlayIconBox is not null)
                    _mainOverlayIconBox.Background = CreateFrozenBrush(Color.FromArgb(22, fg.R, fg.G, fg.B));
                break;
            }
            case nameof(Appearance.TermMutedHex):
            {
                var muted = TerminalView.ThemeMuted;
                foreach (var t in _tabs)
                    t.Session.View.SetContentMuted(muted);
                break;
            }
            case nameof(Appearance.SelectedHex):
            {
                foreach (var t in _tabs)
                    t.Session.View.InvalidateVisual();
                break;
            }
        }
    }

    private void ApplyDerivedFontSizes()
    {
        var subSize = Math.Max(10.0, Appearance.Instance.EffectiveFontSize - 1.0);
        TextElement.SetFontSize(StatusBarGrid, subSize);
        if (_mainOverlayHint is not null)
            _mainOverlayHint.FontSize = subSize;
    }

    private static SolidColorBrush CreateFrozenBrush(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }

    // ---------- 独立会话创建（SSH / Telnet / 本地 / RTT） ----------

    private void NewSsh_Click(object sender, RoutedEventArgs e)
    {
        NewSessPopup.IsOpen = false;
        OpenSshDialog(prefill: null);
    }

    private void NewTelnet_Click(object sender, RoutedEventArgs e)
    {
        NewSessPopup.IsOpen = false;
        OpenTelnetDialog(prefill: null);
    }

    private void NewLocal_Click(object sender, RoutedEventArgs e)
    {
        NewSessPopup.IsOpen = false;
        StartLocalSession();
    }

    private void NewRtt_Click(object sender, RoutedEventArgs e)
    {
        NewSessPopup.IsOpen = false;
        OpenRttDialog(prefill: null);
    }

    /// <summary>新建本地终端会话（ConPTY 承载 pwsh → powershell 探测兜底，或按已保存命令行拉起）。</summary>
    private void StartLocalSession(string? customTitle = null, string? commandLine = null)
    {
        var view = new TerminalView();
        ConPtySession con;
        var title = "本地终端";
        try
        {
            var cmd = string.IsNullOrWhiteSpace(commandLine) ? null : commandLine.Trim();
            con = cmd is not null
                ? new ConPtySession(cmd, view.Terminal.Cols, view.Terminal.Rows)
                : new ConPtySession(view.Terminal.Cols, view.Terminal.Rows);
            title = !string.IsNullOrWhiteSpace(customTitle)
                ? customTitle.Trim()
                : con.CommandLine.StartsWith("pwsh", StringComparison.OrdinalIgnoreCase) ? "PowerShell"
                : con.CommandLine.StartsWith("powershell", StringComparison.OrdinalIgnoreCase) ? "PowerShell 5"
                : "cmd";
        }
        catch (Exception ex)
        {
            AppLog.Warn("本地终端启动失败", ex);
            view.Dispose();
            ShowMessage($"本地终端启动失败：{ex.Message}", "终端", MessageBoxImage.Warning);
            return;
        }
        AppLog.Info($"本地终端会话开启：{con.CommandLine}");
        var session = TerminalSession.Local(con, view, title);
        var cmdDesc = $"本地 ConPTY · {con.CommandLine}";
        var saveTpl = new SavedSession(title, "local", con.CommandLine, 0, "", 0, "");
        var tab = AddTab(session, SessionKind.Local, closable: true, () => cmdDesc, saveTpl);
        SelectTab(tab);
    }

    private SavedSession? ResolveActiveSaveTemplate()
    {
        if (_activeTab?.SaveTemplate is { } tpl)
            return tpl;

        // 主连接标签若当前在调试视图配置了有效 SSH 目标，也支持一键保存（凭据绝不落盘）
        if (_activeTab?.Session.IsMain == true && _vm.IsSsh && !string.IsNullOrWhiteSpace(_vm.SshHost))
        {
            var host = _vm.SshHost.Trim();
            var user = string.IsNullOrWhiteSpace(_vm.SshUser) ? "root" : _vm.SshUser.Trim();
            var port = _vm.SshPort is > 0 and <= 65535 ? _vm.SshPort : 22;
            var authIndex = _vm.SshAuthIndex == 1 ? 1 : 0;
            var keyPath = authIndex == 1 ? (_vm.SshKeyPath ?? "").Trim() : "";
            return new SavedSession($"{user}@{host}", "ssh", host, port, user, authIndex, keyPath);
        }

        return null;
    }

    private static (string badge, string brushKey, string desc) FormatSavedSessionMeta(SavedSession s) => s.Kind switch
    {
        "ssh" => ("SSH", "OkBrush", $"{s.User}@{s.Host}:{s.Port} · {(s.AuthIndex == 1 ? "私钥" : "密码")}"),
        "telnet" => ("TELNET", "WarnBrush", $"{s.Host}:{s.Port}"),
        "rtt" => ("RTT", "CmdBrush", $"{s.Host} · {(s.AuthIndex == 1 ? "JTAG" : "SWD")} {s.Port}kHz · ch{s.User}"),
        "local" => ("PS", "AccentBrush", s.Host),
        _ => ("TERM", "MutedBrush", s.Host),
    };

    private void SaveCurrentBtn_Click(object sender, RoutedEventArgs e)
    {
        if (SaveSessPopup.IsOpen)
        {
            SaveSessPopup.IsOpen = false;
            return;
        }
        if (Environment.TickCount64 - _savePopupClosedTick < 180)
            return;

        var tpl = ResolveActiveSaveTemplate();
        if (tpl is null) return;

        NewSessPopup.IsOpen = false;
        _pendingSaveTemplate = tpl;

        var (badge, brushKey, desc) = FormatSavedSessionMeta(tpl);
        SaveSessKindText.Text = badge;
        SaveSessKindBadge.SetResourceReference(Border.BackgroundProperty, brushKey);
        SaveSessDescText.Text = desc;
        SaveSessNameBox.Text = tpl.Name;

        SaveSessPopup.PlacementTarget = SaveCurrentBtn;
        SaveSessPopup.IsOpen = true;
        Dispatcher.BeginInvoke(() =>
        {
            SaveSessNameBox.Focus();
            SaveSessNameBox.SelectAll();
        }, DispatcherPriority.Input);
    }

    private void SaveSessPopup_Closed(object? sender, EventArgs e)
    {
        _savePopupClosedTick = Environment.TickCount64;
        _pendingSaveTemplate = null;
    }

    private void CancelSaveSession_Click(object sender, RoutedEventArgs e)
        => SaveSessPopup.IsOpen = false;

    private void ConfirmSaveSession_Click(object sender, RoutedEventArgs e)
        => ConfirmSaveSession();

    private void SaveSessNameBox_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter)
        {
            e.Handled = true;
            ConfirmSaveSession();
        }
        else if (e.Key == Key.Escape)
        {
            e.Handled = true;
            SaveSessPopup.IsOpen = false;
        }
    }

    private void ConfirmSaveSession()
    {
        var tpl = _pendingSaveTemplate ?? ResolveActiveSaveTemplate();
        if (tpl is null)
        {
            SaveSessPopup.IsOpen = false;
            return;
        }

        var name = SaveSessNameBox.Text.Trim();
        if (string.IsNullOrEmpty(name))
        {
            SaveSessNameBox.Focus();
            return;
        }

        var toSave = tpl with { Name = name };
        _saved.AddOrUpdate(toSave);
        AppLog.Info($"终端会话已保存：{toSave.Name}（{toSave.Kind} · {toSave.Host}）");
        RefreshSavedCombo(selectName: toSave.Name);
        SaveSessPopup.IsOpen = false;
    }

    private void ConnectSaved_Click(object sender, RoutedEventArgs e)
    {
        if (SavedCombo.SelectedItem is not SavedSession s)
        {
            ShowMessage("请先在左侧下拉选择一个已保存的会话", "终端", MessageBoxImage.Information);
            return;
        }
        if (s.Kind == "local")
            StartLocalSession(customTitle: s.Name, commandLine: s.Host);
        else if (s.Kind == "telnet")
            OpenTelnetDialog(s);
        else if (s.Kind == "rtt")
            OpenRttDialog(s);
        else
            OpenSshDialog(s);
    }

    private void DeleteSaved_Click(object sender, RoutedEventArgs e)
    {
        if (SavedCombo.SelectedItem is SavedSession s && _saved.Remove(s.Name))
            RefreshSavedCombo();
    }

    private void SavedCombo_SelectionChanged(object sender, SelectionChangedEventArgs e)
        => SyncSavedSessionControls();

    private void SyncSavedSessionControls()
    {
        var hasSelection = SavedCombo.SelectedItem is SavedSession;
        SavedComboPlaceholder.Visibility = hasSelection ? Visibility.Collapsed : Visibility.Visible;
        ConnectSavedBtn.IsEnabled = hasSelection;
        DeleteSavedBtn.IsEnabled = hasSelection;
    }

    private void RefreshSavedCombo(string? selectName = null)
    {
        var targetName = selectName ?? (SavedCombo.SelectedItem as SavedSession)?.Name;
        SavedCombo.ItemsSource = null;
        SavedCombo.ItemsSource = _saved.Items;
        if (!string.IsNullOrEmpty(targetName))
        {
            for (int i = 0; i < _saved.Items.Count; i++)
            {
                if (string.Equals(_saved.Items[i].Name, targetName, StringComparison.Ordinal))
                {
                    SavedCombo.SelectedIndex = i;
                    break;
                }
            }
        }
        if (SavedCombo.SelectedIndex < 0 && _saved.Items.Count > 0)
            SavedCombo.SelectedIndex = 0;
        SyncSavedSessionControls();
    }

    private async void OpenSshDialog(SavedSession? prefill)
    {
        var dlg = new SshConnectDialog(_vm) { Owner = OwnerWindow };
        if (prefill is not null)
            dlg.Prefill(prefill);
        if (dlg.ShowDialog() != true || dlg.Request is not { } req)
            return;

        var title = $"{req.User}@{req.Host}";
        var saveTpl = new SavedSession(req.SaveName ?? title, "ssh", req.Host, req.Port, req.User,
            req.Password is null ? 1 : 0, req.KeyPath ?? "");
        if (req.SaveToList)
        {
            _saved.AddOrUpdate(saveTpl);
            RefreshSavedCombo(selectName: saveTpl.Name);
        }

        var backend = new SshBackend();
        backend.HostKeyVerifying += (_, e) => Dispatcher.Invoke(() => _vm.VerifyHostKey(e));
        var view = new TerminalView();
        var session = TerminalSession.Ssh(backend, view, title);

        try
        {
            var cfg = new SshConfig(req.Host, req.Port, req.User,
                req.Password, req.KeyPath, req.KeyPassphrase, view.Terminal.Cols, view.Terminal.Rows);
            await Task.Run(() => backend.Open(cfg));
        }
        catch (Exception ex)
        {
            AppLog.Warn($"独立 SSH 会话连接失败：{req.User}@{req.Host}:{req.Port}", ex);
            DisposeSessionAsync(session);
            if (!_disposed)
                ShowMessage($"连接失败：{ex.Message}", "新建 SSH 会话", MessageBoxImage.Warning);
            return;
        }

        if (_disposed)
        {
            DisposeSessionAsync(session);
            return;
        }

        AppLog.Info($"独立 SSH 会话已连接：{req.User}@{req.Host}:{req.Port}");
        var authKind = req.Password is null ? "私钥认证" : "密码认证";
        var info = $"SSH {req.User}@{req.Host}:{req.Port} · {authKind}";
        var tab = AddTab(session, SessionKind.Ssh, closable: true, () => info, saveTpl);
        SelectTab(tab);
    }

    private async void OpenTelnetDialog(SavedSession? prefill)
    {
        if (_telnetConnecting)
        {
            ShowMessage("正在建立 Telnet 连接，请稍候完成后再试", "新建 Telnet 会话", MessageBoxImage.Information);
            return;
        }

        var dlg = new TelnetConnectDialog() { Owner = OwnerWindow };
        if (prefill is not null)
            dlg.Prefill(prefill);
        if (dlg.ShowDialog() != true || dlg.Request is not { } req)
            return;

        var saveTpl = new SavedSession(req.SaveName ?? $"{req.Host}:{req.Port}", "telnet", req.Host, req.Port, "", 0, "");
        if (req.SaveToList)
        {
            _saved.AddOrUpdate(saveTpl);
            RefreshSavedCombo(selectName: saveTpl.Name);
        }

        var backend = new Backends.Telnet.TelnetBackend();
        var view = new TerminalView();
        var session = TerminalSession.Telnet(backend, view, $"telnet {req.Host}:{req.Port}");

        _telnetConnecting = true;
        try
        {
            var cfg = new Backends.Telnet.TelnetConfig(req.Host, req.Port);
            await Task.Run(() => backend.Open(cfg));
        }
        catch (Exception ex)
        {
            AppLog.Warn($"独立 Telnet 会话连接失败：{req.Host}:{req.Port}", ex);
            DisposeSessionAsync(session);
            if (!_disposed)
                ShowMessage($"连接失败：{ex.Message}", "新建 Telnet 会话", MessageBoxImage.Warning);
            return;
        }
        finally
        {
            _telnetConnecting = false;
        }

        if (_disposed)
        {
            DisposeSessionAsync(session);
            return;
        }

        AppLog.Info($"独立 Telnet 会话已连接：{req.Host}:{req.Port}");
        var info = $"Telnet {req.Host}:{req.Port} · RFC 854 IAC";
        var tab = AddTab(session, SessionKind.Telnet, closable: true, () => info, saveTpl);
        SelectTab(tab);
    }

    private async void OpenRttDialog(SavedSession? prefill)
    {
        var dlg = new RttConnectDialog() { Owner = OwnerWindow };
        if (prefill is not null)
            dlg.Prefill(prefill);
        if (dlg.ShowDialog() != true || dlg.Request is not { } req)
            return;

        var title = $"{req.Device} · RTT{req.Channel}";
        var saveTpl = new SavedSession(req.SaveName ?? title, "rtt", req.Device, req.SpeedKhz,
            req.Channel.ToString(), req.Iface, req.ControlBlockAddress is { } a ? $"0x{a:X}" : "",
            $"sn={req.SerialNumber?.ToString() ?? ""};reset={(req.ResetTarget ? 1 : 0)}");
        if (req.SaveToList)
        {
            _saved.AddOrUpdate(saveTpl);
            RefreshSavedCombo(selectName: saveTpl.Name);
        }

        var backend = new Backends.Rtt.RttBackend();
        var view = new TerminalView();
        var session = TerminalSession.Rtt(backend, view, title);

        var ifaceName = req.Iface == 1 ? "JTAG" : "SWD";
        var cbDesc = req.ControlBlockAddress is { } cb ? $"控制块 0x{cb:X}" : "控制块自动搜索";
        AppLog.Info(
            $"独立 RTT 会话连接开始：{req.Device} {ifaceName}@{req.SpeedKhz}kHz" +
            $" ch{req.Channel} sn={req.SerialNumber?.ToString() ?? "默认"}" +
            $" 控制块={(req.ControlBlockAddress is { } cbLog ? $"0x{cbLog:X}" : "自动")} 复位={(req.ResetTarget ? "开" : "关")}");
        try
        {
            var cfg = new Backends.Rtt.RttConfig(req.Device, req.SpeedKhz, req.Iface,
                req.Channel, req.ControlBlockAddress, req.SerialNumber, req.ResetTarget);
            await Task.Run(() => backend.Open(cfg));
        }
        catch (Exception ex)
        {
            AppLog.Warn($"独立 RTT 会话连接失败：{req.Device}", ex);
            DisposeSessionAsync(session);
            if (!_disposed)
                ShowMessage($"连接失败：{ex.Message}", "新建 RTT 会话", MessageBoxImage.Warning);
            return;
        }

        if (_disposed)
        {
            DisposeSessionAsync(session);
            return;
        }

        AppLog.Info($"独立 RTT 会话已连接：{req.Device} {ifaceName}@{req.SpeedKhz}kHz ch{req.Channel}");
        var snPart = req.SerialNumber is { } sn ? $"J-Link S/N {sn}" : "J-Link";
        var info = $"{snPart} · {ifaceName} {req.SpeedKhz} kHz · 通道 {req.Channel} · {cbDesc}";
        var tab = AddTab(session, SessionKind.Rtt, closable: true, () => info, saveTpl);
        SelectTab(tab);
    }

    private static void DisposeSessionAsync(TerminalSession session)
    {
        session.DisposeView();
        _ = Task.Run(() =>
        {
            try { session.DisposeBackend(); }
            catch { }
        });
    }

    private void CloseTab(TerminalSession session)
    {
        var idx = _tabs.FindIndex(t => ReferenceEquals(t.Session, session));
        if (idx < 0 || session.IsMain) return;

        var tab = _tabs[idx];
        var wasActive = ReferenceEquals(_activeTab, tab);
        AppLog.Info($"终端会话关闭：{session.Title}");

        _tabs.RemoveAt(idx);
        TabStrip.Children.Remove(tab.TabRoot);
        TermViewsHost.Children.Remove(tab.ContentRoot);

        if (wasActive)
        {
            _activeTab = null;
            if (_tabs.Count > 0)
            {
                SelectTab(_tabs[Math.Min(idx, _tabs.Count - 1)]);
            }
            else
            {
                RefreshAllTabVisuals();
                UpdateToolbarAndStatus();
            }
        }
        else
        {
            RefreshAllTabVisuals();
            UpdateToolbarAndStatus();
        }

        // 先移除 UI 标签并在 UI 线程释放视图资源，再将后端断开与 Thread.Join 卸载至后台线程
        DisposeSessionAsync(session);
    }

    // ---------- 生命周期回收 ----------

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;

        NewSessPopup.IsOpen = false;
        SaveSessPopup.IsOpen = false;
        _vm.RawRxTap -= OnRawRx;
        _vm.PropertyChanged -= OnVmPropertyChanged;
        Appearance.Instance.PropertyChanged -= OnAppearanceChanged;

        foreach (var t in _tabs)
            t.Session.Dispose();
        _tabs.Clear();
        _activeTab = null;
    }
}
