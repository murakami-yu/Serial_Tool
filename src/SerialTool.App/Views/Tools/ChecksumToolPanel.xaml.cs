using System.Globalization;
using System.Windows;
using System.Windows.Controls;
using SerialTool.App.Controls;
using SerialTool.App.Services;
using SerialTool.Core.Toolkit;

namespace SerialTool.App.Views.Tools;

/// <summary>
/// 工具 2：校验与 CRC（16 种内置校验/CRC 预设一键实时输出 + Rocksoft 参数化自定义 CRC）。
/// </summary>
public partial class ChecksumToolPanel : UserControl
{
    private sealed record CrcPresetOption(ChecksumPreset? Preset, string Label)
    {
        public override string ToString() => Label;
    }

    private sealed class PresetRowView
    {
        public required ChecksumPreset Preset { get; init; }
        public required TextBlock NameTb { get; init; }
        public required TextBlock MetaTb { get; init; }
        public required TextBlock ValTb { get; init; }
        public required TextBlock BeTb { get; init; }
        public required TextBlock LeTb { get; init; }
        public required TextBlock FrameTb { get; init; }
        public ChecksumRowResult? Latest { get; set; }
    }

    private readonly List<PresetRowView> _presetRows = new();
    private byte[] _currentBytes = Array.Empty<byte>();
    private ChecksumRowResult? _customResult;
    private bool _syncing = true;

    /// <summary>用户成功复制任意校验值或完整帧时触发。</summary>
    public event Action<string>? Copied;

    public ChecksumToolPanel()
    {
        InitializeComponent();

        try
        {
            var cfg = ToolsSettings.Instance;

            InputModeSeg.ItemsSource = new[] { "HEX", "文本" };
            InputModeSeg.SetSelectedIndexImmediate(cfg.ChecksumInputIsHex ? 0 : 1);

            CharsetSeg.ItemsSource = new[] { "ASCII", "UTF-8", "GBK" };
            CharsetSeg.SetSelectedIndexImmediate(Math.Clamp(cfg.ChecksumTextCharsetIndex, 0, 2));
            CharsetSeg.Visibility = cfg.ChecksumInputIsHex ? Visibility.Collapsed : Visibility.Visible;
            UpdateInputPlaceholder();

            // 自定义 CRC 预设填充下拉框
            var crcOptions = new List<CrcPresetOption> { new(null, "自定义参数（手动输入）") };
            foreach (var preset in ChecksumCalculator.CrcPresets)
                crcOptions.Add(new CrcPresetOption(preset, ChecksumCalculator.GetPresetName(preset)));
            CustomPresetCombo.ItemsSource = crcOptions;
            CustomPresetCombo.SelectedIndex = 0;

            CustomWidthSeg.ItemsSource = new[] { "8 位", "16 位", "32 位" };
            CustomWidthSeg.SetSelectedIndexImmediate(WidthToIndex(cfg.CustomCrcWidth));

            PolyInput.Text = cfg.CustomCrcPoly;
            InitInput.Text = cfg.CustomCrcInit;
            XorOutInput.Text = cfg.CustomCrcXorOut;
            ToggleSwitchBehavior.SetCheckedImmediate(RefInSwitch, cfg.CustomCrcRefIn);
            ToggleSwitchBehavior.SetCheckedImmediate(RefOutSwitch, cfg.CustomCrcRefOut);

            ToggleSwitchBehavior.SetCheckedImmediate(CustomExpandSwitch, cfg.CustomCrcExpanded);
            CustomCrcBody.Visibility = cfg.CustomCrcExpanded ? Visibility.Visible : Visibility.Collapsed;
        }
        finally
        {
            _syncing = false;
        }

        BuildPresetRows();
        RecalculateAll();
    }

    private bool IsHexMode => InputModeSeg.SelectedIndex == 0;

    private TextEncodingKind CurrentCharset => CharsetSeg.SelectedIndex switch
    {
        0 => TextEncodingKind.Ascii,
        2 => TextEncodingKind.Gbk,
        _ => TextEncodingKind.Utf8,
    };

