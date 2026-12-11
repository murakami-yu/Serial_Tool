using System.Globalization;
using System.Numerics;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using SerialTool.App.Services;
using SerialTool.Core.Toolkit;

namespace SerialTool.App.Views.Tools;

/// <summary>
/// 工具 3：进制与位图（8 / 16 / 32 / 64 位无符号/有符号四进制同步、可点击寄存器位图、位段提取器）。
/// </summary>
public partial class BitRegisterToolPanel : UserControl
{
    private enum BaseField
    {
        None,
        Hex,
        Dec,
        Oct,
        Bin,
    }

    private sealed class BitTileView
    {
        public required int BitIndex { get; init; }
        public required TextBlock IndexTb { get; init; }
        public required Border PillBorder { get; init; }
        public required TextBlock ValueTb { get; init; }
        public bool IsSet { get; set; }
        public bool IsInBitField { get; set; }
    }

    private readonly Dictionary<int, BitTileView> _bitTiles = new();

    private ulong _rawValue;
    private BitWidth _width = BitWidth.Bits32;
    private bool _signed;
    private int _highBit = 7;
    private int _lowBit;
    private bool _compact64Grid;
    private bool _syncing = true;

    /// <summary>用户成功复制任意进制或位段结果时触发。</summary>
    public event Action<string>? Copied;

    public BitRegisterToolPanel()
    {
        InitializeComponent();

        try
        {
            var cfg = ToolsSettings.Instance;

            WidthSeg.ItemsSource = new[] { "8 位", "16 位", "32 位", "64 位" };
            int wIdx = Math.Clamp(cfg.BitWidthIndex, 0, 3);
            _width = IndexToBitWidth(wIdx);
            WidthSeg.SetSelectedIndexImmediate(wIdx);

            SignSeg.ItemsSource = new[] { "无符号", "有符号" };
            _signed = cfg.BitSigned;
            SignSeg.SetSelectedIndexImmediate(_signed ? 1 : 0);

            ClampBitFieldInputs();
        }
        finally
        {
            _syncing = false;
        }

        RebuildBitGrid();
        SyncAllOutputs(skipField: BaseField.None);
    }

    private static BitWidth IndexToBitWidth(int index) => index switch
    {
        0 => BitWidth.Bits8,
        1 => BitWidth.Bits16,
        3 => BitWidth.Bits64,
        _ => BitWidth.Bits32,
    };

    private void Panel_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (!e.WidthChanged || ActualWidth <= 1.0)
            return;

        if (_width != BitWidth.Bits64)
            return;

