using System.ComponentModel;
using System.Diagnostics;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using SerialTool.App.Services;

namespace SerialTool.App.Controls;

/// <summary>现代毛玻璃外观工作室浮层（附着于五视图标题栏右上角常驻调色盘按钮）：
/// Tab 1「外观预设」（6 张迷你窗口主题卡 + 8 色强调圆环 + 一体化 5 段字号条含 9~24 px 列表）；
/// Tab 2「精细调色」（6 分类 × 52 项全量实时可调令牌 + 无裁切 2D HSV 色板 + 不透明度滑条 + HEX/ARGB/RGB）。</summary>
public partial class PaletteFlyout : UserControl
{
    private static readonly int[] QuickFontPresets = { 12, 13, 14, 16 };
    private static readonly SolidColorBrush SwatchInnerBorderBrush = CreateFrozenBrush(Color.FromArgb(48, 128, 128, 128));
    private static readonly SolidColorBrush ChipDotBorderBrush = CreateFrozenBrush(Color.FromArgb(64, 128, 128, 128));
    private static readonly SolidColorBrush MiniDotRedBrush = CreateFrozenBrush(Color.FromRgb(255, 95, 86));
    private static readonly SolidColorBrush MiniDotYellowBrush = CreateFrozenBrush(Color.FromRgb(255, 189, 46));
    private static readonly SolidColorBrush MiniDotGreenBrush = CreateFrozenBrush(Color.FromRgb(39, 201, 63));
    private static readonly DrawingBrush SmallCheckerBrush = CreateCheckerboardBrush(3.5);
    private static readonly DrawingBrush BarCheckerBrush = CreateCheckerboardBrush(4.5);

    private static SolidColorBrush CreateFrozenBrush(Color c, double opacity = 1.0)
    {
        var b = new SolidColorBrush(c);
        if (opacity < 0.999) b.Opacity = opacity;
        b.Freeze();
        return b;
    }

    private static DrawingBrush CreateCheckerboardBrush(double tileSize)
    {
        var group = new DrawingGroup();
        group.Children.Add(new GeometryDrawing(
            CreateFrozenBrush(Color.FromRgb(0xF2, 0xF2, 0xF5)),
            null,
            new RectangleGeometry(new Rect(0, 0, tileSize * 2, tileSize * 2))));
        var darkGeo = new GeometryGroup();
        darkGeo.Children.Add(new RectangleGeometry(new Rect(0, 0, tileSize, tileSize)));
        darkGeo.Children.Add(new RectangleGeometry(new Rect(tileSize, tileSize, tileSize, tileSize)));
        darkGeo.Freeze();
        group.Children.Add(new GeometryDrawing(
            CreateFrozenBrush(Color.FromRgb(0xC6, 0xC6, 0xCE)),
            null,
            darkGeo));
        group.Freeze();

        var brush = new DrawingBrush(group)
        {
            TileMode = TileMode.Tile,
            Viewport = new Rect(0, 0, tileSize * 2, tileSize * 2),
            ViewportUnits = BrushMappingMode.Absolute,
        };
        brush.Freeze();
        return brush;
    }

    private static string FormatTokenHex(byte a, Color rgb)
        => a == 255
            ? $"#{rgb.R:X2}{rgb.G:X2}{rgb.B:X2}"
            : $"#{a:X2}{rgb.R:X2}{rgb.G:X2}{rgb.B:X2}";

    private sealed class TokenChipSlot
    {
        public required Border Chip { get; init; }
        public required SolidColorBrush DotBrush { get; init; }
        public required TextBlock Label { get; init; }
        public PaletteTokenItem? Item { get; set; }
    }

    private readonly SolidColorBrush _editPreviewBrush = new(Color.FromRgb(0, 122, 255));
    private readonly SolidColorBrush _svThumbBrush = new(Color.FromRgb(0, 122, 255));
    private readonly SolidColorBrush _hueThumbBrush = new(Color.FromRgb(0, 122, 255));
    private readonly SolidColorBrush _alphaThumbBrush = new(Color.FromArgb(255, 0, 122, 255));
    private readonly SolidColorBrush _activeAccentRingBrush = new(Color.FromRgb(0, 122, 255));
    private readonly List<TokenChipSlot> _tokenChipSlots = new(16);

    private int _catIndex;
    private string _activeTokenProp = nameof(Appearance.MainBgHex);
    private double _h = 211;
    private double _s = 1;
    private double _v = 1;
    private byte _a = 255;
    private bool _syncing;
    private bool _syncingPerf;
    private bool _draggingSv;
    private bool _draggingHue;
    private bool _draggingAlpha;
    private bool _inLivePreview;
    private bool _vsyncHooked;
    private string? _pendingTokenProp;
    private string? _pendingTokenHex;
    private TimeSpan _lastVsyncTime = TimeSpan.MinValue;
    private readonly PopupToggleGuard _hostGuard;
    private readonly PopupToggleGuard _fontMenuGuard;

