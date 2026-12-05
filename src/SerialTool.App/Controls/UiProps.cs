using System.Windows;
using System.Windows.Media;

namespace SerialTool.App.Controls;

/// <summary>通用 UI 附加属性：驱动 Style A 极简线条控件的语义状态（连接绿边、左对齐下拉、图标、圆角、占位符）。</summary>
public static class UiProps
{
    public static readonly DependencyProperty IsLiveProperty =
        DependencyProperty.RegisterAttached("IsLive", typeof(bool), typeof(UiProps),
            new FrameworkPropertyMetadata(false, FrameworkPropertyMetadataOptions.AffectsRender));

    public static bool GetIsLive(DependencyObject obj) => (bool)obj.GetValue(IsLiveProperty);
    public static void SetIsLive(DependencyObject obj, bool value) => obj.SetValue(IsLiveProperty, value);

    public static readonly DependencyProperty AlignLeftProperty =
        DependencyProperty.RegisterAttached("AlignLeft", typeof(bool), typeof(UiProps),
            new FrameworkPropertyMetadata(false, FrameworkPropertyMetadataOptions.AffectsArrange));

    public static bool GetAlignLeft(DependencyObject obj) => (bool)obj.GetValue(AlignLeftProperty);
    public static void SetAlignLeft(DependencyObject obj, bool value) => obj.SetValue(AlignLeftProperty, value);

    public static readonly DependencyProperty IconDataProperty =
        DependencyProperty.RegisterAttached("IconData", typeof(Geometry), typeof(UiProps),
            new FrameworkPropertyMetadata(null, FrameworkPropertyMetadataOptions.AffectsRender));

    public static Geometry? GetIconData(DependencyObject obj) => (Geometry?)obj.GetValue(IconDataProperty);
    public static void SetIconData(DependencyObject obj, Geometry? value) => obj.SetValue(IconDataProperty, value);

    public static readonly DependencyProperty IconSizeProperty =
        DependencyProperty.RegisterAttached("IconSize", typeof(double), typeof(UiProps),
            new FrameworkPropertyMetadata(14.0, FrameworkPropertyMetadataOptions.AffectsMeasure));

    public static double GetIconSize(DependencyObject obj) => (double)obj.GetValue(IconSizeProperty);
    public static void SetIconSize(DependencyObject obj, double value) => obj.SetValue(IconSizeProperty, value);

    public static readonly DependencyProperty CornerRadiusProperty =
        DependencyProperty.RegisterAttached("CornerRadius", typeof(CornerRadius), typeof(UiProps),
            new FrameworkPropertyMetadata(new CornerRadius(9), FrameworkPropertyMetadataOptions.AffectsRender));

    public static CornerRadius GetCornerRadius(DependencyObject obj) => (CornerRadius)obj.GetValue(CornerRadiusProperty);
    public static void SetCornerRadius(DependencyObject obj, CornerRadius value) => obj.SetValue(CornerRadiusProperty, value);

    public static readonly DependencyProperty PlaceholderProperty =
        DependencyProperty.RegisterAttached("Placeholder", typeof(string), typeof(UiProps),
            new FrameworkPropertyMetadata(string.Empty));

    public static string GetPlaceholder(DependencyObject obj) => (string)obj.GetValue(PlaceholderProperty);
    public static void SetPlaceholder(DependencyObject obj, string value) => obj.SetValue(PlaceholderProperty, value);
}
