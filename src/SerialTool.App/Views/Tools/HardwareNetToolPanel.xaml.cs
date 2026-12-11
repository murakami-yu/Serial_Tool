using System.Globalization;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;
using SerialTool.App.Controls;
using SerialTool.App.Services;
using SerialTool.Core.Toolkit;

namespace SerialTool.App.Views.Tools;

/// <summary>
/// 工具 7「硬件与网络」面板：内嵌 3 子页签「RGB565」「ADC / 分压」「IP / MAC」。
/// </summary>
public partial class HardwareNetToolPanel : UserControl
{
    public event Action<string>? Copied;

    private static readonly (string Name, byte R, byte G, byte B)[] RgbPresets =
    [
        ("红", 255, 0, 0),
        ("绿", 0, 255, 0),
        ("蓝", 0, 0, 255),
        ("白", 255, 255, 255),
        ("黑", 0, 0, 0),
        ("琥珀", 255, 149, 0),
        ("青", 0, 188, 212),
        ("紫", 175, 82, 222),
    ];

    private static readonly int[] AdcResolutions = [8, 10, 12, 14, 16, 24];
    private static readonly double[] VrefPresets = [1.8, 2.5, 3.0, 3.3, 5.0];

    private enum AdcActiveDriver
    {
        None,
        RawDec,
        RawHex,
        PinV,
        PinMv,
        Vin,
    }

    private bool _isInitializing = true;
    private bool _isUpdatingRgb;
    private bool _isUpdatingAdc;
    private bool _isUpdatingIp;
    private int _displayedSubTab;
    private int _subTabAnimVersion;

    private Rgb565Result? _lastRgbResult;
    private AdcCalculationResult? _lastAdcResult;
    private AdcActiveDriver _adcLastDriver = AdcActiveDriver.None;
    private Ipv4AnalysisResult? _lastIpResult;
    private MacAddressResult? _lastMacResult;

    public HardwareNetToolPanel()
    {
        try
        {
            InitializeComponent();

            var settings = ToolsSettings.Instance;

            // 顶部 3 段子页签
            SubTabSeg.ItemsSource = new[]
            {
                new SegmentItem("RGB565"),
                new SegmentItem("ADC / 分压"),
                new SegmentItem("IP / MAC"),
            };
            var initialSub = Math.Clamp(settings.HardwareNetSubTab, 0, 2);
            SubTabSeg.SetSelectedIndexImmediate(initialSub);
            _displayedSubTab = initialSub;
            SnapSubTabImmediate(initialSub);
            SubTabSeg.SelectionChanged += (_, idx) => OnSubTabChanged(idx);

            // RGB565 预设色芯片
            BuildRgbPresetChips();

            // ADC 参数初始化
            AdcResSeg.ItemsSource = AdcResolutions.Select(static b => new SegmentItem($"{b}位")).ToArray();
            var resIdx = Array.IndexOf(AdcResolutions, settings.AdcResolutionBits);
            AdcResSeg.SetSelectedIndexImmediate(resIdx >= 0 ? resIdx : 2);
            AdcResSeg.SelectionChanged += (_, idx) => OnAdcResolutionChanged(idx);

            BuildVrefPresetChips();
            AdcVrefInput.Text = FormatCompactNumber(settings.AdcVref);
            AdcR1Input.Text = FormatCompactNumber(settings.AdcR1KOhm);
            AdcR2Input.Text = FormatCompactNumber(settings.AdcR2KOhm);
            AdcDividerSwitch.IsChecked = settings.AdcDividerEnabled;
            UpdateAdcDividerVisibility(settings.AdcDividerEnabled);

            // IP / CIDR 参数初始化
            var cidrs = new string[33];
            for (var i = 0; i <= 32; i++)
                cidrs[i] = $"/{i}";
            IpCidrCombo.ItemsSource = cidrs;
            IpCidrCombo.SelectedIndex = Math.Clamp(settings.IpCidrPrefix, 0, 32);

            IpReverseEndianSeg.ItemsSource = new[]
            {
                new SegmentItem("大端 (网络序)"),
                new SegmentItem("小端 (主机序)"),
            };
            IpReverseEndianSeg.SetSelectedIndexImmediate(0);
            IpReverseEndianSeg.SelectionChanged += (_, _) => OnIpReverseEndianChanged();
        }
        finally
        {
            _isInitializing = false;
        }

        // RGB565 初始化一个清晰可见的示例色（展示实时色块与量化对比）
        ApplyRgbResult(HardwareNetworkConverter.FromRgb888(0, 122, 255), source: null);
        // ADC 冷启动输入框留空，但立即刷新满量程码值、LSB 与分压比指标
        RefreshAdcStaticMetrics();
    }

    private void BuildRgbPresetChips()
    {
        RgbPresetHost.Children.Clear();
        var btnStyle = TryFindResource("AgySubtleButton") as Style;

        foreach (var (name, r, g, b) in RgbPresets)
        {
            var cr = r;
            var cg = g;
            var cb = b;

            var swatchBrush = new SolidColorBrush(Color.FromRgb(cr, cg, cb));
            swatchBrush.Freeze();

            var dot = new Border
            {
                Width = 11,
                Height = 11,
                CornerRadius = new CornerRadius(5.5),
                Background = swatchBrush,
                BorderThickness = new Thickness(0.75),
                Margin = new Thickness(0, 0, 5, 0),
                VerticalAlignment = VerticalAlignment.Center,
            };
            dot.SetResourceReference(Border.BorderBrushProperty, "ControlBorderBrush");

            var lbl = new TextBlock
            {
                Text = name,
                FontSize = 11,
                VerticalAlignment = VerticalAlignment.Center,
            };

            var content = new StackPanel
            {
                Orientation = Orientation.Horizontal,
                VerticalAlignment = VerticalAlignment.Center,
            };
            content.Children.Add(dot);
            content.Children.Add(lbl);

            var btn = new Button
            {
                Style = btnStyle,
                Height = 24,
                Padding = new Thickness(7, 0, 8, 0),
                Margin = new Thickness(0, 0, 5, 5),
                Content = content,
                ToolTip = $"{name} (#{cr:X2}{cg:X2}{cb:X2})",
            };
            btn.Click += (_, _) => ApplyRgbResult(HardwareNetworkConverter.FromRgb888(cr, cg, cb), source: null);
            RgbPresetHost.Children.Add(btn);
        }
    }

