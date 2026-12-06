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
/// 左侧 S1 单线条图标 + 恒定「Serial Tool」品牌名；正中 50% 固定四视图对称两字滑块切换器（调试/终端/图表/模板）；
/// 右侧可选扩展内容（仅调试视图显示「发送工具」）+ 常驻调色盘（打开 PaletteFlyout）+ 极简窗口控制按钮。</summary>
public partial class AppTitleBar : UserControl
{
    public static readonly DependencyProperty CurrentWindowProperty =
        DependencyProperty.Register(nameof(CurrentWindow), typeof(AppWindowKind), typeof(AppTitleBar),
            new FrameworkPropertyMetadata(AppWindowKind.Debug, OnCurrentWindowChanged));

    public static readonly DependencyProperty ExtraContentProperty =
        DependencyProperty.Register(nameof(ExtraContent), typeof(object), typeof(AppTitleBar),
            new FrameworkPropertyMetadata(null));

    public static readonly DependencyProperty ShowExtraContentProperty =
        DependencyProperty.Register(nameof(ShowExtraContent), typeof(bool), typeof(AppTitleBar),
            new FrameworkPropertyMetadata(true));

    public static readonly DependencyProperty ShowSubtitleProperty =
        DependencyProperty.Register(nameof(ShowSubtitle), typeof(bool), typeof(AppTitleBar),
            new FrameworkPropertyMetadata(true, OnShowSubtitleChanged));

    public static readonly DependencyProperty IsNotDebugViewProperty =
        DependencyProperty.Register(nameof(IsNotDebugView), typeof(bool), typeof(AppTitleBar),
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

    private Window? _hostWindow;
    private bool _syncingSwitcher;

    public AppTitleBar()
    {
        InitializeComponent();

        var v = typeof(AppTitleBar).Assembly.GetName().Version
             ?? Assembly.GetEntryAssembly()?.GetName().Version;
        if (v is not null)
        {
            var verStr = v.Build > 0 ? $"v{v.Major}.{v.Minor}.{v.Build}" : $"v{v.Major}.{v.Minor}";
            SubtitleText.Text = $"通用串口调试工具 · {verStr}";
        }

        WinSwitcher.ItemsSource = new[]
        {
            new SegmentItem("调试", TryFindResource("IcoDebug") as Geometry, "调试 · 收发与会话控制 (Alt+1)", "main"),
            new SegmentItem("终端", TryFindResource("IcoTerminal") as Geometry, "终端 · SSH / Telnet / 本地 / RTT (Alt+2)", "term"),
            new SegmentItem("图表", TryFindResource("IcoWaveform") as Geometry, "图表 · 时序图与字段曲线 (Alt+3)", "chart"),
            new SegmentItem("模板", TryFindResource("IcoTemplate") as Geometry, "模板 · 协议帧模板编辑器 (Alt+4)", "tpl"),
        };
        WinSwitcher.OpenedMask = 0; // 单窗多视图模式：无多窗口蓝色圆点
        WinSwitcher.SelectedIndex = (int)WindowCoordinator.Instance.ActiveView;
        WinSwitcher.SelectionChanged += OnSwitcherSelectionChanged;

        PaletteStudio.OpenStateChanged += (_, isOpen) =>
        {
            if (isOpen)
            {
                PaletteBtn.SetResourceReference(ForegroundProperty, "TintTextBrush");
                PaletteBtn.SetResourceReference(BackgroundProperty, "TintBgBrush");
            }
            else
            {
                PaletteBtn.SetResourceReference(ForegroundProperty, "MutedBrush");
                PaletteBtn.ClearValue(BackgroundProperty);
            }
        };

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
        }
    }

    private static void OnShowSubtitleChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is AppTitleBar bar && e.NewValue is bool show)
            bar.SubtitleText.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        SyncToView(WindowCoordinator.Instance.ActiveView);
        WindowCoordinator.Instance.ActiveViewChanged += OnActiveViewChanged;

        _hostWindow = Window.GetWindow(this);
        if (_hostWindow is not null)
        {
            _hostWindow.StateChanged += OnHostStateChanged;
            UpdateMaxRestoreIcon();
        }
    }

    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        WindowCoordinator.Instance.ActiveViewChanged -= OnActiveViewChanged;
        if (_hostWindow is not null)
        {
            _hostWindow.StateChanged -= OnHostStateChanged;
            _hostWindow = null;
        }
    }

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
        var target = (AppWindowKind)Math.Clamp(index, 0, 3);
        PaletteStudio.Close();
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

    private void OnHostStateChanged(object? sender, EventArgs e) => UpdateMaxRestoreIcon();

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

    /// <summary>获取最大化按钮在屏幕物理像素坐标系下的矩形（供主窗 WM_NCHITTEST 返回 HTMAXBUTTON 触发 Win11 Snap Layouts）。</summary>
    public bool TryGetMaxButtonScreenBounds(out Rect screenRect)
    {
        screenRect = Rect.Empty;
        if (!IsLoaded || !MaxRestoreBtn.IsVisible || MaxRestoreBtn.ActualWidth <= 0 || MaxRestoreBtn.ActualHeight <= 0)
            return false;
        try
        {
            var tl = MaxRestoreBtn.PointToScreen(new Point(0, 0));
            var br = MaxRestoreBtn.PointToScreen(new Point(MaxRestoreBtn.ActualWidth, MaxRestoreBtn.ActualHeight));
            screenRect = new Rect(tl, br);
            return true;
        }
        catch
        {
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

    private void PaletteBtn_Click(object sender, RoutedEventArgs e) => PaletteStudio.Toggle(PaletteBtn);

    private void CrossViewLinkBtn_Click(object sender, RoutedEventArgs e)
    {
        PaletteStudio.Close();
        WindowCoordinator.Instance.NavigateTo(AppWindowKind.Debug);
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