        bool wantCompact64 = _compact64Grid ? ActualWidth < 880.0 : ActualWidth < 860.0;
        if (wantCompact64 != _compact64Grid)
        {
            _compact64Grid = wantCompact64;
            RebuildBitGrid();
            RefreshBitTiles();
        }
    }

    private void WidthSeg_SelectionChanged(object? sender, int index)
    {
        if (_syncing) return;

        int clamped = Math.Clamp(index, 0, 3);
        _width = IndexToBitWidth(clamped);
        _rawValue = BitRegisterModel.Mask(_rawValue, _width);

        ToolsSettings.Instance.BitWidthIndex = clamped;
        ToolsSettings.Instance.Save();

        if (_width == BitWidth.Bits64 && ActualWidth > 1.0)
            _compact64Grid = ActualWidth < 860.0;

        ClampBitFieldInputs();
        RebuildBitGrid();
        HideBaseError();
        SyncAllOutputs(skipField: BaseField.None);
    }

    private void SignSeg_SelectionChanged(object? sender, int index)
    {
        if (_syncing) return;

        _signed = index == 1;
        ToolsSettings.Instance.BitSigned = _signed;
        ToolsSettings.Instance.Save();

        HideBaseError();
        SyncAllOutputs(skipField: BaseField.None);
    }

    // ---------- 快捷位运算 ----------

    private void OnOpClear(object sender, RoutedEventArgs e) => ApplyDirectValue(BitRegisterModel.ClearAll());

    private void OnOpSetAll(object sender, RoutedEventArgs e) => ApplyDirectValue(BitRegisterModel.SetAll(_width));

    private void OnOpNot(object sender, RoutedEventArgs e) => ApplyDirectValue(BitRegisterModel.BitwiseNot(_rawValue, _width));

    private void OnOpShiftLeft(object sender, RoutedEventArgs e) => ApplyDirectValue(BitRegisterModel.ShiftLeft(_rawValue, _width, 1));

    private void OnOpShiftRight(object sender, RoutedEventArgs e) => ApplyDirectValue(BitRegisterModel.ShiftRightLogical(_rawValue, _width, 1));

    private void OnOpEndianSwap(object sender, RoutedEventArgs e) => ApplyDirectValue(BitRegisterModel.EndianSwap(_rawValue, _width));

    private void ApplyDirectValue(ulong value)
    {
        _rawValue = BitRegisterModel.Mask(value, _width);
        HideBaseError();
        SyncAllOutputs(skipField: BaseField.None);
    }

    // ---------- 四进制输入联动 ----------

    private void HexBaseInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        HandleBaseEdit(HexBaseInput.Text, BaseField.Hex,
            (string? text, out ulong raw, out string? err) => BitRegisterModel.TryParseHex(text, _width, out raw, out err));
    }

    private void DecBaseInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        HandleBaseEdit(DecBaseInput.Text, BaseField.Dec,
            (string? text, out ulong raw, out string? err) => BitRegisterModel.TryParseDec(text, _width, _signed, out raw, out err));
    }

    private void OctBaseInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        HandleBaseEdit(OctBaseInput.Text, BaseField.Oct,
            (string? text, out ulong raw, out string? err) => BitRegisterModel.TryParseOct(text, _width, out raw, out err));
    }

    private void BinBaseInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        HandleBaseEdit(BinBaseInput.Text, BaseField.Bin,
            (string? text, out ulong raw, out string? err) => BitRegisterModel.TryParseBin(text, _width, out raw, out err));
    }

    private delegate bool BaseTryParser(string? text, out ulong raw, out string? error);

    private void HandleBaseEdit(string? text, BaseField source, BaseTryParser parser)
    {
        if (string.IsNullOrWhiteSpace(text))
        {
            _rawValue = 0UL;
            HideBaseError();
            SyncAllOutputs(skipField: source);
            return;
        }

        if (!parser(text, out var parsed, out var err))
        {
            ShowBaseError(err ?? "输入格式无效");
            return;
        }

        _rawValue = BitRegisterModel.Mask(parsed, _width);
        HideBaseError();
        SyncAllOutputs(skipField: source);
    }

    private void ShowBaseError(string message)
    {
        BaseErrorText.Text = message;
        BaseErrorBadge.Visibility = Visibility.Visible;
    }

    private void HideBaseError()
    {
        BaseErrorBadge.Visibility = Visibility.Collapsed;
        BaseErrorText.Text = string.Empty;
    }

    private void SyncAllOutputs(BaseField skipField)
    {
        _syncing = true;
        try
        {
            if (skipField != BaseField.Hex)
                HexBaseInput.Text = BitRegisterModel.FormatHex(_rawValue, _width, withPrefix: true, padded: true);
            if (skipField != BaseField.Dec)
                DecBaseInput.Text = BitRegisterModel.FormatDec(_rawValue, _width, _signed);
            if (skipField != BaseField.Oct)
                OctBaseInput.Text = BitRegisterModel.FormatOct(_rawValue, _width);
            if (skipField != BaseField.Bin)
                BinBaseInput.Text = BitRegisterModel.FormatBin(_rawValue, _width, grouped: true);
        }
        finally
        {
            _syncing = false;
        }

        RefreshBitFieldResult();
        RefreshBitTiles();
    }

    // ---------- 交互式位图构建与刷新 ----------

    private void RebuildBitGrid()
    {
        BitRowsHost.Children.Clear();
        _bitTiles.Clear();

        int totalBits = (int)_width;
        int bitsPerRow = _width switch
        {
            BitWidth.Bits8 => 8,
            BitWidth.Bits16 => 16,
            BitWidth.Bits32 => 16,
            BitWidth.Bits64 => _compact64Grid ? 16 : 32,
            _ => 16,
        };
        double tileWidth = bitsPerRow >= 32 ? 20.0 : 26.0;
        double tileHeight = bitsPerRow >= 32 ? 24.0 : 27.0;
        double indexFontSize = bitsPerRow >= 32 ? 8.5 : 9.5;
        double valFontSize = bitsPerRow >= 32 ? 11.5 : 12.5;

        int rowCount = totalBits / bitsPerRow;
        for (int r = 0; r < rowCount; r++)
        {
            int rowHigh = totalBits - 1 - r * bitsPerRow;
            int rowLow = rowHigh - bitsPerRow + 1;

            var rowHost = new Border
            {
                CornerRadius = new CornerRadius(9),
                Padding = new Thickness(8, 7, 8, 7),
                Margin = r < rowCount - 1 ? new Thickness(0, 0, 0, 7) : new Thickness(0),
                BorderThickness = new Thickness(1),
                SnapsToDevicePixels = true,
            };
            rowHost.SetResourceReference(Border.BackgroundProperty, "SubCardBrush");
            rowHost.SetResourceReference(Border.BorderBrushProperty, "SeparatorBrush");

            var rowGrid = new Grid();
            rowGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            rowGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(8) });
            rowGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var rangeBadge = new Border
            {
                CornerRadius = new CornerRadius(6),
                Padding = new Thickness(6, 2, 6, 2),
                VerticalAlignment = VerticalAlignment.Center,
                MinWidth = 54,
            };
            rangeBadge.SetResourceReference(Border.BackgroundProperty, "FillBrush");
            var rangeTb = new TextBlock
            {
                Text = $"[{rowHigh}:{rowLow}]",
                FontSize = 10,
                FontWeight = FontWeights.SemiBold,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
            };
            rangeTb.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");
            rangeTb.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
            rangeBadge.Child = rangeTb;
            Grid.SetColumn(rangeBadge, 0);
            rowGrid.Children.Add(rangeBadge);

            var nibblesPanel = new StackPanel
            {
                Orientation = Orientation.Horizontal,
                VerticalAlignment = VerticalAlignment.Center,
            };

            int nibbleCount = bitsPerRow / 4;
            for (int n = 0; n < nibbleCount; n++)
            {
                var nibblePanel = new StackPanel
                {
                    Orientation = Orientation.Horizontal,
                    Margin = n < nibbleCount - 1
                        ? new Thickness(0, 0, (n % 2 == 1 ? 10 : 6), 0)
                        : new Thickness(0),
                };

                for (int b = 0; b < 4; b++)
                {
                    int bitIdx = rowHigh - n * 4 - b;
                    var tile = CreateBitTile(bitIdx, tileWidth, tileHeight, indexFontSize, valFontSize);
                    _bitTiles[bitIdx] = tile;

                    var tileStack = new StackPanel
                    {
                        Margin = b < 3 ? new Thickness(0, 0, 2, 0) : new Thickness(0),
                    };
                    tileStack.Children.Add(tile.IndexTb);
                    tileStack.Children.Add(tile.PillBorder);
                    nibblePanel.Children.Add(tileStack);
                }

                nibblesPanel.Children.Add(nibblePanel);
            }

            Grid.SetColumn(nibblesPanel, 2);
            rowGrid.Children.Add(nibblesPanel);

            rowHost.Child = rowGrid;
            BitRowsHost.Children.Add(rowHost);
        }
    }

    private BitTileView CreateBitTile(int bitIndex, double width, double height, double idxFontSize, double valFontSize)
    {
        var idxTb = new TextBlock
        {
            Text = bitIndex.ToString(CultureInfo.InvariantCulture),
            FontSize = idxFontSize,
            HorizontalAlignment = HorizontalAlignment.Center,
            Margin = new Thickness(0, 0, 0, 3),
        };
        idxTb.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");
        idxTb.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");

        var valTb = new TextBlock
        {
            Text = "0",
            FontSize = valFontSize,
            FontWeight = FontWeights.Medium,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
        };
        valTb.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");

        var pill = new Border
        {
            Width = width,
            Height = height,
            CornerRadius = new CornerRadius(6),
            BorderThickness = new Thickness(1),
            Cursor = Cursors.Hand,
            Focusable = true,
            SnapsToDevicePixels = true,
            ToolTip = $"Bit {bitIndex}（点击翻转 0 / 1）",
            Child = valTb,
        };
        pill.SetResourceReference(FrameworkElement.FocusVisualStyleProperty, "SoftFocusVisual");

        void FlipThisBit()
        {
            _rawValue = BitRegisterModel.FlipBit(_rawValue, bitIndex, _width);
            HideBaseError();
            SyncAllOutputs(skipField: BaseField.None);
        }

        pill.MouseLeftButtonDown += (_, args) =>
        {
            args.Handled = true;
            FlipThisBit();
        };
        pill.KeyDown += (_, args) =>
        {
            if (args.Key is Key.Enter or Key.Space)
            {
                args.Handled = true;
                FlipThisBit();
            }
        };
        pill.MouseEnter += (_, _) => pill.Opacity = 0.86;
        pill.MouseLeave += (_, _) => pill.Opacity = 1.0;

        var view = new BitTileView
        {
            BitIndex = bitIndex,
            IndexTb = idxTb,
            PillBorder = pill,
            ValueTb = valTb,
        };
        ApplyBitTileStyle(view, isSet: false, inBitField: false, force: true);
        return view;
    }

    private void RefreshBitTiles()
    {
        int totalBits = (int)_width;
        ulong masked = BitRegisterModel.Mask(_rawValue, _width);
        int setCount = BitOperations.PopCount(masked);
        BitSummaryText.Text = $"置位 {setCount} / {totalBits}";

        int lo = Math.Min(_lowBit, _highBit);
        int hi = Math.Max(_lowBit, _highBit);

        foreach (var (bitIdx, tile) in _bitTiles)
        {
            bool isSet = BitRegisterModel.GetBit(masked, bitIdx, _width);
            bool inField = bitIdx >= lo && bitIdx <= hi;
            ApplyBitTileStyle(tile, isSet, inField, force: false);
        }
    }

    private static void ApplyBitTileStyle(BitTileView tile, bool isSet, bool inBitField, bool force)
    {
        if (force || tile.IsSet != isSet)
        {
            tile.IsSet = isSet;
            tile.ValueTb.Text = isSet ? "1" : "0";
            tile.ValueTb.FontWeight = isSet ? FontWeights.Bold : FontWeights.Medium;
            if (isSet)
            {
                tile.PillBorder.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");
                tile.PillBorder.SetResourceReference(Border.BorderBrushProperty, "AccentBrush");
                tile.ValueTb.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
            }
            else
            {
                tile.PillBorder.SetResourceReference(Border.BackgroundProperty, "FillBrush");
                tile.PillBorder.SetResourceReference(Border.BorderBrushProperty, "SeparatorBrush");
                tile.ValueTb.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
            }
        }

        if (force || tile.IsInBitField != inBitField)
        {
            tile.IsInBitField = inBitField;
            tile.IndexTb.FontWeight = inBitField ? FontWeights.Bold : FontWeights.Normal;
            tile.IndexTb.SetResourceReference(TextBlock.ForegroundProperty, inBitField ? "TintTextBrush" : "MutedBrush");
        }
    }

    // ---------- 位段提取器 ----------

    private void ClampBitFieldInputs()
    {
        int maxBit = (int)_width - 1;
        _highBit = Math.Clamp(_highBit, 0, maxBit);
        _lowBit = Math.Clamp(_lowBit, 0, maxBit);
        if (_highBit < _lowBit)
            _lowBit = _highBit;

        HighBitInput.Text = _highBit.ToString(CultureInfo.InvariantCulture);
        LowBitInput.Text = _lowBit.ToString(CultureInfo.InvariantCulture);
    }

    private void BitFieldInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing || !IsInitialized || HighBitInput is null || LowBitInput is null) return;

        int maxBit = (int)_width - 1;
        if (!int.TryParse((HighBitInput.Text ?? string.Empty).Trim(), NumberStyles.Integer, CultureInfo.InvariantCulture, out int hi))
            return;
        if (!int.TryParse((LowBitInput.Text ?? string.Empty).Trim(), NumberStyles.Integer, CultureInfo.InvariantCulture, out int lo))
            return;

        _highBit = Math.Clamp(hi, 0, maxBit);
        _lowBit = Math.Clamp(lo, 0, maxBit);

        RefreshBitFieldResult();
        RefreshBitTiles();
    }

    private void RefreshBitFieldResult()
    {
        int maxBit = (int)_width - 1;
        int hi = Math.Clamp(Math.Max(_highBit, _lowBit), 0, maxBit);
        int lo = Math.Clamp(Math.Min(_highBit, _lowBit), 0, maxBit);

        if (!BitRegisterModel.TryExtractBitField(_rawValue, _width, hi, lo, out var bf, out _) || bf is null)
            return;

        BitFieldRangeBadge.Text = $"[{bf.HighBit}:{bf.LowBit}] · {bf.Length} bit";
        BfDecText.Text = bf.Value.ToString(CultureInfo.InvariantCulture);
        BfHexText.Text = bf.HexValue;
        BfMaskText.Text = bf.MaskHex;
        BfBinText.Text = GroupBinText(bf.BinValue);
        BfCExprText.Text = bf.CExpression;
        BfCExprText.ToolTip = bf.CExpression;
    }

    private static string GroupBinText(string bin)
    {
        if (bin.Length <= 4)
            return bin;

        var chars = new List<char>(bin.Length + bin.Length / 4);
        int rem = bin.Length % 4;
        for (int i = 0; i < bin.Length; i++)
        {
            if (i > 0 && (i - rem) % 4 == 0)
                chars.Add(' ');
            chars.Add(bin[i]);
        }
        return new string(chars.ToArray());
    }

    private void OnCopyBase(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { Tag: string tag })
            return;

        (string text, string label) = tag switch
        {
            "hex" => (HexBaseInput.Text, "HEX"),
            "dec" => (DecBaseInput.Text, "DEC"),
            "oct" => (OctBaseInput.Text, "OCT"),
            "bin" => (BinBaseInput.Text, "BIN"),
            _ => (string.Empty, string.Empty),
        };

        ToolsUiHelper.CopyAndNotify(text, label, Copied);
    }

    private void OnCopyBitField(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { Tag: string tag })
            return;

        (string text, string label) = tag switch
        {
            "dec" => (BfDecText.Text, "位段 DEC"),
            "hex" => (BfHexText.Text, "位段 HEX"),
            "mask" => (BfMaskText.Text, "位段掩码"),
            "bin" => (BfBinText.Text, "位段 BIN"),
            "cexpr" => (BfCExprText.Text, "C 提取表达式"),
            _ => (string.Empty, string.Empty),
        };

        ToolsUiHelper.CopyAndNotify(text, label, Copied);
    }
}
