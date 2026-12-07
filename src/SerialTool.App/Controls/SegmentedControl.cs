using System.Collections;
using System.Collections.Specialized;
using System.Windows;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Data;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;

namespace SerialTool.App.Controls;

/// <summary>分段切换器数据项（支持纯文本或图标+文本+提示+下拉箭头）。</summary>
public sealed record SegmentItem(
    string Label,
    Geometry? Icon = null,
    string? ToolTip = null,
    string? Key = null,
    bool HasChevron = false);

/// <summary>iOS UISegmentedControl 风格滑动分段切换器：
/// 白色圆角滑块采用无过冲 CubicEase 平滑过渡 + ClipToBounds 严格边界钳制（永不溢出）；
/// 支持 OpenedMask（四窗标题栏蓝色已打开圆点）与跨窗 AnimateFromIndex 过渡。</summary>
public sealed class SegmentedControl : ContentControl
{
    public static readonly DependencyProperty ItemsSourceProperty =
        DependencyProperty.Register(nameof(ItemsSource), typeof(IEnumerable), typeof(SegmentedControl),
            new FrameworkPropertyMetadata(null, OnItemsSourceChanged));

    public static readonly DependencyProperty SelectedIndexProperty =
        DependencyProperty.Register(nameof(SelectedIndex), typeof(int), typeof(SegmentedControl),
            new FrameworkPropertyMetadata(0, FrameworkPropertyMetadataOptions.BindsTwoWayByDefault, OnSelectedIndexChanged));

    public static readonly DependencyProperty CompactProperty =
        DependencyProperty.Register(nameof(Compact), typeof(bool), typeof(SegmentedControl),
            new FrameworkPropertyMetadata(false, OnVisualModeChanged));

    public static readonly DependencyProperty OpenedMaskProperty =
        DependencyProperty.Register(nameof(OpenedMask), typeof(int), typeof(SegmentedControl),
            new FrameworkPropertyMetadata(0, OnOpenedMaskChanged));

    public static readonly DependencyProperty UniformWidthProperty =
        DependencyProperty.Register(nameof(UniformWidth), typeof(bool), typeof(SegmentedControl),
            new FrameworkPropertyMetadata(true, OnVisualModeChanged));

    public static readonly DependencyProperty ItemMinWidthProperty =
        DependencyProperty.Register(nameof(ItemMinWidth), typeof(double), typeof(SegmentedControl),
            new FrameworkPropertyMetadata(0.0, OnVisualModeChanged));

    public static readonly DependencyProperty ItemPaddingProperty =
        DependencyProperty.Register(nameof(ItemPadding), typeof(Thickness), typeof(SegmentedControl),
            new FrameworkPropertyMetadata(new Thickness(10, 0, 10, 0), OnVisualModeChanged));

    public static readonly DependencyProperty CornerRadiusProperty =
        DependencyProperty.Register(nameof(CornerRadius), typeof(CornerRadius), typeof(SegmentedControl),
            new FrameworkPropertyMetadata(new CornerRadius(10), OnVisualModeChanged));

    public IEnumerable? ItemsSource
    {
        get => (IEnumerable?)GetValue(ItemsSourceProperty);
        set => SetValue(ItemsSourceProperty, value);
    }

    public int SelectedIndex
    {
        get => (int)GetValue(SelectedIndexProperty);
        set => SetValue(SelectedIndexProperty, value);
    }

    public bool Compact
    {
        get => (bool)GetValue(CompactProperty);
        set => SetValue(CompactProperty, value);
    }

    public int OpenedMask
    {
        get => (int)GetValue(OpenedMaskProperty);
        set => SetValue(OpenedMaskProperty, value);
    }

    public bool UniformWidth
    {
        get => (bool)GetValue(UniformWidthProperty);
        set => SetValue(UniformWidthProperty, value);
    }

    public double ItemMinWidth
    {
        get => (double)GetValue(ItemMinWidthProperty);
        set => SetValue(ItemMinWidthProperty, value);
    }

