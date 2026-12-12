using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using SerialTool.App.Services;

namespace SerialTool.App.Controls;

/// <summary>毛玻璃快捷 HSV 取色浮层：用于接收设置 TX/RX 配色等场景，支持屏幕边界防裁切与双向实时同步。</summary>
public partial class QuickColorPopover : UserControl
{
    private static readonly SolidColorBrush SwatchInnerBorderBrush = CreateFrozenBrush(Color.FromArgb(48, 128, 128, 128));

    private static SolidColorBrush CreateFrozenBrush(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }

    private readonly SolidColorBrush _previewBrush = new(Color.FromRgb(0, 122, 255));
    private readonly SolidColorBrush _svThumbBrush = new(Color.FromRgb(0, 122, 255));
    private readonly SolidColorBrush _hueThumbBrush = new(Color.FromRgb(0, 122, 255));

    private double _h;
    private double _s = 1;
    private double _v = 1;
    private bool _syncing;
    private bool _draggingSv;
    private bool _draggingHue;
    private bool _inLivePreview;
    private bool _vsyncHooked;
    private string? _pendingHex;
    private TimeSpan _lastVsyncTime = TimeSpan.MinValue;
    private string _defaultHex = "#007AFF";
    private Action<string>? _onColorChanged;
    private readonly PopupToggleGuard _popupGuard;
    private Action? _onClosed;
    private FrameworkElement? _alignRightOf;

    private const uint MONITOR_DEFAULTTONEAREST = 0x00000002;

    [StructLayout(LayoutKind.Sequential)]
    private struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    private struct MONITORINFO
    {
        public int cbSize;
        public RECT rcMonitor;
        public RECT rcWork;
        public uint dwFlags;
    }

