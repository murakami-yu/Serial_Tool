using System.Buffers.Binary;
using System.Globalization;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using SerialTool.App.Controls;
using SerialTool.App.Services;
using SerialTool.Core;
using SerialTool.Core.Toolkit;

namespace SerialTool.App.Views.Tools;

/// <summary>
/// 工具 4：浮点与字节序（2 / 4 / 8 字节多端序同步解码矩阵 + 数值双向反算 + IEEE-754 位结构解剖）。
/// </summary>
public partial class FloatEndianToolPanel : UserControl
{
    private sealed record OptionItem(int Index, string Label)
    {
        public override string ToString() => Label;
    }

    private sealed class MatrixCardView
    {
        public required Border Card { get; init; }
        public required TextBlock HeaderTb { get; init; }
        public required Border ActivePill { get; init; }
        public required TextBlock HexTb { get; init; }
        public required TextBlock Val1LabelTb { get; init; }
        public required TextBlock Val1Tb { get; init; }
        public required TextBlock Val2LabelTb { get; init; }
        public required TextBlock Val2Tb { get; init; }
        public TextBlock? Val3LabelTb { get; init; }
        public TextBlock? Val3Tb { get; init; }
        public string LatestHex { get; set; } = string.Empty;
        public string LatestVal1 { get; set; } = string.Empty;
        public string LatestVal2 { get; set; } = string.Empty;
        public string LatestVal3 { get; set; } = string.Empty;
    }

    private readonly List<MatrixCardView> _matrixCards = new();
    private byte[]? _currentBytes;
    private string _latestIeeeSummary = string.Empty;
    private bool _syncing = true;
    private bool _isCompactInput;
    private bool _isSingleColMatrix;

    /// <summary>用户成功复制任意字节序或数值结果时触发。</summary>
    public event Action<string>? Copied;

    public FloatEndianToolPanel()
    {
        InitializeComponent();

        try
        {
            ByteWidthSeg.ItemsSource = new[] { "2 字节 (16b)", "4 字节 (32b)", "8 字节 (64b)" };
            int widthIdx = Math.Clamp(ToolsSettings.Instance.FloatByteWidthIndex, 0, 2);
            ByteWidthSeg.SetSelectedIndexImmediate(widthIdx);
            ConfigureModeUi(widthIdx);
        }
        finally
        {
            _syncing = false;
        }

        RebuildMatrixLayout();
        ClearDisplayedResults();
    }

    private int ByteWidthIndex => Math.Clamp(ByteWidthSeg.SelectedIndex, 0, 2);

    private int ExpectedByteCount => ByteWidthIndex switch
    {
        0 => 2,
        2 => 8,
        _ => 4,
    };

    private void Panel_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (!e.WidthChanged || ActualWidth <= 1.0)
            return;

        bool wantCompactInput = _isCompactInput ? ActualWidth < 760.0 : ActualWidth < 740.0;
        if (wantCompactInput != _isCompactInput)
            ApplyInputResponsiveLayout(wantCompactInput);

