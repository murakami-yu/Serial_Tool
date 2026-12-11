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
/// 工具 5「时间与字符」面板：内嵌子页签「时间戳 / RTC」与「ASCII 速查表」。
/// </summary>
public partial class TimeAsciiToolPanel : UserControl
{
    public event Action<string>? Copied;

    private bool _isInitializing = true;
    private bool _isUpdating;
    private int _displayedSubTab;
    private int _subTabAnimVersion;
    private TimestampSnapshot? _currentSnapshot;

    public TimeAsciiToolPanel()
    {
        try
        {
            InitializeComponent();

            var settings = ToolsSettings.Instance;

            SubTabSeg.ItemsSource = new[]
            {
                new SegmentItem("时间戳 / RTC"),
                new SegmentItem("ASCII 速查表"),
            };
            var initialSub = Math.Clamp(settings.TimeAsciiSubTab, 0, 1);
            SubTabSeg.SetSelectedIndexImmediate(initialSub);
            _displayedSubTab = initialSub;
            SnapSubTabImmediate(initialSub);
            SubTabSeg.SelectionChanged += (_, idx) => OnSubTabChanged(idx);

            BcdModeSeg.ItemsSource = new[]
            {
                new SegmentItem("6字节 BCD"),
                new SegmentItem("7字节 BCD (含星期)"),
            };
            BcdModeSeg.SetSelectedIndexImmediate(settings.RtcSevenByteMode ? 1 : 0);
            UpdateBcdModeChrome(settings.RtcSevenByteMode);
            BcdModeSeg.SelectionChanged += (_, idx) => OnBcdModeChanged(idx == 1);

            AsciiFilterSeg.ItemsSource = new[]
            {
                new SegmentItem("全部 128"),
                new SegmentItem("控制字符 33"),
                new SegmentItem("可打印 95"),
            };
            var initialFilter = Math.Clamp(settings.AsciiFilterMode, 0, 2);
            AsciiFilterSeg.SetSelectedIndexImmediate(initialFilter);
            AsciiFilterSeg.SelectionChanged += (_, idx) => OnAsciiFilterChanged(idx);

            UpdateLocalTimeZoneBadge();
            ApplyAsciiFilter();
        }
        finally
        {
            _isInitializing = false;
        }
    }

    private void UpdateLocalTimeZoneBadge()
    {
        var offset = TimeZoneInfo.Local.GetUtcOffset(DateTime.Now);
        var sign = offset < TimeSpan.Zero ? "-" : "+";
        var abs = offset.Duration();
        TzBadgeText.Text = $"本地时区 UTC{sign}{abs.Hours:D2}:{abs.Minutes:D2}";
    }

    // ---------- 子页签切换 ----------

    private (UIElement pane, TranslateTransform tr) GetSubTabSlot(int idx)
        => idx == 0 ? (TimestampPane, TimestampPaneTranslate) : (AsciiPane, AsciiPaneTranslate);

    private static void ClearTabAnim(UIElement el, TranslateTransform tr)
    {
        tr.BeginAnimation(TranslateTransform.XProperty, null);
        el.BeginAnimation(OpacityProperty, null);
    }

    private void SnapSubTabImmediate(int idx)
    {
        _subTabAnimVersion++;
        _displayedSubTab = idx;
        for (var i = 0; i < 2; i++)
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
        SubTabHintText.Text = idx == 0
            ? "Unix 时间戳 · 32/64 位 HEX · 嵌入式 BCD RTC 双向互转"
            : "标准 7-bit ASCII 码表 (0x00..0x7F)，实时多维检索与一键复制";
    }

