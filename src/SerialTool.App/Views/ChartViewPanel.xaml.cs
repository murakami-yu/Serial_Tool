using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using SerialTool.App.Controls;
using SerialTool.App.Services;
using SerialTool.App.ViewModels;
using SerialTool.Core.Framing;

namespace SerialTool.App.Views;

/// <summary>图表主视图面板（嵌于单窗 MainWindow 内部原位切换，匹配 v32 设计系统）：
/// 时序图（物理 UART 边沿记录 + 手动解码波特率 + 统一 HEX/文本 + 波形字节标注与 FE 标红 + 点击定位）
/// + 字段曲线（多通道实时曲线 + 自定义配色浮层 + 主题实时联动）。</summary>
public partial class ChartViewPanel : UserControl, IDisposable
{
    private const double RxHigh = 1.6, RxLow = 1.0;
    private const double TxHigh = 0.2, TxLow = -0.4;
    private const double WaveYMin = -0.9, WaveYMax = 2.35;
    private const double FollowWindowSec = 0.1;         // 时序图跟随窗口：100 ms
    private const double FieldFollowWindowSec = 60.0;   // 字段曲线跟随窗口：60 s
    private const int WaveThrottleMs = 100;             // 时序图渲染节流：最高 10 Hz
    private const int MaxVisibleAnnotatedBytes = 120;
    private const int MaxVisibleFeRects = 200;
    private const int MaxResultChipCount = 160;

    private static readonly ScottPlot.Color PlotTransparent = ScottPlot.Color.FromARGB(0);

    private readonly MainViewModel _vm;
    private readonly DispatcherTimer _keepAlive;
    private readonly DispatcherTimer _waveThrottle;

    private Window? _hostWindow;
    private bool _disposed;
    private bool _syncingFmt;
    private bool _themeRefreshPending;
    private bool _waveInteractPending;
    private bool _fieldInteractPending;
    private bool _waveDirty;
    private long _lastWaveRenderTick;
    private long _helpClosedTick;
    private Point? _waveDragStart;
    private Point? _fieldDragStart;

    // 时序图缓存快照与图元引用
    private ScottPlot.Plottables.Scatter? _waveRx;
    private ScottPlot.Plottables.Scatter? _waveTx;
    private readonly List<ScottPlot.IPlottable> _waveAnnotations = new();
    private List<WaveEdge> _lastRxEdges = new();
    private List<WaveEdge> _lastTxEdges = new();
    private List<DecodedByte> _lastRxDec = new();
    private List<DecodedByte> _lastTxDec = new();
    private int _lastDecodeBaud = 115200;

    // 解析结果条缓存签名：避免 1Hz 保底刷新反复重建 300+ 按钮控件与重置横向滚动
    private (int rxCnt, int txCnt, double rxLast, double txLast, int baud, bool hex) _lastResSig = (-1, -1, -1, -1, -1, true);
    private DispatcherTimer? _flashTimer;

    // 字段曲线图元引用
    private readonly List<ScottPlot.Plottables.Scatter> _fieldScatters = new();

    public ChartViewPanel(MainViewModel vm)
    {
        InitializeComponent();
        _vm = vm;
        DataContext = vm;

        // 顶部图表分页器（时序图 / 字段曲线）
        ChartTabSeg.ItemsSource = new[]
        {
            new SegmentItem("时序图"),
            new SegmentItem("字段曲线"),
        };
        ChartTabSeg.SelectedIndex = 0;
        ChartTabSeg.SelectionChanged += (_, idx) => OnChartTabChanged(idx);

        // 底部解析结果 HEX / 文本 统一滑动切换器
        WresFmtSeg.ItemsSource = new[]
        {
            new SegmentItem("HEX"),
            new SegmentItem("文本"),
        };
        _syncingFmt = true;
        WresFmtSeg.SelectedIndex = _vm.WaveHexMode ? 0 : 1;
        _syncingFmt = false;
        WresFmtSeg.SelectionChanged += (_, idx) =>
        {
            if (_syncingFmt) return;
            _vm.WaveHexMode = idx == 0;
        };

        WaveBaudBox.BaudCommitted += (_, _) =>
        {
            _lastWaveRenderTick = 0;
            FlashWaveResultsBox();
        };

        InitWavePlot();
        InitFieldPlot();

        // 100ms（10Hz）时序图渲染节流定时器：高频吞吐下合并重绘，空窗后自动停止
        _waveThrottle = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(WaveThrottleMs),
        };
        _waveThrottle.Tick += (_, _) =>
        {
            if (_disposed || !IsVisible || ChartTabSeg.SelectedIndex != 0)
            {
                _waveDirty = false;
                _waveThrottle.Stop();
                return;
            }
            if (_waveDirty)
            {
                _waveDirty = false;
                RenderWaveNow();
            }
            else
            {
                _waveThrottle.Stop();
            }
        };

        _vm.WaveRendered += OnWaveRendered;
        _vm.FieldPlotsRendered += OnFieldPlotsRendered;
        _vm.PropertyChanged += OnVmPropertyChanged;
        Appearance.Instance.PropertyChanged += OnAppearanceChanged;

