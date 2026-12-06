using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;

namespace SerialTool.App.Controls;

/// <summary>
/// iOS 滑动开关动效行为：
/// 1. 首次加载、由隐藏变可见、列表容器回收（DataContext 变更）或外部文档切换回填时直接静默落位，彻底消除「从关弹到开」的误动画；
/// 2. 仅在控件已加载且可见状态下的真实状态切换（用户点击 / 空格触发 / 同项双向联动）执行无过冲 CubicEase 平滑滑动；
/// 3. 提供 <see cref="SetCheckedImmediate"/> 供模板切换等表单回填场景静默同步开关状态。
/// </summary>
public static class ToggleSwitchBehavior
{
    internal static readonly CubicEase SharedCubicOut = CreateFrozenCubicOut();

    private static readonly DoubleAnimation OpOnStdAnim = CreateFrozenAnim(1.0, 160);
    private static readonly DoubleAnimation OpOffStdAnim = CreateFrozenAnim(0.0, 150);
    private static readonly DoubleAnimation OpOnXsAnim = CreateFrozenAnim(1.0, 150);
    private static readonly DoubleAnimation OpOffXsAnim = CreateFrozenAnim(0.0, 140);

    private static readonly DoubleAnimation SlideOn16Anim = CreateFrozenAnim(16.0, 180);
    private static readonly DoubleAnimation SlideOff16Anim = CreateFrozenAnim(0.0, 160);
    private static readonly DoubleAnimation SlideOn13Anim = CreateFrozenAnim(13.0, 160);
    private static readonly DoubleAnimation SlideOff13Anim = CreateFrozenAnim(0.0, 150);

    private static CubicEase CreateFrozenCubicOut()
    {
        var e = new CubicEase { EasingMode = EasingMode.EaseOut };
        e.Freeze();
        return e;
    }

    private static DoubleAnimation CreateFrozenAnim(double to, int durationMs)
    {
        var a = new DoubleAnimation(to, TimeSpan.FromMilliseconds(durationMs))
        {
            EasingFunction = SharedCubicOut
        };
        a.Freeze();
        return a;
    }

    public static readonly DependencyProperty SlideDistanceProperty =
        DependencyProperty.RegisterAttached(
            "SlideDistance",
            typeof(double),
            typeof(ToggleSwitchBehavior),
            new PropertyMetadata(0.0, OnSlideDistanceChanged));

    public static double GetSlideDistance(DependencyObject obj) => (double)obj.GetValue(SlideDistanceProperty);
    public static void SetSlideDistance(DependencyObject obj, double value) => obj.SetValue(SlideDistanceProperty, value);

    public static readonly DependencyProperty SuppressAnimationProperty =
        DependencyProperty.RegisterAttached(
            "SuppressAnimation",
            typeof(bool),
            typeof(ToggleSwitchBehavior),
            new PropertyMetadata(false));

    public static bool GetSuppressAnimation(DependencyObject obj) => (bool)obj.GetValue(SuppressAnimationProperty);
    public static void SetSuppressAnimation(DependencyObject obj, bool value) => obj.SetValue(SuppressAnimationProperty, value);

    private static readonly DependencyProperty IsReadyProperty =
        DependencyProperty.RegisterAttached(
            "IsReady",
            typeof(bool),
            typeof(ToggleSwitchBehavior),
            new PropertyMetadata(false));

    private static readonly DependencyProperty SuppressUntilIdleProperty =
        DependencyProperty.RegisterAttached(
            "SuppressUntilIdle",
            typeof(bool),
            typeof(ToggleSwitchBehavior),
            new PropertyMetadata(false));

    /// <summary>静默设置开关勾选状态并立即落位圆钮（不播放滑动动画），适用于切换文档/模板的表单回填。</summary>
    public static void SetCheckedImmediate(CheckBox cb, bool isChecked)
    {
        bool prev = GetSuppressAnimation(cb);
        SetSuppressAnimation(cb, true);
        try
        {
            if (cb.IsChecked != isChecked)
                cb.IsChecked = isChecked;
            SyncVisual(cb, animate: false);
        }
        finally
        {
            SetSuppressAnimation(cb, prev);
        }
    }