    [DllImport("user32.dll")]
    private static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint dwFlags);

    [DllImport("user32.dll")]
    private static extern bool GetMonitorInfo(IntPtr hMonitor, ref MONITORINFO lpmi);

    public bool IsOpen => HostPopup.IsOpen;

    internal PopupToggleGuard ToggleGuard => _popupGuard;

    public QuickColorPopover()
    {
        InitializeComponent();
        _popupGuard = new PopupToggleGuard(HostPopup, this);
        PreviewDot.Background = _previewBrush;
        SvThumb.Fill = _svThumbBrush;
        HueThumb.Fill = _hueThumbBrush;
        HostPopup.CustomPopupPlacementCallback = ComputePlacement;
        BuildQuickSwatches();
        SvArea.SizeChanged += (_, _) => UpdateHsvThumbs();
        HueArea.SizeChanged += (_, _) => UpdateHsvThumbs();
        Unloaded += (_, _) => UnhookVsync();
    }

    /// <summary>打开快捷取色浮层（同锚点再次点击确定性收起不重弹，不同锚点无缝切换；多屏按当前显示器工作区钳制）。
    /// 返回 true 表示实际打开，false 表示本次点击执行了关闭或抑制重弹。</summary>
    public bool Open(
        FrameworkElement anchor,
        string title,
        string currentHex,
        string defaultHex,
        Action<string> onColorChanged,
        Action? onClosed = null,
        FrameworkElement? alignRightOf = null)
    {
        if (!_popupGuard.TryBeginOpen(anchor))
            return false;

        FinishLivePreview();
        TitleText.Text = title;
        _defaultHex = defaultHex;
        _onColorChanged = onColorChanged;
        _onClosed = onClosed;
        _alignRightOf = alignRightOf;

        var c = Appearance.Instance.ResolveOpaqueColor(currentHex);
        LoadColorIntoUi(c, emit: false);

        HostPopup.PlacementTarget = anchor;
        HostPopup.IsOpen = true;
        Dispatcher.BeginInvoke(UpdateHsvThumbs, System.Windows.Threading.DispatcherPriority.Loaded);
        return true;
    }

    public void Close() => _popupGuard.Close();

    private CustomPopupPlacement[] ComputePlacement(Size popupSize, Size targetSize, Point offset)
    {
        var anchor = HostPopup.PlacementTarget as FrameworkElement;
        if (anchor is null)
            return new[] { new CustomPopupPlacement(new Point(0, targetSize.Height + 6), PopupPrimaryAxis.Horizontal) };

        double desiredX = targetSize.Width + 10;
        if (_alignRightOf is not null && _alignRightOf.IsLoaded)
        {
            try
            {
                var rightEdgeInAnchor = _alignRightOf.TranslatePoint(new Point(_alignRightOf.ActualWidth, 0), anchor);
                desiredX = rightEdgeInAnchor.X + 10;
            }
            catch { }
        }

        double desiredY = -20;

        // 钳制在屏幕工作区内（四周保留 10px 安全边距）
        try
        {
            var anchorScreen = anchor.PointToScreen(new Point(0, 0));
            var src = PresentationSource.FromVisual(anchor);
            double dpiX = src?.CompositionTarget?.TransformToDevice.M11 ?? 1.0;
            double dpiY = src?.CompositionTarget?.TransformToDevice.M22 ?? 1.0;
            double ax = anchorScreen.X / dpiX;
            double ay = anchorScreen.Y / dpiY;

            // 通过 Win32 MonitorFromWindow 获取宿主所在当前显示器工作区（彻底修复副屏瞬移回主屏问题）
            var work = GetAnchorMonitorWorkAreaDip(anchor, dpiX, dpiY);
            double popX = ax + desiredX;
            double popY = ay + desiredY;

            if (popX + popupSize.Width > work.Right - 10)
                popX = Math.Max(work.Left + 10, ax - popupSize.Width - 10);
            if (popX < work.Left + 10)
                popX = work.Left + 10;
            if (popY + popupSize.Height > work.Bottom - 10)
                popY = work.Bottom - 10 - popupSize.Height;
            if (popY < work.Top + 10)
                popY = work.Top + 10;

            desiredX = popX - ax;
            desiredY = popY - ay;
        }
        catch { }

        return new[]
        {
            new CustomPopupPlacement(new Point(desiredX, desiredY), PopupPrimaryAxis.Vertical),
            new CustomPopupPlacement(new Point(0, targetSize.Height + 6), PopupPrimaryAxis.Horizontal)
        };
    }

    private static Rect GetAnchorMonitorWorkAreaDip(FrameworkElement anchor, double dpiX, double dpiY)
    {
        try
        {
            var win = Window.GetWindow(anchor);
            var hwnd = win is not null ? new WindowInteropHelper(win).Handle : IntPtr.Zero;
            if (hwnd != IntPtr.Zero)
            {
                var hMon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                if (hMon != IntPtr.Zero)
                {
                    var mi = new MONITORINFO { cbSize = Marshal.SizeOf<MONITORINFO>() };
                    if (GetMonitorInfo(hMon, ref mi))
                    {
                        var r = mi.rcWork;
                        return new Rect(
                            r.Left / dpiX,
                            r.Top / dpiY,
                            Math.Max(1, (r.Right - r.Left) / dpiX),
                            Math.Max(1, (r.Bottom - r.Top) / dpiY));
                    }
                }
            }
        }
        catch { }
        return SystemParameters.WorkArea;
    }

    private void BuildQuickSwatches()
    {
        QuickSwatchesGrid.Children.Clear();
        foreach (var (name, hex) in Appearance.QuickSwatches)
        {
            var h = hex;
            var ring = new Border
            {
                Width = 22,
                Height = 22,
                CornerRadius = new CornerRadius(11),
                Margin = new Thickness(2),
                Padding = new Thickness(2),
                BorderThickness = new Thickness(1.5),
                BorderBrush = Brushes.Transparent,
                Cursor = Cursors.Hand,
                ToolTip = $"{name} ({h})",
                Tag = h,
                Child = new Border
                {
                    CornerRadius = new CornerRadius(9),
                    Background = CreateFrozenBrush(Appearance.ParseColorOrDefault(h, Colors.Blue)),
                    BorderBrush = SwatchInnerBorderBrush,
                    BorderThickness = new Thickness(0.75)
                }
            };
            ring.MouseLeftButtonDown += (_, e) =>
            {
                e.Handled = true;
                var c = Appearance.ParseColorOrDefault(h, Colors.Blue);
                LoadColorIntoUi(c, emit: true);
            };
            QuickSwatchesGrid.Children.Add(ring);
        }
    }

    private void LoadColorIntoUi(Color c, bool emit)
    {
        (var h, var s, var v) = RgbToHsv(c);
        if (s > 0.001) _h = h;
        _s = s;
        _v = v;
        SyncControlsFromHsv(emit);
    }

    private void SyncControlsFromHsv(bool emit)
    {
        var c = HsvToRgb(_h, _s, _v);
        var hex = Appearance.FormatRgb(c);
        var pureHue = HsvToRgb(_h, 1, 1);

        _syncing = true;
        try
        {
            HueStop.Color = pureHue;
            _previewBrush.Color = c;
            _svThumbBrush.Color = c;
            _hueThumbBrush.Color = pureHue;
            if (HexBox.Text != hex) HexBox.Text = hex;
            var rStr = c.R.ToString();
            var gStr = c.G.ToString();
            var bStr = c.B.ToString();
            if (RBox.Text != rStr) RBox.Text = rStr;
            if (GBox.Text != gStr) GBox.Text = gStr;
            if (BBox.Text != bStr) BBox.Text = bStr;
            UpdateQuickSwatchRing(hex);
            UpdateHsvThumbs();
        }
        finally
        {
            _syncing = false;
        }

        if (emit)
        {
            if (_inLivePreview)
                ScheduleVsyncEmit(hex);
            else
                _onColorChanged?.Invoke(hex);
        }
    }

    private void UpdateQuickSwatchRing(string activeHex)
    {
        foreach (var child in QuickSwatchesGrid.Children)
        {
            if (child is not Border ring || ring.Tag is not string h) continue;
            if (string.Equals(h, activeHex, StringComparison.OrdinalIgnoreCase))
                ring.SetResourceReference(Border.BorderBrushProperty, "AccentBrush");
            else
                ring.BorderBrush = Brushes.Transparent;
        }
    }

    private void UpdateHsvThumbs()
    {
        if (SvArea.ActualWidth > 1 && SvArea.ActualHeight > 1)
        {
            Canvas.SetLeft(SvThumbWrap, _s * SvArea.ActualWidth - SvThumbWrap.Width / 2);
            Canvas.SetTop(SvThumbWrap, (1 - _v) * SvArea.ActualHeight - SvThumbWrap.Height / 2);
        }
        if (HueArea.ActualWidth > 1)
        {
            Canvas.SetLeft(HueThumbWrap, (_h / 360.0) * HueArea.ActualWidth - HueThumbWrap.Width / 2);
            Canvas.SetTop(HueThumbWrap, (HueArea.ActualHeight - HueThumbWrap.Height) / 2);
        }
    }

    private void UpdateSvFromPoint(Point pt)
    {
        if (SvArea.ActualWidth <= 1 || SvArea.ActualHeight <= 1) return;
        _s = Math.Clamp(pt.X / SvArea.ActualWidth, 0, 1);
        _v = Math.Clamp(1 - pt.Y / SvArea.ActualHeight, 0, 1);
        SyncControlsFromHsv(emit: true);
    }

    private void UpdateHueFromPoint(Point pt)
    {
        if (HueArea.ActualWidth <= 1) return;
        _h = Math.Clamp(pt.X / HueArea.ActualWidth, 0, 1) * 359.99;
        EnsureChromaticForHuePick(ref _s, ref _v);
        SyncControlsFromHsv(emit: true);
    }

    /// <summary>在近灰白（低饱和度）或近纯黑（极低亮度）颜色上直接拖动彩虹色相条时，
    /// 自动抬升至清晰可辨的彩色区间，避免拖色相条后色值仍停留在灰/黑区域造成“改色无反应”错觉。</summary>
    internal static void EnsureChromaticForHuePick(ref double s, ref double v)
    {
        if (s < 0.16) s = 0.68;
        if (v < 0.16) v = 0.55;
    }

    private void StartLivePreview()
    {
        if (_inLivePreview) return;
        _inLivePreview = true;
        Appearance.Instance.BeginLivePreview();
    }

    private void FinishLivePreview()
    {
        FlushPendingVsyncEmit();
        UnhookVsync();
        if (!_inLivePreview) return;
        _inLivePreview = false;
        Appearance.Instance.EndLivePreview();
    }

    private void ScheduleVsyncEmit(string hex)
    {
        _pendingHex = hex;
        if (_vsyncHooked) return;
        _vsyncHooked = true;
        _lastVsyncTime = TimeSpan.MinValue;
        CompositionTarget.Rendering += OnLivePreviewRendering;
    }

    private void UnhookVsync()
    {
        if (!_vsyncHooked) return;
        _vsyncHooked = false;
        _lastVsyncTime = TimeSpan.MinValue;
        CompositionTarget.Rendering -= OnLivePreviewRendering;
    }

    private void OnLivePreviewRendering(object? sender, EventArgs e)
    {
        if (e is RenderingEventArgs re)
        {
            if (re.RenderingTime == _lastVsyncTime) return;
            _lastVsyncTime = re.RenderingTime;
        }

        if (_pendingHex is null)
        {
            if (!_draggingSv && !_draggingHue)
                UnhookVsync();
            return;
        }

        FlushPendingVsyncEmit();
        if (!_draggingSv && !_draggingHue && _pendingHex is null)
            UnhookVsync();
    }

    private void FlushPendingVsyncEmit()
    {
        var hex = _pendingHex;
        _pendingHex = null;
        if (hex is not null)
            _onColorChanged?.Invoke(hex);
    }

    private void Sv_MouseDown(object sender, MouseButtonEventArgs e)
    {
        _draggingSv = true;
        StartLivePreview();
        SvStage.CaptureMouse();
        UpdateSvFromPoint(e.GetPosition(SvArea));
    }

    private void Sv_MouseMove(object sender, MouseEventArgs e)
    {
        if (_draggingSv) UpdateSvFromPoint(e.GetPosition(SvArea));
    }

    private void Sv_MouseUp(object sender, MouseButtonEventArgs e)
    {
        if (!_draggingSv) return;
        _draggingSv = false;
        SvStage.ReleaseMouseCapture();
        FinishLivePreview();
    }

    private void Sv_LostMouseCapture(object sender, MouseEventArgs e)
    {
        if (!_draggingSv) return;
        _draggingSv = false;
        FinishLivePreview();
    }

    private void Hue_MouseDown(object sender, MouseButtonEventArgs e)
    {
        _draggingHue = true;
        StartLivePreview();
        HueStage.CaptureMouse();
        UpdateHueFromPoint(e.GetPosition(HueArea));
    }

    private void Hue_MouseMove(object sender, MouseEventArgs e)
    {
        if (_draggingHue) UpdateHueFromPoint(e.GetPosition(HueArea));
    }

    private void Hue_MouseUp(object sender, MouseButtonEventArgs e)
    {
        if (!_draggingHue) return;
        _draggingHue = false;
        HueStage.ReleaseMouseCapture();
        FinishLivePreview();
    }

    private void Hue_LostMouseCapture(object sender, MouseEventArgs e)
    {
        if (!_draggingHue) return;
        _draggingHue = false;
        FinishLivePreview();
    }

    private void HexBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        var raw = HexBox.Text.Trim();
        if (!raw.StartsWith('#')) raw = "#" + raw;
        if (raw.Length == 7 && Appearance.TryParseColor(raw, out var c))
            LoadColorIntoUi(c, emit: true);
    }

    private void RgbBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        if (byte.TryParse(RBox.Text.Trim(), out var r) &&
            byte.TryParse(GBox.Text.Trim(), out var g) &&
            byte.TryParse(BBox.Text.Trim(), out var b))
        {
            LoadColorIntoUi(Color.FromRgb(r, g, b), emit: true);
        }
    }

    private void Reset_Click(object sender, RoutedEventArgs e)
    {
        var c = Appearance.Instance.ResolveOpaqueColor(_defaultHex);
        LoadColorIntoUi(c, emit: true);
    }

    private void Close_Click(object sender, RoutedEventArgs e) => _popupGuard.Close();

    private void HostPopup_Closed(object? sender, EventArgs e)
    {
        _draggingSv = false;
        _draggingHue = false;
        FinishLivePreview();
        _onClosed?.Invoke();
    }

    internal static (double H, double S, double V) RgbToHsv(Color c)
    {
        double r = c.R / 255.0, g = c.G / 255.0, b = c.B / 255.0;
        double max = Math.Max(r, Math.Max(g, b));
        double min = Math.Min(r, Math.Min(g, b));
        double d = max - min;
        double h = 0;
        if (d > 1e-6)
        {
            if (Math.Abs(max - r) < 1e-6) h = 60 * (((g - b) / d) % 6);
            else if (Math.Abs(max - g) < 1e-6) h = 60 * (((b - r) / d) + 2);
            else h = 60 * (((r - g) / d) + 4);
        }
        if (h < 0) h += 360;
        double s = max <= 1e-6 ? 0 : d / max;
        return (h, s, max);
    }

    internal static Color HsvToRgb(double h, double s, double v)
    {
        h = ((h % 360) + 360) % 360;
        double c = v * s;
        double x = c * (1 - Math.Abs((h / 60.0) % 2 - 1));
        double m = v - c;
        (double r, double g, double b) = h switch
        {
            < 60 => (c, x, 0.0),
            < 120 => (x, c, 0.0),
            < 180 => (0.0, c, x),
            < 240 => (0.0, x, c),
            < 300 => (x, 0.0, c),
            _ => (c, 0.0, x)
        };
        return Color.FromRgb(
            (byte)Math.Clamp(Math.Round((r + m) * 255), 0, 255),
            (byte)Math.Clamp(Math.Round((g + m) * 255), 0, 255),
            (byte)Math.Clamp(Math.Round((b + m) * 255), 0, 255));
    }
}