        // 1Hz 空闲保底重绘（仅在视图可见时运行，防止 SkiaSharp 表面失效导致坐标轴消失）
        _keepAlive = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromSeconds(1),
        };
        _keepAlive.Tick += (_, _) =>
        {
            if (!_disposed && IsVisible)
                RefreshAll();
        };

        Loaded += OnLoaded;
        Unloaded += OnUnloaded;
        IsVisibleChanged += OnPanelIsVisibleChanged;
        SizeChanged += (_, _) =>
        {
            if (!_disposed && IsVisible)
                RefreshAllDeferred();
        };

        UpdateWaveViewActive();
    }

    private void UpdateWaveViewActive()
    {
        _vm.IsWaveViewActive = !_disposed && IsVisible && ChartTabSeg.SelectedIndex == 0;
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        if (_disposed) return;
        var win = Window.GetWindow(this);
        if (!ReferenceEquals(_hostWindow, win))
        {
            if (_hostWindow is not null)
                _hostWindow.Activated -= OnHostWindowActivated;
            _hostWindow = win;
            if (_hostWindow is not null)
                _hostWindow.Activated += OnHostWindowActivated;
        }

        UpdateWaveViewActive();
        if (IsVisible)
        {
            if (!_keepAlive.IsEnabled) _keepAlive.Start();
            RefreshAllDeferred();
        }
    }

    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        _keepAlive.Stop();
        _waveThrottle.Stop();
        _waveDirty = false;
        _vm.IsWaveViewActive = false;
        if (_hostWindow is not null)
        {
            _hostWindow.Activated -= OnHostWindowActivated;
            _hostWindow = null;
        }
    }

    private void OnHostWindowActivated(object? sender, EventArgs e)
    {
        if (!_disposed && IsVisible)
            RefreshAllDeferred();
    }

    private void OnPanelIsVisibleChanged(object sender, DependencyPropertyChangedEventArgs e)
    {
        if (_disposed) return;
        UpdateWaveViewActive();
        if (IsVisible)
        {
            if (!_keepAlive.IsEnabled) _keepAlive.Start();
            // 切换回图表页签时，在 Loaded 与 Background 双重调度刷新确保 SkiaSharp 表面稳定呈现坐标轴与曲线
            Dispatcher.BeginInvoke(new Action(RefreshAll), DispatcherPriority.Loaded);
            RefreshAllDeferred();
        }
        else
        {
            _keepAlive.Stop();
            _waveThrottle.Stop();
            _waveDirty = false;
            HelpPopup.IsOpen = false;
            CurveColorPop.Close();
        }
    }

    private void RefreshAllDeferred()
        => Dispatcher.BeginInvoke(new Action(() =>
        {
            if (!_disposed && IsVisible)
                RefreshAll();
        }), DispatcherPriority.Background);

    /// <summary>按当前快照刷新当前可见画布。</summary>
    public void RefreshAll()
    {
        if (_disposed || !IsVisible) return;
        if (ChartTabSeg.SelectedIndex == 0)
            RenderWaveNow();
        else
            OnFieldPlotsRendered(this, EventArgs.Empty);
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;

        _vm.IsWaveViewActive = false;
        _keepAlive.Stop();
        _waveThrottle.Stop();
        _waveDirty = false;
        _flashTimer?.Stop();
        HelpPopup.IsOpen = false;
        CurveColorPop.Close();

        if (_hostWindow is not null)
        {
            _hostWindow.Activated -= OnHostWindowActivated;
            _hostWindow = null;
        }

        _vm.WaveRendered -= OnWaveRendered;
        _vm.FieldPlotsRendered -= OnFieldPlotsRendered;
        _vm.PropertyChanged -= OnVmPropertyChanged;
        Appearance.Instance.PropertyChanged -= OnAppearanceChanged;
    }

    // ---------- 页签切换与上下文「使用说明」浮层 ----------

    private void OnChartTabChanged(int idx)
    {
        WavePane.Visibility = idx == 0 ? Visibility.Visible : Visibility.Collapsed;
        FieldPane.Visibility = idx == 1 ? Visibility.Visible : Visibility.Collapsed;
        if (idx != 0)
        {
            _waveThrottle.Stop();
            _waveDirty = false;
        }
        UpdateWaveViewActive();

        if (HelpPopup.IsOpen)
            PopulateHelpContent(idx);

        RefreshAllDeferred();
    }

    private void HelpBtn_Click(object sender, RoutedEventArgs e)
    {
        if (HelpPopup.IsOpen)
        {
            HelpPopup.IsOpen = false;
            return;
        }
        if (Environment.TickCount64 - _helpClosedTick < 180)
            return;

        PopulateHelpContent(ChartTabSeg.SelectedIndex);
        HelpPopup.HorizontalOffset = HelpBtn.ActualWidth - 404;
        HelpPopup.IsOpen = true;
    }

    private void HelpPopup_Opened(object? sender, EventArgs e) => UiProps.SetIsLive(HelpBtn, true);

    private void HelpPopup_Closed(object? sender, EventArgs e)
    {
        _helpClosedTick = Environment.TickCount64;
        UiProps.SetIsLive(HelpBtn, false);
    }

    private void HelpClose_Click(object sender, RoutedEventArgs e) => HelpPopup.IsOpen = false;

    private void PopulateHelpContent(int tabIndex)
    {
        var isWave = tabIndex == 0;
        HelpTitleText.Text = isWave ? "时序图 · 使用说明" : "字段曲线 · 使用说明";
        HelpTagText.Text = isWave ? "UART 波形" : "解析字段";

        (string title, string desc)[] items = isWave
            ? new[]
            {
                ("物理电平记录", "以 µs 时间轴记录 RX / TX 真实高低电平边沿；放大至逐位模式可查看起始位 S、数据位 D0~D7 与停止位 P。"),
                ("手动切换解码波特率", "支持 4800~115200 常用预设，也可在下拉列表底部直接输入自定义波特率并点「重新解析」重采样物理波形。"),
                ("帧错误高亮 (FE)", "当所选解码波特率与实际物理波形不一致时，停止位校验失败将以红色高亮标出 FE 错误字节。"),
                ("交互缩放与定位", "滚轮缩放、左键拖动平移、双击画布适应全部；点击下方解析结果中的任意字节可直接定位放大该波形。"),
            }
            : new[]
            {
                ("协议帧采样来源", "仅从主窗口「帧解析」校验通过的帧中提取物理量；请先开启帧解析并启用对应协议模板。"),
                ("灵活字段映射与一键导入", "可在配置表按模板下拉与命令 HEX 过滤，支持 1/2/4B 整数及 IEEE 754 单精度浮点（勾选「浮点」自动锁定 4B）；也可点击「从模板导入」直接同步模板载荷子字段。"),
                ("实时滚动与回看", "「跟随最新」自动锁定最近 60 秒；鼠标滚轮缩放或左键拖动平移时自动暂停跟随，双击恢复全量历史。"),
                ("命名建议", "曲线名称建议使用英文或数字简写（如 temp / humi / vbat），保证跨平台图例清晰一致。"),
            };

        HelpBodyStack.Children.Clear();
        for (var i = 0; i < items.Length; i++)
        {
            var (title, desc) = items[i];
            var row = new Grid
            {
                Margin = i == 0 ? new Thickness(0) : new Thickness(0, 9, 0, 0),
            };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            var numText = new TextBlock
            {
                Text = (i + 1).ToString(),
                FontSize = 11,
                FontWeight = FontWeights.Bold,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
            };
            numText.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");

            var numBadge = new Border
            {
                Width = 19,
                Height = 19,
                CornerRadius = new CornerRadius(9.5),
                Margin = new Thickness(0, 1, 9, 0),
                VerticalAlignment = VerticalAlignment.Top,
                Child = numText,
            };
            numBadge.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");
            Grid.SetColumn(numBadge, 0);

            var titleTb = new TextBlock
            {
                Text = title,
                FontSize = 12.5,
                FontWeight = FontWeights.SemiBold,
                TextWrapping = TextWrapping.Wrap,
            };
            titleTb.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");

            var descTb = new TextBlock
            {
                Text = desc,
                FontSize = 11.5,
                LineHeight = 18,
                Margin = new Thickness(0, 2, 0, 0),
                TextWrapping = TextWrapping.Wrap,
            };
            descTb.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");

            var textStack = new StackPanel();
            textStack.Children.Add(titleTb);
            textStack.Children.Add(descTb);
            Grid.SetColumn(textStack, 1);

            row.Children.Add(numBadge);
            row.Children.Add(textStack);
            HelpBodyStack.Children.Add(row);
        }
    }

    // ---------- 外观实时换肤联动 ----------

    private void OnAppearanceChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (_themeRefreshPending) return;
        _themeRefreshPending = true;
        Dispatcher.BeginInvoke(new Action(() =>
        {
            _themeRefreshPending = false;
            if (_disposed) return;
            ApplyPlotTheme(WavePlot, isField: false);
            ApplyPlotTheme(FieldPlotCtl, isField: true);
            if (IsVisible)
                RefreshAll();
        }), DispatcherPriority.Background);
    }

    private void OnVmPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(MainViewModel.WaveHexMode))
        {
            _syncingFmt = true;
            WresFmtSeg.SelectedIndex = _vm.WaveHexMode ? 0 : 1;
            _syncingFmt = false;
        }
        else if (e.PropertyName == nameof(MainViewModel.WaveFollow) && _vm.WaveFollow && IsVisible)
        {
            RefreshAllDeferred();
        }
    }

    private static ScottPlot.Color ToScottColor(string hex, Color fallback)
    {
        var c = Appearance.ParseColorOrDefault(hex, fallback);
        return new ScottPlot.Color(c.R, c.G, c.B, c.A);
    }

    private static void ApplyPlotTheme(ScottPlot.WPF.WpfPlot plot, bool isField)
    {
        var ap = Appearance.Instance;
        var muted = ToScottColor(ap.MutedHex, Colors.Gray);
        var text = ToScottColor(ap.TextHex, Colors.Black);
        var sep = ToScottColor(ap.SeparatorHex, Color.FromArgb(40, 128, 128, 128));
        var border = ToScottColor(ap.BorderHex, Color.FromArgb(64, 128, 128, 128));

        plot.Plot.FigureBackground.Color = PlotTransparent;
        plot.Plot.DataBackground.Color = PlotTransparent;
        plot.Plot.Axes.Color(muted);
        plot.Plot.Grid.MajorLineColor = sep.Alpha < 24 ? sep.WithAlpha(36) : sep;

        if (isField)
        {
            plot.Plot.Legend.BackgroundColor = PlotTransparent;
            plot.Plot.Legend.ShadowColor = PlotTransparent;
            plot.Plot.Legend.OutlineColor = border;
            plot.Plot.Legend.FontColor = text;
        }
    }

    // ---------- Tab 1: 时序图（UART 物理波形 + 手动波特率解码） ----------

    private void InitWavePlot()
    {
        ApplyPlotTheme(WavePlot, isField: false);
        WavePlot.Plot.Axes.Bottom.Label.Text = "Time (s)";
        WavePlot.Plot.Axes.Left.Label.Text = "RX / TX";
        WavePlot.Plot.Axes.SetLimitsY(WaveYMin, WaveYMax);
        WavePlot.Plot.Axes.Left.SetTicks(
            new[] { (RxHigh + RxLow) / 2.0, (TxHigh + TxLow) / 2.0 },
            new[] { "RX", "TX" });
        // 锁定纵轴范围：逻辑分析仪缩放/平移仅作用在时间轴，RX/TX 电平带始终清晰居中
        WavePlot.Plot.Axes.Rules.Add(
            new ScottPlot.AxisRules.LockedVertical(WavePlot.Plot.Axes.Left, WaveYMin, WaveYMax));
    }

    private static void ExpandEdgesToSquare(
        IReadOnlyList<WaveEdge> edges, double high, double low, double tailEndSec,
        out double[] outXs, out double[] outYs)
    {
        if (edges.Count == 0)
        {
            outXs = Array.Empty<double>();
            outYs = Array.Empty<double>();
            return;
        }

        var ox = new List<double>(edges.Count * 2 + 4);
        var oy = new List<double>(ox.Capacity);

        var prevLevel = high; // UART 空闲默认高电平 (1)
        ox.Add(edges[0].TimeSec);
        oy.Add(prevLevel);

        for (var i = 0; i < edges.Count; i++)
        {
            var e = edges[i];
            var lvl = e.Level > 0 ? high : low;
            if (Math.Abs(lvl - prevLevel) < 1e-6) continue;
            ox.Add(e.TimeSec);
            oy.Add(prevLevel);
            ox.Add(e.TimeSec);
            oy.Add(lvl);
            prevLevel = lvl;
        }

        var finalT = Math.Max(edges[^1].TimeSec, tailEndSec);
        if (finalT > ox[^1])
        {
            ox.Add(finalT);
            oy.Add(prevLevel);
        }

        outXs = ox.ToArray();
        outYs = oy.ToArray();
    }

    private ScottPlot.Plottables.Scatter AddWaveTrace(
        IReadOnlyList<WaveEdge> edges, double high, double low, double tailEndSec, ScottPlot.Color color)
    {
        ExpandEdgesToSquare(edges, high, low, tailEndSec, out var ox, out var oy);
        var s = WavePlot.Plot.Add.Scatter(ox, oy);
        s.LineWidth = 1.6f;
        s.MarkerSize = 0;
        s.Color = color;
        return s;
    }

    private void OnWaveRendered(object? sender, EventArgs e)
    {
        if (_disposed || !IsVisible || WavePlot is null || ChartTabSeg.SelectedIndex != 0) return;

        var now = Environment.TickCount64;
        if (now - _lastWaveRenderTick >= WaveThrottleMs && !_waveThrottle.IsEnabled)
        {
            RenderWaveNow();
        }
        else
        {
            _waveDirty = true;
            if (!_waveThrottle.IsEnabled)
                _waveThrottle.Start();
        }
    }

    private void RenderWaveNow()
    {
        if (_disposed || !IsVisible || WavePlot is null) return;
        _waveDirty = false;
        _lastWaveRenderTick = Environment.TickCount64;

        var (rxEdges, txEdges, rxDec, txDec) = _vm.WaveDecodeSnapshot();
        _lastRxEdges = rxEdges;
        _lastTxEdges = txEdges;
        _lastRxDec = rxDec;
        _lastTxDec = txDec;
        _lastDecodeBaud = Math.Clamp(_vm.WaveDecodeBaud, 50, 12_000_000);

        var byteSec = 10.0 / _lastDecodeBaud;
        var rxEnd = Math.Max(
            rxEdges.Count > 0 ? rxEdges[^1].TimeSec + byteSec * 0.25 : 0.0,
            rxDec.Count > 0 ? rxDec[^1].StartSec + byteSec : 0.0);
        var txEnd = Math.Max(
            txEdges.Count > 0 ? txEdges[^1].TimeSec + byteSec * 0.25 : 0.0,
            txDec.Count > 0 ? txDec[^1].StartSec + byteSec : 0.0);

        if (_waveRx is not null) WavePlot.Plot.Remove(_waveRx);
        if (_waveTx is not null) WavePlot.Plot.Remove(_waveTx);

        var rxColor = ToScottColor(Appearance.Instance.TxHex, Color.FromRgb(0x00, 0x7A, 0xFF));
        var txColor = ToScottColor(Appearance.Instance.WarnHex, Color.FromRgb(0xE0, 0x82, 0x00));
        _waveRx = AddWaveTrace(rxEdges, RxHigh, RxLow, rxEnd, rxColor);
        _waveTx = AddWaveTrace(txEdges, TxHigh, TxLow, txEnd, txColor);

        if (_vm.WaveFollow)
        {
            var last = Math.Max(rxEnd, txEnd);
            if (last > 0)
                WavePlot.Plot.Axes.SetLimitsX(last - FollowWindowSec, last + FollowWindowSec * 0.02);
        }

        RebuildWaveAnnotations();
        RebuildWaveResultsIfNeeded();
        WavePlot.Refresh();
    }

    private void RebuildWaveAnnotations()
    {
        foreach (var p in _waveAnnotations)
            WavePlot.Plot.Remove(p);
        _waveAnnotations.Clear();

        var lim = WavePlot.Plot.Axes.GetLimits();
        var xMin = lim.Left;
        var xMax = lim.Right;
        var span = xMax - xMin;
        if (span <= 0 || double.IsNaN(span) || double.IsInfinity(span))
        {
            WaveInfoText.Text = $"解码 {_lastDecodeBaud} bps";
            return;
        }

        var plotPx = Math.Max(120.0, WavePlot.ActualWidth - 72.0);
        var bitSec = 1.0 / _lastDecodeBaud;
        var byteSec = 10.0 * bitSec;
        var bytePx = (byteSec / span) * plotPx;

        var textColor = ToScottColor(Appearance.Instance.TextHex, Colors.Black);
        var errColor = ToScottColor(Appearance.Instance.ErrHex, Colors.Red);

        AddChannelAnnotations(_lastRxDec, RxLow, RxHigh, xMin, xMax, bitSec, byteSec, bytePx, textColor, errColor);
        AddChannelAnnotations(_lastTxDec, TxLow, TxHigh, xMin, xMax, bitSec, byteSec, bytePx, textColor, errColor);

        var modeHint = bytePx >= 16.0 ? "逐位标注" : "缩略视图";
        WaveInfoText.Text = $"解码 {_lastDecodeBaud} bps · 视窗 {FormatSpanSec(span)} · {modeHint}";
    }

    private void AddChannelAnnotations(
        IReadOnlyList<DecodedByte> decs,
        double bandLow,
        double bandHigh,
        double xMin,
        double xMax,
        double bitSec,
        double byteSec,
        double bytePx,
        ScottPlot.Color textColor,
        ScottPlot.Color errColor)
    {
        if (decs.Count == 0) return;

        var startIdx = LowerBoundDecoded(decs, xMin - byteSec);
        var endIdx = startIdx;
        while (endIdx < decs.Count && decs[endIdx].StartSec <= xMax)
            endIdx++;

        var visCount = endIdx - startIdx;
        if (visCount <= 0) return;

        var drawText = visCount <= MaxVisibleAnnotatedBytes && bytePx >= 16.0;
        var hexMode = _vm.WaveHexMode;
        var feRectCount = 0;

        for (var i = startIdx; i < endIdx; i++)
        {
            var db = decs[i];
            if (db.FramingError && feRectCount < MaxVisibleFeRects)
            {
                var rect = WavePlot.Plot.Add.Rectangle(
                    db.StartSec,
                    db.StartSec + byteSec,
                    bandLow - 0.08,
                    bandHigh + 0.08);
                rect.FillColor = errColor.WithAlpha(38);
                rect.LineColor = errColor.WithAlpha(150);
                rect.LineWidth = 1f;
                _waveAnnotations.Add(rect);
                feRectCount++;
            }

            if (drawText)
            {
                var lblText = UartWaveDecoder.FormatByte(db.Value, hexMode, db.FramingError);
                var txt = WavePlot.Plot.Add.Text(lblText, db.StartSec + 5.0 * bitSec, bandHigh + 0.05);
                txt.LabelAlignment = ScottPlot.Alignment.LowerCenter;
                txt.LabelFontSize = 11f;
                txt.LabelBold = db.FramingError;
                txt.LabelFontColor = db.FramingError ? errColor : textColor;
                _waveAnnotations.Add(txt);
            }
        }
    }

    private static int LowerBoundDecoded(IReadOnlyList<DecodedByte> list, double timeSec)
    {
        var lo = 0;
        var hi = list.Count;
        while (lo < hi)
        {
            var mid = lo + ((hi - lo) >> 1);
            if (list[mid].StartSec < timeSec) lo = mid + 1;
            else hi = mid;
        }
        return lo;
    }

    private void RebuildWaveResultsIfNeeded()
    {
        var rxLast = _lastRxDec.Count > 0 ? _lastRxDec[^1].StartSec : -1.0;
        var txLast = _lastTxDec.Count > 0 ? _lastTxDec[^1].StartSec : -1.0;
        var sig = (_lastRxDec.Count, _lastTxDec.Count, rxLast, txLast, _lastDecodeBaud, _vm.WaveHexMode);
        if (sig == _lastResSig) return;
        _lastResSig = sig;

        var feCount = 0;
        foreach (var d in _lastRxDec) if (d.FramingError) feCount++;
        foreach (var d in _lastTxDec) if (d.FramingError) feCount++;

        WresBaudText.Text = $"{_lastDecodeBaud} bps · 8N1";
        WresStatText.Text = $"RX {_lastRxDec.Count} B · TX {_lastTxDec.Count} B";
        FeLegend.Visibility = feCount > 0 ? Visibility.Visible : Visibility.Collapsed;

        if (feCount > 0)
        {
            WresErrPill.SetResourceReference(Border.BackgroundProperty, "DangerBgBrush");
            WresErrText.SetResourceReference(TextBlock.ForegroundProperty, "DangerBrush");
            WresErrText.Text = $"{feCount} 帧错误 · 波特率可能不匹配";
        }
        else
        {
            WresErrPill.SetResourceReference(Border.BackgroundProperty, "OkBgBrush");
            WresErrText.SetResourceReference(TextBlock.ForegroundProperty, "OkBrush");
            WresErrText.Text = "0 帧错误";
        }

        PopulateByteChips(WresRxBytes, "RX", _lastRxDec);
        PopulateByteChips(WresTxBytes, "TX", _lastTxDec);
    }

    private void PopulateByteChips(StackPanel host, string ch, IReadOnlyList<DecodedByte> decs)
    {
        host.Children.Clear();
        if (decs.Count == 0)
        {
            var empty = new TextBlock
            {
                Text = "无解码数据",
                FontSize = 11.5,
                VerticalAlignment = VerticalAlignment.Center,
            };
            empty.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
            host.Children.Add(empty);
            return;
        }

        var start = Math.Max(0, decs.Count - MaxResultChipCount);
        if (start > 0)
        {
            var more = new TextBlock
            {
                Text = $"…共 {decs.Count} B",
                FontSize = 11,
                Margin = new Thickness(0, 0, 6, 0),
                VerticalAlignment = VerticalAlignment.Center,
            };
            more.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
            host.Children.Add(more);
        }

        var normalStyle = (Style)FindResource("WaveByteChipStyle");
        var feStyle = (Style)FindResource("WaveByteFeChipStyle");
        var hexMode = _vm.WaveHexMode;

        for (var i = start; i < decs.Count; i++)
        {
            var d = decs[i];
            var asciiHint = UartWaveDecoder.FormatByte(d.Value, hexMode: false, framingError: false);
            var btn = new Button
            {
                Style = d.FramingError ? feStyle : normalStyle,
                Content = UartWaveDecoder.FormatByte(d.Value, hexMode, d.FramingError),
                ToolTip = $"{ch} @ {d.StartSec * 1000.0:F3} ms · 0x{d.Value:X2} ({asciiHint})"
                        + (d.FramingError ? " · 停止位错误 (FE)" : string.Empty),
            };
            btn.Click += (_, _) => JumpToDecodedByte(d);
            host.Children.Add(btn);
        }
    }

    private void JumpToDecodedByte(DecodedByte d)
    {
        _vm.WaveFollow = false;
        WavePlot.Plot.Axes.SetLimitsX(d.StartSec - 6.0 * d.BitSec, d.StartSec + 16.0 * d.BitSec);
        RebuildWaveAnnotations();
        WavePlot.Refresh();
    }

    private void WaveRedecode_Click(object sender, RoutedEventArgs e)
    {
        _lastWaveRenderTick = 0;
        FlashWaveResultsBox();
    }

    private void FlashWaveResultsBox()
    {
        WaveResBox.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");
        _flashTimer ??= new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(260) };
        _flashTimer.Stop();
        _flashTimer.Tick -= OnFlashTimerTick;
        _flashTimer.Tick += OnFlashTimerTick;
        _flashTimer.Start();
    }

    private void OnFlashTimerTick(object? sender, EventArgs e)
    {
        _flashTimer?.Stop();
        WaveResBox.SetResourceReference(Border.BackgroundProperty, "SubCardBrush");
    }

    private void ByteStrip_PreviewMouseWheel(object sender, MouseWheelEventArgs e)
    {
        if (sender is not ScrollViewer sv || sv.ScrollableWidth <= 0) return;
        sv.ScrollToHorizontalOffset(sv.HorizontalOffset - e.Delta * 0.65);
        e.Handled = true;
    }

    // ---------- 时序图缩放 / 适应 / 交互事件 ----------

    private void WaveZoomIn_Click(object sender, RoutedEventArgs e) => ZoomWaveBy(1.0 / 1.5);

    private void WaveZoomOut_Click(object sender, RoutedEventArgs e) => ZoomWaveBy(1.5);

    private void WaveFit_Click(object sender, RoutedEventArgs e) => FitWaveAll();

    private void ZoomWaveBy(double factor)
    {
        _vm.WaveFollow = false;
        var lim = WavePlot.Plot.Axes.GetLimits();
        var span = lim.Right - lim.Left;
        if (span <= 0) span = FollowWindowSec;
        var center = (lim.Left + lim.Right) * 0.5;
        var newSpan = Math.Clamp(span * factor, 1e-5, 3600.0);
        WavePlot.Plot.Axes.SetLimitsX(center - newSpan * 0.5, center + newSpan * 0.5);
        RebuildWaveAnnotations();
        WavePlot.Refresh();
    }

    private void FitWaveAll()
    {
        _vm.WaveFollow = false;
        var byteSec = 10.0 / Math.Max(50, _lastDecodeBaud);
        var minT = double.PositiveInfinity;
        var maxT = double.NegativeInfinity;

        if (_lastRxEdges.Count > 0)
        {
            minT = Math.Min(minT, _lastRxEdges[0].TimeSec);
            maxT = Math.Max(maxT, _lastRxEdges[^1].TimeSec + byteSec);
        }
        if (_lastTxEdges.Count > 0)
        {
            minT = Math.Min(minT, _lastTxEdges[0].TimeSec);
            maxT = Math.Max(maxT, _lastTxEdges[^1].TimeSec + byteSec);
        }

        if (double.IsInfinity(minT) || double.IsInfinity(maxT))
        {
            WavePlot.Plot.Axes.SetLimitsX(0, FollowWindowSec);
        }
        else
        {
            var pad = Math.Max((maxT - minT) * 0.03, byteSec * 0.5);
            WavePlot.Plot.Axes.SetLimitsX(minT - pad, maxT + pad);
        }
        RebuildWaveAnnotations();
        WavePlot.Refresh();
    }

    private void WavePlot_PreviewMouseWheel(object sender, MouseWheelEventArgs e)
    {
        if (_vm.WaveFollow) _vm.WaveFollow = false;
        ScheduleWavePostInteraction();
    }

    private void WavePlot_PreviewMouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (e.ClickCount == 2)
        {
            e.Handled = true;
            FitWaveAll();
            return;
        }
        _waveDragStart = e.GetPosition(WavePlot);
    }

    private void WavePlot_PreviewMouseRightButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (_vm.WaveFollow) _vm.WaveFollow = false;
        ScheduleWavePostInteraction();
    }

    private void WavePlot_PreviewMouseMove(object sender, MouseEventArgs e)
    {
        if (_waveDragStart is not Point p || e.LeftButton != MouseButtonState.Pressed) return;
        var cur = e.GetPosition(WavePlot);
        if (Math.Abs(cur.X - p.X) > 3 || Math.Abs(cur.Y - p.Y) > 3)
        {
            if (_vm.WaveFollow) _vm.WaveFollow = false;
            ScheduleWavePostInteraction();
        }
    }

    private void WavePlot_PreviewMouseUp(object sender, MouseButtonEventArgs e)
    {
        _waveDragStart = null;
        ScheduleWavePostInteraction();
    }

    private void ScheduleWavePostInteraction()
    {
        if (_waveInteractPending) return;
        _waveInteractPending = true;
        Dispatcher.BeginInvoke(new Action(() =>
        {
            _waveInteractPending = false;
            if (_disposed || !IsVisible) return;
            RebuildWaveAnnotations();
            WavePlot.Refresh();
        }), DispatcherPriority.Background);
    }

    // ---------- Tab 2: 字段曲线（多通道物理量曲线） ----------

    private void InitFieldPlot()
    {
        ApplyPlotTheme(FieldPlotCtl, isField: true);
        FieldPlotCtl.Plot.Axes.Bottom.Label.Text = "Time (s)";
    }

    private void OnFieldPlotsRendered(object? sender, EventArgs e)
    {
        if (_disposed || !IsVisible || FieldPlotCtl is null || ChartTabSeg.SelectedIndex != 1) return;

        var snap = _vm.FieldPlotSeriesSnapshot();

        foreach (var s in _fieldScatters)
            FieldPlotCtl.Plot.Remove(s);
        _fieldScatters.Clear();

        var last = double.NaN;
        for (var i = 0; i < snap.Length; i++)
        {
            var c = snap[i];
            if (!c.Enabled || c.Xs.Length == 0) continue;

            var s = FieldPlotCtl.Plot.Add.Scatter(c.Xs, c.Ys);
            s.LineWidth = 1.8f;
            s.MarkerSize = 0;
            s.Color = ToScottColor(c.ColorHex, Color.FromRgb(0x00, 0x7A, 0xFF));
            s.LegendText = string.IsNullOrEmpty(c.Unit) ? c.Name : $"{c.Name} ({c.Unit})";
            _fieldScatters.Add(s);

            if (double.IsNaN(last) || c.Xs[^1] > last)
                last = c.Xs[^1];
        }

        if (_fieldScatters.Count > 0)
            FieldPlotCtl.Plot.ShowLegend();
        else
            FieldPlotCtl.Plot.HideLegend();

        if (_vm.WaveFollow && !double.IsNaN(last))
        {
            FieldPlotCtl.Plot.Axes.SetLimitsX(last - FieldFollowWindowSec, last + 1.0);
            FieldPlotCtl.Plot.Axes.AutoScaleY();
        }

        UpdateFieldInfoText();
        FieldPlotCtl.Refresh();
    }

    private void UpdateFieldInfoText()
    {
        var lim = FieldPlotCtl.Plot.Axes.GetLimits();
        var span = lim.Right - lim.Left;
        FieldInfoText.Text = span > 0 && !double.IsNaN(span) && !double.IsInfinity(span)
            ? $"视窗 {FormatSpanSec(span)}"
            : "视窗 60 s";
    }

    private void FieldZoomIn_Click(object sender, RoutedEventArgs e) => ZoomFieldBy(1.0 / 1.5);

    private void FieldZoomOut_Click(object sender, RoutedEventArgs e) => ZoomFieldBy(1.5);

    private void FieldFit_Click(object sender, RoutedEventArgs e) => FitFieldAll();

    private void ZoomFieldBy(double factor)
    {
        _vm.WaveFollow = false;
        var lim = FieldPlotCtl.Plot.Axes.GetLimits();
        var span = lim.Right - lim.Left;
        if (span <= 0) span = FieldFollowWindowSec;
        var center = (lim.Left + lim.Right) * 0.5;
        var newSpan = Math.Clamp(span * factor, 0.2, 86400.0);
        FieldPlotCtl.Plot.Axes.SetLimitsX(center - newSpan * 0.5, center + newSpan * 0.5);
        UpdateFieldInfoText();
        FieldPlotCtl.Refresh();
    }

    private void FitFieldAll()
    {
        _vm.WaveFollow = false;
        FieldPlotCtl.Plot.Axes.AutoScale();
        UpdateFieldInfoText();
        FieldPlotCtl.Refresh();
    }

    private void FieldPlot_PreviewMouseWheel(object sender, MouseWheelEventArgs e)
    {
        if (_vm.WaveFollow) _vm.WaveFollow = false;
        ScheduleFieldPostInteraction();
    }

    private void FieldPlot_PreviewMouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (e.ClickCount == 2)
        {
            e.Handled = true;
            FitFieldAll();
            return;
        }
        _fieldDragStart = e.GetPosition(FieldPlotCtl);
    }

    private void FieldPlot_PreviewMouseRightButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (_vm.WaveFollow) _vm.WaveFollow = false;
        ScheduleFieldPostInteraction();
    }

    private void FieldPlot_PreviewMouseMove(object sender, MouseEventArgs e)
    {
        if (_fieldDragStart is not Point p || e.LeftButton != MouseButtonState.Pressed) return;
        var cur = e.GetPosition(FieldPlotCtl);
        if (Math.Abs(cur.X - p.X) > 3 || Math.Abs(cur.Y - p.Y) > 3)
        {
            if (_vm.WaveFollow) _vm.WaveFollow = false;
            ScheduleFieldPostInteraction();
        }
    }

    private void FieldPlot_PreviewMouseUp(object sender, MouseButtonEventArgs e)
    {
        _fieldDragStart = null;
        ScheduleFieldPostInteraction();
    }

    private void ScheduleFieldPostInteraction()
    {
        if (_fieldInteractPending) return;
        _fieldInteractPending = true;
        Dispatcher.BeginInvoke(new Action(() =>
        {
            _fieldInteractPending = false;
            if (_disposed || !IsVisible) return;
            UpdateFieldInfoText();
        }), DispatcherPriority.Background);
    }

    /// <summary>字段曲线顶部引导条：一键开启主窗「帧解析」。</summary>
    private void EnableParseFromChart_Click(object sender, RoutedEventArgs e) => _vm.ParseEnabled = true;

    /// <summary>清空全部曲线配置规则（需二次确认，防止误把「清配置」当「清数据」）。</summary>
    private void ClearPlotConfigs_Click(object sender, RoutedEventArgs e)
    {
        if (_vm.FieldPlots.Count == 0) return;
        var owner = Window.GetWindow(this);
        var msg = $"确定清空全部 {_vm.FieldPlots.Count} 条曲线配置规则？此操作不可撤销。";
        var res = owner is not null
            ? MessageBox.Show(owner, msg, "清空曲线配置", MessageBoxButton.OKCancel, MessageBoxImage.Warning, MessageBoxResult.Cancel)
            : MessageBox.Show(msg, "清空曲线配置", MessageBoxButton.OKCancel, MessageBoxImage.Warning, MessageBoxResult.Cancel);
        if (res == MessageBoxResult.OK)
            _vm.ClearPlotsCommand.Execute(null);
    }

    /// <summary>曲线颜色圆点点击：打开 HSV 取色浮层实时编辑曲线颜色（不清空历史点集）。</summary>
    private void CurveSwatch_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement anchor || anchor.DataContext is not FieldPlotViewModel plot)
            return;

        var idx = _vm.FieldPlots.IndexOf(plot);
        var defaultHex = FieldPlotViewModel.DefaultPalette[(idx >= 0 ? idx : 0) % FieldPlotViewModel.DefaultPalette.Length];
        var label = string.IsNullOrWhiteSpace(plot.Name) ? "曲线颜色" : $"曲线颜色 · {plot.Name}";

        CurveColorPop.Open(
            anchor,
            label,
            plot.ColorHex,
            defaultHex,
            hex => plot.ColorHex = hex);
    }

    // ---------- 时间跨度格式化 ----------

    private static string FormatSpanSec(double sec)
    {
        if (sec >= 60.0) return $"{sec / 60.0:F1} min";
        if (sec >= 1.0) return sec < 10.0 ? $"{sec:F2} s" : $"{sec:F1} s";
        var ms = sec * 1000.0;
        if (ms >= 1.0) return ms < 10.0 ? $"{ms:F2} ms" : $"{ms:F1} ms";
        return $"{sec * 1e6:F0} µs";
    }
}