        bool wantSingleCol = _isSingleColMatrix ? ActualWidth < 600.0 : ActualWidth < 580.0;
        if (wantSingleCol != _isSingleColMatrix)
        {
            _isSingleColMatrix = wantSingleCol;
            RebuildMatrixLayout();
            RenderCurrentBytes();
        }
    }

    private void ApplyInputResponsiveLayout(bool compact)
    {
        _isCompactInput = compact;
        DetachElement(HexPaneGroup);
        DetachElement(NumPaneGroup);

        if (compact)
        {
            InputCompactTop.Child = HexPaneGroup;
            InputCompactBottom.Child = NumPaneGroup;
            InputWideGrid.Visibility = Visibility.Collapsed;
            InputCompactHost.Visibility = Visibility.Visible;
        }
        else
        {
            Grid.SetColumn(HexPaneGroup, 0);
            InputWideGrid.Children.Add(HexPaneGroup);
            Grid.SetColumn(NumPaneGroup, 2);
            InputWideGrid.Children.Add(NumPaneGroup);
            InputCompactHost.Visibility = Visibility.Collapsed;
            InputWideGrid.Visibility = Visibility.Visible;
        }
    }

    private static void DetachElement(UIElement element)
    {
        var parent = VisualTreeHelper.GetParent(element);
        if (parent is Panel panel)
            panel.Children.Remove(element);
        else if (parent is Decorator decorator && ReferenceEquals(decorator.Child, element))
            decorator.Child = null;
    }

    private void ConfigureModeUi(int widthIdx)
    {
        if (widthIdx == 0)
        {
            HexInputLabel.Text = "原始 HEX 字节（2 字节）";
            UiProps.SetPlaceholder(HexBytesInput, "如 03 E8 或 FF 85");
            SampleBtn1Text.Text = "1000";
            SampleBtn1.ToolTip = "填入 16 位示例 03 E8（大端 1000）";
            SampleBtn2Text.Text = "-123";
            SampleBtn2.ToolTip = "填入 16 位有符号示例 FF 85（大端 -123）";

            NumericTypeCombo.ItemsSource = new[]
            {
                new OptionItem(0, "Int16"),
                new OptionItem(1, "UInt16"),
            };
            NumericTypeCombo.SelectedIndex = 0;

            TargetOrderCombo.ItemsSource = new[]
            {
                new OptionItem(0, "AB (大端 BE)"),
                new OptionItem(1, "BA (小端 LE)"),
            };
            TargetOrderCombo.SelectedIndex = 0;

            IeeeCard.Visibility = Visibility.Collapsed;
        }
        else if (widthIdx == 1)
        {
            HexInputLabel.Text = "原始 HEX 字节（4 字节）";
            UiProps.SetPlaceholder(HexBytesInput, "如 41 C8 00 00（Float32 = 25.0）");
            SampleBtn1Text.Text = "25.0f";
            SampleBtn1.ToolTip = "填入 Float32 示例 41 C8 00 00（ABCD = 25.0）";
            SampleBtn2Text.Text = "-12.5f";
            SampleBtn2.ToolTip = "填入 Float32 示例 C1 48 00 00（ABCD = -12.5）";

            NumericTypeCombo.ItemsSource = new[]
            {
                new OptionItem(0, "Float32"),
                new OptionItem(1, "Int32"),
                new OptionItem(2, "UInt32"),
            };
            NumericTypeCombo.SelectedIndex = 0;

            TargetOrderCombo.ItemsSource = new[]
            {
                new OptionItem(0, "ABCD (大端)"),
                new OptionItem(1, "DCBA (小端)"),
                new OptionItem(2, "CDAB (字交换)"),
                new OptionItem(3, "BADC (字节交换)"),
            };
            TargetOrderCombo.SelectedIndex = 0;

            IeeeCard.Visibility = Visibility.Visible;
            IeeeTitleText.Text = "IEEE-754 Float32 位结构解剖";
            IeeeOrderSeg.ItemsSource = new[] { "ABCD", "DCBA", "CDAB", "BADC" };
            IeeeOrderSeg.SetSelectedIndexImmediate(0);
        }
        else
        {
            HexInputLabel.Text = "原始 HEX 字节（8 字节）";
            UiProps.SetPlaceholder(HexBytesInput, "如 40 09 21 FB 54 44 2D 18（Double64 ≈ π）");
            SampleBtn1Text.Text = "π (64b)";
            SampleBtn1.ToolTip = "填入 Double64 示例 40 09 21 FB 54 44 2D 18（BE ≈ π）";
            SampleBtn2Text.Text = "-25.5";
            SampleBtn2.ToolTip = "填入 Double64 示例 C0 39 80 00 00 00 00 00（BE = -25.5）";

            NumericTypeCombo.ItemsSource = new[]
            {
                new OptionItem(0, "Double64"),
                new OptionItem(1, "Int64"),
                new OptionItem(2, "UInt64"),
            };
            NumericTypeCombo.SelectedIndex = 0;

            TargetOrderCombo.ItemsSource = new[]
            {
                new OptionItem(0, "BE (ABCDEFGH)"),
                new OptionItem(1, "LE (HGFEDCBA)"),
                new OptionItem(2, "WordSwap (GHEFCDAB)"),
                new OptionItem(3, "DWordSwap (EFGHABCD)"),
            };
            TargetOrderCombo.SelectedIndex = 0;

            IeeeCard.Visibility = Visibility.Visible;
            IeeeTitleText.Text = "IEEE-754 Double64 位结构解剖";
            IeeeOrderSeg.ItemsSource = new[] { "BE", "LE", "WordSwap", "DWordSwap" };
            IeeeOrderSeg.SetSelectedIndexImmediate(0);
        }
    }

    private void RebuildMatrixLayout()
    {
        MatrixHost.Children.Clear();
        MatrixHost.RowDefinitions.Clear();
        MatrixHost.ColumnDefinitions.Clear();
        _matrixCards.Clear();

        int widthIdx = ByteWidthIndex;
        int cardCount = widthIdx == 0 ? 2 : 4;
        bool hasThreeRows = widthIdx != 0;

        int cols = _isSingleColMatrix ? 1 : 2;
        int rows = (cardCount + cols - 1) / cols;

        for (int c = 0; c < cols; c++)
        {
            if (c > 0)
                MatrixHost.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(10) });
            MatrixHost.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        }

        for (int r = 0; r < rows; r++)
        {
            if (r > 0)
                MatrixHost.RowDefinitions.Add(new RowDefinition { Height = new GridLength(10) });
            MatrixHost.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        }

        string[] headers = widthIdx switch
        {
            0 => new[] { "AB · 大端 BE", "BA · 小端 LE" },
            2 => new[] { "ABCDEFGH · 大端 BE", "HGFEDCBA · 小端 LE", "GHEFCDAB · 16位字反序", "EFGHABCD · 32位双字交换" },
            _ => new[] { "ABCD · 大端 BE", "DCBA · 小端 LE", "CDAB · 字交换 LE", "BADC · 字节交换 BE" },
        };

        string lbl1 = widthIdx switch { 0 => "Int16", 2 => "Double64", _ => "Float32" };
        string lbl2 = widthIdx switch { 0 => "UInt16", 2 => "Int64", _ => "Int32" };
        string? lbl3 = widthIdx switch { 0 => null, 2 => "UInt64", _ => "UInt32" };

        for (int i = 0; i < cardCount; i++)
        {
            var cardView = CreateMatrixCard(headers[i], lbl1, lbl2, lbl3, hasThreeRows);
            int r = i / cols;
            int c = i % cols;
            Grid.SetRow(cardView.Card, r * 2);
            Grid.SetColumn(cardView.Card, c * 2);
            MatrixHost.Children.Add(cardView.Card);
            _matrixCards.Add(cardView);
        }
    }

    private MatrixCardView CreateMatrixCard(string header, string lbl1, string lbl2, string? lbl3, bool hasThird)
    {
        var card = new Border
        {
            CornerRadius = new CornerRadius(10),
            BorderThickness = new Thickness(1),
            Padding = new Thickness(11, 9, 11, 9),
            SnapsToDevicePixels = true,
        };
        card.SetResourceReference(Border.BackgroundProperty, "SubCardBrush");
        card.SetResourceReference(Border.BorderBrushProperty, "SeparatorBrush");

        var stack = new StackPanel();

        // 顶标题行 + 匹配端序微标
        var topGrid = new Grid { Margin = new Thickness(0, 0, 0, 7) };
        topGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        topGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        var headerTb = new TextBlock
        {
            Text = header,
            FontSize = 12,
            FontWeight = FontWeights.Bold,
            VerticalAlignment = VerticalAlignment.Center,
            TextTrimming = TextTrimming.CharacterEllipsis,
        };
        headerTb.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
        Grid.SetColumn(headerTb, 0);
        topGrid.Children.Add(headerTb);

        var activePill = new Border
        {
            CornerRadius = new CornerRadius(7),
            Padding = new Thickness(6, 1.5, 6, 1.5),
            Visibility = Visibility.Collapsed,
            VerticalAlignment = VerticalAlignment.Center,
        };
        activePill.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");
        var activeTb = new TextBlock
        {
            Text = "目标序",
            FontSize = 10,
            FontWeight = FontWeights.SemiBold,
        };
        activeTb.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
        activePill.Child = activeTb;
        Grid.SetColumn(activePill, 1);
        topGrid.Children.Add(activePill);
        stack.Children.Add(topGrid);

        MatrixCardView? view = null;

        // 行 0：逻辑重排 HEX
        var hexTb = CreateMonoValueText(accent: false);
        stack.Children.Add(BuildMatrixRow("HEX 字节", hexTb, "复制该字节序重排 HEX", (_, _) =>
        {
            if (view is not null)
                ToolsUiHelper.CopyAndNotify(view.LatestHex, $"{header} HEX", Copied);
        }));

        // 行 1：主数值（Float32 / Double64 / Int16）
        var val1LabelTb = CreateRowLabelText(lbl1);
        var val1Tb = CreateMonoValueText(accent: true);
        stack.Children.Add(BuildMatrixRow(val1LabelTb, val1Tb, $"复制 {lbl1}", (_, _) =>
        {
            if (view is not null)
                ToolsUiHelper.CopyAndNotify(view.LatestVal1, $"{header} {lbl1}", Copied);
        }));

        // 行 2：次数值（Int32 / Int64 / UInt16）
        var val2LabelTb = CreateRowLabelText(lbl2);
        var val2Tb = CreateMonoValueText(accent: false);
        stack.Children.Add(BuildMatrixRow(val2LabelTb, val2Tb, $"复制 {lbl2}", (_, _) =>
        {
            if (view is not null)
                ToolsUiHelper.CopyAndNotify(view.LatestVal2, $"{header} {lbl2}", Copied);
        }));

        TextBlock? val3LabelTb = null;
        TextBlock? val3Tb = null;
        if (hasThird && lbl3 is not null)
        {
            val3LabelTb = CreateRowLabelText(lbl3);
            val3Tb = CreateMonoValueText(accent: false);
            stack.Children.Add(BuildMatrixRow(val3LabelTb, val3Tb, $"复制 {lbl3}", (_, _) =>
            {
                if (view is not null)
                    ToolsUiHelper.CopyAndNotify(view.LatestVal3, $"{header} {lbl3}", Copied);
            }));
        }

        card.Child = stack;

        view = new MatrixCardView
        {
            Card = card,
            HeaderTb = headerTb,
            ActivePill = activePill,
            HexTb = hexTb,
            Val1LabelTb = val1LabelTb,
            Val1Tb = val1Tb,
            Val2LabelTb = val2LabelTb,
            Val2Tb = val2Tb,
            Val3LabelTb = val3LabelTb,
            Val3Tb = val3Tb,
        };
        return view;
    }

    private static TextBlock CreateRowLabelText(string label)
    {
        var tb = new TextBlock
        {
            Text = label,
            FontSize = 11,
            VerticalAlignment = VerticalAlignment.Center,
        };
        tb.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
        return tb;
    }

    private static TextBlock CreateMonoValueText(bool accent)
    {
        var tb = new TextBlock
        {
            Text = "—",
            FontSize = 12,
            FontWeight = accent ? FontWeights.SemiBold : FontWeights.Normal,
            VerticalAlignment = VerticalAlignment.Center,
            TextTrimming = TextTrimming.CharacterEllipsis,
        };
        tb.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");
        tb.SetResourceReference(TextBlock.ForegroundProperty, accent ? "TintTextBrush" : "TextBrush");
        return tb;
    }

    private Border BuildMatrixRow(string labelText, TextBlock valTb, string copyTip, RoutedEventHandler onCopy)
        => BuildMatrixRow(CreateRowLabelText(labelText), valTb, copyTip, onCopy);

    private Border BuildMatrixRow(TextBlock labelTb, TextBlock valTb, string copyTip, RoutedEventHandler onCopy)
    {
        var bd = new Border
        {
            CornerRadius = new CornerRadius(7),
            Padding = new Thickness(8, 4, 4, 4),
            Margin = new Thickness(0, 0, 0, 4),
            BorderThickness = new Thickness(1),
            SnapsToDevicePixels = true,
        };
        bd.SetResourceReference(Border.BackgroundProperty, "PanelBrush");
        bd.SetResourceReference(Border.BorderBrushProperty, "SeparatorBrush");

        var g = new Grid();
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(66) });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        Grid.SetColumn(labelTb, 0);
        g.Children.Add(labelTb);

        Grid.SetColumn(valTb, 1);
        g.Children.Add(valTb);

        var copyBtn = ToolsUiHelper.CreateCopyIconButton(this, copyTip, onCopy, size: 22, iconSize: 11.5);
        Grid.SetColumn(copyBtn, 2);
        g.Children.Add(copyBtn);

        bd.Child = g;
        return bd;
    }

    // ---------- 交互事件 ----------

    private void ByteWidthSeg_SelectionChanged(object? sender, int index)
    {
        if (_syncing) return;

        int clamped = Math.Clamp(index, 0, 2);
        ToolsSettings.Instance.FloatByteWidthIndex = clamped;
        ToolsSettings.Instance.Save();

        _syncing = true;
        try
        {
            ConfigureModeUi(clamped);
            HexBytesInput.Text = string.Empty;
            NumericInput.Text = string.Empty;
        }
        finally
        {
            _syncing = false;
        }

        _currentBytes = null;
        HideInputError();
        RebuildMatrixLayout();
        ClearDisplayedResults();
    }

    private void HexBytesInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;

        var raw = HexBytesInput.Text ?? string.Empty;
        if (string.IsNullOrWhiteSpace(raw))
        {
            _currentBytes = null;
            HideInputError();
            _syncing = true;
            try { NumericInput.Text = string.Empty; }
            finally { _syncing = false; }
            ClearDisplayedResults();
            return;
        }

        if (!FloatEndianConverter.TryParseFixedBytes(raw, ExpectedByteCount, out var bytes, out var err))
        {
            ShowInputError(err ?? $"需要恰好 {ExpectedByteCount} 字节 HEX 数据");
            return;
        }

        _currentBytes = bytes;
        HideInputError();
        SyncNumericFromCurrentBytes();
        RenderCurrentBytes();
    }

    private void NumericInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        EncodeFromNumericInput();
    }

    private void NumericEncodeOption_Changed(object sender, SelectionChangedEventArgs e)
    {
        if (_syncing) return;

        if (!string.IsNullOrWhiteSpace(NumericInput.Text))
            EncodeFromNumericInput();
        else if (_currentBytes is not null)
        {
            SyncNumericFromCurrentBytes();
            UpdateTargetHighlights();
        }
    }

    private void IeeeOrderSeg_SelectionChanged(object? sender, int index)
    {
        if (_syncing) return;
        RenderIeeeBreakdown();
    }

    private void OnSample1(object sender, RoutedEventArgs e)
    {
        HexBytesInput.Text = ByteWidthIndex switch
        {
            0 => "03 E8",
            2 => "40 09 21 FB 54 44 2D 18",
            _ => "41 C8 00 00",
        };
    }

    private void OnSample2(object sender, RoutedEventArgs e)
    {
        HexBytesInput.Text = ByteWidthIndex switch
        {
            0 => "FF 85",
            2 => "C0 39 80 00 00 00 00 00",
            _ => "C1 48 00 00",
        };
    }

    private void OnClear(object sender, RoutedEventArgs e)
    {
        _currentBytes = null;
        HideInputError();
        _syncing = true;
        try
        {
            HexBytesInput.Text = string.Empty;
            NumericInput.Text = string.Empty;
        }
        finally
        {
            _syncing = false;
        }
        ClearDisplayedResults();
    }

    // ---------- 双向编码与矩阵刷新 ----------

    private void EncodeFromNumericInput()
    {
        var text = (NumericInput.Text ?? string.Empty).Trim();
        if (string.IsNullOrEmpty(text))
        {
            _currentBytes = null;
            HideInputError();
            _syncing = true;
            try { HexBytesInput.Text = string.Empty; }
            finally { _syncing = false; }
            ClearDisplayedResults();
            return;
        }

        int widthIdx = ByteWidthIndex;
        int typeIdx = Math.Max(0, NumericTypeCombo.SelectedIndex);
        int orderIdx = Math.Max(0, TargetOrderCombo.SelectedIndex);
        byte[]? encoded = null;
        string? err = null;

        if (widthIdx == 0)
        {
            var order = (ByteOrder2)Math.Clamp(orderIdx, 0, 1);
            if (typeIdx == 0)
            {
                if (short.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out short v))
                    encoded = FloatEndianConverter.EncodeInt16(v, order);
                else
                    err = "请输入有效的 Int16 整数（-32768 ~ 32767）";
            }
            else
            {
                if (ushort.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out ushort v))
                    encoded = FloatEndianConverter.EncodeUInt16(v, order);
                else
                    err = "请输入有效的 UInt16 无符号整数（0 ~ 65535）";
            }
        }
        else if (widthIdx == 1)
        {
            var order = (ByteOrder4)Math.Clamp(orderIdx, 0, 3);
            if (typeIdx == 0)
            {
                if (TryParseFloatSpecial(text, out float v))
                    encoded = FloatEndianConverter.EncodeFloat32(v, order);
                else
                    err = "请输入有效的 Float32 浮点数（支持科学计数法、NaN、Infinity、-Infinity）";
            }
            else if (typeIdx == 1)
            {
                if (int.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out int v))
                    encoded = FloatEndianConverter.EncodeInt32(v, order);
                else
                    err = "请输入有效的 Int32 整数";
            }
            else
            {
                if (uint.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out uint v))
                    encoded = FloatEndianConverter.EncodeUInt32(v, order);
                else
                    err = "请输入有效的 UInt32 无符号整数";
            }
        }
        else
        {
            var order = (ByteOrder8)Math.Clamp(orderIdx, 0, 3);
            if (typeIdx == 0)
            {
                if (TryParseDoubleSpecial(text, out double v))
                    encoded = FloatEndianConverter.EncodeDouble64(v, order);
                else
                    err = "请输入有效的 Double64 双精度浮点数（支持科学计数法、NaN、Infinity、-Infinity）";
            }
            else if (typeIdx == 1)
            {
                if (long.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out long v))
                    encoded = FloatEndianConverter.EncodeInt64(v, order);
                else
                    err = "请输入有效的 Int64 整数";
            }
            else
            {
                if (ulong.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out ulong v))
                    encoded = FloatEndianConverter.EncodeUInt64(v, order);
                else
                    err = "请输入有效的 UInt64 无符号整数";
            }
        }

        if (encoded is null)
        {
            ShowInputError(err ?? "数值格式无效");
            return;
        }

        _currentBytes = encoded;
        HideInputError();

        _syncing = true;
        try
        {
            HexBytesInput.Text = Hex.Encode(encoded);
            if (widthIdx != 0)
                IeeeOrderSeg.SetSelectedIndexImmediate(Math.Clamp(orderIdx, 0, 3));
        }
        finally
        {
            _syncing = false;
        }

        RenderCurrentBytes();
    }

    private static bool TryParseFloatSpecial(string s, out float value)
    {
        if (s.Equals("inf", StringComparison.OrdinalIgnoreCase) || s.Equals("+inf", StringComparison.OrdinalIgnoreCase) || s.Equals("+infinity", StringComparison.OrdinalIgnoreCase))
        {
            value = float.PositiveInfinity;
            return true;
        }
        if (s.Equals("-inf", StringComparison.OrdinalIgnoreCase) || s.Equals("-infinity", StringComparison.OrdinalIgnoreCase))
        {
            value = float.NegativeInfinity;
            return true;
        }
        if (s.Equals("nan", StringComparison.OrdinalIgnoreCase))
        {
            value = float.NaN;
            return true;
        }
        return float.TryParse(s, NumberStyles.Float | NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out value);
    }

    private static bool TryParseDoubleSpecial(string s, out double value)
    {
        if (s.Equals("inf", StringComparison.OrdinalIgnoreCase) || s.Equals("+inf", StringComparison.OrdinalIgnoreCase) || s.Equals("+infinity", StringComparison.OrdinalIgnoreCase))
        {
            value = double.PositiveInfinity;
            return true;
        }
        if (s.Equals("-inf", StringComparison.OrdinalIgnoreCase) || s.Equals("-infinity", StringComparison.OrdinalIgnoreCase))
        {
            value = double.NegativeInfinity;
            return true;
        }
        if (s.Equals("nan", StringComparison.OrdinalIgnoreCase))
        {
            value = double.NaN;
            return true;
        }
        return double.TryParse(s, NumberStyles.Float | NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out value);
    }

    private void SyncNumericFromCurrentBytes()
    {
        if (_currentBytes is null) return;

        int widthIdx = ByteWidthIndex;
        int typeIdx = Math.Max(0, NumericTypeCombo.SelectedIndex);
        int orderIdx = Math.Max(0, TargetOrderCombo.SelectedIndex);
        string text;

        if (widthIdx == 0 && _currentBytes.Length == 2)
        {
            var order = (ByteOrder2)Math.Clamp(orderIdx, 0, 1);
            text = typeIdx == 0
                ? FloatEndianConverter.DecodeInt16(_currentBytes, order).ToString(CultureInfo.InvariantCulture)
                : FloatEndianConverter.DecodeUInt16(_currentBytes, order).ToString(CultureInfo.InvariantCulture);
        }
        else if (widthIdx == 1 && _currentBytes.Length == 4)
        {
            var order = (ByteOrder4)Math.Clamp(orderIdx, 0, 3);
            text = typeIdx switch
            {
                0 => FloatEndianConverter.DecodeFloat32(_currentBytes, order).ToString("G9", CultureInfo.InvariantCulture),
                1 => FloatEndianConverter.DecodeInt32(_currentBytes, order).ToString(CultureInfo.InvariantCulture),
                _ => FloatEndianConverter.DecodeUInt32(_currentBytes, order).ToString(CultureInfo.InvariantCulture),
            };
        }
        else if (widthIdx == 2 && _currentBytes.Length == 8)
        {
            var order = (ByteOrder8)Math.Clamp(orderIdx, 0, 3);
            text = typeIdx switch
            {
                0 => FloatEndianConverter.DecodeDouble64(_currentBytes, order).ToString("G15", CultureInfo.InvariantCulture),
                1 => FloatEndianConverter.DecodeInt64(_currentBytes, order).ToString(CultureInfo.InvariantCulture),
                _ => FloatEndianConverter.DecodeUInt64(_currentBytes, order).ToString(CultureInfo.InvariantCulture),
            };
        }
        else
        {
            return;
        }

        _syncing = true;
        try { NumericInput.Text = text; }
        finally { _syncing = false; }
    }

    private void RenderCurrentBytes()
    {
        if (_currentBytes is null || _currentBytes.Length != ExpectedByteCount)
        {
            ClearDisplayedResults();
            return;
        }

        int widthIdx = ByteWidthIndex;

        if (widthIdx == 0)
        {
            var list = FloatEndianConverter.DecodeAll16(_currentBytes);
            for (int i = 0; i < list.Count && i < _matrixCards.Count; i++)
            {
                var r = list[i];
                var cv = _matrixCards[i];
                string logicalHex = FormatUInt16SpacedHex(r.UInt16Value);
                SetCardValues(cv, logicalHex,
                    r.Int16Value.ToString(CultureInfo.InvariantCulture),
                    r.UInt16Value.ToString(CultureInfo.InvariantCulture),
                    string.Empty,
                    r.RawHex);
            }
        }
        else if (widthIdx == 1)
        {
            var list = FloatEndianConverter.DecodeAll32(_currentBytes);
            for (int i = 0; i < list.Count && i < _matrixCards.Count; i++)
            {
                var r = list[i];
                var cv = _matrixCards[i];
                string logicalHex = FormatUInt32SpacedHex(r.UInt32Value);
                SetCardValues(cv, logicalHex,
                    r.Float32Text,
                    r.Int32Value.ToString(CultureInfo.InvariantCulture),
                    r.UInt32Value.ToString(CultureInfo.InvariantCulture),
                    r.RawHex);
            }
        }
        else
        {
            var list = FloatEndianConverter.DecodeAll64(_currentBytes);
            for (int i = 0; i < list.Count && i < _matrixCards.Count; i++)
            {
                var r = list[i];
                var cv = _matrixCards[i];
                string logicalHex = FormatUInt64SpacedHex(r.UInt64Value);
                SetCardValues(cv, logicalHex,
                    r.Double64Text,
                    r.Int64Value.ToString(CultureInfo.InvariantCulture),
                    r.UInt64Value.ToString(CultureInfo.InvariantCulture),
                    r.RawHex);
            }
        }

        UpdateTargetHighlights();
        RenderIeeeBreakdown();
    }

    private void UpdateTargetHighlights()
    {
        int targetIdx = Math.Max(0, TargetOrderCombo.SelectedIndex);
        bool hasData = _currentBytes is not null;
        for (int i = 0; i < _matrixCards.Count; i++)
        {
            bool isTarget = hasData && i == targetIdx;
            _matrixCards[i].ActivePill.Visibility = isTarget ? Visibility.Visible : Visibility.Collapsed;
            _matrixCards[i].Card.SetResourceReference(Border.BorderBrushProperty, isTarget ? "AccentBrush" : "SeparatorBrush");
        }
    }

    private static void SetCardValues(MatrixCardView cv, string hexBytes, string v1, string v2, string v3, string rawHexTip)
    {
        cv.LatestHex = hexBytes;
        cv.LatestVal1 = v1;
        cv.LatestVal2 = v2;
        cv.LatestVal3 = v3;

        cv.HexTb.Text = hexBytes;
        cv.HexTb.ToolTip = $"{hexBytes} ({rawHexTip})";
        cv.Val1Tb.Text = v1;
        cv.Val1Tb.ToolTip = v1;
        cv.Val2Tb.Text = v2;
        cv.Val2Tb.ToolTip = v2;
        if (cv.Val3Tb is not null)
        {
            cv.Val3Tb.Text = v3;
            cv.Val3Tb.ToolTip = v3;
        }
    }

    private void RenderIeeeBreakdown()
    {
        if (ByteWidthIndex == 0 || _currentBytes is null || _currentBytes.Length != ExpectedByteCount)
        {
            ClearIeeeDisplay();
            return;
        }

        int ordIdx = Math.Clamp(IeeeOrderSeg.SelectedIndex, 0, 3);
        Ieee754Breakdown bd;
        string decodedText;

        if (ByteWidthIndex == 1)
        {
            var ord = (ByteOrder4)ordIdx;
            bd = FloatEndianConverter.AnalyzeFloat32(_currentBytes, ord);
            decodedText = FloatEndianConverter.DecodeFloat32(_currentBytes, ord).ToString("G9", CultureInfo.InvariantCulture);
        }
        else
        {
            var ord = (ByteOrder8)ordIdx;
            bd = FloatEndianConverter.AnalyzeDouble64(_currentBytes, ord);
            decodedText = FloatEndianConverter.DecodeDouble64(_currentBytes, ord).ToString("G15", CultureInfo.InvariantCulture);
        }

        IeeeClassText.Text = $"{bd.ClassificationZh} ({bd.Classification})";
        ApplyIeeeClassBadgeColors(bd.Classification);

        IeeeSignBitsText.Text = bd.SignBits;
        IeeeSignMetaText.Text = bd.SignBit == 0 ? "+ 正号 (0)" : "- 负号 (1)";

        int expBits = bd.IsDouble ? 11 : 8;
        int manBits = bd.IsDouble ? 52 : 23;
        int manHexDigits = bd.IsDouble ? 13 : 6;

        IeeeExpTitleText.Text = $"Exponent 指数 ({expBits}b)";
        IeeeExpBitsText.Text = bd.ExponentBits;
        IeeeExpMetaText.Text = $"原始 {bd.RawExponent} · 偏置 {bd.Bias} · 实际指数 {bd.UnbiasedExponent}";

        IeeeManTitleText.Text = $"Mantissa 尾数 ({manBits}b)";
        IeeeManBitsText.Text = GroupMantissaBits(bd.MantissaBits);
        IeeeManMetaText.Text = $"HEX: 0x{bd.RawMantissa.ToString($"X{manHexDigits}", CultureInfo.InvariantCulture)}";

        string signChar = bd.SignBit == 0 ? "+1" : "-1";
        string formula = bd.Classification switch
        {
            "Normal" => $"({signChar}) × 2^({bd.RawExponent} - {bd.Bias} = {bd.UnbiasedExponent}) × (1 + 0x{bd.RawMantissa.ToString($"X{manHexDigits}", CultureInfo.InvariantCulture)} / 2^{manBits}) = {decodedText}",
            "Subnormal" => $"({signChar}) × 2^({bd.UnbiasedExponent}) × (0 + 0x{bd.RawMantissa.ToString($"X{manHexDigits}", CultureInfo.InvariantCulture)} / 2^{manBits}) = {decodedText}",
            "Zero" => $"({signChar}) × 0 = {decodedText}（指数与尾数全为 0）",
            "+Infinity" or "-Infinity" => $"{decodedText}（指数全 1，尾数全 0）",
            "NaN" => $"NaN（指数全 1，尾数非零 0x{bd.RawMantissa.ToString($"X{manHexDigits}", CultureInfo.InvariantCulture)}）",
            _ => decodedText,
        };
        IeeeFormulaText.Text = formula;

        _latestIeeeSummary = $"IEEE-754 {(bd.IsDouble ? "Double64" : "Float32")} = {decodedText} | {bd.ClassificationZh} | S={bd.SignBits} E={bd.ExponentBits} ({bd.RawExponent}, 实际 {bd.UnbiasedExponent}) M={bd.MantissaBits} (0x{bd.RawMantissa.ToString($"X{manHexDigits}", CultureInfo.InvariantCulture)})";
    }

    private void ApplyIeeeClassBadgeColors(string classification)
    {
        switch (classification)
        {
            case "Normal":
                IeeeClassBadge.SetResourceReference(Border.BackgroundProperty, "OkBgBrush");
                IeeeClassText.SetResourceReference(TextBlock.ForegroundProperty, "OkTextBrush");
                break;
            case "Zero":
            case "Subnormal":
                IeeeClassBadge.SetResourceReference(Border.BackgroundProperty, "WarnBgBrush");
                IeeeClassText.SetResourceReference(TextBlock.ForegroundProperty, "WarnTextBrush");
                break;
            default:
                IeeeClassBadge.SetResourceReference(Border.BackgroundProperty, "DangerBgBrush");
                IeeeClassText.SetResourceReference(TextBlock.ForegroundProperty, "DangerBrush");
                break;
        }
    }

    private void ClearDisplayedResults()
    {
        foreach (var cv in _matrixCards)
        {
            cv.LatestHex = string.Empty;
            cv.LatestVal1 = string.Empty;
            cv.LatestVal2 = string.Empty;
            cv.LatestVal3 = string.Empty;
            cv.ActivePill.Visibility = Visibility.Collapsed;
            cv.Card.SetResourceReference(Border.BorderBrushProperty, "SeparatorBrush");
            cv.HexTb.Text = "—";
            cv.Val1Tb.Text = "—";
            cv.Val2Tb.Text = "—";
            if (cv.Val3Tb is not null)
                cv.Val3Tb.Text = "—";
        }

        ClearIeeeDisplay();
    }

    private void ClearIeeeDisplay()
    {
        _latestIeeeSummary = string.Empty;
        IeeeClassText.Text = "等待输入";
        IeeeClassBadge.SetResourceReference(Border.BackgroundProperty, "FillBrush");
        IeeeClassText.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
        IeeeSignBitsText.Text = "—";
        IeeeSignMetaText.Text = "符号位";
        IeeeExpBitsText.Text = "—";
        IeeeExpMetaText.Text = "等待输入有效字节";
        IeeeManBitsText.Text = "—";
        IeeeManMetaText.Text = "HEX: —";
        IeeeFormulaText.Text = "输入 4 字节或 8 字节 HEX（或右侧数值）查看 IEEE-754 位结构分解";
    }

    private void ShowInputError(string message)
    {
        InputErrorText.Text = message;
        InputErrorBanner.Visibility = Visibility.Visible;
    }

    private void HideInputError()
    {
        InputErrorBanner.Visibility = Visibility.Collapsed;
        InputErrorText.Text = string.Empty;
    }

    private static string GroupMantissaBits(string bits)
    {
        if (bits.Length <= 8)
            return bits;

        // 从低位按 8 位分组便于阅读
        const int group = 8;
        int first = bits.Length % group;
        var chars = new List<char>(bits.Length + bits.Length / group + 2);
        for (int i = 0; i < bits.Length; i++)
        {
            if (i > 0 && ((first > 0 && i == first) || (i > first && (i - first) % group == 0)))
                chars.Add(' ');
            chars.Add(bits[i]);
        }
        return new string(chars.ToArray());
    }

    private static string FormatUInt16SpacedHex(ushort val)
    {
        Span<byte> buf = stackalloc byte[2];
        BinaryPrimitives.WriteUInt16BigEndian(buf, val);
        return Hex.Encode(buf);
    }

    private static string FormatUInt32SpacedHex(uint val)
    {
        Span<byte> buf = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32BigEndian(buf, val);
        return Hex.Encode(buf);
    }

    private static string FormatUInt64SpacedHex(ulong val)
    {
        Span<byte> buf = stackalloc byte[8];
        BinaryPrimitives.WriteUInt64BigEndian(buf, val);
        return Hex.Encode(buf);
    }

    private void OnCopyRawHex(object sender, RoutedEventArgs e)
        => ToolsUiHelper.CopyAndNotify(HexBytesInput.Text, "原始 HEX", Copied);

    private void OnCopyIeeeSummary(object sender, RoutedEventArgs e)
        => ToolsUiHelper.CopyAndNotify(_latestIeeeSummary, "IEEE-754 位分解", Copied);
}
