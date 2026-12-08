using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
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
        public required Func<string> InfoProvider { get; set; }
        public required Grid TabRoot { get; init; }
        public required System.Windows.Shapes.Path ActiveShape { get; init; }
        public required Border HoverBg { get; init; }
        public required Border LeftDivider { get; init; }
        public required Border Badge { get; init; }
        public required TextBlock BadgeTextBlock { get; init; }
        public required string BadgeBrushKey { get; init; }
        public required TextBlock HeaderText { get; init; }
        public required Border RecBadge { get; init; }
        public required Grid ContentRoot { get; init; }
        public required Grid CanvasHost { get; init; }
        public LineIcon? LockIcon { get; init; }
        public Button? CloseButton { get; init; }
        public SavedSession? SaveTemplate { get; set; }
        public Border? DisconnectBanner { get; init; }
        public TextBlock? DisconnectText { get; init; }
        public Button? ReconnectButton { get; init; }
        public Func<SessionTab, Task>? ReconnectHandler { get; set; }
        public bool BannerDismissed { get; set; }
        public bool IsReconnecting { get; set; }
        public bool IsHovered { get; set; }
        public bool IsLazyPending { get; set; }
        public Border? LazyOverlay { get; set; }
        public Border? LazyOverlayIconBox { get; set; }
        public TextBlock? LazyOverlayHint { get; set; }
    }

    private readonly MainViewModel _vm;
    private readonly TerminalView _mainView;
    private readonly TerminalSession _mainSession;
    private readonly SavedSessionsStore _saved;
    private readonly List<SessionTab> _tabs = new();
    private readonly DispatcherTimer _searchDebounceTimer;

    private SessionTab? _activeTab;
    private Border? _mainOverlay;
    private Border? _mainOverlayIconBox;
    private TextBlock? _mainOverlayHint;

    private bool _disposed;
    private volatile bool _mainHasUnbrokenRx;
    private bool _telnetConnecting;
    private bool _rttConnecting;
    private readonly PopupToggleGuard _newSessGuard;
    private readonly PopupToggleGuard _saveSessGuard;
    private SavedSession? _pendingSaveTemplate;

    /// <summary>当前键盘焦点是否位于终端画布输入内（供主窗视图感知快捷键精准避让）。</summary>
    public bool IsTerminalViewFocused => _activeTab?.Session.View.IsInputFocused == true;

    /// <summary>当前活动终端是否正处于备用屏幕（vim / less / htop 等全屏 TUI）。</summary>
    public bool IsActiveTerminalAltBuffer => _activeTab?.Session.View.IsAltBuffer == true;

    /// <summary>当前仍在运行中的独立终端会话数量（不含主连接镜像标签、不含未启动的惰性占位页与已断开会话）。</summary>
    public int ActiveStandaloneSessionCount
    {
        get
        {
            var count = 0;
            foreach (var t in _tabs)
            {
                if (!t.Session.IsMain && !t.IsLazyPending && !t.Session.IsDisconnected)
                    count++;
            }
            return count;
        }
    }

    private Window? OwnerWindow => Window.GetWindow(this);

    public TerminalViewPanel(MainViewModel vm)
    {
        InitializeComponent();
        _newSessGuard = new PopupToggleGuard(NewSessPopup, this, () => TabPlusBtn);
        _saveSessGuard = new PopupToggleGuard(SaveSessPopup, this, () => SaveCurrentBtn);
        _vm = vm;

        var sessionsPath = ConfigStorage.GetPath("terminal_sessions.json");
        var seedSessionsPath = ConfigStorage.ResolveReadPath("terminal_sessions.json");
        if (!string.Equals(sessionsPath, seedSessionsPath, StringComparison.OrdinalIgnoreCase)
            && !File.Exists(sessionsPath) && File.Exists(seedSessionsPath))
        {
            try { ConfigStorage.WriteAllTextAtomic(sessionsPath, File.ReadAllText(seedSessionsPath)); } catch { }
        }
        _saved = new SavedSessionsStore(sessionsPath);

        _searchDebounceTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(100),
        };
        _searchDebounceTimer.Tick += (_, _) =>
        {
            _searchDebounceTimer.Stop();
            if (!_disposed && TermSearchBar.Visibility == Visibility.Visible)
                RunActiveSearch();
        };

        // 主连接固定标签：字节流经 MainViewModel.RawRxTap 旁路，输入回写 SendTerminalBytes；
        // 非 SSH（串口 / TCP）下开启 ConvertEol 将裸 LF 折算为 CRLF 防止嵌入式 printf("...\n") 阶梯缩进
        _mainView = new TerminalView(PerformanceProfile.Instance.TerminalScrollback) { ConvertEol = !_vm.IsSsh };
        _mainSession = TerminalSession.ForMain(_mainView, "主连接（未连接）");
        var mainTab = AddTab(_mainSession, SessionKind.Main, closable: false, BuildMainInfoText);

        _mainView.InputEmitted += bytes => _vm.SendTerminalBytes(bytes);
        _mainView.Resized += (cols, rows) => _vm.NotifyTerminalResized(cols, rows);

        _vm.RawRxTap += OnRawRx;
        _vm.MainTerminalFrameBreak += OnMainTerminalFrameBreak;
        _vm.PropertyChanged += OnVmPropertyChanged;
        Appearance.Instance.PropertyChanged += OnAppearanceChanged;
        Appearance.Instance.BatchCommitted += OnAppearanceBatchCommitted;

        UpdateMainTitle();
        RefreshSavedCombo();
        ApplyDerivedFontSizes();

        // 按需惰性启动：主连接未建立时自动创建一个待激活本地 PowerShell 标签（不派生任何后台子进程），
        // 用户按任意键或点击「启动终端」即刻拉起；用户主动点击顶栏 + 新建本地标签则直接启动无需确认
        if (!_vm.IsPortOpen)
            StartLazyLocalSession();
        else
            SelectTab(mainTab);

        Loaded += (_, _) =>
        {
            UpdateToolbarAndStatus();
            if (IsVisible)
            {
                if (_activeTab is not null)
                    BringTabIntoView(_activeTab);
                Dispatcher.BeginInvoke(FocusActiveView, DispatcherPriority.Input);
            }
        };
        IsVisibleChanged += (_, _) =>
        {
            if (IsVisible)
            {
                UpdateToolbarAndStatus();
                if (_activeTab is not null)
                    BringTabIntoView(_activeTab);
                Dispatcher.BeginInvoke(FocusActiveView, DispatcherPriority.Input);
            }
            else
            {
                _newSessGuard.Close();
                _saveSessGuard.Close();
            }
        };

        UpdateToolbarAndStatus();
    }

    /// <summary>读取线程回调：仅入队（由 MainViewModel._mainTermTapLock 与分帧换行严格串行保序），UI 泵统一消费。</summary>
    private void OnRawRx(object? sender, byte[] bytes)
    {
        if (_disposed || bytes.Length == 0) return;
        _mainHasUnbrokenRx = bytes[^1] != (byte)'\n';
        _mainSession.FeedMainBytes(bytes);
    }

    /// <summary>主连接分帧完成换行通知：非全屏 TUI 备用缓冲且当前行存在未换行接收字节时，注入回车换行。</summary>
    private void OnMainTerminalFrameBreak(object? sender, EventArgs e)
    {
        if (_disposed || !_mainHasUnbrokenRx || _mainView.IsAltBuffer)
            return;
        _mainHasUnbrokenRx = false;
        _mainSession.NotifyLineBreak();
        _mainView.EnqueueBytes(TerminalView.FrameBreakCrLf);
    }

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

    private void ToggleNewSessionMenu(FrameworkElement anchor)
    {
        if (!_newSessGuard.TryBeginOpen(anchor))
            return;

        _saveSessGuard.Close();
        NewSessPopup.PlacementTarget = anchor;
        NewSessPopup.IsOpen = true;
        UiProps.SetIsLive(TabPlusBtn, true);
    }

    private void NewSessPopup_Closed(object? sender, EventArgs e)
        => UiProps.SetIsLive(TabPlusBtn, false);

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
        var isLazy = tab?.IsLazyPending == true;
        LogToggleBtn.IsEnabled = s is { IsMain: false } && !isLazy;
        UiProps.SetIsLive(LogToggleBtn, logging);
        LogToggleBtn.ToolTip = s is null || s.IsMain
            ? "选择一个独立会话标签（SSH / Telnet / 本地 / RTT）后开启实时日志"
            : isLazy
                ? "请先启动当前本地终端会话后再开启实时日志"
                : logging
                    ? $"实时记录中 → {s.LogPath}（点击停止）"
                    : "开启当前标签的实时日志（接收数据落盘 Logs/terminal/，开启即倾倒当前全部内容含滚回）";

        // 时间戳胶囊开关（主连接与独立会话统一支持；主连接支持打开前预开启与连接后实时切换）
        var ts = s is { TimestampsEnabled: true };
        TsToggleBtn.IsEnabled = s is not null;
        UiProps.SetIsLive(TsToggleBtn, ts);
        TsToggleBtn.ToolTip = s is null
            ? "暂无活动会话"
            : s.IsMain
                ? (ts
                    ? "主连接时间戳已开启：每行行首 [HH:mm:ss.fff]（点击关闭）"
                    : "开启主连接实时时间戳：每行行首注入 [HH:mm:ss.fff]（显示与导出一致）")
                : (ts
                    ? "时间戳已开启：每行行首 [HH:mm:ss.fff]（点击关闭）"
                    : "开启时间戳：每行行首注入 [HH:mm:ss.fff]（显示/日志/导出一致）");

        ExportBtn.IsEnabled = s is not null && !isLazy;

        var saveTpl = ResolveActiveSaveTemplate();
        SaveCurrentBtn.IsEnabled = saveTpl is not null;
        SaveCurrentBtn.ToolTip = saveTpl is not null
            ? "将当前活动会话保存到已保存列表（便于下次一键快速连接，凭据不落盘）"
            : "请切换到独立终端会话（SSH / Telnet / 本地终端 / RTT），或在调试视图配置 SSH 主连接后再保存";

        // 刷新所有标签上的 REC 红色徽章与断线原位重连横幅
        foreach (var item in _tabs)
        {
            item.RecBadge.Visibility = item.Session.Logging ? Visibility.Visible : Visibility.Collapsed;
            UpdateDisconnectBanner(item);
        }

        // 底部状态栏
        if (tab is null || s is null)
        {
            StatusLedGlow.Visibility = Visibility.Collapsed;
            StatusLedDot.SetResourceReference(Shape.FillProperty, "MutedBrush");
            StatusLedDot.Opacity = 0.42;
            StatusConnText.Text = "无活动会话";
            StatusSizeText.Text = "—";
            StatusEncodingText.Text = "UTF-8";
            StatusEncodingBtn.IsEnabled = false;
            StatusLogText.Text = "关";
            StatusLogBtn.IsEnabled = false;
            StatusLogBtn.ToolTip = null;
            StatusLogText.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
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
        UpdateStatusSizeText(s.View);

        StatusEncodingBtn.IsEnabled = true;
        StatusEncodingText.Text = s.UseGbkEncoding ? "GBK" : "UTF-8";
        StatusEncodingText.SetResourceReference(TextBlock.ForegroundProperty, s.UseGbkEncoding ? "TintTextBrush" : "TextBrush");

        if (s.Logging && !string.IsNullOrEmpty(s.LogPath))
        {
            StatusLogText.Text = FormatRelativeLogPath(s.LogPath);
            StatusLogText.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
            StatusLogBtn.IsEnabled = true;
            StatusLogBtn.ToolTip = $"{s.LogPath}\n点击在资源管理器中定位并打开日志目录";
        }
        else
        {
            StatusLogText.Text = "关";
            StatusLogText.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
            StatusLogBtn.IsEnabled = false;
            StatusLogBtn.ToolTip = null;
        }
    }

    private void UpdateStatusSizeText(TerminalView view)
    {
        var baseSize = Appearance.Instance.EffectiveFontSize;
        var zoomed = Math.Abs(view.CurrentFontSize - baseSize) >= 0.4;
        StatusSizeText.Text = zoomed
            ? $"{view.Terminal.Cols}×{view.Terminal.Rows} · {view.CurrentFontSize:0}pt"
            : $"{view.Terminal.Cols}×{view.Terminal.Rows}";
    }

    private static void UpdateDisconnectBanner(SessionTab tab)
    {
        if (tab.DisconnectBanner is null || tab.DisconnectText is null || tab.ReconnectButton is null)
            return;

        if (!tab.Session.IsDisconnected)
        {
            tab.BannerDismissed = false;
            tab.DisconnectBanner.Visibility = Visibility.Collapsed;
            return;
        }

        if (tab.BannerDismissed)
        {
            tab.DisconnectBanner.Visibility = Visibility.Collapsed;
            return;
        }

        var reason = string.IsNullOrWhiteSpace(tab.Session.Status) ? "会话已断开" : tab.Session.Status;
        tab.DisconnectText.Text = $"{reason}（滚回历史已完整保留）";
        tab.ReconnectButton.IsEnabled = !tab.IsReconnecting && tab.ReconnectHandler is not null;
        tab.DisconnectBanner.Visibility = Visibility.Visible;
    }

    private void StatusEncodingBtn_Click(object sender, RoutedEventArgs e)
    {
        var s = ActiveSession;
        if (s is null) return;
        s.UseGbkEncoding = !s.UseGbkEncoding;
        AppLog.Info($"终端会话编码切换：{s.Title} → {(s.UseGbkEncoding ? "GBK" : "UTF-8")}");
        UpdateToolbarAndStatus();
        FocusActiveView();
    }

    private void StatusLogBtn_Click(object sender, RoutedEventArgs e)
    {
        var path = ActiveSession?.LogPath;
        if (string.IsNullOrWhiteSpace(path)) return;
        try
        {
            if (File.Exists(path))
            {
                Process.Start(new ProcessStartInfo("explorer.exe", $"/select,\"{path}\"") { UseShellExecute = true });
            }
            else
            {
                var dir = System.IO.Path.GetDirectoryName(path);
                if (!string.IsNullOrWhiteSpace(dir) && Directory.Exists(dir))
                    Process.Start(new ProcessStartInfo(dir) { UseShellExecute = true });
            }
        }
        catch (Exception ex)
        {
            AppLog.Warn($"打开终端日志目录失败：{path}", ex);
        }
    }

    // ---------- 滚回搜索条（Ctrl+F / Ctrl+Shift+F） ----------

    /// <summary>打开并聚焦终端滚回搜索条（供 Ctrl+F / Ctrl+Shift+F / 工具栏与右键菜单共用）。</summary>
    public void OpenSearchBar()
    {
        if (_disposed || _activeTab is null) return;
        TermSearchBar.Visibility = Visibility.Visible;
        Dispatcher.BeginInvoke(() =>
        {
            TermSearchBox.Focus();
            TermSearchBox.SelectAll();
            if (!string.IsNullOrEmpty(TermSearchBox.Text))
                RunActiveSearch();
        }, DispatcherPriority.Input);
    }

    public void CloseSearchBar()
    {
        _searchDebounceTimer.Stop();
        TermSearchBar.Visibility = Visibility.Collapsed;
        TermSearchCountText.Text = "";
        foreach (var t in _tabs)
            t.Session.View.ClearSearch();
        FocusActiveView();
    }

    private void RunActiveSearch()
    {
        _searchDebounceTimer.Stop();
        var view = _activeTab?.Session.View;
        if (view is null) return;
        var q = TermSearchBox.Text;
        if (string.IsNullOrEmpty(q))
        {
            view.ClearSearch();
            TermSearchCountText.Text = "";
            return;
        }
        var total = view.Search(q, TermSearchCaseBtn.IsChecked == true);
        UpdateSearchCountText(view.CurrentSearchMatchIndex, total);
    }

    private void NavigateActiveSearch(int delta)
    {
        var view = _activeTab?.Session.View;
        if (view is null || string.IsNullOrEmpty(TermSearchBox.Text)) return;
        if (_searchDebounceTimer.IsEnabled || view.SearchMatchCount == 0)
        {
            RunActiveSearch();
            return;
        }
        var (cur, total) = view.NavigateSearchMatch(delta);
        UpdateSearchCountText(cur, total);
    }

    private void UpdateSearchCountText(int curIdx, int total)
    {
        if (string.IsNullOrEmpty(TermSearchBox.Text))
        {
            TermSearchCountText.Text = "";
            TermSearchCountText.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
            return;
        }
        if (total <= 0)
        {
            TermSearchCountText.Text = "0/0";
            TermSearchCountText.SetResourceReference(TextBlock.ForegroundProperty, "DangerBrush");
        }
        else
        {
            TermSearchCountText.Text = $"{curIdx + 1}/{total}";
            TermSearchCountText.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
        }
    }

    private void TermSearchBtn_Click(object sender, RoutedEventArgs e)
    {
        if (TermSearchBar.Visibility == Visibility.Visible)
            CloseSearchBar();
        else
            OpenSearchBar();
    }

    private void TermSearchBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (string.IsNullOrEmpty(TermSearchBox.Text))
        {
            _searchDebounceTimer.Stop();
            RunActiveSearch();
            return;
        }
        _searchDebounceTimer.Stop();
        _searchDebounceTimer.Start();
    }

    private void TermSearchCase_Changed(object sender, RoutedEventArgs e) => RunActiveSearch();

    private void TermSearchPrev_Click(object sender, RoutedEventArgs e) => NavigateActiveSearch(-1);

    private void TermSearchNext_Click(object sender, RoutedEventArgs e) => NavigateActiveSearch(+1);

    private void TermSearchClose_Click(object sender, RoutedEventArgs e) => CloseSearchBar();

    private void TermSearchBox_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Escape)
        {
            e.Handled = true;
            CloseSearchBar();
        }
        else if (e.Key is Key.Enter or Key.Return)
        {
            e.Handled = true;
            var dir = Keyboard.Modifiers.HasFlag(ModifierKeys.Shift) ? -1 : +1;
            NavigateActiveSearch(dir);
        }
        else if (e.Key == Key.F3)
        {
            e.Handled = true;
            var dir = Keyboard.Modifiers.HasFlag(ModifierKeys.Shift) ? -1 : +1;
            NavigateActiveSearch(dir);
        }
    }

    private static string FormatRelativeLogPath(string fullPath)
    {
        var baseDir = AppContext.BaseDirectory;
        if (fullPath.StartsWith(baseDir, StringComparison.OrdinalIgnoreCase))
            return fullPath[baseDir.Length..].TrimStart('\\', '/');
        var logsDir = ConfigStorage.DefaultLogsDir;
        if (fullPath.StartsWith(logsDir, StringComparison.OrdinalIgnoreCase))
            return System.IO.Path.Combine("Logs", fullPath[logsDir.Length..].TrimStart('\\', '/'));
        return System.IO.Path.GetFileName(fullPath);
    }

    private void TsToggle_Click(object sender, RoutedEventArgs e)
    {
        var s = ActiveSession;
        if (s is null) return;
        s.TimestampsEnabled = !s.TimestampsEnabled;
        if (s.TimestampsEnabled && (s.View.Terminal.Buffer.X == 0 || (s.IsMain && !_mainHasUnbrokenRx)))
            s.NotifyLineBreak();
        AppLog.Info($"终端会话时间戳{(s.TimestampsEnabled ? "开启" : "关闭")}：{s.Title}");
        UpdateToolbarAndStatus();
        FocusActiveView();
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
            var path = System.IO.Path.Combine(ConfigStorage.DefaultLogsDir, "terminal",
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
        if (ActiveSession is { } s)
            ExportSession(s);
    }

    // ---------- 主连接状态同步 ----------

    private void OnVmPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(MainViewModel.IsPortOpen))
        {
            _mainHasUnbrokenRx = false;
            _mainSession.NotifyLineBreak();
            if (_mainOverlay is not null)
                _mainOverlay.Visibility = _vm.IsPortOpen ? Visibility.Collapsed : Visibility.Visible;
            if (_vm.IsPortOpen && IsVisible && _activeTab?.Session.IsMain == true)
                FocusActiveView();
        }

        if (e.PropertyName is nameof(MainViewModel.ConnTypeIndex) or nameof(MainViewModel.IsPortOpen))
            _mainView.ConvertEol = !_vm.IsSsh;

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
        SavedSession? saveTemplate = null,
        Func<SessionTab, Task>? reconnectHandler = null)
    {
        var (badgeText, badgeBrushKey) = GetBadgeInfo(kind, saveTemplate);
        var (badgeBgBrush, badgeFgBrush) = ResolveBadgeBrushes(badgeBrushKey);

        var badgeTextBlock = new TextBlock
        {
            Text = badgeText,
            FontSize = 10,
            FontWeight = FontWeights.Bold,
            VerticalAlignment = VerticalAlignment.Center,
            Foreground = badgeFgBrush,
        };

        var badge = new Border
        {
            CornerRadius = new CornerRadius(5),
            Padding = new Thickness(5, 1, 5, 1),
            VerticalAlignment = VerticalAlignment.Center,
            Background = badgeBgBrush,
            Child = badgeTextBlock,
            SnapsToDevicePixels = true,
        };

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
                UpdateStatusSizeText(view);
        };
        view.FontSizeChanged += _ =>
        {
            if (!_disposed && ReferenceEquals(_activeTab?.Session, session))
                UpdateStatusSizeText(view);
        };
        view.SearchRequested += () =>
        {
            if (!_disposed && ReferenceEquals(_activeTab?.Session, session))
                OpenSearchBar();
        };
        if (view.ContextMenu is not null)
        {
            foreach (var item in view.ContextMenu.Items)
            {
                if (item is MenuItem { Header: string header } clearItem && header == "清屏")
                {
                    clearItem.Click += (_, _) =>
                    {
                        session.NotifyLineBreak();
                        if (session.IsMain)
                            _mainHasUnbrokenRx = false;
                    };
                    break;
                }
            }
        }

        session.StatusChanged += () =>
        {
            if (!_disposed)
                Dispatcher.BeginInvoke(UpdateToolbarAndStatus);
        };

        // 终端内容区采用两行网格：Row 0 = 断线原位重连横幅（独立会话断线时出现，保留全部滚回）；Row 1 = 终端画布 + 滚动条
        var contentRoot = new Grid
        {
            Visibility = Visibility.Collapsed,
            Background = Brushes.Transparent,
        };
        contentRoot.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        contentRoot.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });

        Border? disconnectBanner = null;
        TextBlock? disconnectText = null;
        Button? reconnectBtn = null;

        if (!session.IsMain)
        {
            (disconnectBanner, disconnectText, reconnectBtn) = BuildDisconnectBanner(session);
            Grid.SetRow(disconnectBanner, 0);
            contentRoot.Children.Add(disconnectBanner);
        }

        var canvasHost = new Grid { Background = Brushes.Transparent };
        canvasHost.Children.Add(view);
        canvasHost.Children.Add(bar);
        if (session.IsMain)
            canvasHost.Children.Add(BuildMainOverlay());
        Grid.SetRow(canvasHost, 1);
        contentRoot.Children.Add(canvasHost);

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
            BadgeTextBlock = badgeTextBlock,
            BadgeBrushKey = badgeBrushKey,
            HeaderText = headText,
            RecBadge = recBadge,
            ContentRoot = contentRoot,
            CanvasHost = canvasHost,
            LockIcon = lockIcon,
            CloseButton = closeButton,
            SaveTemplate = saveTemplate,
            DisconnectBanner = disconnectBanner,
            DisconnectText = disconnectText,
            ReconnectButton = reconnectBtn,
            ReconnectHandler = reconnectHandler,
        };

        if (reconnectBtn is not null)
        {
            reconnectBtn.Click += async (_, _) => await ReconnectTabAsync(tab);
        }
        if (disconnectBanner?.Tag is Button dismissBtn)
        {
            dismissBtn.Click += (_, _) =>
            {
                tab.BannerDismissed = true;
                disconnectBanner.Visibility = Visibility.Collapsed;
            };
        }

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
        plugIcon.SetResourceReference(TextElement.ForegroundProperty, "TermMutedBrush");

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

    private (Border banner, TextBlock text, Button reconnectBtn) BuildDisconnectBanner(TerminalSession session)
    {
        var ico = new LineIcon
        {
            Data = (Geometry)FindResource("IcoWarn"),
            Size = 14.5,
            Margin = new Thickness(0, 0, 7, 0),
        };
        ico.SetResourceReference(TextElement.ForegroundProperty, "WarnBrush");

        var text = new TextBlock
        {
            Text = "会话已断开（滚回历史已完整保留）",
            FontSize = 12,
            VerticalAlignment = VerticalAlignment.Center,
            TextTrimming = TextTrimming.CharacterEllipsis,
        };
        text.SetResourceReference(TextBlock.ForegroundProperty, "TermTextBrush");

        var leftGrid = new Grid { VerticalAlignment = VerticalAlignment.Center };
        leftGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        leftGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        Grid.SetColumn(ico, 0);
        Grid.SetColumn(text, 1);
        leftGrid.Children.Add(ico);
        leftGrid.Children.Add(text);

        var recIco = new LineIcon { Data = (Geometry)FindResource("IcoRefresh"), Size = 12, Margin = new Thickness(0, 0, 5, 0) };
        recIco.SetResourceReference(TextElement.ForegroundProperty, "AccentFgBrush");
        var recStack = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        recStack.Children.Add(recIco);
        recStack.Children.Add(new TextBlock { Text = "重新连接", VerticalAlignment = VerticalAlignment.Center });

        var reconnectBtn = new Button
        {
            Style = (Style)FindResource("PrimaryButton"),
            Height = 26,
            MinHeight = 26,
            Padding = new Thickness(11, 0, 11, 0),
            FontSize = 11.5,
            Content = recStack,
            ToolTip = "在当前标签原位重新连接，保留全部滚回历史",
        };
        UiProps.SetCornerRadius(reconnectBtn, new CornerRadius(8));

        var expIco = new LineIcon { Data = (Geometry)FindResource("IcoExport"), Size = 12, Margin = new Thickness(0, 0, 5, 0) };
        expIco.SetResourceReference(TextElement.ForegroundProperty, "TermMutedBrush");
        var expStack = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        expStack.Children.Add(expIco);
        expStack.Children.Add(new TextBlock { Text = "导出日志", VerticalAlignment = VerticalAlignment.Center });

        var exportBtn = new Button
        {
            Style = (Style)FindResource("AgySubtleButton"),
            Height = 25,
            Padding = new Thickness(9, 0, 9, 0),
            Margin = new Thickness(6, 0, 0, 0),
            FontSize = 11.5,
            Content = expStack,
            ToolTip = "导出当前标签完整滚回文本",
        };
        exportBtn.SetResourceReference(Control.ForegroundProperty, "TermTextBrush");
        exportBtn.Click += (_, _) => ExportSession(session);

        var dismissBtn = new Button
        {
            Style = (Style)FindResource("BorderlessIconButton"),
            Width = 24,
            Height = 24,
            Margin = new Thickness(4, 0, 0, 0),
            ToolTip = "隐藏提示条",
        };
        UiProps.SetIconData(dismissBtn, (Geometry)FindResource("IcoXmark"));
        UiProps.SetIconSize(dismissBtn, 11);
        dismissBtn.SetResourceReference(Control.ForegroundProperty, "TermMutedBrush");

        var actions = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(10, 0, 0, 0),
        };
        actions.Children.Add(reconnectBtn);
        actions.Children.Add(exportBtn);
        actions.Children.Add(dismissBtn);

        var row = new Grid();
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        Grid.SetColumn(leftGrid, 0);
        Grid.SetColumn(actions, 1);
        row.Children.Add(leftGrid);
        row.Children.Add(actions);

        var banner = new Border
        {
            Background = CreateFrozenBrush(Color.FromArgb(44, 224, 130, 0)),
            BorderThickness = new Thickness(0, 0, 0, 1),
            Padding = new Thickness(12, 6, 10, 6),
            Visibility = Visibility.Collapsed,
            Tag = dismissBtn,
            Child = row,
            SnapsToDevicePixels = true,
        };
        banner.SetResourceReference(Border.BorderBrushProperty, "WarnBrush");
        return (banner, text, reconnectBtn);
    }

    private async Task ReconnectTabAsync(SessionTab tab)
    {
        if (_disposed || tab.IsReconnecting || tab.ReconnectHandler is null) return;
        tab.IsReconnecting = true;
        if (tab.ReconnectButton is not null) tab.ReconnectButton.IsEnabled = false;
        if (tab.DisconnectText is not null) tab.DisconnectText.Text = "正在重新连接…";
        try
        {
            await tab.ReconnectHandler(tab);
        }
        finally
        {
            tab.IsReconnecting = false;
            if (!_disposed)
            {
                UpdateToolbarAndStatus();
                if (!tab.Session.IsDisconnected && ReferenceEquals(_activeTab, tab))
                    FocusActiveView();
            }
        }
    }

    private void ExportSession(TerminalSession s)
    {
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

    private static (string text, string brushKey) GetBadgeInfo(SessionKind kind, SavedSession? tpl = null) => kind switch
    {
        SessionKind.Main => ("MAIN", "MutedBrush"),
        SessionKind.Ssh => ("SSH", "OkBrush"),
        SessionKind.Telnet => ("TELNET", "WarnBrush"),
        SessionKind.Local => (tpl?.Host?.StartsWith("cmd", StringComparison.OrdinalIgnoreCase) == true ? "CMD" : "PS", "AccentBrush"),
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

        if (TermSearchBar.Visibility == Visibility.Visible)
            RunActiveSearch();
        else
            FocusActiveView();
        UpdateToolbarAndStatus();
    }

    private void BringTabIntoView(SessionTab tab, bool allowDefer = true)
    {
        if (_disposed || !IsLoaded || !IsVisible)
            return;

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
        else if (allowDefer)
        {
            // 新建标签首次尚未完成布局，至多单次延后到布局完成再滚动（禁止无上限递归以免隐藏态空转饿死 Background 队列）
            Dispatcher.BeginInvoke(() =>
            {
                if (!_disposed && IsLoaded && IsVisible && ReferenceEquals(_activeTab, tab))
                    BringTabIntoView(tab, allowDefer: false);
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
            var (badgeBgBrush, badgeFgBrush) = ResolveBadgeBrushes(tab.BadgeBrushKey);
            tab.Badge.Background = badgeBgBrush;
            tab.Badge.Opacity = (active || hovered) ? 1.0 : 0.92;
            tab.BadgeTextBlock.Foreground = badgeFgBrush;

            var fgKey = (active || hovered) ? "TermTextBrush" : "TermTabMutedBrush";
            tab.HeaderText.FontWeight = active ? FontWeights.SemiBold : FontWeights.Normal;
            tab.HeaderText.SetResourceReference(TextBlock.ForegroundProperty, fgKey);
            tab.LockIcon?.SetResourceReference(TextElement.ForegroundProperty, active ? "TermMutedBrush" : fgKey);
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
        if (_activeTab.IsLazyPending && _activeTab.LazyOverlay is { } lazyOv)
        {
            lazyOv.Focus();
            Keyboard.Focus(lazyOv);
            return;
        }
        _activeTab.Session.View.Focus();
    }

    // ---------- 外观实时换肤联动 ----------

    private void OnAppearanceChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (_disposed || Appearance.Instance.IsBatchUpdating)
            return;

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
                var ovBg = CreateFrozenBrush(Color.FromArgb(228, bg.R, bg.G, bg.B));
                foreach (var t in _tabs)
                {
                    t.Session.View.SetContentBackground(bg);
                    if (t.LazyOverlay is not null)
                        t.LazyOverlay.Background = ovBg;
                }
                if (_mainOverlay is not null)
                    _mainOverlay.Background = ovBg;
                break;
            }
            case nameof(Appearance.TermTextHex):
            {
                var fg = TerminalView.ThemeForeground;
                var iconBg = CreateFrozenBrush(Color.FromArgb(22, fg.R, fg.G, fg.B));
                foreach (var t in _tabs)
                {
                    t.Session.View.SetContentForeground(fg);
                    if (t.LazyOverlayIconBox is not null)
                        t.LazyOverlayIconBox.Background = iconBg;
                }
                if (_mainOverlayIconBox is not null)
                    _mainOverlayIconBox.Background = iconBg;
                break;
            }
            case nameof(Appearance.TermMutedHex):
            {
                var muted = TerminalView.ThemeMuted;
                foreach (var t in _tabs)
                    t.Session.View.SetContentMuted(muted);
                break;
            }
            case nameof(Appearance.TermCursorHex):
            {
                var cursor = TerminalView.ThemeCursor;
                foreach (var t in _tabs)
                    t.Session.View.SetCursorColor(cursor);
                break;
            }
            case nameof(Appearance.TermTabStripBgHex):
            {
                RefreshAllTabVisuals();
                break;
            }
            case nameof(Appearance.SelectedHex):
            {
                foreach (var t in _tabs)
                    t.Session.View.RefreshSelectionVisual();
                break;
            }
            case nameof(Appearance.FindMatchBgHex):
            case nameof(Appearance.FindCurrentBgHex):
            case nameof(Appearance.FindCurrentBorderHex):
            {
                foreach (var t in _tabs)
                    t.Session.View.RefreshSearchHighlightVisual();
                break;
            }
            case nameof(Appearance.MutedHex):
            case nameof(Appearance.OkHex):
            case nameof(Appearance.WarnHex):
            case nameof(Appearance.AccentHex):
            case nameof(Appearance.CmdHex):
            case "":
            case null:
            {
                RefreshTabBadgeForegrounds();
                break;
            }
        }
    }

    private void OnAppearanceBatchCommitted()
    {
        if (_disposed) return;

        void ApplyAllTerminalAppearance()
        {
            if (_disposed) return;
            var (family, size) = TerminalView.ResolveFont();
            var bg = TerminalView.ThemeBackground;
            var fg = TerminalView.ThemeForeground;
            var muted = TerminalView.ThemeMuted;
            var cursor = TerminalView.ThemeCursor;
            var ovBg = CreateFrozenBrush(Color.FromArgb(228, bg.R, bg.G, bg.B));
            var iconBg = CreateFrozenBrush(Color.FromArgb(22, fg.R, fg.G, fg.B));

            foreach (var t in _tabs)
            {
                t.Session.View.SetFont(family, size);
                t.Session.View.SetContentBackground(bg);
                t.Session.View.SetContentForeground(fg);
                t.Session.View.SetContentMuted(muted);
                t.Session.View.SetCursorColor(cursor);
                t.Session.View.RefreshSelectionVisual();
                t.Session.View.RefreshSearchHighlightVisual();
                if (t.LazyOverlay is not null) t.LazyOverlay.Background = ovBg;
                if (t.LazyOverlayIconBox is not null) t.LazyOverlayIconBox.Background = iconBg;
            }
            if (_mainOverlay is not null) _mainOverlay.Background = ovBg;
            if (_mainOverlayIconBox is not null) _mainOverlayIconBox.Background = iconBg;
            ApplyDerivedFontSizes();
            RefreshTabBadgeForegrounds();
            RefreshAllTabVisuals();
        }

        if (Dispatcher.CheckAccess())
            ApplyAllTerminalAppearance();
        else
            Dispatcher.BeginInvoke(ApplyAllTerminalAppearance, DispatcherPriority.Loaded);
    }

    private void RefreshTabBadgeForegrounds()
    {
        for (int i = 0; i < _tabs.Count; i++)
        {
            var tab = _tabs[i];
            var (bgBrush, fgBrush) = ResolveBadgeBrushes(tab.BadgeBrushKey);
            tab.Badge.Background = bgBrush;
            tab.BadgeTextBlock.Foreground = fgBrush;
        }
    }

    private (Brush Background, Brush Foreground) ResolveBadgeBrushes(string badgeBrushKey)
    {
        var hex = badgeBrushKey switch
        {
            "MutedBrush" => Appearance.Instance.MutedHex,
            "OkBrush" => Appearance.Instance.OkHex,
            "WarnBrush" => Appearance.Instance.WarnHex,
            "AccentBrush" => Appearance.Instance.AccentHex,
            "CmdBrush" => Appearance.Instance.CmdHex,
            _ => null
        };

        Color bgColor = Colors.DodgerBlue;
        if (!string.IsNullOrEmpty(hex) && Appearance.TryParseColor(hex, out var parsed))
            bgColor = parsed;
        else if (TryFindResource(badgeBrushKey) is SolidColorBrush scb)
            bgColor = scb.Color;

        var (adjBg, fg) = Appearance.PickHighContrastBadgeColors(bgColor, minRatio: 7.4);
        return (CreateFrozenBrush(adjBg), CreateFrozenBrush(fg));
    }

    private void ApplyDerivedFontSizes()
    {
        var subSize = Math.Max(10.0, Appearance.Instance.EffectiveFontSize - 1.0);
        TextElement.SetFontSize(StatusBarGrid, subSize);
        if (_mainOverlayHint is not null)
            _mainOverlayHint.FontSize = subSize;
        foreach (var t in _tabs)
        {
            if (t.LazyOverlayHint is not null)
                t.LazyOverlayHint.FontSize = subSize;
        }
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
        _newSessGuard.Close();
        OpenSshDialog(prefill: null);
    }

    private void NewTelnet_Click(object sender, RoutedEventArgs e)
    {
        _newSessGuard.Close();
        OpenTelnetDialog(prefill: null);
    }

    private void NewLocal_Click(object sender, RoutedEventArgs e)
    {
        _newSessGuard.Close();
        StartLocalSession();
    }

    private void NewCmd_Click(object sender, RoutedEventArgs e)
    {
        _newSessGuard.Close();
        StartLocalSession(customTitle: "cmd", commandLine: "cmd.exe");
    }

    private void NewRtt_Click(object sender, RoutedEventArgs e)
    {
        _newSessGuard.Close();
        OpenRttDialog(prefill: null);
    }

    /// <summary>新建惰性待激活本地终端标签（仅探测可用 Shell 路径与展示轻量就绪提示，零后台子进程占用；
    /// 用户在该标签按任意键或点击「启动终端」按钮时秒级拉起 ConPTY）。</summary>
    private void StartLazyLocalSession()
    {
        var preferredCmd = ConPtySession.PreferredShell();
        var title = preferredCmd.StartsWith("pwsh", StringComparison.OrdinalIgnoreCase)
            ? "PowerShell"
            : preferredCmd.StartsWith("powershell", StringComparison.OrdinalIgnoreCase)
                ? "PowerShell 5"
                : "cmd";

        var view = new TerminalView(PerformanceProfile.Instance.TerminalScrollback);
        var session = TerminalSession.LazyLocal(view, title);
        var saveTpl = new SavedSession(title, "local", preferredCmd, 0, "", 0, "");

        SessionTab? capturedTab = null;
        var tab = AddTab(
            session,
            SessionKind.Local,
            closable: true,
            () => capturedTab?.IsLazyPending == true
                ? $"本地 {title} 已就绪 · 按任意键或点击启动"
                : $"本地 ConPTY · {preferredCmd}",
            saveTpl);
        capturedTab = tab;
        tab.IsLazyPending = true;

        var overlay = BuildLazyLocalOverlay(tab, title, preferredCmd);
        tab.CanvasHost.Children.Add(overlay);
        tab.ContentRoot.PreviewKeyDown += (_, e) =>
        {
            if (!tab.IsLazyPending || _disposed) return;
            if (!ShouldActivateLazyShellOnKey(e)) return;
            e.Handled = true;
            ActivateLazyLocalTab(tab, preferredCmd);
        };

        SelectTab(tab);
    }

    private static bool ShouldActivateLazyShellOnKey(KeyEventArgs e)
    {
        if ((Keyboard.Modifiers & (ModifierKeys.Control | ModifierKeys.Alt | ModifierKeys.Windows)) != 0)
            return false;

        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        return key is not (Key.None
            or Key.LeftCtrl or Key.RightCtrl
            or Key.LeftShift or Key.RightShift
            or Key.LeftAlt or Key.RightAlt
            or Key.LWin or Key.RWin
            or Key.Capital or Key.NumLock or Key.Scroll);
    }

    private Border BuildLazyLocalOverlay(SessionTab tab, string shellTitle, string commandLine)
    {
        var bg = TerminalView.ThemeBackground;
        var fg = TerminalView.ThemeForeground;

        var termIcon = new LineIcon
        {
            Data = (Geometry)FindResource("IcoTerminal"),
            Size = 28,
            StrokeThickness = 1.6,
        };
        termIcon.SetResourceReference(TextElement.ForegroundProperty, "AccentBrush");

        var iconBox = new Border
        {
            Width = 54,
            Height = 54,
            CornerRadius = new CornerRadius(16),
            Background = CreateFrozenBrush(Color.FromArgb(22, fg.R, fg.G, fg.B)),
            Margin = new Thickness(0, 0, 0, 12),
            HorizontalAlignment = HorizontalAlignment.Center,
            SnapsToDevicePixels = true,
            Child = termIcon,
        };

        var title = new TextBlock
        {
            Text = $"本地 {shellTitle} 终端已就绪",
            FontSize = 15,
            FontWeight = FontWeights.Bold,
            HorizontalAlignment = HorizontalAlignment.Center,
        };
        title.SetResourceReference(TextBlock.ForegroundProperty, "TermTextBrush");

        var hint = new TextBlock
        {
            Text = $"按任意键或点击「启动终端」立即开启（{commandLine}）\n未启动前不派生后台子进程，保持零额外内存占用。",
            FontSize = Math.Max(10.0, Appearance.Instance.EffectiveFontSize - 1.0),
            LineHeight = 19,
            Margin = new Thickness(16, 7, 16, 16),
            TextWrapping = TextWrapping.Wrap,
            TextAlignment = TextAlignment.Center,
            MaxWidth = 440,
        };
        hint.SetResourceReference(TextBlock.ForegroundProperty, "TermMutedBrush");

        var startBtn = new Button
        {
            Style = (Style)FindResource("PrimaryButton"),
            Content = "启动终端",
            Height = 32,
            Padding = new Thickness(20, 0, 20, 0),
            HorizontalAlignment = HorizontalAlignment.Center,
        };
        UiProps.SetCornerRadius(startBtn, new CornerRadius(16));
        startBtn.Click += (_, _) => ActivateLazyLocalTab(tab, commandLine);

        var stack = new StackPanel
        {
            VerticalAlignment = VerticalAlignment.Center,
            HorizontalAlignment = HorizontalAlignment.Center,
        };
        stack.Children.Add(iconBox);
        stack.Children.Add(title);
        stack.Children.Add(hint);
        stack.Children.Add(startBtn);

        var overlay = new Border
        {
            Background = CreateFrozenBrush(Color.FromArgb(228, bg.R, bg.G, bg.B)),
            IsHitTestVisible = true,
            Focusable = true,
            FocusVisualStyle = null,
            Child = stack,
        };
        overlay.MouseLeftButtonDown += (_, _) =>
        {
            overlay.Focus();
            Keyboard.Focus(overlay);
        };
        Panel.SetZIndex(overlay, 5);

        tab.LazyOverlay = overlay;
        tab.LazyOverlayIconBox = iconBox;
        tab.LazyOverlayHint = hint;
        return overlay;
    }

    private void ActivateLazyLocalTab(SessionTab tab, string commandLine)
    {
        if (_disposed || !tab.IsLazyPending) return;
        tab.IsLazyPending = false;

        ConPtySession con;
        try
        {
            con = new ConPtySession(commandLine, tab.Session.View.Terminal.Cols, tab.Session.View.Terminal.Rows);
        }
        catch (Exception ex)
        {
            tab.IsLazyPending = true;
            AppLog.Warn("本地终端按需启动失败", ex);
            ShowMessage($"本地终端启动失败：{ex.Message}", "终端", MessageBoxImage.Warning);
            return;
        }

        var launchedCmd = con.CommandLine;
        AppLog.Info($"本地终端按需开启：{launchedCmd}");

        if (tab.LazyOverlay is { } ov)
        {
            tab.CanvasHost.Children.Remove(ov);
            tab.LazyOverlay = null;
            tab.LazyOverlayIconBox = null;
            tab.LazyOverlayHint = null;
        }

        tab.ReconnectHandler = async t =>
        {
            try
            {
                var nextCon = new ConPtySession(launchedCmd, t.Session.View.Terminal.Cols, t.Session.View.Terminal.Rows);
                AppLog.Info($"本地终端原位重连：{launchedCmd}");
                t.Session.ReattachLocal(nextCon);
            }
            catch (Exception ex)
            {
                AppLog.Warn($"本地终端重连失败：{launchedCmd}", ex);
                if (!_disposed)
                    ShowMessage($"重新启动本地终端失败：{ex.Message}", "重新连接", MessageBoxImage.Warning);
            }
            await Task.CompletedTask;
        };

        tab.Session.ActivateLocal(con);
        UpdateToolbarAndStatus();
        FocusActiveView();
    }

    /// <summary>新建本地终端会话（ConPTY 承载 pwsh → powershell 探测兜底，或按已保存命令行拉起，支持断线原位重连）。</summary>
    private void StartLocalSession(string? customTitle = null, string? commandLine = null)
    {
        var view = new TerminalView(PerformanceProfile.Instance.TerminalScrollback);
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
        var launchedCmd = con.CommandLine;
        AppLog.Info($"本地终端会话开启：{launchedCmd}");
        var session = TerminalSession.Local(con, view, title);
        var cmdDesc = $"本地 ConPTY · {launchedCmd}";
        var saveTpl = new SavedSession(title, "local", launchedCmd, 0, "", 0, "");
        var tab = AddTab(session, SessionKind.Local, closable: true, () => cmdDesc, saveTpl, async t =>
        {
            try
            {
                var nextCon = new ConPtySession(launchedCmd, t.Session.View.Terminal.Cols, t.Session.View.Terminal.Rows);
                AppLog.Info($"本地终端原位重连：{launchedCmd}");
                t.Session.ReattachLocal(nextCon);
            }
            catch (Exception ex)
            {
                AppLog.Warn($"本地终端重连失败：{launchedCmd}", ex);
                if (!_disposed)
                    ShowMessage($"重新启动本地终端失败：{ex.Message}", "重新连接", MessageBoxImage.Warning);
            }
            await Task.CompletedTask;
        });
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
        "local" => (s.Host.StartsWith("cmd", StringComparison.OrdinalIgnoreCase) ? "CMD" : "PS", "AccentBrush", s.Host),
        _ => ("TERM", "MutedBrush", s.Host),
    };

    private void SaveCurrentBtn_Click(object sender, RoutedEventArgs e)
    {
        if (!_saveSessGuard.TryBeginOpen(SaveCurrentBtn))
            return;

        var tpl = ResolveActiveSaveTemplate();
        if (tpl is null) return;

        _newSessGuard.Close();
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
        => _pendingSaveTemplate = null;

    private void CancelSaveSession_Click(object sender, RoutedEventArgs e)
        => _saveSessGuard.Close();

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
            _saveSessGuard.Close();
        }
    }

    private void ConfirmSaveSession()
    {
        var tpl = _pendingSaveTemplate ?? ResolveActiveSaveTemplate();
        if (tpl is null)
        {
            _saveSessGuard.Close();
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
        _saveSessGuard.Close();
    }

    private void ConnectSaved_Click(object sender, RoutedEventArgs e)
    {
        if (SavedCombo.SelectedItem is not SavedSession s)
        {
            ShowMessage("请先在左侧下拉选择一个已保存的会话", "终端", MessageBoxImage.Information);
            return;
        }
        var editBeforeConnect = Keyboard.Modifiers.HasFlag(ModifierKeys.Shift);
        if (s.Kind == "local")
        {
            StartLocalSession(customTitle: s.Name, commandLine: s.Host);
        }
        else if (s.Kind == "telnet")
        {
            if (editBeforeConnect || string.IsNullOrWhiteSpace(s.Host) || s.Port is <= 0 or > 65535)
                OpenTelnetDialog(s);
            else
                ConnectTelnetDirectAsync(s.Host.Trim(), s.Port, s, customTitle: s.Name);
        }
        else if (s.Kind == "rtt")
        {
            if (!editBeforeConnect && TryBuildRttRequest(s, out var rttReq))
                ConnectRttDirectAsync(rttReq, s);
            else
                OpenRttDialog(s);
        }
        else
        {
            OpenSshDialog(s);
        }
    }

    private static bool TryBuildRttRequest(SavedSession s, out RttConnectRequest req)
    {
        req = null!;
        var device = (s.Host ?? "").Trim();
        if (device.Length == 0 || s.Port is < 1000 or > 50000) return false;
        var iface = s.AuthIndex is 0 or 1 ? s.AuthIndex : 0;
        if (!int.TryParse(s.User, out var channel) || channel is < 0 or > 3)
            channel = 0;

        uint? addr = null;
        var addrText = (s.KeyPath ?? "").Trim();
        if (addrText.Length > 0)
        {
            var hex = addrText.StartsWith("0x", StringComparison.OrdinalIgnoreCase) ? addrText[2..] : addrText;
            if (!uint.TryParse(hex, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var parsedAddr))
                return false;
            addr = parsedAddr;
        }

        uint? sn = null;
        var reset = true;
        foreach (var kv in (s.Notes ?? "").Split(';', StringSplitOptions.RemoveEmptyEntries))
        {
            var idx = kv.IndexOf('=');
            if (idx <= 0) continue;
            var k = kv[..idx].Trim();
            var v = kv[(idx + 1)..].Trim();
            if (k == "sn" && v.Length > 0)
            {
                if (!uint.TryParse(v, out var parsedSn)) return false;
                sn = parsedSn;
            }
            else if (k == "reset")
            {
                reset = v != "0";
            }
        }

        req = new RttConnectRequest(s.Name, device, s.Port, iface, channel, addr, SaveToList: false, sn, reset);
        return true;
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
        var view = new TerminalView(PerformanceProfile.Instance.TerminalScrollback);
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
        var tab = AddTab(session, SessionKind.Ssh, closable: true, () => info, saveTpl, ReconnectSshInPlaceAsync);
        SelectTab(tab);
    }

    private async Task ReconnectSshInPlaceAsync(SessionTab tab)
    {
        // SSH 凭据绝不落盘：原位重连时预填当前会话参数并自动聚焦密码/口令框，连接成功后复用同一标签与滚回历史
        var dlg = new SshConnectDialog(_vm) { Owner = OwnerWindow };
        if (tab.SaveTemplate is not null)
            dlg.Prefill(tab.SaveTemplate);
        if (dlg.ShowDialog() != true || dlg.Request is not { } req)
            return;

        var backend = new SshBackend();
        backend.HostKeyVerifying += (_, e) => Dispatcher.Invoke(() => _vm.VerifyHostKey(e));
        try
        {
            var cfg = new SshConfig(req.Host, req.Port, req.User,
                req.Password, req.KeyPath, req.KeyPassphrase, tab.Session.View.Terminal.Cols, tab.Session.View.Terminal.Rows);
            await Task.Run(() => backend.Open(cfg));
        }
        catch (Exception ex)
        {
            AppLog.Warn($"SSH 原位重连失败：{req.User}@{req.Host}:{req.Port}", ex);
            _ = Task.Run(() => { try { backend.Close(); backend.Dispose(); } catch { } });
            if (!_disposed)
                ShowMessage($"重新连接失败：{ex.Message}", "SSH 重新连接", MessageBoxImage.Warning);
            return;
        }

        if (_disposed)
        {
            _ = Task.Run(() => { try { backend.Close(); backend.Dispose(); } catch { } });
            return;
        }

        var title = $"{req.User}@{req.Host}";
        var authKind = req.Password is null ? "私钥认证" : "密码认证";
        var info = $"SSH {req.User}@{req.Host}:{req.Port} · {authKind}";
        tab.SaveTemplate = new SavedSession(req.SaveName ?? title, "ssh", req.Host, req.Port, req.User,
            req.Password is null ? 1 : 0, req.KeyPath ?? "");
        tab.Session.Title = title;
        tab.HeaderText.Text = title;
        tab.InfoProvider = () => info;
        tab.Session.ReattachSsh(backend);
        AppLog.Info($"独立 SSH 会话原位重连成功：{req.User}@{req.Host}:{req.Port}");
    }

    private void OpenTelnetDialog(SavedSession? prefill)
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

        ConnectTelnetDirectAsync(req.Host, req.Port, saveTpl);
    }

    private async void ConnectTelnetDirectAsync(string host, int port, SavedSession saveTpl, string? customTitle = null)
    {
        if (_telnetConnecting)
        {
            ShowMessage("正在建立 Telnet 连接，请稍候完成后再试", "Telnet 连接", MessageBoxImage.Information);
            return;
        }

        var backend = new Backends.Telnet.TelnetBackend();
        var view = new TerminalView(PerformanceProfile.Instance.TerminalScrollback);
        var title = !string.IsNullOrWhiteSpace(customTitle) ? customTitle.Trim() : $"telnet {host}:{port}";
        var session = TerminalSession.Telnet(backend, view, title);

        _telnetConnecting = true;
        try
        {
            var cfg = new Backends.Telnet.TelnetConfig(host, port);
            await Task.Run(() => backend.Open(cfg));
        }
        catch (Exception ex)
        {
            AppLog.Warn($"独立 Telnet 会话连接失败：{host}:{port}", ex);
            DisposeSessionAsync(session);
            if (!_disposed)
                ShowMessage($"连接失败：{ex.Message}", "Telnet 连接", MessageBoxImage.Warning);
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

        AppLog.Info($"独立 Telnet 会话已连接：{host}:{port}");
        var info = $"Telnet {host}:{port} · RFC 854 IAC";
        var tab = AddTab(session, SessionKind.Telnet, closable: true, () => info, saveTpl, async t =>
        {
            var nextBackend = new Backends.Telnet.TelnetBackend();
            try
            {
                var cfg = new Backends.Telnet.TelnetConfig(host, port);
                await Task.Run(() => nextBackend.Open(cfg));
                if (_disposed) { _ = Task.Run(() => { try { nextBackend.Close(); nextBackend.Dispose(); } catch { } }); return; }
                t.Session.ReattachTelnet(nextBackend);
                AppLog.Info($"独立 Telnet 会话原位重连成功：{host}:{port}");
            }
            catch (Exception ex)
            {
                AppLog.Warn($"Telnet 原位重连失败：{host}:{port}", ex);
                _ = Task.Run(() => { try { nextBackend.Close(); nextBackend.Dispose(); } catch { } });
                if (!_disposed)
                    ShowMessage($"重新连接失败：{ex.Message}", "Telnet 重新连接", MessageBoxImage.Warning);
            }
        });
        SelectTab(tab);
    }

    private void OpenRttDialog(SavedSession? prefill)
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

        ConnectRttDirectAsync(req, saveTpl);
    }

    private async void ConnectRttDirectAsync(RttConnectRequest req, SavedSession saveTpl)
    {
        if (_rttConnecting)
        {
            ShowMessage("正在建立 RTT 连接，请稍候完成后再试", "RTT 连接", MessageBoxImage.Information);
            return;
        }

        var title = !string.IsNullOrWhiteSpace(req.SaveName) ? req.SaveName.Trim() : $"{req.Device} · RTT{req.Channel}";
        var backend = new Backends.Rtt.RttBackend();
        var view = new TerminalView(PerformanceProfile.Instance.TerminalScrollback) { ConvertEol = true };
        var session = TerminalSession.Rtt(backend, view, title);

        var ifaceName = req.Iface == 1 ? "JTAG" : "SWD";
        var cbDesc = req.ControlBlockAddress is { } cb ? $"控制块 0x{cb:X}" : "控制块自动搜索";
        AppLog.Info(
            $"独立 RTT 会话连接开始：{req.Device} {ifaceName}@{req.SpeedKhz}kHz" +
            $" ch{req.Channel} sn={req.SerialNumber?.ToString() ?? "默认"}" +
            $" 控制块={(req.ControlBlockAddress is { } cbLog ? $"0x{cbLog:X}" : "自动")} 复位={(req.ResetTarget ? "开" : "关")}");

        _rttConnecting = true;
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
                ShowMessage($"连接失败：{ex.Message}", "RTT 连接", MessageBoxImage.Warning);
            return;
        }
        finally
        {
            _rttConnecting = false;
        }

        if (_disposed)
        {
            DisposeSessionAsync(session);
            return;
        }

        AppLog.Info($"独立 RTT 会话已连接：{req.Device} {ifaceName}@{req.SpeedKhz}kHz ch{req.Channel}");
        var snPart = req.SerialNumber is { } sn ? $"J-Link S/N {sn}" : "J-Link";
        var info = $"{snPart} · {ifaceName} {req.SpeedKhz} kHz · 通道 {req.Channel} · {cbDesc}";
        var tab = AddTab(session, SessionKind.Rtt, closable: true, () => info, saveTpl, async t =>
        {
            var nextBackend = new Backends.Rtt.RttBackend();
            try
            {
                var cfg = new Backends.Rtt.RttConfig(req.Device, req.SpeedKhz, req.Iface,
                    req.Channel, req.ControlBlockAddress, req.SerialNumber, req.ResetTarget);
                await Task.Run(() => nextBackend.Open(cfg));
                if (_disposed) { _ = Task.Run(() => { try { nextBackend.Close(); nextBackend.Dispose(); } catch { } }); return; }
                t.Session.ReattachRtt(nextBackend);
                AppLog.Info($"独立 RTT 会话原位重连成功：{req.Device} {ifaceName}@{req.SpeedKhz}kHz ch{req.Channel}");
            }
            catch (Exception ex)
            {
                AppLog.Warn($"RTT 原位重连失败：{req.Device}", ex);
                _ = Task.Run(() => { try { nextBackend.Close(); nextBackend.Dispose(); } catch { } });
                if (!_disposed)
                    ShowMessage($"重新连接失败：{ex.Message}", "RTT 重新连接", MessageBoxImage.Warning);
            }
        });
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

        _searchDebounceTimer.Stop();
        _newSessGuard.Close();
        _saveSessGuard.Close();
        _newSessGuard.Dispose();
        _saveSessGuard.Dispose();
        _vm.RawRxTap -= OnRawRx;
        _vm.MainTerminalFrameBreak -= OnMainTerminalFrameBreak;
        _vm.PropertyChanged -= OnVmPropertyChanged;
        Appearance.Instance.PropertyChanged -= OnAppearanceChanged;
        Appearance.Instance.BatchCommitted -= OnAppearanceBatchCommitted;

        var exitTasks = new List<Task>(_tabs.Count);
        foreach (var t in _tabs)
        {
            t.Session.DisposeView();
            exitTasks.Add(t.Session.DisposeBackendForExitAsync());
        }
        _tabs.Clear();
        _activeTab = null;

        if (exitTasks.Count > 0)
        {
            try { Task.WaitAll(exitTasks.ToArray(), millisecondsTimeout: 1200); }
            catch { /* 关窗收尾期忽略异常 */ }
        }
    }
}