    private static int WidthToIndex(int width) => width switch
    {
        8 => 0,
        32 => 2,
        _ => 1,
    };

    private static int IndexToWidth(int index) => index switch
    {
        0 => 8,
        2 => 32,
        _ => 16,
    };

    private void UpdateInputPlaceholder()
    {
        UiProps.SetPlaceholder(DataInput, IsHexMode
            ? "粘贴 HEX 字节流（兼容 0x / 逗号 / C 数组，例如 01 03 00 00 00 0A）..."
            : "输入待校验文本（例如 123456789）...");
    }

    private void BuildPresetRows()
    {
        PresetRowsHost.Children.Clear();
        _presetRows.Clear();

        var allPresets = ChecksumCalculator.AllPresets;
        for (int i = 0; i < allPresets.Count; i++)
        {
            var preset = allPresets[i];
            bool isLast = i == allPresets.Count - 1;

            var rowBorder = new Border
            {
                Padding = new Thickness(10, 6, 10, 6),
                BorderThickness = isLast ? new Thickness(0) : new Thickness(0, 0, 0, 1),
                SnapsToDevicePixels = true,
            };
            rowBorder.SetResourceReference(Border.BorderBrushProperty, "SeparatorBrush");

            var grid = new Grid();
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.25, GridUnitType.Star), MinWidth = 136 });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(0.85, GridUnitType.Star), MinWidth = 88 });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.0, GridUnitType.Star), MinWidth = 98 });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.0, GridUnitType.Star), MinWidth = 98 });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.45, GridUnitType.Star), MinWidth = 128 });

            // Col 0: 算法名称 + 分类/默认序微标
            var nameStack = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            var nameTb = new TextBlock
            {
                Text = ChecksumCalculator.GetPresetName(preset),
                FontSize = 12,
                FontWeight = FontWeights.SemiBold,
                TextTrimming = TextTrimming.CharacterEllipsis,
            };
            nameTb.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");

            var metaTb = new TextBlock
            {
                FontSize = 10.5,
                Margin = new Thickness(0, 1, 0, 0),
                TextTrimming = TextTrimming.CharacterEllipsis,
            };
            metaTb.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
            nameStack.Children.Add(nameTb);
            nameStack.Children.Add(metaTb);
            Grid.SetColumn(nameStack, 0);
            grid.Children.Add(nameStack);

            // Col 1: 校验值
            var valTb = new TextBlock
            {
                FontSize = 12,
                FontWeight = FontWeights.SemiBold,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(6, 0, 4, 0),
                TextTrimming = TextTrimming.CharacterEllipsis,
            };
            valTb.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");
            valTb.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
            Grid.SetColumn(valTb, 1);
            grid.Children.Add(valTb);

            PresetRowView? rowView = null;

            // Col 2: 大端 BE + 复制
            var beTb = CreateMonoCellText();
            var beCell = WrapCellWithCopy(beTb, "复制大端字节序", (_, _) =>
            {
                if (rowView?.Latest is { } r)
                    ToolsUiHelper.CopyAndNotify(r.BigEndianHex, $"{r.Name} (BE)", Copied);
            });
            Grid.SetColumn(beCell, 2);
            grid.Children.Add(beCell);

            // Col 3: 小端 LE + 复制
            var leTb = CreateMonoCellText();
            var leCell = WrapCellWithCopy(leTb, "复制小端字节序", (_, _) =>
            {
                if (rowView?.Latest is { } r)
                    ToolsUiHelper.CopyAndNotify(r.LittleEndianHex, $"{r.Name} (LE)", Copied);
            });
            Grid.SetColumn(leCell, 3);
            grid.Children.Add(leCell);

            // Col 4: 默认完整帧 + 复制
            var frameTb = CreateMonoCellText();
            var frameCell = WrapCellWithCopy(frameTb, "复制默认字节序完整帧", (_, _) =>
            {
                if (rowView?.Latest is { } r)
                    ToolsUiHelper.CopyAndNotify(r.DefaultFullFrame, $"{r.Name} 完整帧", Copied);
            });
            Grid.SetColumn(frameCell, 4);
            grid.Children.Add(frameCell);

            rowView = new PresetRowView
            {
                Preset = preset,
                NameTb = nameTb,
                MetaTb = metaTb,
                ValTb = valTb,
                BeTb = beTb,
                LeTb = leTb,
                FrameTb = frameTb,
            };

            rowBorder.Child = grid;
            PresetRowsHost.Children.Add(rowBorder);
            _presetRows.Add(rowView);
        }
    }

    private static TextBlock CreateMonoCellText()
    {
        var tb = new TextBlock
        {
            FontSize = 11.5,
            VerticalAlignment = VerticalAlignment.Center,
            TextTrimming = TextTrimming.CharacterEllipsis,
        };
        tb.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");
        tb.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
        return tb;
    }

    private Grid WrapCellWithCopy(TextBlock tb, string copyTip, RoutedEventHandler onCopy)
    {
        var g = new Grid { Margin = new Thickness(6, 0, 2, 0), VerticalAlignment = VerticalAlignment.Center };
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        Grid.SetColumn(tb, 0);
        g.Children.Add(tb);

        var btn = ToolsUiHelper.CreateCopyIconButton(this, copyTip, onCopy, size: 22, iconSize: 11.5);
        btn.Margin = new Thickness(3, 0, 0, 0);
        Grid.SetColumn(btn, 1);
        g.Children.Add(btn);
        return g;
    }

    private void InputModeSeg_SelectionChanged(object? sender, int index)
    {
        if (_syncing) return;

        bool isHex = index == 0;
        ToolsSettings.Instance.ChecksumInputIsHex = isHex;
        ToolsSettings.Instance.Save();

        CharsetSeg.Visibility = isHex ? Visibility.Collapsed : Visibility.Visible;
        UpdateInputPlaceholder();
        RecalculateAll();
    }

    private void CharsetSeg_SelectionChanged(object? sender, int index)
    {
        if (_syncing) return;
        ToolsSettings.Instance.ChecksumTextCharsetIndex = Math.Clamp(index, 0, 2);
        ToolsSettings.Instance.Save();
        RecalculateAll();
    }

    private void DataInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        RecalculateAll();
    }

    private void OnFillVector123456789(object sender, RoutedEventArgs e)
    {
        _syncing = true;
        try
        {
            InputModeSeg.SetSelectedIndexImmediate(1);
            CharsetSeg.SetSelectedIndexImmediate(0);
            CharsetSeg.Visibility = Visibility.Visible;
            UpdateInputPlaceholder();
            DataInput.Text = "123456789";

            ToolsSettings.Instance.ChecksumInputIsHex = false;
            ToolsSettings.Instance.ChecksumTextCharsetIndex = 0;
            ToolsSettings.Instance.Save();
        }
        finally
        {
            _syncing = false;
        }
        RecalculateAll();
    }

    private void OnFillModbusSample(object sender, RoutedEventArgs e)
    {
        _syncing = true;
        try
        {
            InputModeSeg.SetSelectedIndexImmediate(0);
            CharsetSeg.Visibility = Visibility.Collapsed;
            UpdateInputPlaceholder();
            DataInput.Text = "01 03 00 00 00 0A";

            ToolsSettings.Instance.ChecksumInputIsHex = true;
            ToolsSettings.Instance.Save();
        }
        finally
        {
            _syncing = false;
        }
        RecalculateAll();
    }

    private void OnClearInput(object sender, RoutedEventArgs e)
    {
        DataInput.Text = string.Empty;
    }

    private void RecalculateAll()
    {
        var rawText = DataInput.Text ?? string.Empty;

        if (IsHexMode)
        {
            if (!EncodingConverter.TryParseHex(rawText, out var parsed, out var err))
            {
                InputErrorText.Text = err ?? "HEX 格式无效";
                InputErrorBanner.Visibility = Visibility.Visible;
                return;
            }
            _currentBytes = parsed;
        }
        else
        {
            _currentBytes = EncodingConverter.TextToBytes(rawText, CurrentCharset);
        }

        InputErrorBanner.Visibility = Visibility.Collapsed;
        InputErrorText.Text = string.Empty;
        ByteCountText.Text = $"{_currentBytes.Length} 字节";

        var results = ChecksumCalculator.ComputeAllPresets(_currentBytes);
        for (int i = 0; i < _presetRows.Count && i < results.Count; i++)
        {
            var rv = _presetRows[i];
            var res = results[i];
            rv.Latest = res;

            string wireTag = res.BitWidth <= 8 ? "8-bit" : (res.DefaultWireIsBigEndian ? "默认大端 BE" : "默认小端 LE");
            rv.MetaTb.Text = $"{res.Category} · {wireTag}";
            rv.ValTb.Text = res.ValueHex;
            rv.ValTb.ToolTip = res.ValueHex;
            rv.BeTb.Text = res.BigEndianHex;
            rv.BeTb.ToolTip = res.BigEndianHex;
            rv.LeTb.Text = res.LittleEndianHex;
            rv.LeTb.ToolTip = res.LittleEndianHex;
            rv.FrameTb.Text = res.DefaultFullFrame;
            rv.FrameTb.ToolTip = res.DefaultFullFrame;
        }

        RecalculateCustomCrc();
    }

    private void CustomExpandSwitch_Changed(object sender, RoutedEventArgs e)
    {
        if (_syncing) return;

        bool expanded = CustomExpandSwitch.IsChecked == true;
        CustomCrcBody.Visibility = expanded ? Visibility.Visible : Visibility.Collapsed;
        ToolsSettings.Instance.CustomCrcExpanded = expanded;
        ToolsSettings.Instance.Save();

        if (expanded)
            RecalculateCustomCrc();
    }

    private void CustomPresetCombo_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_syncing) return;
        if (CustomPresetCombo.SelectedItem is not CrcPresetOption { Preset: { } preset })
            return;

        if (!ChecksumCalculator.TryGetPresetParams(preset, out var p))
            return;

        int hexDigits = p.Width / 4;
        _syncing = true;
        try
        {
            CustomWidthSeg.SetSelectedIndexImmediate(WidthToIndex(p.Width));
            PolyInput.Text = p.Polynomial.ToString($"X{hexDigits}", CultureInfo.InvariantCulture);
            InitInput.Text = p.Init.ToString($"X{hexDigits}", CultureInfo.InvariantCulture);
            XorOutInput.Text = p.XorOut.ToString($"X{hexDigits}", CultureInfo.InvariantCulture);
            ToggleSwitchBehavior.SetCheckedImmediate(RefInSwitch, p.RefIn);
            ToggleSwitchBehavior.SetCheckedImmediate(RefOutSwitch, p.RefOut);
        }
        finally
        {
            _syncing = false;
        }

        SaveCustomCrcSettings();
        RecalculateCustomCrc();
    }

    private void CustomWidthSeg_SelectionChanged(object? sender, int index)
    {
        if (_syncing) return;
        ResetPresetDropdownToManual();
        SaveCustomCrcSettings();
        RecalculateCustomCrc();
    }

    private void CustomParam_Changed(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        ResetPresetDropdownToManual();
        SaveCustomCrcSettings();
        RecalculateCustomCrc();
    }

    private void CustomRefSwitch_Changed(object sender, RoutedEventArgs e)
    {
        if (_syncing) return;
        ResetPresetDropdownToManual();
        SaveCustomCrcSettings();
        RecalculateCustomCrc();
    }

    private void ResetPresetDropdownToManual()
    {
        if (CustomPresetCombo.SelectedIndex == 0)
            return;

        _syncing = true;
        try { CustomPresetCombo.SelectedIndex = 0; }
        finally { _syncing = false; }
    }

    private void SaveCustomCrcSettings()
    {
        var cfg = ToolsSettings.Instance;
        cfg.CustomCrcWidth = IndexToWidth(CustomWidthSeg.SelectedIndex);
        cfg.CustomCrcPoly = (PolyInput.Text ?? string.Empty).Trim();
        cfg.CustomCrcInit = (InitInput.Text ?? string.Empty).Trim();
        cfg.CustomCrcXorOut = (XorOutInput.Text ?? string.Empty).Trim();
        cfg.CustomCrcRefIn = RefInSwitch.IsChecked == true;
        cfg.CustomCrcRefOut = RefOutSwitch.IsChecked == true;
        cfg.Save();
    }

    private void RecalculateCustomCrc()
    {
        int width = IndexToWidth(CustomWidthSeg.SelectedIndex);

        if (!ToolsUiHelper.TryParseHexUInt32(PolyInput.Text, out var poly))
        {
            ShowCustomError("多项式 Poly 需为合法十六进制数（如 8005 或 0x1021）");
            return;
        }
        if (!ToolsUiHelper.TryParseHexUInt32(InitInput.Text, out var init))
        {
            ShowCustomError("初始值 Init 需为合法十六进制数（如 FFFF 或 0000）");
            return;
        }
        if (!ToolsUiHelper.TryParseHexUInt32(XorOutInput.Text, out var xorOut))
        {
            ShowCustomError("结果异或 XorOut 需为合法十六进制数（如 0000 或 FFFFFFFF）");
            return;
        }

        var parameters = new CustomCrcParams(
            Width: width,
            Polynomial: poly,
            Init: init,
            RefIn: RefInSwitch.IsChecked == true,
            RefOut: RefOutSwitch.IsChecked == true,
            XorOut: xorOut);

        if (!ChecksumCalculator.TryComputeCustomCrc(_currentBytes, parameters, out var res, out var err) || res is null)
        {
            ShowCustomError(err ?? "自定义 CRC 参数超出位宽范围");
            return;
        }

        _customResult = res;
        CustomErrorBanner.Visibility = Visibility.Collapsed;
        CustomErrorText.Text = string.Empty;

        CustomValText.Text = res.ValueHex;
        CustomBeText.Text = res.BigEndianHex;
        CustomLeText.Text = res.LittleEndianHex;
        CustomFrameBeText.Text = res.FullFrameBigEndian;
        CustomFrameBeText.ToolTip = res.FullFrameBigEndian;
        CustomFrameLeText.Text = res.FullFrameLittleEndian;
        CustomFrameLeText.ToolTip = res.FullFrameLittleEndian;
    }

    private void ShowCustomError(string message)
    {
        _customResult = null;
        CustomErrorText.Text = message;
        CustomErrorBanner.Visibility = Visibility.Visible;
        CustomValText.Text = "—";
        CustomBeText.Text = "—";
        CustomLeText.Text = "—";
        CustomFrameBeText.Text = "—";
        CustomFrameLeText.Text = "—";
    }

    private void OnCopyCustomResult(object sender, RoutedEventArgs e)
    {
        if (_customResult is null || sender is not FrameworkElement { Tag: string tag })
            return;

        (string text, string label) = tag switch
        {
            "val" => (_customResult.ValueHex, "自定义 CRC 校验值"),
            "be" => (_customResult.BigEndianHex, "自定义 CRC (BE)"),
            "le" => (_customResult.LittleEndianHex, "自定义 CRC (LE)"),
            "frameBe" => (_customResult.FullFrameBigEndian, "自定义 CRC 完整帧 (BE)"),
            "frameLe" => (_customResult.FullFrameLittleEndian, "自定义 CRC 完整帧 (LE)"),
            _ => (string.Empty, string.Empty),
        };

        ToolsUiHelper.CopyAndNotify(text, label, Copied);
    }
}