    private void OnSubTabChanged(int idx)
    {
        var clamped = Math.Clamp(idx, 0, 1);
        var prev = _displayedSubTab;

        ToolsSettings.Instance.TimeAsciiSubTab = clamped;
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

    // ---------- 子页签 0：时间戳 / RTC ----------

    private RtcBcdLayout CurrentBcdLayout
        => ToolsSettings.Instance.RtcSevenByteMode
            ? RtcBcdLayout.SevenByteYmdDowHms
            : RtcBcdLayout.SixByteYmdHms;

    private void UpdateBcdModeChrome(bool sevenByte)
    {
        BcdFormatPillText.Text = sevenByte
            ? "7 字节：YY MM DD DOW HH MM SS (DOW 01=周一..07=周日)"
            : "6 字节：YY MM DD HH MM SS";
        UiProps.SetPlaceholder(
            BcdHexInput,
            sevenByte
                ? "输入 7 字节 BCD HEX（如 26 04 15 03 14 30 00），支持空格/逗号/0x 前缀"
                : "输入 6 字节 BCD HEX（如 26 04 15 14 30 00），支持空格/逗号/0x 前缀");
        Ds1307RefRow.Visibility = sevenByte ? Visibility.Visible : Visibility.Collapsed;
    }

    private void OnBcdModeChanged(bool sevenByte)
    {
        ToolsSettings.Instance.RtcSevenByteMode = sevenByte;
        ToolsSettings.Instance.Save();
        UpdateBcdModeChrome(sevenByte);

        if (_currentSnapshot is not null)
        {
            ApplySnapshot(_currentSnapshot, source: null);
        }
        else if (!string.IsNullOrWhiteSpace(BcdHexInput.Text))
        {
            ParseFromBcdInput();
        }
    }

    private void NowBtn_Click(object sender, RoutedEventArgs e)
    {
        UpdateLocalTimeZoneBadge();
        var snap = TimestampRtcConverter.FromNow();
        ApplySnapshot(snap, source: null);
    }

    private void ClearTsBtn_Click(object sender, RoutedEventArgs e)
    {
        _currentSnapshot = null;
        _isUpdating = true;
        try
        {
            UnixSecInput.Text = string.Empty;
            UnixMsInput.Text = string.Empty;
            LocalTimeInput.Text = string.Empty;
            UtcTimeInput.Text = string.Empty;
            IsoUtcInput.Text = string.Empty;
            IsoLocalOutput.Text = string.Empty;
            Hex32BeInput.Text = string.Empty;
            Hex32LeInput.Text = string.Empty;
            Hex64MsBeInput.Text = string.Empty;
            Hex64MsLeInput.Text = string.Empty;
            BcdHexInput.Text = string.Empty;
            BcdDs1307Output.Text = string.Empty;
            ClearBcdBreakdown();
            SetTsError(null);
            SetTsWarning(null);
        }
        finally
        {
            _isUpdating = false;
        }
    }

    private void UnixSecInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || _isUpdating || !IsInitialized) return;
        if (string.IsNullOrWhiteSpace(UnixSecInput.Text))
        {
            ClearSnapshotExcept(UnixSecInput);
            return;
        }
        if (TimestampRtcConverter.TryFromUnixSeconds(UnixSecInput.Text, out var snap, out var err) && snap is not null)
            ApplySnapshot(snap, UnixSecInput);
        else
            SetTsError(err);
    }

    private void UnixMsInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || _isUpdating || !IsInitialized) return;
        if (string.IsNullOrWhiteSpace(UnixMsInput.Text))
        {
            ClearSnapshotExcept(UnixMsInput);
            return;
        }
        if (TimestampRtcConverter.TryFromUnixMilliseconds(UnixMsInput.Text, out var snap, out var err) && snap is not null)
            ApplySnapshot(snap, UnixMsInput);
        else
            SetTsError(err);
    }

    private void LocalTimeInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || _isUpdating || !IsInitialized) return;
        if (string.IsNullOrWhiteSpace(LocalTimeInput.Text))
        {
            ClearSnapshotExcept(LocalTimeInput);
            return;
        }
        if (TimestampRtcConverter.TryFromDateTimeText(LocalTimeInput.Text, out var snap, out var err, assumeUtcWhenNoOffset: false) && snap is not null)
            ApplySnapshot(snap, LocalTimeInput);
        else
            SetTsError(err);
    }

    private void UtcTimeInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || _isUpdating || !IsInitialized) return;
        if (string.IsNullOrWhiteSpace(UtcTimeInput.Text))
        {
            ClearSnapshotExcept(UtcTimeInput);
            return;
        }
        if (TimestampRtcConverter.TryFromDateTimeText(UtcTimeInput.Text, out var snap, out var err, assumeUtcWhenNoOffset: true) && snap is not null)
            ApplySnapshot(snap, UtcTimeInput);
        else
            SetTsError(err);
    }

    private void IsoUtcInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || _isUpdating || !IsInitialized) return;
        if (string.IsNullOrWhiteSpace(IsoUtcInput.Text))
        {
            ClearSnapshotExcept(IsoUtcInput);
            return;
        }
        if (TimestampRtcConverter.TryFromDateTimeText(IsoUtcInput.Text, out var snap, out var err, assumeUtcWhenNoOffset: true) && snap is not null)
            ApplySnapshot(snap, IsoUtcInput);
        else
            SetTsError(err);
    }

    private void Hex32BeInput_TextChanged(object sender, TextChangedEventArgs e)
        => ParseFromHexInput(Hex32BeInput, TimestampHexKind.UInt32SecondsBigEndian);

    private void Hex32LeInput_TextChanged(object sender, TextChangedEventArgs e)
        => ParseFromHexInput(Hex32LeInput, TimestampHexKind.UInt32SecondsLittleEndian);

    private void Hex64MsBeInput_TextChanged(object sender, TextChangedEventArgs e)
        => ParseFromHexInput(Hex64MsBeInput, TimestampHexKind.Int64MillisecondsBigEndian);

    private void Hex64MsLeInput_TextChanged(object sender, TextChangedEventArgs e)
        => ParseFromHexInput(Hex64MsLeInput, TimestampHexKind.Int64MillisecondsLittleEndian);

    private void ParseFromHexInput(TextBox source, TimestampHexKind kind)
    {
        if (_isInitializing || _isUpdating || !IsInitialized) return;
        if (string.IsNullOrWhiteSpace(source.Text))
        {
            ClearSnapshotExcept(source);
            return;
        }
        if (TimestampRtcConverter.TryFromHexBytes(source.Text, kind, out var snap, out var err) && snap is not null)
            ApplySnapshot(snap, source);
        else
            SetTsError(err);
    }

    private void BcdHexInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || _isUpdating || !IsInitialized) return;
        ParseFromBcdInput();
    }

    private void ParseFromBcdInput()
    {
        if (string.IsNullOrWhiteSpace(BcdHexInput.Text))
        {
            ClearSnapshotExcept(BcdHexInput);
            return;
        }
        if (TimestampRtcConverter.TryFromBcdBytes(BcdHexInput.Text, CurrentBcdLayout, out var snap, out var err) && snap is not null)
            ApplySnapshot(snap, BcdHexInput);
        else
            SetTsError(err);
    }

    private void ClearSnapshotExcept(TextBox source)
    {
        _currentSnapshot = null;
        _isUpdating = true;
        try
        {
            if (!ReferenceEquals(source, UnixSecInput)) UnixSecInput.Text = string.Empty;
            if (!ReferenceEquals(source, UnixMsInput)) UnixMsInput.Text = string.Empty;
            if (!ReferenceEquals(source, LocalTimeInput)) LocalTimeInput.Text = string.Empty;
            if (!ReferenceEquals(source, UtcTimeInput)) UtcTimeInput.Text = string.Empty;
            if (!ReferenceEquals(source, IsoUtcInput)) IsoUtcInput.Text = string.Empty;
            IsoLocalOutput.Text = string.Empty;
            if (!ReferenceEquals(source, Hex32BeInput)) Hex32BeInput.Text = string.Empty;
            if (!ReferenceEquals(source, Hex32LeInput)) Hex32LeInput.Text = string.Empty;
            if (!ReferenceEquals(source, Hex64MsBeInput)) Hex64MsBeInput.Text = string.Empty;
            if (!ReferenceEquals(source, Hex64MsLeInput)) Hex64MsLeInput.Text = string.Empty;
            if (!ReferenceEquals(source, BcdHexInput)) BcdHexInput.Text = string.Empty;
            BcdDs1307Output.Text = string.Empty;
            ClearBcdBreakdown();
            SetTsError(null);
            SetTsWarning(null);
        }
        finally
        {
            _isUpdating = false;
        }
    }

    private void ApplySnapshot(TimestampSnapshot snap, TextBox? source)
    {
        _currentSnapshot = snap;
        var sevenByte = ToolsSettings.Instance.RtcSevenByteMode;

        _isUpdating = true;
        try
        {
            if (!ReferenceEquals(source, UnixSecInput))
                UnixSecInput.Text = snap.UnixSeconds.ToString(CultureInfo.InvariantCulture);
            if (!ReferenceEquals(source, UnixMsInput))
                UnixMsInput.Text = snap.UnixMilliseconds.ToString(CultureInfo.InvariantCulture);
            if (!ReferenceEquals(source, LocalTimeInput))
                LocalTimeInput.Text = snap.LocalTimeText;
            if (!ReferenceEquals(source, UtcTimeInput))
                UtcTimeInput.Text = snap.UtcTimeText;
            if (!ReferenceEquals(source, IsoUtcInput))
                IsoUtcInput.Text = snap.Iso8601Utc;

            IsoLocalOutput.Text = snap.Iso8601Local;

            if (!ReferenceEquals(source, Hex32BeInput))
                Hex32BeInput.Text = snap.Hex32SecondsBigEndian ?? string.Empty;
            if (!ReferenceEquals(source, Hex32LeInput))
                Hex32LeInput.Text = snap.Hex32SecondsLittleEndian ?? string.Empty;
            if (!ReferenceEquals(source, Hex64MsBeInput))
                Hex64MsBeInput.Text = snap.Hex64MillisecondsBigEndian;
            if (!ReferenceEquals(source, Hex64MsLeInput))
                Hex64MsLeInput.Text = snap.Hex64MillisecondsLittleEndian;

            if (!ReferenceEquals(source, BcdHexInput))
                BcdHexInput.Text = sevenByte ? (snap.Bcd7Hex ?? string.Empty) : (snap.Bcd6Hex ?? string.Empty);

            BcdDs1307Output.Text = snap.Bcd7Ds1307Hex ?? string.Empty;

            if (snap.BcdBreakdown is { } bd)
            {
                BcdYearText.Text = bd.Year.ToString("D4", CultureInfo.InvariantCulture);
                BcdMonthText.Text = bd.Month.ToString("D2", CultureInfo.InvariantCulture);
                BcdDayText.Text = bd.Day.ToString("D2", CultureInfo.InvariantCulture);
                BcdDowText.Text = $"{bd.DayOfWeekZh} ({bd.IsoDayOfWeek})";
                BcdHourText.Text = bd.Hour.ToString("D2", CultureInfo.InvariantCulture);
                BcdMinuteText.Text = bd.Minute.ToString("D2", CultureInfo.InvariantCulture);
                BcdSecondText.Text = bd.Second.ToString("D2", CultureInfo.InvariantCulture);
            }
            else
            {
                ClearBcdBreakdown();
            }

            SetTsError(null);

            var warnings = new List<string>(3);
            if (!string.IsNullOrWhiteSpace(snap.WarningMessage))
                warnings.Add(snap.WarningMessage);
            if (!snap.IsUInt32SecondsInRange)
                warnings.Add("当前时间超出 32-bit 无符号 Unix 秒范围（1970–2106），32 位 HEX 已留空。");
            if (!snap.IsBcdRtcInRange)
                warnings.Add("当前年份超出 2 字节年份 BCD RTC 范围（2000–2099），BCD 字节流已留空。");

            SetTsWarning(warnings.Count > 0 ? string.Join(" ", warnings) : null);
        }
        finally
        {
            _isUpdating = false;
        }
    }

    private void ClearBcdBreakdown()
    {
        BcdYearText.Text = "—";
        BcdMonthText.Text = "—";
        BcdDayText.Text = "—";
        BcdDowText.Text = "—";
        BcdHourText.Text = "—";
        BcdMinuteText.Text = "—";
        BcdSecondText.Text = "—";
    }

    private void SetTsError(string? error)
    {
        if (string.IsNullOrWhiteSpace(error))
        {
            TsErrorBanner.Visibility = Visibility.Collapsed;
            TsErrorText.Text = string.Empty;
        }
        else
        {
            TsErrorText.Text = error;
            TsErrorBanner.Visibility = Visibility.Visible;
        }
    }

    private void SetTsWarning(string? warning)
    {
        if (string.IsNullOrWhiteSpace(warning))
        {
            TsWarnBanner.Visibility = Visibility.Collapsed;
            TsWarnText.Text = string.Empty;
        }
        else
        {
            TsWarnText.Text = warning;
            TsWarnBanner.Visibility = Visibility.Visible;
        }
    }

    private void CopyUnixSec_Click(object sender, RoutedEventArgs e) => CopyValue(UnixSecInput.Text, "Unix 秒");
    private void CopyUnixMs_Click(object sender, RoutedEventArgs e) => CopyValue(UnixMsInput.Text, "Unix 毫秒");
    private void CopyLocalTime_Click(object sender, RoutedEventArgs e) => CopyValue(LocalTimeInput.Text, "本地时间");
    private void CopyUtcTime_Click(object sender, RoutedEventArgs e) => CopyValue(UtcTimeInput.Text, "UTC 时间");
    private void CopyIsoUtc_Click(object sender, RoutedEventArgs e) => CopyValue(IsoUtcInput.Text, "ISO-8601 (UTC)");
    private void CopyIsoLocal_Click(object sender, RoutedEventArgs e) => CopyValue(IsoLocalOutput.Text, "ISO-8601 (本地)");
    private void CopyHex32Be_Click(object sender, RoutedEventArgs e) => CopyValue(Hex32BeInput.Text, "32-bit Unix 秒 (BE)");
    private void CopyHex32Le_Click(object sender, RoutedEventArgs e) => CopyValue(Hex32LeInput.Text, "32-bit Unix 秒 (LE)");
    private void CopyHex64MsBe_Click(object sender, RoutedEventArgs e) => CopyValue(Hex64MsBeInput.Text, "64-bit Unix 毫秒 (BE)");
    private void CopyHex64MsLe_Click(object sender, RoutedEventArgs e) => CopyValue(Hex64MsLeInput.Text, "64-bit Unix 毫秒 (LE)");
    private void CopyBcdHex_Click(object sender, RoutedEventArgs e) => CopyValue(BcdHexInput.Text, "BCD RTC 字节流");
    private void CopyDs1307_Click(object sender, RoutedEventArgs e) => CopyValue(BcdDs1307Output.Text, "DS1307 BCD 字节流");

    // ---------- 子页签 1：ASCII 速查表 ----------

    private void AsciiSearchInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || !IsInitialized) return;
        AsciiClearSearchBtn.Visibility = string.IsNullOrEmpty(AsciiSearchInput.Text)
            ? Visibility.Collapsed
            : Visibility.Visible;
        ApplyAsciiFilter();
    }

    private void AsciiClearSearchBtn_Click(object sender, RoutedEventArgs e)
    {
        AsciiSearchInput.Text = string.Empty;
        AsciiSearchInput.Focus();
    }

    private void OnAsciiFilterChanged(int modeIdx)
    {
        var clamped = Math.Clamp(modeIdx, 0, 2);
        ToolsSettings.Instance.AsciiFilterMode = clamped;
        ToolsSettings.Instance.Save();
        ApplyAsciiFilter();
    }

    private void ApplyAsciiFilter()
    {
        var mode = (AsciiFilterMode)Math.Clamp(ToolsSettings.Instance.AsciiFilterMode, 0, 2);
        var query = AsciiSearchInput.Text;
        var filtered = AsciiTableData.Filter(query, mode);

        AsciiListBox.ItemsSource = filtered;
        AsciiEmptyHint.Visibility = filtered.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        AsciiCountText.Text = string.IsNullOrEmpty(query)
            ? $"共 {filtered.Count} 项"
            : $"匹配 {filtered.Count} 项";
    }

    private void AsciiCopyHex_Click(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: AsciiEntry entry })
            CopyValue(entry.Hex, $"ASCII {entry.Symbol} HEX");
    }

    private void AsciiCopyEscape_Click(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: AsciiEntry entry })
            CopyValue(entry.CEscape, $"ASCII {entry.Symbol} 转义");
    }

    // ---------- 安全剪贴板复制 ----------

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