    public Thickness ItemPadding
    {
        get => (Thickness)GetValue(ItemPaddingProperty);
        set => SetValue(ItemPaddingProperty, value);
    }

    public CornerRadius CornerRadius
    {
        get => (CornerRadius)GetValue(CornerRadiusProperty);
        set => SetValue(CornerRadiusProperty, value);
    }

    /// <summary>选中索引变化时触发（参数为新索引）。</summary>
    public event EventHandler<int>? SelectionChanged;

    /// <summary>任意分段被点击时触发（即使点击已选中项或下拉扩展段也触发；若处理方将 Handled 置 true 则不自动改 SelectedIndex）。</summary>
    public event EventHandler<SegmentClickedEventArgs>? SegmentClicked;

    private static readonly SolidColorBrush ThumbShadowBrush = CreateFrozenBrush(Color.FromArgb(0x18, 0, 0, 0));
    private static readonly SolidColorBrush ThumbStrokeBrush = CreateFrozenBrush(Color.FromArgb(0x12, 0, 0, 0));
    private static readonly CubicEase SharedCubicOut = CreateFrozenCubicOut();

    private static SolidColorBrush CreateFrozenBrush(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }

    private static CubicEase CreateFrozenCubicOut()
    {
        var e = new CubicEase { EasingMode = EasingMode.EaseOut };
        e.Freeze();
        return e;
    }

    private readonly Border _outerBorder;
    private readonly Grid _innerGrid;
    private readonly Canvas _thumbCanvas;
    private readonly Grid _thumb;
    private readonly Border _thumbShadow;
    private readonly Border _thumbSurface;
    private readonly TranslateTransform _thumbTranslate;
    private readonly Grid _itemsHost;
    private readonly List<SegmentSlot> _slots = new();
    private bool _isAnimating;
    private bool _suppressNextThumbAnim;
    private int? _pendingFromIndex;
    private double _lastHostWidth = -1;

    private sealed record SegmentSlot(
        Border ButtonBorder,
        TextBlock Text,
        LineIcon? Icon,
        Ellipse OpenDot,
        SegmentItem Item);

    public SegmentedControl()
    {
        Focusable = true;
        IsTabStop = true;
        SetResourceReference(FocusVisualStyleProperty, "SoftFocusVisual");
        VerticalAlignment = VerticalAlignment.Center;

        _thumbTranslate = new TranslateTransform();
        _thumbShadow = new Border
        {
            CornerRadius = new CornerRadius(7),
            Background = ThumbShadowBrush,
            Margin = new Thickness(0, 1, 0, -1),
            SnapsToDevicePixels = true,
            IsHitTestVisible = false
        };
        _thumbSurface = new Border
        {
            CornerRadius = new CornerRadius(7),
            BorderBrush = ThumbStrokeBrush,
            BorderThickness = new Thickness(0.6),
            SnapsToDevicePixels = true,
            IsHitTestVisible = false
        };
        _thumbSurface.SetResourceReference(Border.BackgroundProperty, "SegActiveBrush");

        _thumb = new Grid
        {
            RenderTransform = _thumbTranslate,
            HorizontalAlignment = HorizontalAlignment.Left,
            VerticalAlignment = VerticalAlignment.Top,
            SnapsToDevicePixels = true,
            IsHitTestVisible = false,
            Visibility = Visibility.Collapsed
        };
        _thumb.Children.Add(_thumbShadow);
        _thumb.Children.Add(_thumbSurface);

        _thumbCanvas = new Canvas { IsHitTestVisible = false };
        _thumbCanvas.Children.Add(_thumb);

        _itemsHost = new Grid();

        _innerGrid = new Grid();
        _innerGrid.Children.Add(_thumbCanvas);
        _innerGrid.Children.Add(_itemsHost);

        _outerBorder = new Border
        {
            Padding = new Thickness(3),
            BorderThickness = new Thickness(0.75),
            ClipToBounds = true,
            SnapsToDevicePixels = true,
            Child = _innerGrid
        };
        _outerBorder.SetResourceReference(Border.BackgroundProperty, "SegBgBrush");
        _outerBorder.SetResourceReference(Border.BorderBrushProperty, "SeparatorBrush");

        Content = _outerBorder;

        ApplyVisualMode();
        Loaded += OnLoaded;
        _innerGrid.SizeChanged += OnInnerSizeChanged;
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        if (_pendingFromIndex is int from)
        {
            _pendingFromIndex = null;
            RunAnimateFromIndex(from);
        }
        else
        {
            PositionThumb(animate: false);
        }
    }

