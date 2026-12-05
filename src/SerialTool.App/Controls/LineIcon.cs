using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Shapes;

namespace SerialTool.App.Controls;

/// <summary>24×24 坐标系的极简单线条图标呈现器：严格保留原始 SVG 留白与比例，自动继承 Foreground。</summary>
public sealed class LineIcon : Control
{
    public static readonly DependencyProperty DataProperty =
        DependencyProperty.Register(nameof(Data), typeof(Geometry), typeof(LineIcon),
            new FrameworkPropertyMetadata(null, FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty SizeProperty =
        DependencyProperty.Register(nameof(Size), typeof(double), typeof(LineIcon),
            new FrameworkPropertyMetadata(15.0, FrameworkPropertyMetadataOptions.AffectsMeasure, OnSizeChanged));

    public static readonly DependencyProperty StrokeThicknessProperty =
        DependencyProperty.Register(nameof(StrokeThickness), typeof(double), typeof(LineIcon),
            new FrameworkPropertyMetadata(1.65, FrameworkPropertyMetadataOptions.AffectsRender));

    public Geometry? Data
    {
        get => (Geometry?)GetValue(DataProperty);
        set => SetValue(DataProperty, value);
    }

    public double Size
    {
        get => (double)GetValue(SizeProperty);
        set => SetValue(SizeProperty, value);
    }

    public double StrokeThickness
    {
        get => (double)GetValue(StrokeThicknessProperty);
        set => SetValue(StrokeThicknessProperty, value);
    }

    private static void OnSizeChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is LineIcon icon && e.NewValue is double sz)
        {
            icon.Width = sz;
            icon.Height = sz;
        }
    }

    public LineIcon()
    {
        Focusable = false;
        IsHitTestVisible = false;
        Width = Size;
        Height = Size;
        VerticalAlignment = VerticalAlignment.Center;
        HorizontalAlignment = HorizontalAlignment.Center;
        Template = CreateTemplate();
    }

    private static ControlTemplate CreateTemplate()
    {
        var vb = new FrameworkElementFactory(typeof(Viewbox));
        vb.SetValue(Viewbox.StretchProperty, Stretch.Uniform);

        var canvas = new FrameworkElementFactory(typeof(Canvas));
        canvas.SetValue(FrameworkElement.WidthProperty, 24.0);
        canvas.SetValue(FrameworkElement.HeightProperty, 24.0);

        var path = new FrameworkElementFactory(typeof(Path));
        path.SetValue(Path.DataProperty, new TemplateBindingExtension(DataProperty));
        path.SetValue(Shape.StrokeProperty, new TemplateBindingExtension(ForegroundProperty));
        path.SetValue(Shape.StrokeThicknessProperty, new TemplateBindingExtension(StrokeThicknessProperty));
        path.SetValue(Shape.StrokeStartLineCapProperty, PenLineCap.Round);
        path.SetValue(Shape.StrokeEndLineCapProperty, PenLineCap.Round);
        path.SetValue(Shape.StrokeLineJoinProperty, PenLineJoin.Round);
        path.SetValue(Shape.FillProperty, Brushes.Transparent);

        canvas.AppendChild(path);
        vb.AppendChild(canvas);

        return new ControlTemplate(typeof(LineIcon)) { VisualTree = vb };
    }
}
