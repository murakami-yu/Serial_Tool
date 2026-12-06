using System.Collections.Concurrent;
using System.Globalization;
using System.Windows;
using System.Windows.Data;
using System.Windows.Media;
using SerialTool.App.Services;

namespace SerialTool.App;

internal static class ConverterBoxes
{
    public static readonly object Int0 = 0;
    public static readonly object Int1 = 1;
    public static readonly object True = true;
    public static readonly object False = false;
    public static readonly object Visible = Visibility.Visible;
    public static readonly object Collapsed = Visibility.Collapsed;
}

/// <summary>bool ↔ ComboBox SelectedIndex（0/1）。</summary>
public sealed class BoolToIndexConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        => value is true ? ConverterBoxes.Int1 : ConverterBoxes.Int0;

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
        => value is int i && i == 1 ? ConverterBoxes.True : ConverterBoxes.False;
}

/// <summary>HEX 字符串 → 冻结 SolidColorBrush（颜色控件的色块填充用，带轻量缓存与零异常快路径）；非法值回退黑色。</summary>
public sealed class HexToBrushConverter : IValueConverter
{
    private static readonly ConcurrentDictionary<Color, SolidColorBrush> BrushCache = new();

    public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
    {
        if (value is string s && Appearance.TryParseColor(s, out var color))
        {
            if (BrushCache.TryGetValue(color, out var cached))
                return cached;

            if (BrushCache.Count > 256)
                BrushCache.Clear();

            var b = new SolidColorBrush(color);
            b.Freeze();
            BrushCache[color] = b;
            return b;
        }

        return Brushes.Black;
    }

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
        => throw new NotSupportedException();
}

/// <summary>启用状态 → 圆点（● 启用 / ○ 停用）。</summary>
public sealed class BoolToDotConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        => value is true ? "●" : "○";

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
        => throw new NotSupportedException();
}

/// <summary>bool 取反。</summary>
public sealed class InverseBoolConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        => value is true ? ConverterBoxes.False : ConverterBoxes.True;

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
        => value is true ? ConverterBoxes.False : ConverterBoxes.True;
}

/// <summary>bool → 取反 Visibility（true=Collapsed, false=Visible）。</summary>
public sealed class InverseBoolToVisConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        => value is true ? ConverterBoxes.Collapsed : ConverterBoxes.Visible;

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
        => throw new NotSupportedException();
}

/// <summary>非空字符串 → Visible，空或空白 → Collapsed。</summary>
public sealed class StringNotEmptyToVisConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        => value is string s && !string.IsNullOrWhiteSpace(s) ? ConverterBoxes.Visible : ConverterBoxes.Collapsed;

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
        => throw new NotSupportedException();
}

/// <summary>空字符串 → Visible（用于 TextBox Placeholder 水印），非空 → Collapsed。</summary>
public sealed class NullOrEmptyToVisConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        => value is string s && s.Length > 0 ? ConverterBoxes.Collapsed : ConverterBoxes.Visible;

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
        => throw new NotSupportedException();
}