    private void BuildVrefPresetChips()
    {
        VrefPresetHost.Children.Clear();
        var chipStyle = TryFindResource("ChipBtnStyle") as Style;

        foreach (var v in VrefPresets)
        {
            var vVal = v;
            var btn = new Button
            {
                Content = $"{vVal:0.0} V",
                Style = chipStyle,
                ToolTip = $"设参考电压为 {vVal:0.0} V",
            };
            btn.Click += (_, _) => AdcVrefInput.Text = vVal.ToString("0.0", CultureInfo.InvariantCulture);
            VrefPresetHost.Children.Add(btn);
        }
    }

    // ---------- 子页签切换 ----------

    private (UIElement pane, TranslateTransform tr) GetSubTabSlot(int idx) => idx switch
    {
        0 => (RgbPane, RgbPaneTranslate),
        1 => (AdcPane, AdcPaneTranslate),
        _ => (NetPane, NetPaneTranslate),
    };

    private static void ClearTabAnim(UIElement el, TranslateTransform tr)
    {
        tr.BeginAnimation(TranslateTransform.XProperty, null);
        el.BeginAnimation(OpacityProperty, null);
    }

    private void SnapSubTabImmediate(int idx)
    {
        _subTabAnimVersion++;
        _displayedSubTab = idx;
        for (var i = 0; i < 3; i++)
        {
            var (pane, tr) = GetSubTabSlot(i);
            ClearTabAnim(pane, tr);
            tr.X = 0;
            pane.Opacity = 1;
            pane.IsHitTestVisible = i == idx;
            Panel.SetZIndex(pane, i == idx ? 2 : 0);
            pane.Visibility = i == idx ? Visibility.Visible : Visibility.Collapsed;
        }
        UpdateSubTabHint(idx);
    }

    private void UpdateSubTabHint(int idx)
    {
        SubTabHintText.Text = idx switch
        {
            0 => "RGB888 / RGB565 双向转换、高低字节与量化色差预览",
            1 => "8–24 位 ADC 原始码值、引脚电压与电阻分压网络双向换算",
            _ => "IPv4 / CIDR 子网与 32 位字节序互转 · MAC 多格式与标志位识别",
        };
    }

    private void OnSubTabChanged(int idx)
    {
        var clamped = Math.Clamp(idx, 0, 2);
        var prev = _displayedSubTab;

        ToolsSettings.Instance.HardwareNetSubTab = clamped;
        ToolsSettings.Instance.Save();
        UpdateSubTabHint(clamped);

        if (!IsLoaded || !IsVisible || prev == clamped || SubPaneHost.ActualWidth <= 20 || !PerformanceProfile.Instance.AnimationsEnabled)
        {
            SnapSubTabImmediate(clamped);
            return;
        }

        _displayedSubTab = clamped;
        var version = ++_subTabAnimVersion;
        var dir = clamped > prev ? 1.0 : -1.0;
        var travel = Math.Clamp(SubPaneHost.ActualWidth * 0.16, 80.0, 180.0);

        var (outPane, outTr) = GetSubTabSlot(prev);
        var (inPane, inTr) = GetSubTabSlot(clamped);

        ClearTabAnim(outPane, outTr);
        ClearTabAnim(inPane, inTr);

        for (var i = 0; i < 3; i++)
        {
            if (i != prev && i != clamped)
            {
                var (other, otherTr) = GetSubTabSlot(i);
                ClearTabAnim(other, otherTr);
                otherTr.X = 0;
                other.Opacity = 1;
                other.Visibility = Visibility.Collapsed;
                Panel.SetZIndex(other, 0);
            }
        }

        outPane.IsHitTestVisible = false;
        Panel.SetZIndex(outPane, 1);
        outPane.Visibility = Visibility.Visible;

        inPane.IsHitTestVisible = true;
        Panel.SetZIndex(inPane, 2);
        inPane.Visibility = Visibility.Visible;
        inTr.X = dir * travel;
        inPane.Opacity = 0;

        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        var animOutX = new DoubleAnimation(0, -dir * travel * 0.55, TimeSpan.FromMilliseconds(180)) { EasingFunction = ease };
        var animOutO = new DoubleAnimation(1, 0, TimeSpan.FromMilliseconds(150)) { EasingFunction = ease };
        var animInX = new DoubleAnimation(dir * travel, 0, TimeSpan.FromMilliseconds(210)) { EasingFunction = ease };
        var animInO = new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(180)) { EasingFunction = ease };

        animOutX.Completed += (_, _) =>
        {
            if (version != _subTabAnimVersion) return;
            ClearTabAnim(outPane, outTr);
            outTr.X = 0;
            outPane.Opacity = 1;
            outPane.Visibility = Visibility.Collapsed;
            Panel.SetZIndex(outPane, 0);
        };
        animInX.Completed += (_, _) =>
        {
            if (version != _subTabAnimVersion) return;
            ClearTabAnim(inPane, inTr);
            inTr.X = 0;
            inPane.Opacity = 1;
        };