    private static void OnSlideDistanceChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is not CheckBox cb) return;
        double oldVal = (double)e.OldValue;
        double newVal = (double)e.NewValue;

        if (oldVal <= 0 && newVal > 0)
        {
            cb.Loaded += OnLoaded;
            cb.Unloaded += OnUnloaded;
            cb.SizeChanged += OnSizeChanged;
            cb.IsVisibleChanged += OnIsVisibleChanged;
            cb.DataContextChanged += OnDataContextChanged;
            cb.Checked += OnCheckChanged;
            cb.Unchecked += OnCheckChanged;

            if (cb.IsLoaded)
            {
                SyncVisual(cb, animate: false);
                cb.SetValue(IsReadyProperty, cb.IsVisible);
            }
        }
        else if (oldVal > 0 && newVal <= 0)
        {
            cb.Loaded -= OnLoaded;
            cb.Unloaded -= OnUnloaded;
            cb.SizeChanged -= OnSizeChanged;
            cb.IsVisibleChanged -= OnIsVisibleChanged;
            cb.DataContextChanged -= OnDataContextChanged;
            cb.Checked -= OnCheckChanged;
            cb.Unchecked -= OnCheckChanged;
            cb.ClearValue(IsReadyProperty);
            cb.ClearValue(SuppressUntilIdleProperty);
        }
    }

    private static void OnSizeChanged(object sender, SizeChangedEventArgs e)
    {
        // 在首帧绘制前的布局阶段先行落位，杜绝 Loaded 触发前的 1 帧错位闪烁
        if (sender is CheckBox cb && !(bool)cb.GetValue(IsReadyProperty))
            SyncVisual(cb, animate: false);
    }

    private static void OnLoaded(object sender, RoutedEventArgs e)
    {
        if (sender is not CheckBox cb) return;
        SyncVisual(cb, animate: false);
        cb.SetValue(IsReadyProperty, cb.IsVisible);
    }

    private static void OnUnloaded(object sender, RoutedEventArgs e)
    {
        if (sender is not CheckBox cb) return;
        cb.SetValue(IsReadyProperty, false);
        cb.SetValue(SuppressUntilIdleProperty, false);
    }

    private static void OnIsVisibleChanged(object sender, DependencyPropertyChangedEventArgs e)
    {
        if (sender is not CheckBox cb) return;
        if (e.NewValue is true)
        {
            if (cb.IsLoaded)
            {
                SyncVisual(cb, animate: false);
                cb.SetValue(IsReadyProperty, true);
            }
        }
        else
        {
            cb.SetValue(IsReadyProperty, false);
        }
    }

    private static void OnDataContextChanged(object sender, DependencyPropertyChangedEventArgs e)
    {
        if (sender is not CheckBox cb || !cb.IsLoaded) return;
        if (e.OldValue is null || e.NewValue is null || ReferenceEquals(e.OldValue, e.NewValue)) return;

        // DataGrid / ItemsControl 虚拟化容器复用时抑制绑定回填触发的伪滑动
        cb.SetValue(SuppressUntilIdleProperty, true);
        SyncVisual(cb, animate: false);
        cb.Dispatcher.BeginInvoke(() =>
        {
            cb.SetValue(SuppressUntilIdleProperty, false);
            if (cb.IsLoaded)
                SyncVisual(cb, animate: false);
        }, DispatcherPriority.Loaded);
    }

    private static void OnCheckChanged(object sender, RoutedEventArgs e)
    {
        if (sender is not CheckBox cb) return;
        bool shouldAnimate = cb.IsLoaded
                             && cb.IsVisible
                             && (bool)cb.GetValue(IsReadyProperty)
                             && !GetSuppressAnimation(cb)
                             && !(bool)cb.GetValue(SuppressUntilIdleProperty);
        SyncVisual(cb, animate: shouldAnimate);
    }

    private static void SyncVisual(CheckBox cb, bool animate)
    {
        double slideDist = GetSlideDistance(cb);
        if (slideDist <= 0) return;

        if (cb.Template is null)
        {
            if (!cb.ApplyTemplate() || cb.Template is null) return;
        }

        var trackOn = cb.Template.FindName("TrackOn", cb) as UIElement;
        var knobSlide = cb.Template.FindName("KnobSlide", cb) as TranslateTransform
                        ?? (cb.Template.FindName("Knob", cb) as FrameworkElement)?.RenderTransform as TranslateTransform;
        if (trackOn is null || knobSlide is null)
        {
            if (!cb.ApplyTemplate()) return;
            trackOn = cb.Template.FindName("TrackOn", cb) as UIElement;
            knobSlide = cb.Template.FindName("KnobSlide", cb) as TranslateTransform
                        ?? (cb.Template.FindName("Knob", cb) as FrameworkElement)?.RenderTransform as TranslateTransform;
            if (trackOn is null || knobSlide is null) return;
        }

        bool isOn = cb.IsChecked == true;
        double targetOpacity = isOn ? 1.0 : 0.0;
        double targetX = isOn ? slideDist : 0.0;

        if (!animate)
        {
            trackOn.BeginAnimation(UIElement.OpacityProperty, null);
            knobSlide.BeginAnimation(TranslateTransform.XProperty, null);
            trackOn.Opacity = targetOpacity;
            knobSlide.X = targetX;
            return;
        }

        bool isCompact = slideDist <= 14.0;
        DoubleAnimation opAnim = isOn
            ? (isCompact ? OpOnXsAnim : OpOnStdAnim)
            : (isCompact ? OpOffXsAnim : OpOffStdAnim);

        DoubleAnimation slideAnim;
        if (Math.Abs(slideDist - 16.0) < 0.01)
        {
            slideAnim = isOn ? SlideOn16Anim : SlideOff16Anim;
        }
        else if (Math.Abs(slideDist - 13.0) < 0.01)
        {
            slideAnim = isOn ? SlideOn13Anim : SlideOff13Anim;
        }
        else
        {
            var xDur = TimeSpan.FromMilliseconds(isOn ? (isCompact ? 160 : 180) : (isCompact ? 150 : 160));
            slideAnim = new DoubleAnimation(targetX, xDur) { EasingFunction = SharedCubicOut };
        }

        trackOn.BeginAnimation(UIElement.OpacityProperty, opAnim);
        knobSlide.BeginAnimation(TranslateTransform.XProperty, slideAnim);
    }
}