    public bool IsOpen => HostPopup.IsOpen;

    internal PopupToggleGuard HostToggleGuard => _hostGuard;
    internal PopupToggleGuard FontMenuToggleGuard => _fontMenuGuard;

    public event EventHandler<bool>? OpenStateChanged;

    public PaletteFlyout()
    {
        InitializeComponent();
        _hostGuard = new PopupToggleGuard(HostPopup, this);
        _fontMenuGuard = new PopupToggleGuard(FontMenuPopup, this);

        EditPreviewHost.Background = SmallCheckerBrush;
        EditPreviewDot.Background = _editPreviewBrush;
        SvThumb.Fill = _svThumbBrush;
        HueThumb.Fill = _hueThumbBrush;
        AlphaCheckerRect.Fill = BarCheckerBrush;
        AlphaThumbChecker.Fill = SmallCheckerBrush;
        AlphaThumb.Fill = _alphaThumbBrush;
        InitTokenChipPool();

        MainTabSeg.ItemsSource = new[]
        {
            new SegmentItem("外观预设"),
            new SegmentItem("精细调色")
        };
        MainTabSeg.SelectionChanged += (_, idx) =>
        {
            PresetsPanel.Visibility = idx == 0 ? Visibility.Visible : Visibility.Collapsed;
            CustomPanel.Visibility = idx == 1 ? Visibility.Visible : Visibility.Collapsed;
            if (idx == 1)
            {
                BuildTokenChips();
                LoadActiveTokenToPicker();
                Dispatcher.BeginInvoke(UpdateHsvThumbs, System.Windows.Threading.DispatcherPriority.Loaded);
            }
        };

        CatSeg.ItemsSource = Appearance.PaletteCategories
            .Select(c => new SegmentItem(c.Label))
            .ToArray();
        CatSeg.SelectionChanged += (_, idx) =>
        {
            _catIndex = Math.Clamp(idx, 0, Appearance.PaletteCategories.Length - 1);
            var items = Appearance.PaletteCategories[_catIndex].Items;
            if (!items.Any(i => i.PropertyName == _activeTokenProp))
                _activeTokenProp = items[0].PropertyName;
            TokenChipsScroll.ScrollToTop();
            BuildTokenChips();
            LoadActiveTokenToPicker();
        };

        FontSeg.SegmentClicked += OnFontSegmentClicked;

        PerfSeg.ItemsSource = new[]
        {
            new SegmentItem("自动"),
            new SegmentItem("标准"),
            new SegmentItem("省电")
        };
        PerfSeg.SelectionChanged += (_, idx) =>
        {
            if (_syncingPerf) return;
            PerformanceProfile.Instance.Mode = idx switch
            {
                1 => PerformanceMode.Standard,
                2 => PerformanceMode.LowPower,
                _ => PerformanceMode.Auto,
            };
            RefreshPerformanceSegment();
        };

        BuildThemeCards();
        BuildAccentRings();
        BuildCustomSwatches();
        BuildFontSizeMenu();
        RebuildFontSegments();
        RefreshPerformanceSegment();

        SvArea.SizeChanged += (_, _) => UpdateHsvThumbs();
        HueArea.SizeChanged += (_, _) => UpdateHsvThumbs();
        AlphaArea.SizeChanged += (_, _) => UpdateHsvThumbs();

        Loaded += (_, _) =>
        {
            Appearance.Instance.PropertyChanged += OnAppearancePropertyChanged;
            PerformanceProfile.Instance.Changed += OnPerformanceProfileChanged;
        };
        Unloaded += (_, _) =>
        {
            Appearance.Instance.PropertyChanged -= OnAppearancePropertyChanged;
            PerformanceProfile.Instance.Changed -= OnPerformanceProfileChanged;
            UnhookVsync();
        };
    }

    public void Toggle(FrameworkElement anchor)
    {
        if (!_hostGuard.TryBeginOpen(anchor))
            return;
        HostPopup.PlacementTarget = anchor;
        HostPopup.HorizontalOffset = anchor.ActualWidth - 408;
        HostPopup.IsOpen = true;
    }

    public void Close()
    {
        _fontMenuGuard.Close();
        _hostGuard.Close();
    }

    private void HostPopup_Opened(object? sender, EventArgs e)
    {
        RefreshAllUi();
        OpenStateChanged?.Invoke(this, true);
        Dispatcher.BeginInvoke(UpdateHsvThumbs, System.Windows.Threading.DispatcherPriority.Loaded);
    }

    private void HostPopup_Closed(object? sender, EventArgs e)
    {
        _draggingSv = false;
        _draggingHue = false;
        _draggingAlpha = false;
        FinishLivePreview();
        _fontMenuGuard.Close();
        OpenStateChanged?.Invoke(this, false);
    }

    private void StartLivePreview()
    {
        if (_inLivePreview) return;
        _inLivePreview = true;
        Appearance.Instance.BeginLivePreview();
    }