    private void OnInnerSizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (Math.Abs(e.NewSize.Width - _lastHostWidth) < 0.25 && _thumb.Visibility == Visibility.Visible)
            return;
        _lastHostWidth = e.NewSize.Width;
        if (!_isAnimating)
            PositionThumb(animate: false);
    }

    /// <summary>跨窗口切换动画：先瞬移滑块到 fromIdx，再平滑滑入当前 SelectedIndex。</summary>
    public void AnimateFromIndex(int fromIdx)
    {
        if (!IsLoaded || _innerGrid.ActualWidth <= 1)
        {
            _pendingFromIndex = fromIdx;
            return;
        }
        RunAnimateFromIndex(fromIdx);
    }

    private void RunAnimateFromIndex(int fromIdx)
    {
        if (fromIdx < 0 || fromIdx >= _slots.Count || fromIdx == SelectedIndex)
        {
            PositionThumb(animate: false);
            return;
        }

        UpdateLayout();
        if (TryGetSlotBounds(fromIdx, out var fromX, out var fromW, out var h))
        {
            _thumb.BeginAnimation(WidthProperty, null);
            _thumbTranslate.BeginAnimation(TranslateTransform.XProperty, null);
            _thumb.Visibility = Visibility.Visible;
            _thumb.Height = h;
            _thumb.Width = fromW;
            _thumbTranslate.X = fromX;
            Dispatcher.BeginInvoke(() => PositionThumb(animate: true), System.Windows.Threading.DispatcherPriority.Render);
        }
        else
        {
            PositionThumb(animate: false);
        }
    }

    /// <summary>获取第 index 项的宿主元素（供外部弹出菜单锚定，如字号条「其他 ⌄」）。</summary>
    public FrameworkElement? GetSegmentElement(int index)
        => index >= 0 && index < _slots.Count ? _slots[index].ButtonBorder : null;

    /// <summary>静默设置选中项并立即落位滑块（用于切换不同模板/文档的表单回填，避免伪交互滑块弹动）。</summary>
    public void SetSelectedIndexImmediate(int index)
    {
        if (SelectedIndex == index)
        {
            PositionThumb(animate: false);
            return;
        }
        _suppressNextThumbAnim = true;
        try
        {
            SelectedIndex = index;
        }
        finally
        {
            _suppressNextThumbAnim = false;
        }
    }

    private static void OnItemsSourceChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is not SegmentedControl seg) return;
        if (e.OldValue is INotifyCollectionChanged oldCol)
            oldCol.CollectionChanged -= seg.OnCollectionChanged;
        if (e.NewValue is INotifyCollectionChanged newCol)
            newCol.CollectionChanged += seg.OnCollectionChanged;
        seg.RebuildItems();
    }

    private void OnCollectionChanged(object? sender, NotifyCollectionChangedEventArgs e) => RebuildItems();

    private static void OnSelectedIndexChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is not SegmentedControl seg) return;
        seg.UpdateSlotStates();
        seg.PositionThumb(animate: !seg._suppressNextThumbAnim && seg.IsLoaded && seg._innerGrid.ActualWidth > 1);
        seg.SelectionChanged?.Invoke(seg, (int)e.NewValue);
    }

    private static void OnVisualModeChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is not SegmentedControl seg) return;
        seg.ApplyVisualMode();
        seg.RebuildItems();
    }

    private static void OnOpenedMaskChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is SegmentedControl seg) seg.UpdateSlotStates();
    }

    private void ApplyVisualMode()
    {
        var r = CornerRadius;
        _outerBorder.CornerRadius = Compact ? new CornerRadius(Math.Max(7, r.TopLeft - 1)) : r;
        _outerBorder.Padding = Compact ? new Thickness(2.5) : new Thickness(3);
        var thumbCorner = Compact ? new CornerRadius(6) : new CornerRadius(Math.Max(6, r.TopLeft - 2.5));
        _thumbShadow.CornerRadius = thumbCorner;
        _thumbSurface.CornerRadius = thumbCorner;
    }

    private void RebuildItems()
    {
        _slots.Clear();
        _itemsHost.Children.Clear();
        _itemsHost.ColumnDefinitions.Clear();

        if (ItemsSource is null) return;

        var items = new List<SegmentItem>();
        foreach (var raw in ItemsSource)
        {
            if (raw is SegmentItem si) items.Add(si);
            else if (raw is not null) items.Add(new SegmentItem(raw.ToString() ?? ""));
        }

        var rowHeight = Compact ? 23.0 : 28.0;
        var fontSize = Compact ? 12.0 : 13.0;

        for (int i = 0; i < items.Count; i++)
        {
            var idx = i;
            var item = items[i];
            _itemsHost.ColumnDefinitions.Add(new ColumnDefinition
            {
                Width = UniformWidth ? new GridLength(1, GridUnitType.Star) : GridLength.Auto
            });

            var contentStack = new StackPanel
            {
                Orientation = Orientation.Horizontal,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center
            };

            LineIcon? icon = null;
            if (item.Icon is not null)
            {
                icon = new LineIcon
                {
                    Data = item.Icon,
                    Size = Compact ? 12.5 : 14,
                    StrokeThickness = 1.65,
                    Margin = string.IsNullOrEmpty(item.Label) ? new Thickness(0) : new Thickness(0, 0, 5.5, 0)
                };
                contentStack.Children.Add(icon);
            }

            var tb = new TextBlock
            {
                Text = item.Label,
                FontSize = fontSize,
                VerticalAlignment = VerticalAlignment.Center,
                TextTrimming = TextTrimming.CharacterEllipsis
            };
            contentStack.Children.Add(tb);

            if (item.HasChevron)
            {
                var chev = new LineIcon
                {
                    Data = TryFindResource("IcoChevronDown") as Geometry,
                    Size = 11,
                    StrokeThickness = 1.8,
                    Margin = new Thickness(3, 1, 0, 0)
                };
                chev.SetBinding(ForegroundProperty, new Binding(nameof(TextBlock.Foreground)) { Source = tb });
                contentStack.Children.Add(chev);
            }

            var dot = new Ellipse
            {
                Width = 5.5,
                Height = 5.5,
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Top,
                Margin = new Thickness(0, 4, 4.5, 0),
                IsHitTestVisible = false,
                Visibility = Visibility.Collapsed
            };
            dot.SetResourceReference(Shape.FillProperty, "AccentBrush");

            var slotGrid = new Grid();
            slotGrid.Children.Add(contentStack);
            slotGrid.Children.Add(dot);

            SegmentSlotBorder? bd = null;
            void ActivateSlot()
            {
                if (bd is null) return;
                var clickArgs = new SegmentClickedEventArgs(idx, item, bd);
                SegmentClicked?.Invoke(this, clickArgs);
                if (!clickArgs.Handled && SelectedIndex != idx)
                    SelectedIndex = idx;
            }

            bd = new SegmentSlotBorder(item.Label, ActivateSlot)
            {
                Height = rowHeight,
                MinWidth = ItemMinWidth,
                Padding = ItemPadding,
                CornerRadius = _thumbSurface.CornerRadius,
                Background = Brushes.Transparent,
                Cursor = Cursors.Hand,
                ToolTip = item.ToolTip,
                Child = slotGrid
            };
            Grid.SetColumn(bd, idx);

            bd.MouseEnter += (_, _) =>
            {
                if (SelectedIndex != idx)
                    bd.SetResourceReference(Border.BackgroundProperty, "HoverBrush");
            };
            bd.MouseLeave += (_, _) => bd.Background = Brushes.Transparent;
            if (item.HasChevron)
            {
                // 带下拉箭头的分段（如「其他 ⌄」）在鼠标释放时触发，避免按下期间打开 StaysOpen=False 弹层后
                // 被紧随其后的 MouseLeftButtonUp 经 Popup.OnPreviewMouseButton 立即收起
                var slotPressed = false;
                bd.MouseLeftButtonDown += (_, args) =>
                {
                    args.Handled = true;
                    slotPressed = true;
                    bd.CaptureMouse();
                };
                bd.MouseLeftButtonUp += (_, args) =>
                {
                    args.Handled = true;
                    var wasPressed = slotPressed;
                    slotPressed = false;
                    if (bd.IsMouseCaptured)
                        bd.ReleaseMouseCapture();
                    if (!wasPressed) return;
                    var pt = args.GetPosition(bd);
                    if (pt.X >= 0 && pt.Y >= 0 && pt.X <= bd.ActualWidth && pt.Y <= bd.ActualHeight)
                        ActivateSlot();
                };
                bd.LostMouseCapture += (_, _) => slotPressed = false;
            }
            else
            {
                bd.MouseLeftButtonDown += (_, args) =>
                {
                    args.Handled = true;
                    ActivateSlot();
                };
            }

            _itemsHost.Children.Add(bd);
            _slots.Add(new SegmentSlot(bd, tb, icon, dot, item));
        }

        UpdateSlotStates();
        if (IsLoaded)
            Dispatcher.BeginInvoke(() => PositionThumb(animate: false), System.Windows.Threading.DispatcherPriority.Loaded);
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        base.OnKeyDown(e);
        if (_slots.Count == 0) return;

        int target = -1;
        switch (e.Key)
        {
            case Key.Left:
            case Key.Up:
                target = Math.Max(0, SelectedIndex - 1);
                break;
            case Key.Right:
            case Key.Down:
                target = Math.Min(_slots.Count - 1, SelectedIndex + 1);
                break;
            case Key.Home:
                target = 0;
                break;
            case Key.End:
                target = _slots.Count - 1;
                break;
            case Key.Enter:
            case Key.Space:
                target = Math.Clamp(SelectedIndex, 0, _slots.Count - 1);
                break;
            default:
                return;
        }

        e.Handled = true;
        if (target >= 0 && target < _slots.Count)
        {
            var slot = _slots[target];
            var clickArgs = new SegmentClickedEventArgs(target, slot.Item, slot.ButtonBorder);
            SegmentClicked?.Invoke(this, clickArgs);
            if (!clickArgs.Handled && SelectedIndex != target)
                SelectedIndex = target;
        }
    }

    private void UpdateSlotStates()
    {
        for (int i = 0; i < _slots.Count; i++)
        {
            var slot = _slots[i];
            var selected = i == SelectedIndex;
            slot.Text.FontWeight = selected ? FontWeights.SemiBold : FontWeights.Medium;
            slot.Text.SetResourceReference(TextBlock.ForegroundProperty, selected ? "TextBrush" : "MutedBrush");
            if (slot.Icon is not null)
                slot.Icon.SetResourceReference(ForegroundProperty, selected ? "TintTextBrush" : "MutedBrush");

            var isOpened = (OpenedMask & (1 << i)) != 0;
            slot.OpenDot.Visibility = isOpened && !selected ? Visibility.Visible : Visibility.Collapsed;
            if (selected)
                slot.ButtonBorder.Background = Brushes.Transparent;
        }
    }

    private bool TryGetSlotBounds(int index, out double x, out double w, out double h)
    {
        x = w = h = 0;
        if (index < 0 || index >= _slots.Count) return false;
        var hostW = _innerGrid.ActualWidth;
        var hostH = _innerGrid.ActualHeight;
        if (hostW <= 1 || hostH <= 1) return false;

        var slot = _slots[index].ButtonBorder;
        if (slot.ActualWidth <= 0) return false;

        var pt = slot.TranslatePoint(new Point(0, 0), _innerGrid);
        // 严格边界钳制：杜绝任何 DPI 取整导致的滑块越界
        x = Math.Clamp(pt.X, 0, Math.Max(0, hostW - 1));
        w = Math.Clamp(slot.ActualWidth, 0, Math.Max(0, hostW - x));
        h = Math.Max(0, hostH);
        return w > 0.5;
    }

    private void PositionThumb(bool animate)
    {
        if (!TryGetSlotBounds(SelectedIndex, out var targetX, out var targetW, out var targetH))
        {
            _thumb.Visibility = Visibility.Collapsed;
            return;
        }

        _thumb.Height = targetH;
        if (!animate || _thumb.Visibility != Visibility.Visible)
        {
            _isAnimating = false;
            _thumb.BeginAnimation(WidthProperty, null);
            _thumbTranslate.BeginAnimation(TranslateTransform.XProperty, null);
            _thumb.Width = targetW;
            _thumbTranslate.X = targetX;
            _thumb.Visibility = Visibility.Visible;
            return;
        }

        _isAnimating = true;
        var dur = TimeSpan.FromMilliseconds(220);

        var animX = new DoubleAnimation(targetX, dur) { EasingFunction = SharedCubicOut };
        double currentW = _thumb.ActualWidth > 0.5 ? _thumb.ActualWidth : _thumb.Width;
        bool animateWidth = double.IsNaN(currentW) || Math.Abs(currentW - targetW) >= 0.5;

        animX.Completed += (_, _) =>
        {
            _isAnimating = false;
            // 动画结束后校准真实坐标，防止动画期间窗口尺寸微变
            if (TryGetSlotBounds(SelectedIndex, out var fx, out var fw, out var fh))
            {
                _thumb.BeginAnimation(WidthProperty, null);
                _thumbTranslate.BeginAnimation(TranslateTransform.XProperty, null);
                _thumb.Width = fw;
                _thumb.Height = fh;
                _thumbTranslate.X = fx;
            }
        };

        _thumbTranslate.BeginAnimation(TranslateTransform.XProperty, animX);
        if (animateWidth)
        {
            var animW = new DoubleAnimation(targetW, dur) { EasingFunction = SharedCubicOut };
            _thumb.BeginAnimation(WidthProperty, animW);
        }
        else
        {
            _thumb.BeginAnimation(WidthProperty, null);
            _thumb.Width = targetW;
        }
    }

    private sealed class SegmentSlotBorder : Border
    {
        private readonly string _label;
        private readonly Action _onInvoke;

        public SegmentSlotBorder(string label, Action onInvoke)
        {
            _label = label;
            _onInvoke = onInvoke;
        }

        internal string Label => _label;

        internal void InvokeFromAutomation()
        {
            if (Dispatcher.CheckAccess())
                _onInvoke();
            else
                Dispatcher.Invoke(_onInvoke);
        }

        protected override AutomationPeer OnCreateAutomationPeer()
            => new SegmentSlotAutomationPeer(this);
    }

    private sealed class SegmentSlotAutomationPeer : FrameworkElementAutomationPeer, IInvokeProvider
    {
        public SegmentSlotAutomationPeer(SegmentSlotBorder owner) : base(owner) { }

        protected override AutomationControlType GetAutomationControlTypeCore()
            => AutomationControlType.Button;

        protected override string GetClassNameCore() => "SegmentButton";

        protected override string GetNameCore()
            => ((SegmentSlotBorder)Owner).Label;

        protected override bool IsControlElementCore() => true;

        protected override bool IsContentElementCore() => true;

        public override object? GetPattern(PatternInterface patternInterface)
            => patternInterface == PatternInterface.Invoke ? this : base.GetPattern(patternInterface);

        public void Invoke()
        {
            if (!IsEnabled()) return;
            ((SegmentSlotBorder)Owner).InvokeFromAutomation();
        }
    }
}

public sealed class SegmentClickedEventArgs : EventArgs
{
    public int Index { get; }
    public SegmentItem Item { get; }
    public FrameworkElement Element { get; }
    public bool Handled { get; set; }

    public SegmentClickedEventArgs(int index, SegmentItem item, FrameworkElement element)
    {
        Index = index;
        Item = item;
        Element = element;
    }
}
