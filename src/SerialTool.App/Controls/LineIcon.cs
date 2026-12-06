using System.Collections.Concurrent;
using System.Windows;
using System.Windows.Documents;
using System.Windows.Media;

namespace SerialTool.App.Controls;

/// <summary>24×24 坐标系的极简单线条图标呈现器：
/// 直接继承轻量 <see cref="FrameworkElement"/> 自绘（零 ControlTemplate / Viewbox / Canvas / Path 子树膨胀），
/// 严格保留原始 24×24 SVG 留白与比例，通过 <see cref="TextElement.ForegroundProperty"/> 继承并兼容全部现有样式与变换。</summary>
public sealed class LineIcon : FrameworkElement
{
    private static readonly ConcurrentDictionary<(Color Color, int ThicknessMilli), Pen> PenCache = new();

    public static readonly DependencyProperty ForegroundProperty =
        TextElement.ForegroundProperty.AddOwner(
            typeof(LineIcon),
            new FrameworkPropertyMetadata(
                SystemColors.ControlTextBrush,
                FrameworkPropertyMetadataOptions.Inherits | FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty DataProperty =
        DependencyProperty.Register(nameof(Data), typeof(Geometry), typeof(LineIcon),
            new FrameworkPropertyMetadata(null, FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty SizeProperty =
        DependencyProperty.Register(nameof(Size), typeof(double), typeof(LineIcon),
            new FrameworkPropertyMetadata(15.0,
                FrameworkPropertyMetadataOptions.AffectsMeasure | FrameworkPropertyMetadataOptions.AffectsRender,
                OnSizeChanged));

    public static readonly DependencyProperty StrokeThicknessProperty =
        DependencyProperty.Register(nameof(StrokeThickness), typeof(double), typeof(LineIcon),
            new FrameworkPropertyMetadata(1.65, FrameworkPropertyMetadataOptions.AffectsRender));

    public Brush? Foreground
    {
        get => (Brush?)GetValue(ForegroundProperty);
        set => SetValue(ForegroundProperty, value);
    }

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

    private double _cachedRenderW = -1;
    private double _cachedRenderH = -1;
    private MatrixTransform? _cachedTransform;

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
    }

    protected override Size MeasureOverride(Size availableSize)
    {
        double w = double.IsNaN(Width) ? Size : Width;
        double h = double.IsNaN(Height) ? Size : Height;
        if (!double.IsInfinity(availableSize.Width)) w = Math.Min(w, availableSize.Width);
        if (!double.IsInfinity(availableSize.Height)) h = Math.Min(h, availableSize.Height);
        return new Size(Math.Max(0, w), Math.Max(0, h));
    }

    protected override void OnRender(DrawingContext dc)
    {
        var geom = Data;
        var fg = Foreground;
        double w = ActualWidth;
        double h = ActualHeight;
        double stroke = StrokeThickness;
        if (geom is null || fg is null || w <= 0 || h <= 0 || stroke <= 0)
            return;

        var pen = GetOrCreatePen(fg, stroke);
        var transform = GetOrCreateTransform(w, h);

        dc.PushTransform(transform);
        dc.DrawGeometry(null, pen, geom);
        dc.Pop();
    }

    private MatrixTransform GetOrCreateTransform(double w, double h)
    {
        if (_cachedTransform is not null &&
            Math.Abs(w - _cachedRenderW) < 1e-4 &&
            Math.Abs(h - _cachedRenderH) < 1e-4)
        {
            return _cachedTransform;
        }

        double scale = Math.Min(w / 24.0, h / 24.0);
        double ox = (w - 24.0 * scale) * 0.5;
        double oy = (h - 24.0 * scale) * 0.5;
        var mt = new MatrixTransform(new Matrix(scale, 0, 0, scale, ox, oy));
        mt.Freeze();

        _cachedRenderW = w;
        _cachedRenderH = h;
        _cachedTransform = mt;
        return mt;
    }

    private static Pen GetOrCreatePen(Brush brush, double thickness)
    {
        if (brush is SolidColorBrush scb)
        {
            var c = scb.Color;
            double op = scb.Opacity;
            if (op < 0.999)
                c = Color.FromArgb((byte)Math.Clamp(Math.Round(c.A * Math.Clamp(op, 0.0, 1.0)), 0, 255), c.R, c.G, c.B);

            int thickKey = (int)Math.Round(thickness * 1000.0);
            var key = (c, thickKey);
            if (PenCache.TryGetValue(key, out var cached))
                return cached;

            if (PenCache.Count > 512)
                PenCache.Clear();

            var solid = new SolidColorBrush(c);
            solid.Freeze();
            var pen = new Pen(solid, thickness)
            {
                StartLineCap = PenLineCap.Round,
                EndLineCap = PenLineCap.Round,
                LineJoin = PenLineJoin.Round,
            };
            pen.Freeze();
            PenCache[key] = pen;
            return pen;
        }

        var customPen = new Pen(brush, thickness)
        {
            StartLineCap = PenLineCap.Round,
            EndLineCap = PenLineCap.Round,
            LineJoin = PenLineJoin.Round,
        };
        if (brush.IsFrozen && customPen.CanFreeze)
            customPen.Freeze();
        return customPen;
    }
}