    private void FinishLivePreview()
    {
        FlushPendingVsyncToken();
        UnhookVsync();
        if (!_inLivePreview) return;
        _inLivePreview = false;
        Appearance.Instance.EndLivePreview();
    }

    private void ScheduleVsyncTokenApply(string propName, string hex)
    {
        _pendingTokenProp = propName;
        _pendingTokenHex = hex;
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

        if (_pendingTokenHex is null)
        {
            if (!_draggingSv && !_draggingHue && !_draggingAlpha)
                UnhookVsync();
            return;
        }

        FlushPendingVsyncToken();
        if (!_draggingSv && !_draggingHue && !_draggingAlpha && _pendingTokenHex is null)
            UnhookVsync();
    }

    private void FlushPendingVsyncToken()
    {
        var prop = _pendingTokenProp;
        var hex = _pendingTokenHex;
        _pendingTokenProp = null;
        _pendingTokenHex = null;
        if (prop is null || hex is null) return;

        bool prevSync = _syncing;
        _syncing = true;
        try
        {
            Appearance.Instance.SetTokenHex(prop, hex);
            RefreshTokenChipSwatches();
            RefreshPresetAndRingHighlights();
        }
        finally
        {
            _syncing = prevSync;
        }
    }

    private void OnAppearancePropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (!HostPopup.IsOpen || _syncing) return;
        RefreshPresetAndRingHighlights();
        if (CustomPanel.Visibility == Visibility.Visible)
        {
            RefreshTokenChipSwatches();
            if (e.PropertyName == _activeTokenProp)
                LoadActiveTokenToPicker();
        }
        if (e.PropertyName == nameof(Appearance.UiFontSize))
            RebuildFontSegments();
    }

    private void OnPerformanceProfileChanged(object? sender, EventArgs e)
    {
        if (!HostPopup.IsOpen) return;
        if (Dispatcher.CheckAccess())
            RefreshPerformanceSegment();
        else
            Dispatcher.BeginInvoke(RefreshPerformanceSegment);
    }

    private void RefreshPerformanceSegment()
    {
        var profile = PerformanceProfile.Instance;
        var idx = profile.Mode switch
        {
            PerformanceMode.Standard => 1,
            PerformanceMode.LowPower => 2,
            _ => 0,
        };

        _syncingPerf = true;
        try
        {
            if (PerfSeg.SelectedIndex != idx)
                PerfSeg.SelectedIndex = idx;
        }
        finally
        {
            _syncingPerf = false;
        }

        PerfModeReadout.Text = profile.Mode switch
        {
            PerformanceMode.Standard => "标准 · 全特效",
            PerformanceMode.LowPower => "省电 · 低内存/低占用",
            _ => profile.IsLowPower ? "自动 · 当前省电" : "自动 · 当前标准",
        };

        var tip = $"硬件自动检测：{profile.AutoDetectedReason}\n" +
                  "标准档：2000 行 / 240K 字符 / 启用过渡动画与浮层投影\n" +
                  "省电档：1000 行 / 120K 字符 / 关闭投影与动画并降低刷新率";
        PerfHeaderGrid.ToolTip = tip;
        PerfSeg.ToolTip = tip;
    }

    private void RefreshAllUi()
    {
        RefreshPresetAndRingHighlights();
        RebuildFontSegments();
        RefreshPerformanceSegment();
        BuildTokenChips();
        LoadActiveTokenToPicker();
    }

    private void BuildThemeCards()
    {
        ThemeCardsGrid.Children.Clear();
        foreach (var preset in Appearance.Presets)
        {
            var p = preset;
            var mainBg = CreateFrozenBrush(Appearance.ParseColorOrDefault(p.MainBg, Colors.White));
            var panelBg = CreateFrozenBrush(Appearance.ParseColorOrDefault(p.Panel, Colors.White));
            var barBg = CreateFrozenBrush(Appearance.ParseColorOrDefault(p.BarBg, Colors.White));
            var accBg = CreateFrozenBrush(Appearance.ParseColorOrDefault(p.Accent, Colors.DodgerBlue));
            var borderBrush = CreateFrozenBrush(Appearance.ParseColorOrDefault(p.Border, Colors.Gray));
            var mutedBg = CreateFrozenBrush(Appearance.ParseColorOrDefault(p.Muted, Colors.Gray), opacity: 0.35);

            // 迷你窗口预览图
            var miniWin = new Border
            {
                Height = 46,
                CornerRadius = new CornerRadius(7),
                Background = mainBg,
                BorderBrush = borderBrush,
                BorderThickness = new Thickness(0.75),
                ClipToBounds = true,
                Margin = new Thickness(0, 0, 0, 5)
            };

            var winGrid = new Grid();
            winGrid.RowDefinitions.Add(new RowDefinition { Height = new GridLength(11) });
            winGrid.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });

            var titleStrip = new Border { Background = barBg, Padding = new Thickness(4, 0, 4, 0) };
            var dots = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            dots.Children.Add(new Ellipse { Width = 3.5, Height = 3.5, Fill = MiniDotRedBrush, Margin = new Thickness(0, 0, 2, 0) });
            dots.Children.Add(new Ellipse { Width = 3.5, Height = 3.5, Fill = MiniDotYellowBrush, Margin = new Thickness(0, 0, 2, 0) });
            dots.Children.Add(new Ellipse { Width = 3.5, Height = 3.5, Fill = MiniDotGreenBrush });
            titleStrip.Child = dots;
            Grid.SetRow(titleStrip, 0);

            var bodyGrid = new Grid { Margin = new Thickness(4) };
            bodyGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(24) });
            bodyGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(3) });
            bodyGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            var sideCard = new Border { CornerRadius = new CornerRadius(3), Background = panelBg, Padding = new Thickness(2.5) };
            var sideStack = new StackPanel();
            sideStack.Children.Add(new Border { Height = 3, CornerRadius = new CornerRadius(1.5), Background = accBg, Margin = new Thickness(0, 1, 2, 2.5) });
            sideStack.Children.Add(new Border { Height = 2.5, CornerRadius = new CornerRadius(1), Background = mutedBg, Margin = new Thickness(0, 0, 5, 2) });
            sideStack.Children.Add(new Border { Height = 2.5, CornerRadius = new CornerRadius(1), Background = mutedBg, Margin = new Thickness(0, 0, 3, 0) });
            sideCard.Child = sideStack;
            Grid.SetColumn(sideCard, 0);

            var mainCard = new Border { CornerRadius = new CornerRadius(3), Background = panelBg, Padding = new Thickness(3.5) };
            var mainStack = new StackPanel();
            mainStack.Children.Add(new Border { Height = 3, Width = 28, HorizontalAlignment = HorizontalAlignment.Left, CornerRadius = new CornerRadius(1.5), Background = accBg, Margin = new Thickness(0, 1, 0, 3) });
            mainStack.Children.Add(new Border { Height = 2.5, CornerRadius = new CornerRadius(1), Background = mutedBg, Margin = new Thickness(0, 0, 6, 2.5) });
            mainStack.Children.Add(new Border { Height = 2.5, CornerRadius = new CornerRadius(1), Background = mutedBg, Margin = new Thickness(0, 0, 14, 0) });
            mainCard.Child = mainStack;
            Grid.SetColumn(mainCard, 2);

            bodyGrid.Children.Add(sideCard);
            bodyGrid.Children.Add(mainCard);
            Grid.SetRow(bodyGrid, 1);

            winGrid.Children.Add(titleStrip);
            winGrid.Children.Add(bodyGrid);
            miniWin.Child = winGrid;

            var labelRow = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center };
            var nameTb = new TextBlock { Text = p.Name, FontSize = 11.5, FontWeight = FontWeights.Medium };
            nameTb.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
            labelRow.Children.Add(nameTb);

            if (!string.IsNullOrEmpty(p.Badge))
            {
                var badge = new Border
                {
                    CornerRadius = new CornerRadius(4),
                    Padding = new Thickness(4, 0.5, 4, 0.5),
                    Margin = new Thickness(4, 0, 0, 0),
                    VerticalAlignment = VerticalAlignment.Center,
                    Child = new TextBlock { Text = p.Badge, FontSize = 9.5, FontWeight = FontWeights.SemiBold }
                };
                badge.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");
                ((TextBlock)badge.Child).SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
                labelRow.Children.Add(badge);
            }

            var content = new StackPanel();
            content.Children.Add(miniWin);
            content.Children.Add(labelRow);

            var card = new Border
            {
                Tag = p,
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(6, 6, 6, 6),
                Margin = new Thickness(3),
                BorderThickness = new Thickness(1.5),
                Cursor = Cursors.Hand,
                Child = content
            };
            card.SetResourceReference(Border.BackgroundProperty, "SubCardBrush");
            card.SetResourceReference(Border.BorderBrushProperty, "SeparatorBrush");

            card.MouseLeftButtonDown += (_, e) =>
            {
                e.Handled = true;
                Appearance.Instance.ApplyPreset(p);
                RefreshPresetAndRingHighlights();
            };

            ThemeCardsGrid.Children.Add(card);
        }
    }

    private void BuildAccentRings()
    {
        AccentRingsGrid.Children.Clear();
        foreach (var (name, hex) in Appearance.AccentSwatches)
        {
            var h = hex;
            var ring = new Border
            {
                Width = 28,
                Height = 28,
                CornerRadius = new CornerRadius(14),
                Padding = new Thickness(2.5),
                Margin = new Thickness(2),
                BorderThickness = new Thickness(2),
                BorderBrush = Brushes.Transparent,
                Cursor = Cursors.Hand,
                ToolTip = $"{name} ({h})",
                Tag = h,
                Child = new Border
                {
                    CornerRadius = new CornerRadius(11),
                    Background = CreateFrozenBrush(Appearance.ParseColorOrDefault(h, Colors.DodgerBlue))
                }
            };
            ring.MouseLeftButtonDown += (_, e) =>
            {
                e.Handled = true;
                Appearance.Instance.ApplyAccent(h);
                RefreshPresetAndRingHighlights();
            };
            AccentRingsGrid.Children.Add(ring);
        }
    }

    private void BuildCustomSwatches()
    {
        CustomSwatchesGrid.Children.Clear();
        foreach (var (name, hex) in Appearance.QuickSwatches)
        {
            var h = hex;
            var ring = new Border
            {
                Width = 24,
                Height = 24,
                CornerRadius = new CornerRadius(12),
                Padding = new Thickness(2),
                Margin = new Thickness(2),
                BorderThickness = new Thickness(1.6),
                BorderBrush = Brushes.Transparent,
                Cursor = Cursors.Hand,
                ToolTip = $"{name} ({h})",
                Tag = h,
                Child = new Border
                {
                    CornerRadius = new CornerRadius(10),
                    Background = CreateFrozenBrush(Appearance.ParseColorOrDefault(h, Colors.DodgerBlue)),
                    BorderBrush = SwatchInnerBorderBrush,
                    BorderThickness = new Thickness(0.75)
                }
            };
            ring.MouseLeftButtonDown += (_, e) =>
            {
                e.Handled = true;
                var c = Appearance.ParseColorOrDefault(h, Colors.DodgerBlue);
                // 快捷色环点击保留当前不透明度 _a（避免半透明高亮瞬间变不透明糊字）
                LoadColorToPicker(c, preserveAlpha: true, applyToAppearance: true);
            };
            CustomSwatchesGrid.Children.Add(ring);
        }
    }

    private void BuildFontSizeMenu()
    {
        FontSizeList.Children.Clear();
        for (int sz = 9; sz <= 24; sz++)
        {
            var s = sz;
            var grid = new Grid();
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var tb = new TextBlock
            {
                Text = s == 13 ? "13 px · 默认" : $"{s} px",
                FontSize = 12,
                VerticalAlignment = VerticalAlignment.Center
            };
            Grid.SetColumn(tb, 0);

            var chk = new LineIcon
            {
                Data = TryFindResource("IcoCheck") as Geometry,
                Size = 12,
                StrokeThickness = 2,
                Margin = new Thickness(8, 0, 0, 0),
                VerticalAlignment = VerticalAlignment.Center,
                Visibility = Visibility.Collapsed
            };
            chk.SetResourceReference(ForegroundProperty, "TintTextBrush");
            Grid.SetColumn(chk, 1);

            grid.Children.Add(tb);
            grid.Children.Add(chk);

            var row = new Border
            {
                Tag = (s, tb, chk),
                CornerRadius = new CornerRadius(6),
                Padding = new Thickness(8, 5, 8, 5),
                Margin = new Thickness(0, 1, 0, 1),
                Background = Brushes.Transparent,
                Cursor = Cursors.Hand,
                Child = grid
            };
            row.MouseEnter += (_, _) =>
            {
                if (Math.Abs(Appearance.Instance.EffectiveFontSize - s) > 0.1)
                    row.SetResourceReference(Border.BackgroundProperty, "FillBrush");
            };
            row.MouseLeave += (_, _) =>
            {
                if (Math.Abs(Appearance.Instance.EffectiveFontSize - s) > 0.1)
                    row.Background = Brushes.Transparent;
            };
            row.MouseLeftButtonDown += (_, e) =>
            {
                e.Handled = true;
                ApplyFontSize(s);
                _fontMenuGuard.Close();
            };
            FontSizeList.Children.Add(row);
        }
    }

    private void RebuildFontSegments()
    {
        var cur = (int)Math.Round(Appearance.Instance.EffectiveFontSize);
        var idx = Array.IndexOf(QuickFontPresets, cur);
        var otherLabel = idx >= 0 ? "其他" : $"{cur}";

        FontSeg.ItemsSource = new[]
        {
            new SegmentItem("12"),
            new SegmentItem("默认"),
            new SegmentItem("14"),
            new SegmentItem("16"),
            new SegmentItem(otherLabel, HasChevron: true)
        };
        FontSeg.SelectedIndex = idx >= 0 ? idx : 4;
        FontSizeReadout.Text = cur == 13 ? "默认 · 13 px" : $"{cur} px";
        RefreshFontMenuHighlights(cur);
    }

    private void RefreshFontMenuHighlights(int cur)
    {
        foreach (var child in FontSizeList.Children)
        {
            if (child is not Border row || row.Tag is not ValueTuple<int, TextBlock, LineIcon> tag) continue;
            var active = tag.Item1 == cur;
            if (active)
            {
                row.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");
                tag.Item2.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
                tag.Item2.FontWeight = FontWeights.SemiBold;
                tag.Item3.Visibility = Visibility.Visible;
            }
            else
            {
                row.Background = Brushes.Transparent;
                tag.Item2.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
                tag.Item2.FontWeight = FontWeights.Normal;
                tag.Item3.Visibility = Visibility.Collapsed;
            }
        }
    }

    private void OnFontSegmentClicked(object? sender, SegmentClickedEventArgs e)
    {
        if (e.Index < 4)
        {
            _fontMenuGuard.Close();
            ApplyFontSize(QuickFontPresets[e.Index]);
            return;
        }

        // 第 5 段「其他 ⌄」：锚定在该分段正下方弹出 9~24 px 选单（确定性开关守卫，支持慢按与即时重开）
        e.Handled = true;
        if (!_fontMenuGuard.TryBeginOpen(e.Element))
            return;
        RefreshFontMenuHighlights((int)Math.Round(Appearance.Instance.EffectiveFontSize));
        FontMenuPopup.PlacementTarget = e.Element;
        FontMenuPopup.IsOpen = true;
    }

    private void FontMenuPopup_Closed(object? sender, EventArgs e)
    {
    }

    private void ApplyFontSize(int size)
    {
        Appearance.Instance.UiFontSize = size == 13 ? "" : size.ToString();
        RebuildFontSegments();
    }

    private void RefreshPresetAndRingHighlights()
    {
        var ap = Appearance.Instance;
        var matched = ap.MatchPreset();
        ActivePresetBadge.Text = matched?.Name ?? "自定义";

        foreach (var child in ThemeCardsGrid.Children)
        {
            if (child is not Border card || card.Tag is not AppearancePreset p) continue;
            var active = matched is not null && string.Equals(matched.Name, p.Name, StringComparison.OrdinalIgnoreCase);
            card.SetResourceReference(Border.BorderBrushProperty, active ? "AccentBrush" : "SeparatorBrush");
            card.SetResourceReference(Border.BackgroundProperty, active ? "TintBgBrush" : "SubCardBrush");
        }

        foreach (var child in AccentRingsGrid.Children)
        {
            if (child is not Border ring || ring.Tag is not string h) continue;
            var active = string.Equals(h, ap.AccentHex, StringComparison.OrdinalIgnoreCase);
            if (active)
            {
                _activeAccentRingBrush.Color = Appearance.ParseColorOrDefault(h, Colors.DodgerBlue);
                ring.BorderBrush = _activeAccentRingBrush;
            }
            else
            {
                ring.BorderBrush = Brushes.Transparent;
            }
        }
    }

    private void InitTokenChipPool()
    {
        TokenChipsGrid.Children.Clear();
        _tokenChipSlots.Clear();
        int maxCount = Appearance.PaletteCategories.Max(c => c.Items.Length);
        for (int i = 0; i < maxCount; i++)
        {
            var dotBrush = new SolidColorBrush(Colors.DodgerBlue);
            var dotFill = new Border
            {
                CornerRadius = new CornerRadius(6.2),
                Background = dotBrush,
            };
            var dot = new Border
            {
                Width = 14,
                Height = 14,
                CornerRadius = new CornerRadius(7),
                BorderBrush = ChipDotBorderBrush,
                BorderThickness = new Thickness(0.8),
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(0, 0, 7, 0),
                Background = SmallCheckerBrush,
                ClipToBounds = true,
                Child = dotFill,
            };
            var lbl = new TextBlock
            {
                FontSize = 12,
                VerticalAlignment = VerticalAlignment.Center,
                TextTrimming = TextTrimming.CharacterEllipsis
            };
            lbl.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");

            var sp = new StackPanel { Orientation = Orientation.Horizontal };
            sp.Children.Add(dot);
            sp.Children.Add(lbl);

            var chip = new Border
            {
                CornerRadius = new CornerRadius(8),
                Padding = new Thickness(8, 5.5, 8, 5.5),
                Margin = new Thickness(3),
                BorderThickness = new Thickness(1.2),
                Cursor = Cursors.Hand,
                Child = sp,
                Visibility = Visibility.Collapsed
            };

            var slot = new TokenChipSlot
            {
                Chip = chip,
                DotBrush = dotBrush,
                Label = lbl
            };
            chip.MouseLeftButtonDown += (_, e) =>
            {
                if (slot.Item is null) return;
                e.Handled = true;
                _activeTokenProp = slot.Item.PropertyName;
                RefreshTokenChipSwatches();
                LoadActiveTokenToPicker();
            };

            _tokenChipSlots.Add(slot);
            TokenChipsGrid.Children.Add(chip);
        }
    }

    private static string? GetTokenToolTip(string propertyName) => propertyName switch
    {
        nameof(Appearance.TermContentBgHex) => "终端画布与激活标签底色（适用于主连接与所有独立终端）",
        nameof(Appearance.TermTextHex) => "终端正文前景色（适用于主连接与所有独立终端文字、ANSI 默认/白色输出与标签标题）",
        nameof(Appearance.TermMutedHex) => "终端弱化字颜色（ANSI 亮黑提示/注释、状态提示行与锁图标）",
        nameof(Appearance.TermCursorHex) => "终端光标颜色（独立于正文色，支持透明度）",
        nameof(Appearance.TermTabStripBgHex) => "终端顶部一体式标签栏背景色",
        _ => null,
    };

    private void BuildTokenChips()
    {
        var cat = Appearance.PaletteCategories[_catIndex];
        for (int i = 0; i < _tokenChipSlots.Count; i++)
        {
            var slot = _tokenChipSlots[i];
            if (i < cat.Items.Length)
            {
                var tk = cat.Items[i];
                slot.Item = tk;
                slot.Label.Text = tk.Label;
                slot.Chip.ToolTip = GetTokenToolTip(tk.PropertyName);
                slot.Chip.Visibility = Visibility.Visible;
            }
            else
            {
                slot.Item = null;
                slot.Chip.ToolTip = null;
                slot.Chip.Visibility = Visibility.Collapsed;
            }
        }
        RefreshTokenChipSwatches();
    }

    private void RefreshTokenChipSwatches()
    {
        for (int i = 0; i < _tokenChipSlots.Count; i++)
        {
            var slot = _tokenChipSlots[i];
            if (slot.Item is not { } tk) continue;
            var rawHex = Appearance.Instance.GetTokenHex(tk.PropertyName);
            slot.DotBrush.Color = Appearance.TryParseColor(rawHex, out var parsed)
                ? parsed
                : Appearance.Instance.ResolveOpaqueColor(rawHex);
            var active = tk.PropertyName == _activeTokenProp;
            slot.Chip.SetResourceReference(Border.BackgroundProperty, active ? "TintBgBrush" : "SubCardBrush");
            slot.Chip.SetResourceReference(Border.BorderBrushProperty, active ? "AccentBrush" : "SeparatorBrush");
            slot.Label.SetResourceReference(TextBlock.ForegroundProperty, active ? "TintTextBrush" : "TextBrush");
            slot.Label.FontWeight = active ? FontWeights.SemiBold : FontWeights.Normal;
        }
    }

    private void RefreshActiveTokenChipSwatchColor(Color c)
    {
        for (int i = 0; i < _tokenChipSlots.Count; i++)
        {
            var slot = _tokenChipSlots[i];
            if (slot.Item is { } tk && tk.PropertyName == _activeTokenProp)
            {
                slot.DotBrush.Color = c;
                break;
            }
        }
    }

    private void LoadActiveTokenToPicker()
    {
        var tokenItem = Appearance.PaletteCategories
            .SelectMany(c => c.Items)
            .FirstOrDefault(i => i.PropertyName == _activeTokenProp);
        EditTokenTitle.Text = tokenItem?.Label ?? _activeTokenProp;
        EditTokenTitle.ToolTip = GetTokenToolTip(_activeTokenProp);

        var raw = Appearance.Instance.GetTokenHex(_activeTokenProp);
        if (!Appearance.TryParseColor(raw, out var parsed))
            parsed = Appearance.Instance.ResolveOpaqueColor(raw);
        LoadColorToPicker(parsed, preserveAlpha: false, applyToAppearance: false);
    }

    private void LoadColorToPicker(Color c, bool preserveAlpha, bool applyToAppearance)
    {
        var (h, s, v) = QuickColorPopover.RgbToHsv(c);
        if (s > 0.001) _h = h;
        _s = s;
        _v = v;
        if (!preserveAlpha)
            _a = c.A;
        SyncPickerFromHsv(applyToAppearance);
    }

    private void SyncPickerFromHsv(bool applyToAppearance)
    {
        var rgb = QuickColorPopover.HsvToRgb(_h, _s, _v);
        var argb = Color.FromArgb(_a, rgb.R, rgb.G, rgb.B);
        var hex = FormatTokenHex(_a, rgb);
        var rgbHex = Appearance.FormatRgb(rgb);
        var pureHue = QuickColorPopover.HsvToRgb(_h, 1, 1);

        _syncing = true;
        try
        {
            HueStop.Color = pureHue;
            AlphaStopStart.Color = Color.FromArgb(0, rgb.R, rgb.G, rgb.B);
            AlphaStopEnd.Color = Color.FromArgb(255, rgb.R, rgb.G, rgb.B);
            _editPreviewBrush.Color = argb;
            _svThumbBrush.Color = rgb;
            _hueThumbBrush.Color = pureHue;
            _alphaThumbBrush.Color = argb;
            AlphaReadout.Text = $"{(int)Math.Round(_a * 100.0 / 255.0)}%";

            if (!string.Equals(HexBox.Text, hex, StringComparison.OrdinalIgnoreCase))
            {
                var wasFocused = HexBox.IsKeyboardFocused;
                HexBox.Text = hex;
                if (wasFocused)
                    HexBox.CaretIndex = hex.Length;
            }
            var rStr = rgb.R.ToString();
            var gStr = rgb.G.ToString();
            var bStr = rgb.B.ToString();
            if (RBox.Text != rStr) RBox.Text = rStr;
            if (GBox.Text != gStr) GBox.Text = gStr;
            if (BBox.Text != bStr) BBox.Text = bStr;

            foreach (var child in CustomSwatchesGrid.Children)
            {
                if (child is not Border ring || ring.Tag is not string h) continue;
                if (string.Equals(h, rgbHex, StringComparison.OrdinalIgnoreCase))
                    ring.SetResourceReference(Border.BorderBrushProperty, "AccentBrush");
                else
                    ring.BorderBrush = Brushes.Transparent;
            }
            UpdateHsvThumbs();

            if (applyToAppearance)
            {
                RefreshActiveTokenChipSwatchColor(argb);
                if (_inLivePreview)
                {
                    ScheduleVsyncTokenApply(_activeTokenProp, hex);
                }
                else
                {
                    Appearance.Instance.SetTokenHex(_activeTokenProp, hex);
                    RefreshTokenChipSwatches();
                    RefreshPresetAndRingHighlights();
                }
            }
        }
        finally
        {
            _syncing = false;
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
        if (AlphaArea.ActualWidth > 1)
        {
            Canvas.SetLeft(AlphaThumbWrap, (_a / 255.0) * AlphaArea.ActualWidth - AlphaThumbWrap.Width / 2);
            Canvas.SetTop(AlphaThumbWrap, (AlphaArea.ActualHeight - AlphaThumbWrap.Height) / 2);
        }
    }

    private void UpdateSvFromPoint(Point pt)
    {
        if (SvArea.ActualWidth <= 1 || SvArea.ActualHeight <= 1) return;
        _s = Math.Clamp(pt.X / SvArea.ActualWidth, 0, 1);
        _v = Math.Clamp(1 - pt.Y / SvArea.ActualHeight, 0, 1);
        SyncPickerFromHsv(applyToAppearance: true);
    }

    private void UpdateHueFromPoint(Point pt)
    {
        if (HueArea.ActualWidth <= 1) return;
        _h = Math.Clamp(pt.X / HueArea.ActualWidth, 0, 1) * 359.99;
        QuickColorPopover.EnsureChromaticForHuePick(ref _s, ref _v);
        SyncPickerFromHsv(applyToAppearance: true);
    }

    private void UpdateAlphaFromPoint(Point pt)
    {
        if (AlphaArea.ActualWidth <= 1) return;
        _a = (byte)Math.Clamp(Math.Round((pt.X / AlphaArea.ActualWidth) * 255.0), 0, 255);
        SyncPickerFromHsv(applyToAppearance: true);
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

    private void Alpha_MouseDown(object sender, MouseButtonEventArgs e)
    {
        _draggingAlpha = true;
        StartLivePreview();
        AlphaStage.CaptureMouse();
        UpdateAlphaFromPoint(e.GetPosition(AlphaArea));
    }

    private void Alpha_MouseMove(object sender, MouseEventArgs e)
    {
        if (_draggingAlpha) UpdateAlphaFromPoint(e.GetPosition(AlphaArea));
    }

    private void Alpha_MouseUp(object sender, MouseButtonEventArgs e)
    {
        if (!_draggingAlpha) return;
        _draggingAlpha = false;
        AlphaStage.ReleaseMouseCapture();
        FinishLivePreview();
    }

    private void Alpha_LostMouseCapture(object sender, MouseEventArgs e)
    {
        if (!_draggingAlpha) return;
        _draggingAlpha = false;
        FinishLivePreview();
    }

    private void HexBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        var raw = HexBox.Text.Trim();
        if (!raw.StartsWith('#')) raw = "#" + raw;
        if ((raw.Length == 7 || raw.Length == 9) && Appearance.TryParseColor(raw, out var c))
            LoadColorToPicker(c, preserveAlpha: false, applyToAppearance: true);
    }

    private void RgbBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        if (byte.TryParse(RBox.Text.Trim(), out var r) &&
            byte.TryParse(GBox.Text.Trim(), out var g) &&
            byte.TryParse(BBox.Text.Trim(), out var b))
        {
            LoadColorToPicker(Color.FromRgb(r, g, b), preserveAlpha: true, applyToAppearance: true);
        }
    }

    private void ResetSingleToken_Click(object sender, RoutedEventArgs e)
    {
        Appearance.Instance.ResetToken(_activeTokenProp);
        RefreshTokenChipSwatches();
        RefreshPresetAndRingHighlights();
        LoadActiveTokenToPicker();
    }

    private void OpenLogsDir_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            Process.Start(new ProcessStartInfo(AppLog.Dir) { UseShellExecute = true });
            Close();
        }
        catch (Exception ex)
        {
            AppLog.Warn("打开日志目录失败", ex);
        }
    }

    private void ResetAll_Click(object sender, RoutedEventArgs e)
    {
        Appearance.Instance.ResetCurrentTheme();
        Appearance.Instance.UiFontSize = "";
        RefreshAllUi();
    }

    private void Close_Click(object sender, RoutedEventArgs e) => Close();
}