        outTr.BeginAnimation(TranslateTransform.XProperty, animOutX);
        outPane.BeginAnimation(OpacityProperty, animOutO);
        inTr.BeginAnimation(TranslateTransform.XProperty, animInX);
        inPane.BeginAnimation(OpacityProperty, animInO);
    }

    // ---------- 子页签 0：RGB565 ----------

    private void RgbHexInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isUpdatingRgb || _isInitializing || !IsInitialized) return;
        if (HardwareNetworkConverter.TryParseRgb888(RgbHexInput.Text, out var res, out var err) && res is not null)
            ApplyRgbResult(res, RgbHexInput);
        else
            SetRgbError(err);
    }

    private void Rgb565HexInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isUpdatingRgb || _isInitializing || !IsInitialized) return;
        if (HardwareNetworkConverter.TryParseRgb565(Rgb565HexInput.Text, out var res, out var err) && res is not null)
            ApplyRgbResult(res, Rgb565HexInput);
        else
            SetRgbError(err);
    }

    private void Rgb565BytesInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isUpdatingRgb || _isInitializing || !IsInitialized) return;
        if (HardwareNetworkConverter.TryParseRgb565(Rgb565BytesInput.Text, out var res, out var err, littleEndianBytes: false) && res is not null)
            ApplyRgbResult(res, Rgb565BytesInput);
        else
            SetRgbError(err);
    }

    private void RgbSlider_ValueChanged(object sender, RoutedPropertyChangedEventArgs<double> e)
    {
        if (_isUpdatingRgb || _isInitializing || !IsInitialized) return;
        var r = (byte)Math.Clamp(Math.Round(RgbSliderR.Value), 0, 255);
        var g = (byte)Math.Clamp(Math.Round(RgbSliderG.Value), 0, 255);
        var b = (byte)Math.Clamp(Math.Round(RgbSliderB.Value), 0, 255);
        ApplyRgbResult(HardwareNetworkConverter.FromRgb888(r, g, b), source: sender);
    }

    private void RgbChannelBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isUpdatingRgb || _isInitializing || !IsInitialized) return;
        if (!byte.TryParse(RgbBoxR.Text?.Trim(), NumberStyles.Integer, CultureInfo.InvariantCulture, out var r)
            || !byte.TryParse(RgbBoxG.Text?.Trim(), NumberStyles.Integer, CultureInfo.InvariantCulture, out var g)
            || !byte.TryParse(RgbBoxB.Text?.Trim(), NumberStyles.Integer, CultureInfo.InvariantCulture, out var b))
        {
            SetRgbError("R / G / B 分量须为 0~255 的十进制整数");
            return;
        }
        ApplyRgbResult(HardwareNetworkConverter.FromRgb888(r, g, b), source: sender);
    }

    private void ApplyRgbResult(Rgb565Result res, object? source)
    {
        _lastRgbResult = res;
        _isUpdatingRgb = true;
        try
        {
            if (!ReferenceEquals(source, RgbHexInput))
                RgbHexInput.Text = res.InputRgb888Hex;
            if (!ReferenceEquals(source, Rgb565HexInput))
                Rgb565HexInput.Text = res.Hex565;
            if (!ReferenceEquals(source, Rgb565BytesInput))
                Rgb565BytesInput.Text = res.BigEndianBytesHex;

            if (!ReferenceEquals(source, RgbBoxR))
                RgbBoxR.Text = res.InputR.ToString(CultureInfo.InvariantCulture);
            if (!ReferenceEquals(source, RgbBoxG))
                RgbBoxG.Text = res.InputG.ToString(CultureInfo.InvariantCulture);
            if (!ReferenceEquals(source, RgbBoxB))
                RgbBoxB.Text = res.InputB.ToString(CultureInfo.InvariantCulture);

            if (!ReferenceEquals(source, RgbSliderR))
                RgbSliderR.Value = res.InputR;
            if (!ReferenceEquals(source, RgbSliderG))
                RgbSliderG.Value = res.InputG;
            if (!ReferenceEquals(source, RgbSliderB))
                RgbSliderB.Value = res.InputB;

            // 实时色块预览（实时呈现用户选定 RGB888 与 RGB565 还原色）
            var inBrush = new SolidColorBrush(Color.FromRgb(res.InputR, res.InputG, res.InputB));
            inBrush.Freeze();
            RgbInputSwatch.Background = inBrush;

            var exBrush = new SolidColorBrush(Color.FromRgb(res.ExpandedR, res.ExpandedG, res.ExpandedB));
            exBrush.Freeze();
            RgbExpandedSwatch.Background = exBrush;

            OutRgb565Hex.Text = $"{res.Hex565}  ({res.Value565})";
            OutRgb565Be.Text = res.BigEndianBytesHex;
            OutRgb565Le.Text = res.LittleEndianBytesHex;
            OutRgb565Macro.Text = res.CMacro;
            OutRgbExpandedHex.Text = $"{res.ExpandedRgb888Hex}  ({res.ExpandedR}, {res.ExpandedG}, {res.ExpandedB})";

            if (res.HasQuantizationLoss)
            {
                var dr = res.ExpandedR - res.InputR;
                var dg = res.ExpandedG - res.InputG;
                var db = res.ExpandedB - res.InputB;
                RgbQuantBadge.SetResourceReference(Border.BackgroundProperty, "WarnBgBrush");
                RgbQuantBadgeText.SetResourceReference(TextBlock.ForegroundProperty, "WarnTextBrush");
                RgbQuantBadgeText.Text = "存在 5-6-5 量化色差";
                RgbQuantDetailText.Text = $"RGB888 ({res.InputR}, {res.InputG}, {res.InputB}) 量化为 RGB565 后还原为 ({res.ExpandedR}, {res.ExpandedG}, {res.ExpandedB})，通道差值 ΔR={dr:+0;-0;0}, ΔG={dg:+0;-0;0}, ΔB={db:+0;-0;0}。";
            }
            else
            {
                RgbQuantBadge.SetResourceReference(Border.BackgroundProperty, "OkBgBrush");
                RgbQuantBadgeText.SetResourceReference(TextBlock.ForegroundProperty, "OkTextBrush");
                RgbQuantBadgeText.Text = "无量化色差";
                RgbQuantDetailText.Text = "当前颜色可由 5-6-5 位宽无损表示，还原 RGB888 与输入值完全一致。";
            }

            SetRgbError(null);
        }
        finally
        {
            _isUpdatingRgb = false;
        }
    }

    private void SetRgbError(string? error)
    {
        if (string.IsNullOrWhiteSpace(error))
        {
            RgbErrorBanner.Visibility = Visibility.Collapsed;
            RgbErrorText.Text = string.Empty;
        }
        else
        {
            RgbErrorText.Text = error;
            RgbErrorBanner.Visibility = Visibility.Visible;
        }
    }

    private void CopyRgb565Hex_Click(object sender, RoutedEventArgs e)
    {
        if (_lastRgbResult is { } r)
            CopyValue(r.Hex565, "RGB565");
    }

    private void CopyRgb565Be_Click(object sender, RoutedEventArgs e)
    {
        if (_lastRgbResult is { } r)
            CopyValue(r.BigEndianBytesHex, "RGB565 大端字节");
    }

    private void CopyRgb565Le_Click(object sender, RoutedEventArgs e)
    {
        if (_lastRgbResult is { } r)
            CopyValue(r.LittleEndianBytesHex, "RGB565 小端字节");
    }

    private void CopyRgb565Macro_Click(object sender, RoutedEventArgs e)
    {
        if (_lastRgbResult is { } r)
            CopyValue(r.CMacro, "RGB565 C 宏");
    }

    private void CopyRgbExpanded_Click(object sender, RoutedEventArgs e)
    {
        if (_lastRgbResult is { } r)
            CopyValue(r.ExpandedRgb888Hex, "还原 RGB888");
    }

    // ---------- 子页签 1：ADC / 分压 ----------

    private int SelectedAdcResolutionBits
        => AdcResolutions[Math.Clamp(AdcResSeg.SelectedIndex, 0, AdcResolutions.Length - 1)];

    private void OnAdcResolutionChanged(int idx)
    {
        if (_isInitializing || !IsInitialized) return;
        var bits = AdcResolutions[Math.Clamp(idx, 0, AdcResolutions.Length - 1)];
        ToolsSettings.Instance.AdcResolutionBits = bits;
        ToolsSettings.Instance.Save();
        RecomputeAdcFromParamsChange();
    }

    private void AdcDividerSwitch_Changed(object sender, RoutedEventArgs e)
    {
        if (_isInitializing || !IsInitialized) return;
        var enabled = AdcDividerSwitch.IsChecked == true;
        ToolsSettings.Instance.AdcDividerEnabled = enabled;
        ToolsSettings.Instance.Save();
        UpdateAdcDividerVisibility(enabled);
        if (!enabled && _adcLastDriver == AdcActiveDriver.Vin)
            _adcLastDriver = AdcActiveDriver.RawDec;
        RecomputeAdcFromParamsChange();
    }

    private void UpdateAdcDividerVisibility(bool enabled)
    {
        var vis = enabled ? Visibility.Visible : Visibility.Collapsed;
        AdcDividerInputsGrid.Visibility = vis;
        AdcDividerSummaryBadge.Visibility = vis;
        AdcVinPanel.Visibility = vis;
        AdcDividerKpiGrid.Visibility = vis;
    }

    private void AdcParamInput_Changed(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || !IsInitialized) return;
        RecomputeAdcFromParamsChange();
    }

    private bool TryReadAdcParams(out int bits, out double vref, out double? r1Ohm, out double? r2Ohm, out string? error)
    {
        bits = SelectedAdcResolutionBits;
        vref = 0;
        r1Ohm = null;
        r2Ohm = null;
        error = null;

        if (!TryParsePositiveDouble(AdcVrefInput.Text, out vref))
        {
            error = "请输入有效的参考电压 Vref（大于 0 V）";
            return false;
        }

        var dividerOn = AdcDividerSwitch.IsChecked == true;
        if (dividerOn)
        {
            if (!TryParsePositiveDouble(AdcR1Input.Text, out var r1K) || !TryParsePositiveDouble(AdcR2Input.Text, out var r2K))
            {
                error = "分压电阻 R1（上拉）与 R2（下拉）均须大于 0 kΩ";
                return false;
            }
            r1Ohm = r1K * 1000.0;
            r2Ohm = r2K * 1000.0;

            var settings = ToolsSettings.Instance;
            settings.AdcVref = vref;
            settings.AdcR1KOhm = r1K;
            settings.AdcR2KOhm = r2K;
            settings.Save();
        }
        else
        {
            ToolsSettings.Instance.AdcVref = vref;
            ToolsSettings.Instance.Save();
        }

        return true;
    }

    private void RefreshAdcStaticMetrics()
    {
        if (!TryReadAdcParams(out var bits, out var vref, out var r1Ohm, out var r2Ohm, out var paramErr))
        {
            SetAdcError(paramErr);
            return;
        }

        SetAdcError(null);
        var maxCode = (1UL << bits) - 1UL;
        var hexDigits = (bits + 3) / 4;
        var lsbMv = vref / maxCode * 1000.0;
        var lsbUv = lsbMv * 1000.0;

        UiProps.SetPlaceholder(AdcRawDecInput, $"0 ~ {maxCode}");
        UiProps.SetPlaceholder(AdcRawHexInput, $"0x{0.ToString($"X{hexDigits}", CultureInfo.InvariantCulture)} ~ 0x{maxCode.ToString($"X{hexDigits}", CultureInfo.InvariantCulture)}");
        UiProps.SetPlaceholder(AdcPinVInput, $"0 ~ {vref:F4} V");
        UiProps.SetPlaceholder(AdcPinMvInput, $"0 ~ {vref * 1000.0:F1} mV");

        KpiAdcMaxCode.Text = maxCode.ToString("N0", CultureInfo.InvariantCulture);
        KpiAdcMaxHex.Text = $"0x{maxCode.ToString($"X{hexDigits}", CultureInfo.InvariantCulture)} ({bits}-bit)";
        KpiAdcLsbMv.Text = lsbMv >= 0.01 ? $"{lsbMv:F4} mV" : $"{lsbUv:F3} µV";
        KpiAdcLsbUv.Text = $"{lsbUv:F2} µV / step";

        if (r1Ohm.HasValue && r2Ohm.HasValue)
        {
            var ratio = r2Ohm.Value / (r1Ohm.Value + r2Ohm.Value);
            var maxVin = vref / ratio;
            AdcDividerSummaryText.Text = $"分压比 {ratio:F4} · 最大 Vin {maxVin:F3} V";
            KpiAdcRatio.Text = ratio.ToString("F4", CultureInfo.InvariantCulture);
            KpiAdcAtten.Text = $"衰减倍数 {1.0 / ratio:F3}×";
            KpiAdcMaxVin.Text = $"{maxVin:F3} V";
            UiProps.SetPlaceholder(AdcVinInput, $"0 ~ {maxVin:F3} V");
        }
    }

    private void RecomputeAdcFromParamsChange()
    {
        RefreshAdcStaticMetrics();

        switch (_adcLastDriver)
        {
            case AdcActiveDriver.RawDec when !string.IsNullOrWhiteSpace(AdcRawDecInput.Text):
                ComputeAdcFromRawDec(source: null);
                break;
            case AdcActiveDriver.RawHex when !string.IsNullOrWhiteSpace(AdcRawHexInput.Text):
                ComputeAdcFromRawHex(source: null);
                break;
            case AdcActiveDriver.PinV when !string.IsNullOrWhiteSpace(AdcPinVInput.Text):
                ComputeAdcFromPinV(source: null);
                break;
            case AdcActiveDriver.PinMv when !string.IsNullOrWhiteSpace(AdcPinMvInput.Text):
                ComputeAdcFromPinMv(source: null);
                break;
            case AdcActiveDriver.Vin when AdcDividerSwitch.IsChecked == true && !string.IsNullOrWhiteSpace(AdcVinInput.Text):
                ComputeAdcFromVin(source: null);
                break;
        }
    }

    private void AdcRawDecInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isUpdatingAdc || _isInitializing || !IsInitialized) return;
        _adcLastDriver = AdcActiveDriver.RawDec;
        ComputeAdcFromRawDec(AdcRawDecInput);
    }

    private void AdcRawHexInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isUpdatingAdc || _isInitializing || !IsInitialized) return;
        _adcLastDriver = AdcActiveDriver.RawHex;
        ComputeAdcFromRawHex(AdcRawHexInput);
    }

    private void AdcPinVInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isUpdatingAdc || _isInitializing || !IsInitialized) return;
        _adcLastDriver = AdcActiveDriver.PinV;
        ComputeAdcFromPinV(AdcPinVInput);
    }

    private void AdcPinMvInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isUpdatingAdc || _isInitializing || !IsInitialized) return;
        _adcLastDriver = AdcActiveDriver.PinMv;
        ComputeAdcFromPinMv(AdcPinMvInput);
    }

    private void AdcVinInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isUpdatingAdc || _isInitializing || !IsInitialized) return;
        _adcLastDriver = AdcActiveDriver.Vin;
        ComputeAdcFromVin(AdcVinInput);
    }

    private void ComputeAdcFromRawDec(TextBox? source)
    {
        if (string.IsNullOrWhiteSpace(AdcRawDecInput.Text))
        {
            ClearAdcValuesExcept(source);
            return;
        }
        if (!TryReadAdcParams(out var bits, out var vref, out var r1Ohm, out var r2Ohm, out var err))
        {
            SetAdcError(err);
            return;
        }

        var cleaned = AdcRawDecInput.Text.Trim().Replace("_", string.Empty, StringComparison.Ordinal).Replace(",", string.Empty, StringComparison.Ordinal);
        if (!ulong.TryParse(cleaned, NumberStyles.Integer, CultureInfo.InvariantCulture, out var raw))
        {
            SetAdcError("ADC 十进制码值须为非负整数");
            return;
        }

        if (HardwareNetworkConverter.TryAdcFromRaw(bits, vref, raw, r1Ohm, r2Ohm, out var res, out err) && res is not null)
            ApplyAdcResult(res, source);
        else
            SetAdcError(err);
    }

    private void ComputeAdcFromRawHex(TextBox? source)
    {
        if (string.IsNullOrWhiteSpace(AdcRawHexInput.Text))
        {
            ClearAdcValuesExcept(source);
            return;
        }
        if (!TryReadAdcParams(out var bits, out var vref, out var r1Ohm, out var r2Ohm, out var err))
        {
            SetAdcError(err);
            return;
        }

        var cleaned = AdcRawHexInput.Text.Trim().Replace("_", string.Empty, StringComparison.Ordinal).Replace(" ", string.Empty, StringComparison.Ordinal);
        if (cleaned.StartsWith("0x", StringComparison.OrdinalIgnoreCase))
            cleaned = cleaned[2..];

        if (cleaned.Length == 0 || !ulong.TryParse(cleaned, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var raw))
        {
            SetAdcError("ADC 十六进制码值无效（示例：0x7FF 或 7FF）");
            return;
        }

        if (HardwareNetworkConverter.TryAdcFromRaw(bits, vref, raw, r1Ohm, r2Ohm, out var res, out err) && res is not null)
            ApplyAdcResult(res, source);
        else
            SetAdcError(err);
    }

    private void ComputeAdcFromPinV(TextBox? source)
    {
        if (string.IsNullOrWhiteSpace(AdcPinVInput.Text))
        {
            ClearAdcValuesExcept(source);
            return;
        }
        if (!TryReadAdcParams(out var bits, out var vref, out var r1Ohm, out var r2Ohm, out var err))
        {
            SetAdcError(err);
            return;
        }

        if (!TryParseNonNegativeDouble(AdcPinVInput.Text, out var pinV))
        {
            SetAdcError("采样引脚电压须为非负数值（单位 V）");
            return;
        }

        if (HardwareNetworkConverter.TryAdcFromPinVoltage(bits, vref, pinV, r1Ohm, r2Ohm, out var res, out err) && res is not null)
            ApplyAdcResult(res, source);
        else
            SetAdcError(err);
    }

    private void ComputeAdcFromPinMv(TextBox? source)
    {
        if (string.IsNullOrWhiteSpace(AdcPinMvInput.Text))
        {
            ClearAdcValuesExcept(source);
            return;
        }
        if (!TryReadAdcParams(out var bits, out var vref, out var r1Ohm, out var r2Ohm, out var err))
        {
            SetAdcError(err);
            return;
        }

        if (!TryParseNonNegativeDouble(AdcPinMvInput.Text, out var pinMv))
        {
            SetAdcError("采样引脚电压须为非负数值（单位 mV）");
            return;
        }

        if (HardwareNetworkConverter.TryAdcFromPinVoltage(bits, vref, pinMv / 1000.0, r1Ohm, r2Ohm, out var res, out err) && res is not null)
            ApplyAdcResult(res, source);
        else
            SetAdcError(err);
    }

    private void ComputeAdcFromVin(TextBox? source)
    {
        if (string.IsNullOrWhiteSpace(AdcVinInput.Text))
        {
            ClearAdcValuesExcept(source);
            return;
        }
        if (!TryReadAdcParams(out var bits, out var vref, out var r1Ohm, out var r2Ohm, out var err))
        {
            SetAdcError(err);
            return;
        }

        if (!r1Ohm.HasValue || !r2Ohm.HasValue)
        {
            SetAdcError("请先启用电阻分压并填写有效的 R1、R2 阻值");
            return;
        }

        if (!TryParseNonNegativeDouble(AdcVinInput.Text, out var vin))
        {
            SetAdcError("实际输入电压 Vin 须为非负数值（单位 V）");
            return;
        }

        if (HardwareNetworkConverter.TryAdcFromInputVoltage(bits, vref, vin, r1Ohm.Value, r2Ohm.Value, out var res, out err) && res is not null)
            ApplyAdcResult(res, source);
        else
            SetAdcError(err);
    }

    private void ApplyAdcResult(AdcCalculationResult res, TextBox? source)
    {
        _lastAdcResult = res;
        _isUpdatingAdc = true;
        try
        {
            if (!ReferenceEquals(source, AdcRawDecInput))
                AdcRawDecInput.Text = res.RawDec;
            if (!ReferenceEquals(source, AdcRawHexInput))
                AdcRawHexInput.Text = res.RawHex;
            if (!ReferenceEquals(source, AdcPinVInput))
                AdcPinVInput.Text = res.PinVoltageV.ToString("F4", CultureInfo.InvariantCulture);
            if (!ReferenceEquals(source, AdcPinMvInput))
                AdcPinMvInput.Text = res.PinVoltageMv.ToString("F2", CultureInfo.InvariantCulture);
            if (!ReferenceEquals(source, AdcVinInput))
                AdcVinInput.Text = res.InputVoltageV.HasValue
                    ? res.InputVoltageV.Value.ToString("F4", CultureInfo.InvariantCulture)
                    : string.Empty;

            var hexDigits = (res.ResolutionBits + 3) / 4;
            KpiAdcMaxCode.Text = res.MaxCode.ToString("N0", CultureInfo.InvariantCulture);
            KpiAdcMaxHex.Text = $"0x{res.MaxCode.ToString($"X{hexDigits}", CultureInfo.InvariantCulture)} ({res.ResolutionBits}-bit)";
            KpiAdcLsbMv.Text = res.LsbMv >= 0.01 ? $"{res.LsbMv:F4} mV" : $"{res.LsbUv:F3} µV";
            KpiAdcLsbUv.Text = $"{res.LsbUv:F2} µV / step";
            KpiAdcFullScale.Text = $"{res.FullScalePercent:F2}%";
            KpiAdcFullScaleSub.Text = $"{res.RawDec} / {res.MaxCode}";

            if (res.HasDivider && res.DividerRatio.HasValue && res.MaxInputVoltageV.HasValue)
            {
                AdcDividerSummaryText.Text = $"分压比 {res.DividerRatio.Value:F4} · 最大 Vin {res.MaxInputVoltageV.Value:F3} V";
                KpiAdcRatio.Text = res.DividerRatio.Value.ToString("F4", CultureInfo.InvariantCulture);
                KpiAdcAtten.Text = $"衰减倍数 {1.0 / res.DividerRatio.Value:F3}×";
                KpiAdcMaxVin.Text = $"{res.MaxInputVoltageV.Value:F3} V";

                if (res.DividerCurrentMa.HasValue && res.DividerCurrentUa.HasValue)
                {
                    KpiAdcCurrent.Text = res.DividerCurrentMa.Value >= 1.0
                        ? $"{res.DividerCurrentMa.Value:F3} mA"
                        : $"{res.DividerCurrentUa.Value:F2} µA";
                    KpiAdcCurrentSub.Text = $"{res.DividerCurrentMa.Value:F4} mA ({res.DividerCurrentUa.Value:F1} µA)";
                }
            }

            SetAdcError(null);
        }
        finally
        {
            _isUpdatingAdc = false;
        }
    }

    private void ClearAdcValuesExcept(TextBox? source)
    {
        _lastAdcResult = null;
        _isUpdatingAdc = true;
        try
        {
            if (!ReferenceEquals(source, AdcRawDecInput)) AdcRawDecInput.Text = string.Empty;
            if (!ReferenceEquals(source, AdcRawHexInput)) AdcRawHexInput.Text = string.Empty;
            if (!ReferenceEquals(source, AdcPinVInput)) AdcPinVInput.Text = string.Empty;
            if (!ReferenceEquals(source, AdcPinMvInput)) AdcPinMvInput.Text = string.Empty;
            if (!ReferenceEquals(source, AdcVinInput)) AdcVinInput.Text = string.Empty;
            KpiAdcFullScale.Text = "—";
            KpiAdcFullScaleSub.Text = "输入码值或电压自动计算";
            KpiAdcCurrent.Text = "—";
            KpiAdcCurrentSub.Text = "I = Vin / (R1 + R2)";
            SetAdcError(null);
        }
        finally
        {
            _isUpdatingAdc = false;
        }
    }

    private void AdcHalfScale_Click(object sender, RoutedEventArgs e)
    {
        var bits = SelectedAdcResolutionBits;
        var half = (1UL << (bits - 1));
        _adcLastDriver = AdcActiveDriver.RawDec;
        AdcRawDecInput.Text = half.ToString(CultureInfo.InvariantCulture);
    }

    private void AdcClearValues_Click(object sender, RoutedEventArgs e)
    {
        _adcLastDriver = AdcActiveDriver.None;
        ClearAdcValuesExcept(null);
    }

    private void SetAdcError(string? error)
    {
        if (string.IsNullOrWhiteSpace(error))
        {
            AdcErrorBanner.Visibility = Visibility.Collapsed;
            AdcErrorText.Text = string.Empty;
        }
        else
        {
            AdcErrorText.Text = error;
            AdcErrorBanner.Visibility = Visibility.Visible;
        }
    }

    private void CopyAdcRawDec_Click(object sender, RoutedEventArgs e) => CopyValue(AdcRawDecInput.Text, "ADC 码值 (DEC)");
    private void CopyAdcRawHex_Click(object sender, RoutedEventArgs e) => CopyValue(AdcRawHexInput.Text, "ADC 码值 (HEX)");
    private void CopyAdcPinV_Click(object sender, RoutedEventArgs e) => CopyValue(AdcPinVInput.Text, "ADC 引脚电压 (V)");
    private void CopyAdcPinMv_Click(object sender, RoutedEventArgs e) => CopyValue(AdcPinMvInput.Text, "ADC 引脚电压 (mV)");
    private void CopyAdcVin_Click(object sender, RoutedEventArgs e) => CopyValue(AdcVinInput.Text, "分压输入电压 Vin (V)");

    private void CopyAdcSummary_Click(object sender, RoutedEventArgs e)
    {
        if (_lastAdcResult is not { } r)
            return;

        var summary = r.HasDivider && r.InputVoltageV.HasValue && r.DividerCurrentUa.HasValue
            ? $"ADC {r.ResolutionBits}-bit (Vref={r.VrefV:G6}V) | Raw={r.RawDec} ({r.RawHex}) | Vpin={r.PinVoltageV:F4}V ({r.PinVoltageMv:F2}mV) | Vin={r.InputVoltageV.Value:F4}V | I={r.DividerCurrentUa.Value:F1}µA"
            : $"ADC {r.ResolutionBits}-bit (Vref={r.VrefV:G6}V) | Raw={r.RawDec} ({r.RawHex}) | Vpin={r.PinVoltageV:F4}V ({r.PinVoltageMv:F2}mV) | LSB={r.LsbMv:F4}mV";
        CopyValue(summary, "ADC 换算摘要");
    }

    // ---------- 子页签 2：IP / MAC ----------

    private int SelectedCidr => Math.Clamp(IpCidrCombo.SelectedIndex, 0, 32);

    private void IpCidrCombo_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_isInitializing || !IsInitialized) return;
        var cidr = SelectedCidr;
        ToolsSettings.Instance.IpCidrPrefix = cidr;
        ToolsSettings.Instance.Save();

        if (!string.IsNullOrWhiteSpace(IpAddrInput.Text))
            RecomputeIpFromAddress(source: null);
        else if (!string.IsNullOrWhiteSpace(IpReverseInput.Text))
            RecomputeIpFromReverse(source: null);
    }

    private void IpAddrInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isUpdatingIp || _isInitializing || !IsInitialized) return;
        RecomputeIpFromAddress(IpAddrInput);
    }

    private void IpReverseInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isUpdatingIp || _isInitializing || !IsInitialized) return;
        RecomputeIpFromReverse(IpReverseInput);
    }

    private void OnIpReverseEndianChanged()
    {
        if (_isUpdatingIp || _isInitializing || !IsInitialized) return;
        if (!string.IsNullOrWhiteSpace(IpReverseInput.Text))
            RecomputeIpFromReverse(IpReverseInput);
        else if (_lastIpResult is not null)
            ApplyIpResult(_lastIpResult, source: null);
    }

    private void RecomputeIpFromAddress(TextBox? source)
    {
        if (string.IsNullOrWhiteSpace(IpAddrInput.Text))
        {
            ClearIpOutputsExcept(source);
            return;
        }

        // 支持直接粘贴含 /CIDR 的 IP（如 192.168.1.100/24）
        var raw = IpAddrInput.Text.Trim();
        var cidr = SelectedCidr;
        var slashIdx = raw.IndexOf('/');
        if (slashIdx > 0 && int.TryParse(raw[(slashIdx + 1)..], NumberStyles.Integer, CultureInfo.InvariantCulture, out var parsedCidr) && parsedCidr is >= 0 and <= 32)
        {
            raw = raw[..slashIdx];
            cidr = parsedCidr;
            if (IpCidrCombo.SelectedIndex != cidr)
            {
                _isUpdatingIp = true;
                IpCidrCombo.SelectedIndex = cidr;
                _isUpdatingIp = false;
                ToolsSettings.Instance.IpCidrPrefix = cidr;
                ToolsSettings.Instance.Save();
            }
        }

        if (HardwareNetworkConverter.TryAnalyzeIpv4(raw, cidr, out var res, out var err) && res is not null)
            ApplyIpResult(res, source);
        else
            SetIpError(err);
    }

    private void RecomputeIpFromReverse(TextBox? source)
    {
        if (string.IsNullOrWhiteSpace(IpReverseInput.Text))
        {
            ClearIpOutputsExcept(source);
            return;
        }

        var isLittle = IpReverseEndianSeg.SelectedIndex == 1;
        if (HardwareNetworkConverter.TryIpv4FromHexOrUInt32(IpReverseInput.Text, isLittle, out var res, out var err, SelectedCidr) && res is not null)
            ApplyIpResult(res, source);
        else
            SetIpError(err);
    }

    private void ApplyIpResult(Ipv4AnalysisResult res, TextBox? source)
    {
        _lastIpResult = res;
        _isUpdatingIp = true;
        try
        {
            if (!ReferenceEquals(source, IpAddrInput))
                IpAddrInput.Text = res.IpAddress;
            if (!ReferenceEquals(source, IpReverseInput))
                IpReverseInput.Text = IpReverseEndianSeg.SelectedIndex == 1 ? res.LittleEndianHex : res.BigEndianHex;

            OutIpBeHex.Text = res.BigEndianHex;
            OutIpLeHex.Text = res.LittleEndianHex;
            OutIpU32Be.Text = $"{res.UInt32BigEndian}  ({res.UInt32BigEndianHex})";
            OutIpU32Le.Text = $"{res.UInt32LittleEndian}  ({res.UInt32LittleEndianHex})";
            OutIpMask.Text = res.SubnetMask;
            OutIpWildcard.Text = res.WildcardMask;
            OutIpNetwork.Text = $"{res.NetworkAddress}/{res.CidrPrefix}";
            OutIpBroadcast.Text = res.BroadcastAddress;
            OutIpHostRange.Text = res.CidrPrefix == 32
                ? $"{res.FirstHost} (单主机)"
                : $"{res.FirstHost} ~ {res.LastHost}";
            OutIpHostCount.Text = res.UsableHostCount.ToString("N0", CultureInfo.InvariantCulture);

            SetIpError(null);
        }
        finally
        {
            _isUpdatingIp = false;
        }
    }

    private void ClearIpOutputsExcept(TextBox? source)
    {
        _lastIpResult = null;
        _isUpdatingIp = true;
        try
        {
            if (!ReferenceEquals(source, IpAddrInput)) IpAddrInput.Text = string.Empty;
            if (!ReferenceEquals(source, IpReverseInput)) IpReverseInput.Text = string.Empty;
            OutIpBeHex.Text = string.Empty;
            OutIpLeHex.Text = string.Empty;
            OutIpU32Be.Text = string.Empty;
            OutIpU32Le.Text = string.Empty;
            OutIpMask.Text = string.Empty;
            OutIpWildcard.Text = string.Empty;
            OutIpNetwork.Text = string.Empty;
            OutIpBroadcast.Text = string.Empty;
            OutIpHostRange.Text = string.Empty;
            OutIpHostCount.Text = string.Empty;
            SetIpError(null);
        }
        finally
        {
            _isUpdatingIp = false;
        }
    }

    private void IpSample_Click(object sender, RoutedEventArgs e) => IpAddrInput.Text = "192.168.1.100";
    private void IpClear_Click(object sender, RoutedEventArgs e) => ClearIpOutputsExcept(null);

    private void SetIpError(string? error)
    {
        if (string.IsNullOrWhiteSpace(error))
        {
            IpErrorBanner.Visibility = Visibility.Collapsed;
            IpErrorText.Text = string.Empty;
        }
        else
        {
            IpErrorText.Text = error;
            IpErrorBanner.Visibility = Visibility.Visible;
        }
    }

    private void CopyIpAddr_Click(object sender, RoutedEventArgs e)
    {
        if (_lastIpResult is { } r)
            CopyValue($"{r.IpAddress}/{r.CidrPrefix}", "IPv4/CIDR");
    }

    private void CopyIpBeHex_Click(object sender, RoutedEventArgs e)
    {
        if (_lastIpResult is { } r) CopyValue(r.BigEndianHex, "IPv4 网络序大端 HEX");
    }

    private void CopyIpLeHex_Click(object sender, RoutedEventArgs e)
    {
        if (_lastIpResult is { } r) CopyValue(r.LittleEndianHex, "IPv4 主机序小端 HEX");
    }

    private void CopyIpU32Be_Click(object sender, RoutedEventArgs e)
    {
        if (_lastIpResult is { } r) CopyValue(r.UInt32BigEndian.ToString(CultureInfo.InvariantCulture), "IPv4 UInt32 (BE)");
    }

    private void CopyIpU32Le_Click(object sender, RoutedEventArgs e)
    {
        if (_lastIpResult is { } r) CopyValue(r.UInt32LittleEndian.ToString(CultureInfo.InvariantCulture), "IPv4 UInt32 (LE)");
    }

    private void CopyIpMask_Click(object sender, RoutedEventArgs e)
    {
        if (_lastIpResult is { } r) CopyValue(r.SubnetMask, "子网掩码");
    }

    private void CopyIpWildcard_Click(object sender, RoutedEventArgs e)
    {
        if (_lastIpResult is { } r) CopyValue(r.WildcardMask, "反掩码");
    }

    private void CopyIpNetwork_Click(object sender, RoutedEventArgs e)
    {
        if (_lastIpResult is { } r) CopyValue(r.NetworkAddress, "网络地址");
    }

    private void CopyIpBroadcast_Click(object sender, RoutedEventArgs e)
    {
        if (_lastIpResult is { } r) CopyValue(r.BroadcastAddress, "广播地址");
    }

    private void CopyIpHostRange_Click(object sender, RoutedEventArgs e)
    {
        if (_lastIpResult is { } r) CopyValue($"{r.FirstHost} ~ {r.LastHost}", "可用主机范围");
    }

    private void CopyIpHostCount_Click(object sender, RoutedEventArgs e)
    {
        if (_lastIpResult is { } r) CopyValue(r.UsableHostCount.ToString(CultureInfo.InvariantCulture), "可用主机数量");
    }

    // ---------- 子页签 2：MAC 地址 ----------

    private void MacInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || !IsInitialized) return;
        if (string.IsNullOrWhiteSpace(MacInput.Text))
        {
            ClearMacOutputs();
            return;
        }

        if (HardwareNetworkConverter.TryConvertMac(MacInput.Text, out var res, out var err) && res is not null)
        {
            _lastMacResult = res;
            MacErrorBanner.Visibility = Visibility.Collapsed;
            MacFlagsPanel.Visibility = Visibility.Visible;

            MacTxBadge.SetResourceReference(Border.BackgroundProperty, res.IsMulticast ? "WarnBgBrush" : "TintBgBrush");
            MacTxBadgeText.SetResourceReference(TextBlock.ForegroundProperty, res.IsMulticast ? "WarnTextBrush" : "TintTextBrush");
            MacTxBadgeText.Text = res.TransmissionTypeZh;

            MacAdminBadge.SetResourceReference(Border.BackgroundProperty, res.IsLocallyAdministered ? "FillBrush" : "OkBgBrush");
            MacAdminBadgeText.SetResourceReference(TextBlock.ForegroundProperty, res.IsLocallyAdministered ? "TextBrush" : "OkTextBrush");
            MacAdminBadgeText.Text = res.AdministrationTypeZh;

            OutMacColon.Text = res.ColonFormat;
            OutMacDash.Text = res.DashFormat;
            OutMacSpaced.Text = res.SpacedHex;
            OutMacCompact.Text = res.CompactHex;
            OutMacDot.Text = res.DotFormat;
            OutMacCArray.Text = res.CArray;
        }
        else
        {
            _lastMacResult = null;
            MacErrorText.Text = err ?? "MAC 地址格式无效";
            MacErrorBanner.Visibility = Visibility.Visible;
            MacFlagsPanel.Visibility = Visibility.Collapsed;
        }
    }

    private void ClearMacOutputs()
    {
        _lastMacResult = null;
        MacErrorBanner.Visibility = Visibility.Collapsed;
        MacFlagsPanel.Visibility = Visibility.Collapsed;
        OutMacColon.Text = string.Empty;
        OutMacDash.Text = string.Empty;
        OutMacSpaced.Text = string.Empty;
        OutMacCompact.Text = string.Empty;
        OutMacDot.Text = string.Empty;
        OutMacCArray.Text = string.Empty;
    }

    private void MacSample_Click(object sender, RoutedEventArgs e) => MacInput.Text = "AA:BB:CC:DD:EE:FF";
    private void MacClear_Click(object sender, RoutedEventArgs e) => MacInput.Text = string.Empty;

    private void CopyMacColon_Click(object sender, RoutedEventArgs e)
    {
        if (_lastMacResult is { } r) CopyValue(r.ColonFormat, "MAC 冒号格式");
    }

    private void CopyMacDash_Click(object sender, RoutedEventArgs e)
    {
        if (_lastMacResult is { } r) CopyValue(r.DashFormat, "MAC 短横线格式");
    }

    private void CopyMacSpaced_Click(object sender, RoutedEventArgs e)
    {
        if (_lastMacResult is { } r) CopyValue(r.SpacedHex, "MAC 空格 HEX");
    }

    private void CopyMacCompact_Click(object sender, RoutedEventArgs e)
    {
        if (_lastMacResult is { } r) CopyValue(r.CompactHex, "MAC 紧凑 HEX");
    }

    private void CopyMacDot_Click(object sender, RoutedEventArgs e)
    {
        if (_lastMacResult is { } r) CopyValue(r.DotFormat, "MAC 点分格式");
    }

    private void CopyMacCArray_Click(object sender, RoutedEventArgs e)
    {
        if (_lastMacResult is { } r) CopyValue(r.CArray, "MAC C 数组");
    }

    // ---------- 辅助解析与安全剪贴板 ----------

    private static bool TryParsePositiveDouble(string? text, out double value)
    {
        value = 0;
        if (string.IsNullOrWhiteSpace(text))
            return false;
        var cleaned = text.Trim().Replace(",", string.Empty, StringComparison.Ordinal).Replace("_", string.Empty, StringComparison.Ordinal);
        return double.TryParse(cleaned, NumberStyles.Float, CultureInfo.InvariantCulture, out value)
            && double.IsFinite(value)
            && value > 0;
    }

    private static bool TryParseNonNegativeDouble(string? text, out double value)
    {
        value = 0;
        if (string.IsNullOrWhiteSpace(text))
            return false;
        var cleaned = text.Trim().Replace(",", string.Empty, StringComparison.Ordinal).Replace("_", string.Empty, StringComparison.Ordinal);
        return double.TryParse(cleaned, NumberStyles.Float, CultureInfo.InvariantCulture, out value)
            && double.IsFinite(value)
            && value >= 0;
    }

    private static string FormatCompactNumber(double value)
    {
        if (Math.Abs(value - Math.Round(value)) < 1e-6)
            return Math.Round(value).ToString("0", CultureInfo.InvariantCulture);
        return value.ToString("G7", CultureInfo.InvariantCulture);
    }

    private void CopyValue(string? value, string label)
    {
        if (string.IsNullOrEmpty(value))
            return;
        if (!TrySetClipboardText(value))
            return;

        var preview = value.Length > 36 ? value[..36] + "…" : value;
        Copied?.Invoke(string.IsNullOrEmpty(label) ? preview : $"{label}：{preview}");
    }

    private static bool TrySetClipboardText(string text)
    {
        for (var attempt = 0; attempt < 4; attempt++)
        {
            try
            {
                Clipboard.SetDataObject(text, copy: true);
                return true;
            }
            catch (ExternalException)
            {
                if (attempt < 3)
                    Thread.Sleep(15);
            }
            catch
            {
                return false;
            }
        }
        return false;
    }
}
