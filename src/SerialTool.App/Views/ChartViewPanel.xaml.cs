using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Globalization;
using System.IO;
using System.Numerics;
using System.Text;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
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
    private const int MaxVisibleAnnotatedBytes = 120;
    private const int MaxVisibleFeRects = 200;
    private const int MaxResultChipCount = 160;

    private sealed record WindowDurationOption(string Label, double Seconds)
    {
        public override string ToString() => Label;
    }

    private static readonly WindowDurationOption[] WaveWindowOptions =
    {
        new("20 ms", 0.02),
        new("50 ms", 0.05),
        new("100 ms", 0.1),
        new("200 ms", 0.2),
        new("500 ms", 0.5),
        new("1 s", 1.0),
        new("5 s", 5.0),
    };

    private static readonly WindowDurationOption[] FieldWindowOptions =
    {
        new("10 s", 10.0),
        new("30 s", 30.0),
        new("60 s", 60.0),
        new("2 min", 120.0),
        new("5 min", 300.0),
        new("10 min", 600.0),
    };

    private static readonly ScottPlot.Color PlotTransparent = ScottPlot.Color.FromARGB(0);

    private sealed class WaveChannelRowSlot
    {
        public required Grid Root { get; init; }
        public required TextBlock ValueTb { get; init; }
        public bool LastIsFe { get; set; }
    }

    private sealed class FieldChannelRowSlot
    {
        public required Grid Root { get; init; }
        public required Border Dot { get; init; }
        public required TextBlock NameTb { get; init; }
        public required TextBlock ValueTb { get; init; }
        public required TextBlock DeltaTb { get; init; }
    }

    private sealed class ByteChipSlot
    {
        public string Channel = "";
        public DecodedByte Byte;
        public bool HasValue;
        public bool LastFe;
        public bool LastHexMode;
    }

    private sealed class ByteChipStripPool
    {
        public required StackPanel Host { get; init; }
        public required TextBlock EmptyTb { get; init; }
        public required TextBlock MoreTb { get; init; }
        public readonly List<Button> Buttons = new(MaxResultChipCount);
    }

    private readonly MainViewModel _vm;
    private readonly DispatcherTimer _keepAlive;
    private readonly DispatcherTimer _waveThrottle;
    private readonly DispatcherTimer _fieldThrottle;

    private int _waveThrottleMs = PerformanceProfile.Instance.ChartWaveIntervalMs;
    private int _fieldThrottleMs = PerformanceProfile.Instance.ChartFieldIntervalMs;
    private int _maxWavePoints = PerformanceProfile.Instance.ChartMaxWavePoints;
    private bool _perfProfileSubscribed;

    private Window? _hostWindow;
    private bool _disposed;
    private bool _syncingFmt;
    private bool _syncingWindow;
    private bool _themeRefreshPending;
    private bool _waveInteractPending;
    private bool _fieldInteractPending;
    private bool _waveDirty;
    private bool _fieldDirty;
    private bool _waveDataDirty = true;
    private bool _fieldDataDirty = true;
    private int _displayedTabIndex;
    private int _tabAnimVersion;
    private bool _fieldPaneRenderedOnce;
    private long _lastWaveRenderTick;
    private long _lastFieldRenderTick;
    private readonly PopupToggleGuard _helpGuard;
    private Point? _waveDragStart;
    private Point? _fieldDragStart;
    private double? _waveAnchorSec;
    private double? _fieldAnchorSec;
    private (string Name, string Unit, string ColorHex, bool Enabled, double[] Xs, double[] Ys)[] _lastFieldSnap = Array.Empty<(string, string, string, bool, double[], double[])>();

    // 时序图常驻 SignalXY 图元与复用阶梯数组缓冲（零 LOH 分配）
    private ScottPlot.Plottables.SignalXY? _waveRx;
    private ScottPlot.Plottables.SignalXY? _waveTx;
    private double[] _rxStepXs = Array.Empty<double>();
    private double[] _rxStepYs = Array.Empty<double>();
    private double[] _txStepXs = Array.Empty<double>();
    private double[] _txStepYs = Array.Empty<double>();
    private (int Count, double FirstT, double LastT, double EndT) _lastRxEdgeSig;
    private (int Count, double FirstT, double LastT, double EndT) _lastTxEdgeSig;
    private readonly List<ScottPlot.IPlottable> _waveAnnotations = new();
    private List<WaveEdge> _lastRxEdges = new();
    private List<WaveEdge> _lastTxEdges = new();
    private List<DecodedByte> _lastRxDec = new();
    private List<DecodedByte> _lastTxDec = new();
    private int _lastDecodeBaud = 115200;

    // 解析结果条缓存签名与对象池：避免高频重建 320 个按钮控件与重置横向滚动
    private (int rxCnt, int txCnt, double rxLast, double txLast, int baud, bool hex) _lastResSig = (-1, -1, -1, -1, -1, true);
    private ByteChipStripPool? _rxChipPool;
    private ByteChipStripPool? _txChipPool;
    private Style? _chipNormalStyle;
    private Style? _chipFeStyle;
    private DispatcherTimer? _flashTimer;

    // 字段曲线常驻 SignalXY 图元引用
    private readonly List<ScottPlot.Plottables.SignalXY> _fieldSignals = new();

    // 十字游标读数面板与吸附圆点对象池（零 MouseMove UIElement 分配）
    private TextBlock? _waveHeaderTb;
    private WaveChannelRowSlot? _waveRxRow;
    private WaveChannelRowSlot? _waveTxRow;
    private TextBlock? _waveDeltaTb;
    private TextBlock? _waveHintTb;

    private TextBlock? _fieldHeaderTb;
    private StackPanel? _fieldRowsPanel;
    private readonly List<FieldChannelRowSlot> _fieldRowPool = new();
    private TextBlock? _fieldEmptyHintTb;
    private TextBlock? _fieldDeltaTb;
    private TextBlock? _fieldHintTb;
    private readonly List<Ellipse> _fieldSnapDotPool = new();
    private readonly Dictionary<string, SolidColorBrush> _curveBrushCache = new(StringComparer.OrdinalIgnoreCase);

    public ChartViewPanel(MainViewModel vm)
    {
        InitializeComponent();
        _helpGuard = new PopupToggleGuard(HelpPopup, this, () => HelpBtn);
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
            _waveDataDirty = true;
            _lastWaveRenderTick = 0;
            FlashWaveResultsBox();
        };

        InitWindowCombos();
        InitWavePlot();
        InitFieldPlot();
        InitWaveReadoutPool();
        InitFieldReadoutPool();
        InitByteChipPools();
        PreviewKeyDown += ChartViewPanel_PreviewKeyDown;

        // 时序图渲染节流定时器（标准 100ms / 省电 250ms）：高频吞吐下合并重绘，空窗后自动停止
        _waveThrottle = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(_waveThrottleMs),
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

        // 字段曲线渲染节流定时器（标准 66ms / 省电 200ms）：高频协议帧涌入时合并重绘，隐藏或切页时立即休眠
        _fieldThrottle = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(_fieldThrottleMs),
        };
        _fieldThrottle.Tick += (_, _) =>
        {
            if (_disposed || !IsVisible || ChartTabSeg.SelectedIndex != 1)
            {
                _fieldDirty = false;
                _fieldThrottle.Stop();
                return;
            }
            if (_fieldDirty)
            {
                _fieldDirty = false;
                RenderFieldNow();
            }
            else
            {
                _fieldThrottle.Stop();
            }
        };

        _vm.WaveRendered += OnWaveRendered;
        _vm.FieldPlotsRendered += OnFieldPlotsRendered;
        _vm.PropertyChanged += OnVmPropertyChanged;
        Appearance.Instance.PropertyChanged += OnAppearanceChanged;
        Appearance.Instance.BatchCommitted += OnAppearanceBatchCommitted;
        SubscribePerformanceProfile();

        // 首次挂载未渲染兜底检查：仅当可见且当前活动画布 RenderCount == 0 时补调一次 Refresh，随后自动停止（零空载轮询重绘）
        _keepAlive = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromSeconds(1),
        };
        _keepAlive.Tick += (_, _) =>
        {
            if (_disposed || !IsVisible)
            {
                _keepAlive.Stop();
                return;
            }
            var activePlot = ChartTabSeg.SelectedIndex == 0 ? WavePlot : FieldPlotCtl;
            if (activePlot.Plot.RenderManager.RenderCount == 0)
                activePlot.Refresh();
            else
                _keepAlive.Stop();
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
        SubscribePerformanceProfile();
        ApplyPerformanceProfile();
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
            EnsureInitialRenderGuard();
            RefreshAllDeferred();
        }
    }

    private void EnsureInitialRenderGuard()
    {
        var activePlot = ChartTabSeg.SelectedIndex == 0 ? WavePlot : FieldPlotCtl;
        if (activePlot.Plot.RenderManager.RenderCount == 0 && !_keepAlive.IsEnabled)
            _keepAlive.Start();
    }

    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        UnsubscribePerformanceProfile();
        _keepAlive.Stop();
        _waveThrottle.Stop();
        _fieldThrottle.Stop();
        _waveDirty = false;
        _fieldDirty = false;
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
            EnsureInitialRenderGuard();
    }

    private void OnPanelIsVisibleChanged(object sender, DependencyPropertyChangedEventArgs e)
    {
        if (_disposed) return;
        UpdateWaveViewActive();
        if (IsVisible)
        {
            _waveDataDirty = true;
            _fieldDataDirty = true;
            EnsureInitialRenderGuard();
            // 切换回图表页签时，在 Loaded 与 Background 双重调度刷新确保 SkiaSharp 表面稳定呈现坐标轴与曲线
            Dispatcher.BeginInvoke(new Action(RefreshAll), DispatcherPriority.Loaded);
            RefreshAllDeferred();
        }
        else
        {
            _keepAlive.Stop();
            _waveThrottle.Stop();
            _fieldThrottle.Stop();
            _waveDirty = false;
            _fieldDirty = false;
            _helpGuard.Close();
            CurveColorPop.Close();
            SnapChartTabImmediate(ChartTabSeg.SelectedIndex);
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
            RenderFieldNow();
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;

        _vm.IsWaveViewActive = false;
        _keepAlive.Stop();
        _waveThrottle.Stop();
        _fieldThrottle.Stop();
        _waveDirty = false;
        _fieldDirty = false;
        _flashTimer?.Stop();
        _helpGuard.Close();
        _helpGuard.Dispose();
        CurveColorPop.Close();
        _curveBrushCache.Clear();

        if (_hostWindow is not null)
        {
            _hostWindow.Activated -= OnHostWindowActivated;
            _hostWindow = null;
        }

        _vm.WaveRendered -= OnWaveRendered;
        _vm.FieldPlotsRendered -= OnFieldPlotsRendered;
        _vm.PropertyChanged -= OnVmPropertyChanged;
        Appearance.Instance.PropertyChanged -= OnAppearanceChanged;
        Appearance.Instance.BatchCommitted -= OnAppearanceBatchCommitted;
        UnsubscribePerformanceProfile();
    }

    private void SubscribePerformanceProfile()
    {
        if (_perfProfileSubscribed || _disposed) return;
        _perfProfileSubscribed = true;
        PerformanceProfile.Instance.Changed += OnPerformanceProfileChanged;
    }

    private void UnsubscribePerformanceProfile()
    {
        if (!_perfProfileSubscribed) return;
        _perfProfileSubscribed = false;
        PerformanceProfile.Instance.Changed -= OnPerformanceProfileChanged;
    }

    private void OnPerformanceProfileChanged(object? sender, EventArgs e) => ApplyPerformanceProfile();

    private void ApplyPerformanceProfile()
    {
        if (_disposed) return;
        if (!Dispatcher.CheckAccess())
        {
            if (!Dispatcher.HasShutdownStarted)
                Dispatcher.BeginInvoke(ApplyPerformanceProfile);
            return;
        }

        var profile = PerformanceProfile.Instance;
        var nextWaveMs = profile.ChartWaveIntervalMs;
        var nextFieldMs = profile.ChartFieldIntervalMs;
        var nextMaxWave = profile.ChartMaxWavePoints;

        if (_waveThrottleMs != nextWaveMs)
        {
            _waveThrottleMs = nextWaveMs;
            _waveThrottle.Interval = TimeSpan.FromMilliseconds(_waveThrottleMs);
        }
        if (_fieldThrottleMs != nextFieldMs)
        {
            _fieldThrottleMs = nextFieldMs;
            _fieldThrottle.Interval = TimeSpan.FromMilliseconds(_fieldThrottleMs);
        }
        if (_maxWavePoints != nextMaxWave)
        {
            _maxWavePoints = nextMaxWave;
            _lastRxEdgeSig = default;
            _lastTxEdgeSig = default;
            if (IsVisible && ChartTabSeg.SelectedIndex == 0)
            {
                _waveDataDirty = true;
                RefreshAllDeferred();
            }
            else if (!IsVisible)
            {
                if (_rxStepXs.Length > _maxWavePoints + 4)
                {
                    _rxStepXs = Array.Empty<double>();
                    _rxStepYs = Array.Empty<double>();
                }
                if (_txStepXs.Length > _maxWavePoints + 4)
                {
                    _txStepXs = Array.Empty<double>();
                    _txStepYs = Array.Empty<double>();
                }
            }
        }
    }

    // ---------- 页签切换（同款方向滑入滑出动效）与上下文「使用说明」浮层 ----------

    private void ChartPaneHost_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        var w = e.NewSize.Width;
        var h = e.NewSize.Height;
        if (w <= 1 || h <= 1) return;
        ChartPaneHost.Clip = BuildBottomRoundedClip(w, h, 13.25);
    }

    /// <summary>生成顶部直角、底部圆角的裁切几何，使滑动切换中的子页签严格贴合 CardBorder 底部 14px 圆角。</summary>
    private static StreamGeometry BuildBottomRoundedClip(double w, double h, double r)
    {
        r = Math.Min(r, Math.Min(w / 2.0, h / 2.0));
        var geo = new StreamGeometry();
        using (var ctx = geo.Open())
        {
            ctx.BeginFigure(new Point(0, 0), isFilled: true, isClosed: true);
            ctx.LineTo(new Point(w, 0), isStroked: false, isSmoothJoin: false);
            ctx.LineTo(new Point(w, h - r), isStroked: false, isSmoothJoin: false);
            ctx.ArcTo(new Point(w - r, h), new Size(r, r), 0, false, SweepDirection.Clockwise, false, false);
            ctx.LineTo(new Point(r, h), isStroked: false, isSmoothJoin: false);
            ctx.ArcTo(new Point(0, h - r), new Size(r, r), 0, false, SweepDirection.Clockwise, false, false);
        }
        geo.Freeze();
        return geo;
    }

    private (Grid pane, TranslateTransform tr) GetChartTabSlot(int idx)
        => idx == 0 ? (WavePane, WavePaneTranslate) : (FieldPane, FieldPaneTranslate);

    private static void ClearTabAnimation(UIElement el, TranslateTransform tr)
    {
        tr.BeginAnimation(TranslateTransform.XProperty, null);
        el.BeginAnimation(OpacityProperty, null);
    }

    private void SnapChartTabImmediate(int idx)
    {
        _tabAnimVersion++;
        _displayedTabIndex = idx;
        for (var i = 0; i < 2; i++)
        {
            var (pane, tr) = GetChartTabSlot(i);
            ClearTabAnimation(pane, tr);
            tr.X = 0;
            pane.Opacity = 1;
            pane.IsHitTestVisible = i == idx;
            Panel.SetZIndex(pane, i == idx ? 2 : 0);
            pane.Visibility = i == idx ? Visibility.Visible : Visibility.Collapsed;
        }
    }

    private void OnChartTabChanged(int idx)
    {
        var prevIdx = _displayedTabIndex;
        if (idx != 0)
        {
            _waveThrottle.Stop();
            _waveDirty = false;
        }
        if (idx != 1)
        {
            _fieldThrottle.Stop();
            _fieldDirty = false;
        }

        // 切换时收起悬停游标与曲线取色浮层，避免动画中途残留浮标
        CurveColorPop.Close();
        WaveVLine.Visibility = Visibility.Collapsed;
        WaveHLine.Visibility = Visibility.Collapsed;
        WaveReadoutCard.Visibility = Visibility.Collapsed;
        FieldVLine.Visibility = Visibility.Collapsed;
        FieldHLine.Visibility = Visibility.Collapsed;
        FieldReadoutCard.Visibility = Visibility.Collapsed;
        HideFieldSnapDots();

        UpdateWaveViewActive();
        EnsureInitialRenderGuard();

        if (HelpPopup.IsOpen)
            PopulateHelpContent(idx);

        if (!IsLoaded || !IsVisible || prevIdx == idx || ChartPaneHost.ActualWidth <= 20 || !PerformanceProfile.Instance.AnimationsEnabled)
        {
            SnapChartTabImmediate(idx);
            RefreshAllDeferred();
            return;
        }

        _displayedTabIndex = idx;
        var version = ++_tabAnimVersion;
        var dir = idx > prevIdx ? 1.0 : -1.0;
        var travel = Math.Clamp(ChartPaneHost.ActualWidth * 0.22, 120.0, 260.0);
        var outTravel = travel * 0.65;

        var (outPane, outTr) = GetChartTabSlot(prevIdx);
        var (inPane, inTr) = GetChartTabSlot(idx);

        var outStartX = outTr.X;
        var outStartOp = outPane.Opacity;

        var inWasVisible = inPane.Visibility == Visibility.Visible;
        var inStartX = inWasVisible ? inTr.X : dir * travel;
        var inStartOp = inWasVisible ? inPane.Opacity : 0.0;

        ClearTabAnimation(outPane, outTr);
        ClearTabAnimation(inPane, inTr);

        outPane.IsHitTestVisible = false;
        Panel.SetZIndex(outPane, 1);
        outPane.Visibility = Visibility.Visible;
        outTr.X = outStartX;
        outPane.Opacity = outStartOp;

        inPane.IsHitTestVisible = true;
        Panel.SetZIndex(inPane, 2);
        inPane.Visibility = Visibility.Visible;
        inTr.X = inStartX;
        inPane.Opacity = inStartOp;

        var needsFirstPaint = idx == 1 && !_fieldPaneRenderedOnce;

        void StartTransition()
        {
            if (_disposed || version != _tabAnimVersion) return;

            if (idx == 0)
                RenderWaveNow();
            else
            {
                _fieldPaneRenderedOnce = true;
                RenderFieldNow();
            }

            var durIn = TimeSpan.FromMilliseconds(250);
            var durOut = TimeSpan.FromMilliseconds(230);
            var easeOut = new CubicEase { EasingMode = EasingMode.EaseOut };

            var animOutX = new DoubleAnimation(outStartX, -dir * outTravel, durOut) { EasingFunction = easeOut };
            var animOutO = new DoubleAnimation(outStartOp, 0.0, TimeSpan.FromMilliseconds(190)) { EasingFunction = easeOut };

            var animInX = new DoubleAnimation(inStartX, 0.0, durIn) { EasingFunction = easeOut };
            var animInO = new DoubleAnimation(inStartOp, 1.0, TimeSpan.FromMilliseconds(200)) { EasingFunction = easeOut };

            animOutX.Completed += (_, _) =>
            {
                if (_disposed || version != _tabAnimVersion) return;
                ClearTabAnimation(outPane, outTr);
                outTr.X = 0;
                outPane.Opacity = 1;
                outPane.Visibility = Visibility.Collapsed;
                Panel.SetZIndex(outPane, 0);
            };

            animInX.Completed += (_, _) =>
            {
                if (_disposed || version != _tabAnimVersion) return;
                ClearTabAnimation(inPane, inTr);
                inTr.X = 0;
                inPane.Opacity = 1;
            };

            outTr.BeginAnimation(TranslateTransform.XProperty, animOutX);
            outPane.BeginAnimation(OpacityProperty, animOutO);
            inTr.BeginAnimation(TranslateTransform.XProperty, animInX);
            inPane.BeginAnimation(OpacityProperty, animInO);
        }

        if (needsFirstPaint)
            Dispatcher.BeginInvoke(StartTransition, DispatcherPriority.Loaded);
        else
            StartTransition();
    }

    private void HelpBtn_Click(object sender, RoutedEventArgs e)
    {
        if (!_helpGuard.TryBeginOpen(HelpBtn))
            return;

        PopulateHelpContent(ChartTabSeg.SelectedIndex);
        HelpPopup.HorizontalOffset = HelpBtn.ActualWidth - 404;
        HelpPopup.IsOpen = true;
    }

    private void HelpPopup_Opened(object? sender, EventArgs e) => UiProps.SetIsLive(HelpBtn, true);

    private void HelpPopup_Closed(object? sender, EventArgs e)
        => UiProps.SetIsLive(HelpBtn, false);

    private void HelpClose_Click(object sender, RoutedEventArgs e) => _helpGuard.Close();

    private void PopulateHelpContent(int tabIndex)
    {
        var isWave = tabIndex == 0;
        HelpTitleText.Text = isWave ? "时序图 · 使用说明" : "字段曲线 · 使用说明";
        HelpTagText.Text = isWave ? "UART 波形" : "解析字段";

        (string title, string desc)[] items = isWave
            ? new[]
            {
                ("物理电平记录", "以 µs 时间轴记录 RX / TX 真实高低电平边沿；放大至逐位模式可查看起始位 S、数据位 D0~D7 与停止位 P。"),
                ("手动切换解码波特率", "支持 4800~115200 常用预设，也可在下拉列表底部直接输入自定义波特率并点「重新解析」重采样物理波形；停止位错误以红色 FE 高亮。"),
                ("十字游标与 Δt 测量", "悬停画布实时显示时间、电平与解码字节；按住 Shift+左键点击可放置测量锚点实时计算 Δt 与等效频率（Shift+右键或 Esc 清除锚点）。"),
                ("独立视窗与 CSV / PNG 导出", "「跟随最新」与视窗宽度独立于字段曲线，滚轮缩放 / 拖动平移自动暂停跟随，支持一键导出解码字节 CSV 与高清 PNG。"),
            }
            : new[]
            {
                ("协议帧采样来源", "仅从调试视图「帧解析」校验通过的帧中提取物理量；请先开启帧解析并启用对应协议模板。"),
                ("灵活字段映射与一键导入", "可在配置表按模板下拉与命令 HEX 过滤，支持 1/2/4B 整数及 IEEE 754 单精度浮点（勾选「浮点」自动锁定 4B）；也可点「从模板导入」同步载荷子字段。"),
                ("十字游标与 Δt / Δy 测量", "悬停画布自动吸附各通道最近采样点并显示实时数值；按住 Shift+左键放置锚点可即时读取各通道差值 Δy 与时间差 Δt（Shift+右键或 Esc 清除）。"),
                ("独立跟随与 CSV / PNG 导出", "「跟随最新」与视窗时长（10 s ~ 10 min）独立于时序图，双击适应全量历史，支持一键导出时间对齐宽表 CSV 与高清 PNG。"),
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
        if (Appearance.Instance.IsBatchUpdating) return;
        SchedulePlotThemeRefresh();
    }

    private void OnAppearanceBatchCommitted() => SchedulePlotThemeRefresh();

    private void SchedulePlotThemeRefresh()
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
            if (IsVisible && ChartTabSeg.SelectedIndex == 0)
            {
                RebuildWaveAnnotations();
                RebuildWaveResultsIfNeeded();
                WavePlot.Refresh();
            }
        }
        else if (e.PropertyName == nameof(MainViewModel.WaveFollow) && _vm.WaveFollow && IsVisible && ChartTabSeg.SelectedIndex == 0)
        {
            RefreshAllDeferred();
        }
        else if (e.PropertyName == nameof(MainViewModel.FieldFollow) && _vm.FieldFollow && IsVisible && ChartTabSeg.SelectedIndex == 1)
        {
            RefreshAllDeferred();
        }
        else if (e.PropertyName == nameof(MainViewModel.WaveWindowSec))
        {
            SyncWindowComboSelection(WaveWindowCombo, WaveWindowOptions, _vm.WaveWindowSec);
        }
        else if (e.PropertyName == nameof(MainViewModel.FieldWindowSec))
        {
            SyncWindowComboSelection(FieldWindowCombo, FieldWindowOptions, _vm.FieldWindowSec);
        }
    }

    private void InitWindowCombos()
    {
        _syncingWindow = true;
        try
        {
            WaveWindowCombo.ItemsSource = WaveWindowOptions;
            FieldWindowCombo.ItemsSource = FieldWindowOptions;
            SyncWindowComboSelection(WaveWindowCombo, WaveWindowOptions, _vm.WaveWindowSec);
            SyncWindowComboSelection(FieldWindowCombo, FieldWindowOptions, _vm.FieldWindowSec);
        }
        finally
        {
            _syncingWindow = false;
        }
    }

    private void SyncWindowComboSelection(ComboBox combo, WindowDurationOption[] options, double seconds)
    {
        _syncingWindow = true;
        try
        {
            var bestIdx = 0;
            var bestDiff = double.PositiveInfinity;
            for (var i = 0; i < options.Length; i++)
            {
                var diff = Math.Abs(options[i].Seconds - seconds);
                if (diff < bestDiff) { bestDiff = diff; bestIdx = i; }
            }
            if (combo.SelectedIndex != bestIdx)
                combo.SelectedIndex = bestIdx;
        }
        finally
        {
            _syncingWindow = false;
        }
    }

    private void WaveWindowCombo_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_syncingWindow || WaveWindowCombo.SelectedItem is not WindowDurationOption opt) return;
        _vm.WaveWindowSec = opt.Seconds;
        if (!_vm.WaveFollow)
        {
            var lim = WavePlot.Plot.Axes.GetLimits();
            var right = lim.Right;
            if (double.IsNaN(right) || double.IsInfinity(right)) right = opt.Seconds;
            WavePlot.Plot.Axes.SetLimitsX(right - opt.Seconds, right);
            RebuildWaveAnnotations();
            WavePlot.Refresh();
            UpdateWaveAnchorVisual();
        }
    }

    private void FieldWindowCombo_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_syncingWindow || FieldWindowCombo.SelectedItem is not WindowDurationOption opt) return;
        _vm.FieldWindowSec = opt.Seconds;
        if (!_vm.FieldFollow)
        {
            var lim = FieldPlotCtl.Plot.Axes.GetLimits();
            var right = lim.Right;
            if (double.IsNaN(right) || double.IsInfinity(right)) right = opt.Seconds;
            FieldPlotCtl.Plot.Axes.SetLimitsX(right - opt.Seconds, right);
            UpdateFieldInfoText();
            FieldPlotCtl.Refresh();
            UpdateFieldAnchorVisual();
        }
    }

    private void ChartViewPanel_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Escape)
        {
            if (ChartTabSeg.SelectedIndex == 0 && _waveAnchorSec.HasValue)
            {
                _waveAnchorSec = null;
                WaveAnchorLine.Visibility = Visibility.Collapsed;
                e.Handled = true;
            }
            else if (ChartTabSeg.SelectedIndex == 1 && _fieldAnchorSec.HasValue)
            {
                _fieldAnchorSec = null;
                FieldAnchorLine.Visibility = Visibility.Collapsed;
                e.Handled = true;
            }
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

        // 预挂载常驻 RX / TX 阶梯波形 SignalXY 图元（零每帧 Add/Remove 与 LOH 分配）
        _waveRx = WavePlot.Plot.Add.SignalXY(new[] { 0.0, 1.0 }, new[] { RxHigh, RxHigh });
        _waveRx.ConnectStyle = ScottPlot.ConnectStyle.StepHorizontal;
        _waveRx.LineWidth = 1.6f;
        _waveRx.MarkerSize = 0;
        _waveRx.IsVisible = false;

        _waveTx = WavePlot.Plot.Add.SignalXY(new[] { 0.0, 1.0 }, new[] { TxHigh, TxHigh });
        _waveTx.ConnectStyle = ScottPlot.ConnectStyle.StepHorizontal;
        _waveTx.LineWidth = 1.6f;
        _waveTx.MarkerSize = 0;
        _waveTx.IsVisible = false;
    }

    private static void BuildStepSignalInPlace(
        IReadOnlyList<WaveEdge> edges,
        int startIndex,
        double high,
        double low,
        double tailEndSec,
        ref double[] bufXs,
        ref double[] bufYs)
    {
        var effectiveCount = edges.Count - startIndex;
        var neededMax = effectiveCount + 3;
        if (bufXs.Length < neededMax || (bufXs.Length > 2048 && neededMax * 2 < bufXs.Length))
        {
            var newCap = Math.Max(256, (int)BitOperations.RoundUpToPowerOf2((uint)neededMax));
            bufXs = new double[newCap];
            bufYs = new double[newCap];
        }

        var count = 0;
        var prevLevel = high; // UART 空闲默认高电平 (1)
        var t0 = edges[startIndex].TimeSec;
        var leadX = t0 - 1e-9;
        bufXs[count] = leadX;
        bufYs[count] = prevLevel;
        count++;
        var lastX = leadX;

        for (var i = startIndex; i < edges.Count; i++)
        {
            var e = edges[i];
            var lvl = e.Level > 0 ? high : low;
            if (Math.Abs(lvl - prevLevel) < 1e-6) continue;
            var tx = e.TimeSec;
            if (tx <= lastX) tx = Math.BitIncrement(lastX);
            bufXs[count] = tx;
            bufYs[count] = lvl;
            count++;
            prevLevel = lvl;
            lastX = tx;
        }

        var finalT = Math.Max(edges[^1].TimeSec, tailEndSec);
        if (finalT <= lastX)
            finalT = lastX + 1e-9;
        bufXs[count] = finalT;
        bufYs[count] = prevLevel;
        count++;

        // 尾部未用槽位填充末点坐标，确保整段数组保持严格非递减且零额外渲染几何偏移
        if (count < bufXs.Length)
        {
            Array.Fill(bufXs, finalT, count, bufXs.Length - count);
            Array.Fill(bufYs, prevLevel, count, bufYs.Length - count);
        }
    }

    private static void UpdateWaveSignalTrace(
        ScottPlot.Plottables.SignalXY? sig,
        IReadOnlyList<WaveEdge> edges,
        int maxPoints,
        double high,
        double low,
        double tailEndSec,
        ScottPlot.Color color,
        ref double[] bufXs,
        ref double[] bufYs,
        ref (int Count, double FirstT, double LastT, double EndT) lastSig)
    {
        if (sig is null) return;
        sig.Color = color;

        if (edges.Count == 0)
        {
            sig.IsVisible = false;
            lastSig = default;
            if (bufXs.Length > 2048)
            {
                bufXs = Array.Empty<double>();
                bufYs = Array.Empty<double>();
            }
            return;
        }

        var cap = Math.Max(256, maxPoints);
        var startIndex = edges.Count > cap ? edges.Count - cap : 0;
        var effectiveCount = edges.Count - startIndex;
        var curSig = (effectiveCount, edges[startIndex].TimeSec, edges[^1].TimeSec, tailEndSec);
        if (curSig != lastSig || bufXs.Length == 0)
        {
            BuildStepSignalInPlace(edges, startIndex, high, low, tailEndSec, ref bufXs, ref bufYs);
            sig.Data = new ScottPlot.DataSources.SignalXYSourceDoubleArray(bufXs, bufYs);
            lastSig = curSig;
        }
        sig.IsVisible = true;
    }

    private void OnWaveRendered(object? sender, EventArgs e)
    {
        _waveDataDirty = true;
        if (_disposed || !IsVisible || WavePlot is null || ChartTabSeg.SelectedIndex != 0) return;

        var now = Environment.TickCount64;
        if (now - _lastWaveRenderTick >= _waveThrottleMs && !_waveThrottle.IsEnabled)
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

        var curBaud = Math.Clamp(_vm.WaveDecodeBaud, 50, 12_000_000);
        if (_waveDataDirty || curBaud != _lastDecodeBaud)
        {
            var (rxEdges, txEdges, rxDec, txDec) = _vm.WaveDecodeSnapshot();
            _lastRxEdges = rxEdges;
            _lastTxEdges = txEdges;
            _lastRxDec = rxDec;
            _lastTxDec = txDec;
            _lastDecodeBaud = curBaud;
            _waveDataDirty = false;
        }

        var byteSec = 10.0 / _lastDecodeBaud;
        var rxEnd = Math.Max(
            _lastRxEdges.Count > 0 ? _lastRxEdges[^1].TimeSec + byteSec * 0.25 : 0.0,
            _lastRxDec.Count > 0 ? _lastRxDec[^1].StartSec + byteSec : 0.0);
        var txEnd = Math.Max(
            _lastTxEdges.Count > 0 ? _lastTxEdges[^1].TimeSec + byteSec * 0.25 : 0.0,
            _lastTxDec.Count > 0 ? _lastTxDec[^1].StartSec + byteSec : 0.0);

        var rxColor = ToScottColor(Appearance.Instance.WaveRxHex, Color.FromRgb(0x00, 0x7A, 0xFF));
        var txColor = ToScottColor(Appearance.Instance.WaveTxHex, Color.FromRgb(0xE0, 0x82, 0x00));
        UpdateWaveSignalTrace(_waveRx, _lastRxEdges, _maxWavePoints, RxHigh, RxLow, rxEnd, rxColor, ref _rxStepXs, ref _rxStepYs, ref _lastRxEdgeSig);
        UpdateWaveSignalTrace(_waveTx, _lastTxEdges, _maxWavePoints, TxHigh, TxLow, txEnd, txColor, ref _txStepXs, ref _txStepYs, ref _lastTxEdgeSig);

        if (_vm.WaveFollow)
        {
            var win = Math.Clamp(_vm.WaveWindowSec, 0.005, 60.0);
            var last = Math.Max(rxEnd, txEnd);
            if (last > 0)
                WavePlot.Plot.Axes.SetLimitsX(last - win, last + win * 0.02);
        }

        RebuildWaveAnnotations();
        RebuildWaveResultsIfNeeded();
        WavePlot.Refresh();
        UpdateWaveAnchorVisual();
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
            WresErrText.SetResourceReference(TextBlock.ForegroundProperty, "OkTextBrush");
            WresErrText.Text = "0 帧错误";
        }

        PopulateByteChips(_rxChipPool, "RX", _lastRxDec);
        PopulateByteChips(_txChipPool, "TX", _lastTxDec);
    }

    private void InitByteChipPools()
    {
        _chipNormalStyle = (Style)FindResource("WaveByteChipStyle");
        _chipFeStyle = (Style)FindResource("WaveByteFeChipStyle");
        _rxChipPool = CreateByteChipStripPool(WresRxBytes);
        _txChipPool = CreateByteChipStripPool(WresTxBytes);
    }

    private static ByteChipStripPool CreateByteChipStripPool(StackPanel host)
    {
        host.Children.Clear();
        var empty = new TextBlock
        {
            Text = "无解码数据",
            FontSize = 11.5,
            VerticalAlignment = VerticalAlignment.Center,
        };
        empty.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");

        var more = new TextBlock
        {
            FontSize = 11,
            Margin = new Thickness(0, 0, 6, 0),
            VerticalAlignment = VerticalAlignment.Center,
            Visibility = Visibility.Collapsed,
        };
        more.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");

        host.Children.Add(empty);
        host.Children.Add(more);
        return new ByteChipStripPool
        {
            Host = host,
            EmptyTb = empty,
            MoreTb = more,
        };
    }

    private void OnByteChipClick(object sender, RoutedEventArgs e)
    {
        if (sender is Button { Tag: ByteChipSlot { HasValue: true } slot })
            JumpToDecodedByte(slot.Byte);
    }

    private void PopulateByteChips(ByteChipStripPool? pool, string ch, IReadOnlyList<DecodedByte> decs)
    {
        if (pool is null) return;
        if (decs.Count == 0)
        {
            pool.EmptyTb.Visibility = Visibility.Visible;
            pool.MoreTb.Visibility = Visibility.Collapsed;
            for (var i = 0; i < pool.Buttons.Count; i++)
                pool.Buttons[i].Visibility = Visibility.Collapsed;
            return;
        }

        pool.EmptyTb.Visibility = Visibility.Collapsed;
        var start = Math.Max(0, decs.Count - MaxResultChipCount);
        if (start > 0)
        {
            pool.MoreTb.Text = $"…共 {decs.Count} B";
            pool.MoreTb.Visibility = Visibility.Visible;
        }
        else
        {
            pool.MoreTb.Visibility = Visibility.Collapsed;
        }

        var normalStyle = _chipNormalStyle ??= (Style)FindResource("WaveByteChipStyle");
        var feStyle = _chipFeStyle ??= (Style)FindResource("WaveByteFeChipStyle");
        var hexMode = _vm.WaveHexMode;
        var chipCount = decs.Count - start;

        while (pool.Buttons.Count < chipCount)
        {
            var slot = new ByteChipSlot();
            var btn = new Button
            {
                Style = normalStyle,
                Tag = slot,
            };
            btn.Click += OnByteChipClick;
            pool.Buttons.Add(btn);
            pool.Host.Children.Add(btn);
        }

        for (var idx = 0; idx < chipCount; idx++)
        {
            var d = decs[start + idx];
            var btn = pool.Buttons[idx];
            var slot = (ByteChipSlot)btn.Tag;

            if (!slot.HasValue || slot.LastFe != d.FramingError)
            {
                btn.Style = d.FramingError ? feStyle : normalStyle;
                slot.LastFe = d.FramingError;
            }

            if (!slot.HasValue || slot.Byte != d || slot.LastHexMode != hexMode || slot.Channel != ch)
            {
                var asciiHint = UartWaveDecoder.FormatByte(d.Value, hexMode: false, framingError: false);
                btn.Content = UartWaveDecoder.FormatByte(d.Value, hexMode, d.FramingError);
                btn.ToolTip = $"{ch} @ {d.StartSec * 1000.0:F3} ms · 0x{d.Value:X2} ({asciiHint})"
                            + (d.FramingError ? " · 停止位错误 (FE)" : string.Empty);
                slot.Byte = d;
                slot.LastHexMode = hexMode;
                slot.Channel = ch;
                slot.HasValue = true;
            }

            if (btn.Visibility != Visibility.Visible)
                btn.Visibility = Visibility.Visible;
        }

        for (var idx = chipCount; idx < pool.Buttons.Count; idx++)
        {
            if (pool.Buttons[idx].Visibility != Visibility.Collapsed)
                pool.Buttons[idx].Visibility = Visibility.Collapsed;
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
        _waveDataDirty = true;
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
        if (span <= 0) span = Math.Clamp(_vm.WaveWindowSec, 0.005, 60.0);
        var center = (lim.Left + lim.Right) * 0.5;
        var newSpan = Math.Clamp(span * factor, 1e-5, 3600.0);
        WavePlot.Plot.Axes.SetLimitsX(center - newSpan * 0.5, center + newSpan * 0.5);
        RebuildWaveAnnotations();
        WavePlot.Refresh();
        UpdateWaveAnchorVisual();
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
            WavePlot.Plot.Axes.SetLimitsX(0, Math.Clamp(_vm.WaveWindowSec, 0.005, 60.0));
        }
        else
        {
            var pad = Math.Max((maxT - minT) * 0.03, byteSec * 0.5);
            WavePlot.Plot.Axes.SetLimitsX(minT - pad, maxT + pad);
        }
        RebuildWaveAnnotations();
        WavePlot.Refresh();
        UpdateWaveAnchorVisual();
    }

    private void WavePlot_PreviewMouseWheel(object sender, MouseWheelEventArgs e)
    {
        if (_vm.WaveFollow) _vm.WaveFollow = false;
        ScheduleWavePostInteraction();
    }

    private void WavePlot_PreviewMouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (Keyboard.Modifiers.HasFlag(ModifierKeys.Shift))
        {
            if (TryGetPlotDataCoords(WavePlot, e.GetPosition(WavePlot), out var coords, out _))
            {
                _waveAnchorSec = coords.X;
                UpdateWaveAnchorVisual();
                UpdateWaveCrosshair(e.GetPosition(WavePlot));
                e.Handled = true;
                return;
            }
        }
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
        if (Keyboard.Modifiers.HasFlag(ModifierKeys.Shift) && _waveAnchorSec.HasValue)
        {
            _waveAnchorSec = null;
            WaveAnchorLine.Visibility = Visibility.Collapsed;
            UpdateWaveCrosshair(e.GetPosition(WavePlot));
            e.Handled = true;
            return;
        }
        if (_vm.WaveFollow) _vm.WaveFollow = false;
        ScheduleWavePostInteraction();
    }

    private void WavePlot_PreviewMouseMove(object sender, MouseEventArgs e)
    {
        var cur = e.GetPosition(WavePlot);
        UpdateWaveCrosshair(cur);

        if (_waveDragStart is not Point p || e.LeftButton != MouseButtonState.Pressed) return;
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

    private void WavePlot_MouseLeave(object sender, MouseEventArgs e)
    {
        WaveVLine.Visibility = Visibility.Collapsed;
        WaveHLine.Visibility = Visibility.Collapsed;
        WaveReadoutCard.Visibility = Visibility.Collapsed;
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
            UpdateWaveAnchorVisual();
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
        _fieldDataDirty = true;
        if (_disposed || !IsVisible || FieldPlotCtl is null || ChartTabSeg.SelectedIndex != 1) return;

        var now = Environment.TickCount64;
        if (now - _lastFieldRenderTick >= _fieldThrottleMs && !_fieldThrottle.IsEnabled)
        {
            RenderFieldNow();
        }
        else
        {
            _fieldDirty = true;
            if (!_fieldThrottle.IsEnabled)
                _fieldThrottle.Start();
        }
    }

    private void RenderFieldNow()
    {
        if (_disposed || !IsVisible || FieldPlotCtl is null) return;
        _fieldDirty = false;
        _lastFieldRenderTick = Environment.TickCount64;

        if (_fieldDataDirty)
        {
            _lastFieldSnap = _vm.FieldPlotSeriesSnapshot();
            _fieldDataDirty = false;
        }
        var snap = _lastFieldSnap;

        var activeCount = 0;
        var last = double.NaN;
        for (var i = 0; i < snap.Length; i++)
        {
            var c = snap[i];
            if (!c.Enabled || c.Xs.Length == 0 || c.Ys.Length == 0) continue;

            var xs = c.Xs.Length == 1 ? new[] { c.Xs[0], c.Xs[0] } : c.Xs;
            var ys = c.Ys.Length == 1 ? new[] { c.Ys[0], c.Ys[0] } : c.Ys;
            var color = ToScottColor(c.ColorHex, Color.FromRgb(0x00, 0x7A, 0xFF));
            var legend = string.IsNullOrEmpty(c.Unit) ? c.Name : $"{c.Name} ({c.Unit})";

            ScottPlot.Plottables.SignalXY sig;
            if (activeCount < _fieldSignals.Count)
            {
                sig = _fieldSignals[activeCount];
                sig.Data = new ScottPlot.DataSources.SignalXYSourceDoubleArray(xs, ys);
            }
            else
            {
                sig = FieldPlotCtl.Plot.Add.SignalXY(xs, ys);
                sig.LineWidth = 1.8f;
                sig.MarkerSize = 0;
                _fieldSignals.Add(sig);
            }

            sig.Color = color;
            sig.LegendText = legend;
            sig.IsVisible = true;
            activeCount++;

            if (double.IsNaN(last) || c.Xs[^1] > last)
                last = c.Xs[^1];
        }

        while (_fieldSignals.Count > activeCount)
        {
            var tailIdx = _fieldSignals.Count - 1;
            FieldPlotCtl.Plot.Remove(_fieldSignals[tailIdx]);
            _fieldSignals.RemoveAt(tailIdx);
        }

        if (activeCount > 0)
            FieldPlotCtl.Plot.ShowLegend();
        else
            FieldPlotCtl.Plot.HideLegend();

        if (_vm.FieldFollow && !double.IsNaN(last))
        {
            var win = Math.Clamp(_vm.FieldWindowSec, 1.0, 3600.0);
            var xLeft = last - win;
            var xRight = last + Math.Max(0.5, win * 0.02);
            FieldPlotCtl.Plot.Axes.SetLimitsX(xLeft, xRight);
            AutoScaleFieldVisibleY(snap, xLeft, xRight);
        }

        UpdateFieldInfoText();
        FieldPlotCtl.Refresh();
        UpdateFieldAnchorVisual();
    }

    private void AutoScaleFieldVisibleY(
        (string Name, string Unit, string ColorHex, bool Enabled, double[] Xs, double[] Ys)[] snap,
        double xLeft,
        double xRight)
    {
        var yMin = double.PositiveInfinity;
        var yMax = double.NegativeInfinity;

        for (var i = 0; i < snap.Length; i++)
        {
            var c = snap[i];
            if (!c.Enabled || c.Xs.Length == 0 || c.Ys.Length == 0) continue;
            var n = Math.Min(c.Xs.Length, c.Ys.Length);

            var lo = Array.BinarySearch(c.Xs, 0, n, xLeft);
            if (lo < 0) lo = ~lo;
            else
            {
                while (lo > 0 && c.Xs[lo - 1] >= xLeft) lo--;
            }
            if (lo > 0) lo--;

            var hi = Array.BinarySearch(c.Xs, 0, n, xRight);
            if (hi < 0) hi = ~hi - 1;
            else
            {
                while (hi + 1 < n && c.Xs[hi + 1] <= xRight) hi++;
            }

            for (var k = lo; k <= hi && k < n; k++)
            {
                var y = c.Ys[k];
                if (double.IsNaN(y) || double.IsInfinity(y)) continue;
                if (y < yMin) yMin = y;
                if (y > yMax) yMax = y;
            }
        }

        if (double.IsInfinity(yMin) || double.IsInfinity(yMax))
            return;

        var span = yMax - yMin;
        var pad = span > 1e-9
            ? span * 0.08
            : Math.Max(Math.Abs(yMax) * 0.08, 0.5);
        FieldPlotCtl.Plot.Axes.SetLimitsY(yMin - pad, yMax + pad);
    }

    private void UpdateFieldInfoText()
    {
        var lim = FieldPlotCtl.Plot.Axes.GetLimits();
        var span = lim.Right - lim.Left;
        FieldInfoText.Text = span > 0 && !double.IsNaN(span) && !double.IsInfinity(span)
            ? $"视窗 {FormatSpanSec(span)}"
            : $"视窗 {FormatSpanSec(Math.Clamp(_vm.FieldWindowSec, 1.0, 3600.0))}";
    }

    private void FieldZoomIn_Click(object sender, RoutedEventArgs e) => ZoomFieldBy(1.0 / 1.5);

    private void FieldZoomOut_Click(object sender, RoutedEventArgs e) => ZoomFieldBy(1.5);

    private void FieldFit_Click(object sender, RoutedEventArgs e) => FitFieldAll();

    private void ZoomFieldBy(double factor)
    {
        _vm.FieldFollow = false;
        var lim = FieldPlotCtl.Plot.Axes.GetLimits();
        var span = lim.Right - lim.Left;
        if (span <= 0) span = Math.Clamp(_vm.FieldWindowSec, 1.0, 3600.0);
        var center = (lim.Left + lim.Right) * 0.5;
        var newSpan = Math.Clamp(span * factor, 0.2, 86400.0);
        FieldPlotCtl.Plot.Axes.SetLimitsX(center - newSpan * 0.5, center + newSpan * 0.5);
        UpdateFieldInfoText();
        FieldPlotCtl.Refresh();
        UpdateFieldAnchorVisual();
    }

    private void FitFieldAll()
    {
        _vm.FieldFollow = false;
        FieldPlotCtl.Plot.Axes.AutoScale();
        UpdateFieldInfoText();
        FieldPlotCtl.Refresh();
        UpdateFieldAnchorVisual();
    }

    private void FieldPlot_PreviewMouseWheel(object sender, MouseWheelEventArgs e)
    {
        if (_vm.FieldFollow) _vm.FieldFollow = false;
        ScheduleFieldPostInteraction();
    }

    private void FieldPlot_PreviewMouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (Keyboard.Modifiers.HasFlag(ModifierKeys.Shift))
        {
            if (TryGetPlotDataCoords(FieldPlotCtl, e.GetPosition(FieldPlotCtl), out var coords, out _))
            {
                _fieldAnchorSec = coords.X;
                UpdateFieldAnchorVisual();
                UpdateFieldCrosshair(e.GetPosition(FieldPlotCtl));
                e.Handled = true;
                return;
            }
        }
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
        if (Keyboard.Modifiers.HasFlag(ModifierKeys.Shift) && _fieldAnchorSec.HasValue)
        {
            _fieldAnchorSec = null;
            FieldAnchorLine.Visibility = Visibility.Collapsed;
            UpdateFieldCrosshair(e.GetPosition(FieldPlotCtl));
            e.Handled = true;
            return;
        }
        if (_vm.FieldFollow) _vm.FieldFollow = false;
        ScheduleFieldPostInteraction();
    }

    private void FieldPlot_PreviewMouseMove(object sender, MouseEventArgs e)
    {
        var cur = e.GetPosition(FieldPlotCtl);
        UpdateFieldCrosshair(cur);

        if (_fieldDragStart is not Point p || e.LeftButton != MouseButtonState.Pressed) return;
        if (Math.Abs(cur.X - p.X) > 3 || Math.Abs(cur.Y - p.Y) > 3)
        {
            if (_vm.FieldFollow) _vm.FieldFollow = false;
            ScheduleFieldPostInteraction();
        }
    }

    private void FieldPlot_PreviewMouseUp(object sender, MouseButtonEventArgs e)
    {
        _fieldDragStart = null;
        ScheduleFieldPostInteraction();
    }

    private void FieldPlot_MouseLeave(object sender, MouseEventArgs e)
    {
        FieldVLine.Visibility = Visibility.Collapsed;
        FieldHLine.Visibility = Visibility.Collapsed;
        FieldReadoutCard.Visibility = Visibility.Collapsed;
        HideFieldSnapDots();
    }

    private void HideFieldSnapDots()
    {
        for (var i = 0; i < _fieldSnapDotPool.Count; i++)
        {
            if (_fieldSnapDotPool[i].Visibility != Visibility.Collapsed)
                _fieldSnapDotPool[i].Visibility = Visibility.Collapsed;
        }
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
            UpdateFieldAnchorVisual();
        }), DispatcherPriority.Background);
    }

    // ---------- 十字游标悬停读数（决策 #3，零 ScottPlot 重绘 + Shift+点击 Δt / Δy 测量） ----------

    private static bool TryGetPlotScale(ScottPlot.WPF.WpfPlot plot, out double scaleX, out double scaleY, out Rect dataDipRect)
    {
        scaleX = scaleY = 1.0;
        dataDipRect = Rect.Empty;
        if (plot.ActualWidth <= 1 || plot.ActualHeight <= 1) return false;
        var lr = plot.Plot.RenderManager.LastRender;
        if (lr.FigureRect.Width <= 1 || lr.FigureRect.Height <= 1 || lr.DataRect.Width <= 1 || lr.DataRect.Height <= 1)
            return false;

        scaleX = lr.FigureRect.Width / plot.ActualWidth;
        scaleY = lr.FigureRect.Height / plot.ActualHeight;
        dataDipRect = new Rect(
            lr.DataRect.Left / scaleX,
            lr.DataRect.Top / scaleY,
            lr.DataRect.Width / scaleX,
            lr.DataRect.Height / scaleY);
        return true;
    }

    private static bool TryGetPlotDataCoords(ScottPlot.WPF.WpfPlot plot, Point dipPos, out ScottPlot.Coordinates coords, out Rect dataDipRect)
    {
        coords = default;
        if (!TryGetPlotScale(plot, out var sx, out var sy, out dataDipRect))
            return false;
        if (!dataDipRect.Contains(dipPos))
            return false;
        coords = plot.Plot.GetCoordinates(
            new ScottPlot.Pixel((float)(dipPos.X * sx), (float)(dipPos.Y * sy)),
            plot.Plot.Axes.Bottom,
            plot.Plot.Axes.Left);
        return !double.IsNaN(coords.X) && !double.IsInfinity(coords.X);
    }

    private static void PositionReadoutCard(FrameworkElement card, Rect dataRect, Point cursor)
    {
        card.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        var cw = card.DesiredSize.Width;
        var ch = card.DesiredSize.Height;
        var x = cursor.X + 14;
        var y = cursor.Y + 14;
        if (x + cw > dataRect.Right - 6) x = cursor.X - cw - 14;
        if (x < dataRect.Left + 6) x = dataRect.Left + 6;
        if (y + ch > dataRect.Bottom - 6) y = cursor.Y - ch - 14;
        if (y < dataRect.Top + 6) y = dataRect.Top + 6;
        Canvas.SetLeft(card, x);
        Canvas.SetTop(card, y);
    }

    private void UpdateWaveAnchorVisual()
    {
        if (!_waveAnchorSec.HasValue || !TryGetPlotScale(WavePlot, out var sx, out _, out var dataRect))
        {
            WaveAnchorLine.Visibility = Visibility.Collapsed;
            return;
        }
        var px = WavePlot.Plot.GetPixel(new ScottPlot.Coordinates(_waveAnchorSec.Value, 0), WavePlot.Plot.Axes.Bottom, WavePlot.Plot.Axes.Left);
        var xDip = px.X / sx;
        if (xDip < dataRect.Left || xDip > dataRect.Right)
        {
            WaveAnchorLine.Visibility = Visibility.Collapsed;
            return;
        }
        WaveAnchorLine.X1 = WaveAnchorLine.X2 = xDip;
        WaveAnchorLine.Y1 = dataRect.Top;
        WaveAnchorLine.Y2 = dataRect.Bottom;
        WaveAnchorLine.Visibility = Visibility.Visible;
    }

    private void InitWaveReadoutPool()
    {
        WaveReadoutStack.Children.Clear();
        _waveHeaderTb = MakeReadoutHeader("");
        _waveRxRow = CreateWaveChannelRowSlot("RX", "WaveRxBrush");
        _waveTxRow = CreateWaveChannelRowSlot("TX", "WaveTxBrush");
        _waveDeltaTb = MakeReadoutDeltaRow("");
        _waveHintTb = MakeReadoutHint("Shift+点击 放锚点测 Δt");

        WaveReadoutStack.Children.Add(_waveHeaderTb);
        WaveReadoutStack.Children.Add(_waveRxRow.Root);
        WaveReadoutStack.Children.Add(_waveTxRow.Root);
        WaveReadoutStack.Children.Add(_waveDeltaTb);
        WaveReadoutStack.Children.Add(_waveHintTb);
    }

    private void InitFieldReadoutPool()
    {
        FieldReadoutStack.Children.Clear();
        _fieldHeaderTb = MakeReadoutHeader("");
        _fieldRowsPanel = new StackPanel();
        _fieldEmptyHintTb = MakeReadoutHint("");
        _fieldDeltaTb = MakeReadoutDeltaRow("");
        _fieldHintTb = MakeReadoutHint("Shift+点击 放锚点测 Δt / Δy");

        FieldReadoutStack.Children.Add(_fieldHeaderTb);
        FieldReadoutStack.Children.Add(_fieldRowsPanel);
        FieldReadoutStack.Children.Add(_fieldEmptyHintTb);
        FieldReadoutStack.Children.Add(_fieldDeltaTb);
        FieldReadoutStack.Children.Add(_fieldHintTb);
    }

    private SolidColorBrush GetCachedCurveBrush(string colorHex)
    {
        var key = colorHex ?? string.Empty;
        if (_curveBrushCache.TryGetValue(key, out var cached))
            return cached;
        if (_curveBrushCache.Count >= 128)
            _curveBrushCache.Clear();
        var color = Appearance.ParseColorOrDefault(key, Color.FromRgb(0x00, 0x7A, 0xFF));
        var brush = new SolidColorBrush(color);
        brush.Freeze();
        _curveBrushCache[key] = brush;
        return brush;
    }

    private void UpdateWaveCrosshair(Point dipPos)
    {
        if (!TryGetPlotDataCoords(WavePlot, dipPos, out var coords, out var dataRect))
        {
            WaveVLine.Visibility = Visibility.Collapsed;
            WaveHLine.Visibility = Visibility.Collapsed;
            WaveReadoutCard.Visibility = Visibility.Collapsed;
            return;
        }

        WaveVLine.X1 = WaveVLine.X2 = dipPos.X;
        WaveVLine.Y1 = dataRect.Top;
        WaveVLine.Y2 = dataRect.Bottom;
        WaveVLine.Visibility = Visibility.Visible;

        WaveHLine.X1 = dataRect.Left;
        WaveHLine.X2 = dataRect.Right;
        WaveHLine.Y1 = WaveHLine.Y2 = dipPos.Y;
        WaveHLine.Visibility = Visibility.Visible;

        var t = coords.X;
        var hexMode = _vm.WaveHexMode;
        var byteSec = 10.0 / Math.Max(50, _lastDecodeBaud);
        var rxLevel = SampleWaveLevelAt(_lastRxEdges, t);
        var txLevel = SampleWaveLevelAt(_lastTxEdges, t);
        var rxByte = FindDecodedByteAt(_lastRxDec, t, byteSec);
        var txByte = FindDecodedByteAt(_lastTxDec, t, byteSec);

        if (_waveHeaderTb is not null)
            _waveHeaderTb.Text = $"t = {FormatTimeReadout(t)}";
        if (_waveRxRow is not null)
            UpdateWaveChannelRowSlot(_waveRxRow, rxLevel, rxByte, hexMode);
        if (_waveTxRow is not null)
            UpdateWaveChannelRowSlot(_waveTxRow, txLevel, txByte, hexMode);

        if (_waveAnchorSec is { } t0)
        {
            var dt = t - t0;
            var absDt = Math.Abs(dt);
            var freqText = absDt >= 1e-7 ? $" · {FormatFreq(1.0 / absDt)}" : "";
            if (_waveDeltaTb is not null)
            {
                _waveDeltaTb.Text = $"Δt = {(dt >= 0 ? "+" : "-")}{FormatSpanSec(absDt)}{freqText}";
                _waveDeltaTb.Visibility = Visibility.Visible;
            }
            if (_waveHintTb is not null)
                _waveHintTb.Visibility = Visibility.Collapsed;
        }
        else
        {
            if (_waveDeltaTb is not null)
                _waveDeltaTb.Visibility = Visibility.Collapsed;
            if (_waveHintTb is not null)
                _waveHintTb.Visibility = Visibility.Visible;
        }

        WaveReadoutCard.Visibility = Visibility.Visible;
        PositionReadoutCard(WaveReadoutCard, dataRect, dipPos);
    }

    private void UpdateFieldAnchorVisual()
    {
        if (!_fieldAnchorSec.HasValue || !TryGetPlotScale(FieldPlotCtl, out var sx, out _, out var dataRect))
        {
            FieldAnchorLine.Visibility = Visibility.Collapsed;
            return;
        }
        var px = FieldPlotCtl.Plot.GetPixel(new ScottPlot.Coordinates(_fieldAnchorSec.Value, 0), FieldPlotCtl.Plot.Axes.Bottom, FieldPlotCtl.Plot.Axes.Left);
        var xDip = px.X / sx;
        if (xDip < dataRect.Left || xDip > dataRect.Right)
        {
            FieldAnchorLine.Visibility = Visibility.Collapsed;
            return;
        }
        FieldAnchorLine.X1 = FieldAnchorLine.X2 = xDip;
        FieldAnchorLine.Y1 = dataRect.Top;
        FieldAnchorLine.Y2 = dataRect.Bottom;
        FieldAnchorLine.Visibility = Visibility.Visible;
    }

    private void UpdateFieldCrosshair(Point dipPos)
    {
        if (!TryGetPlotDataCoords(FieldPlotCtl, dipPos, out var coords, out var dataRect)
            || !TryGetPlotScale(FieldPlotCtl, out var sx, out var sy, out _))
        {
            FieldVLine.Visibility = Visibility.Collapsed;
            FieldHLine.Visibility = Visibility.Collapsed;
            FieldReadoutCard.Visibility = Visibility.Collapsed;
            HideFieldSnapDots();
            return;
        }

        FieldVLine.X1 = FieldVLine.X2 = dipPos.X;
        FieldVLine.Y1 = dataRect.Top;
        FieldVLine.Y2 = dataRect.Bottom;
        FieldVLine.Visibility = Visibility.Visible;

        FieldHLine.X1 = dataRect.Left;
        FieldHLine.X2 = dataRect.Right;
        FieldHLine.Y1 = FieldHLine.Y2 = dipPos.Y;
        FieldHLine.Visibility = Visibility.Visible;

        var t = coords.X;
        if (_fieldHeaderTb is not null)
            _fieldHeaderTb.Text = $"t = {FormatTimeReadout(t)}";

        var shown = 0;
        var dotCount = 0;
        for (var i = 0; i < _lastFieldSnap.Length; i++)
        {
            var c = _lastFieldSnap[i];
            if (!c.Enabled || c.Xs.Length == 0 || c.Ys.Length == 0) continue;
            var idx = FindNearestSampleIndex(c.Xs, t);
            if (idx < 0) continue;
            var xVal = c.Xs[idx];
            var yVal = c.Ys[idx];
            var brush = GetCachedCurveBrush(c.ColorHex);

            string? dyText = null;
            if (_fieldAnchorSec is { } t0)
            {
                var idx0 = FindNearestSampleIndex(c.Xs, t0);
                if (idx0 >= 0)
                {
                    var dy = yVal - c.Ys[idx0];
                    dyText = $"Δ{(dy >= 0 ? "+" : "")}{dy:G5}";
                }
            }

            var unitPart = string.IsNullOrWhiteSpace(c.Unit) ? "" : $" {c.Unit}";
            var rowSlot = GetOrCreateFieldRowSlot(shown);
            UpdateFieldRowSlot(rowSlot, c.Name, $"{yVal:G6}{unitPart}", dyText, brush);
            shown++;

            // 在曲线上复用池化吸附圆点
            var px = FieldPlotCtl.Plot.GetPixel(new ScottPlot.Coordinates(xVal, yVal), FieldPlotCtl.Plot.Axes.Bottom, FieldPlotCtl.Plot.Axes.Left);
            var dx = px.X / sx;
            var dyDip = px.Y / sy;
            if (dataRect.Contains(new Point(dx, dyDip)))
            {
                var dot = GetOrCreateSnapDot(dotCount);
                dot.Fill = brush;
                Canvas.SetLeft(dot, dx - 3.5);
                Canvas.SetTop(dot, dyDip - 3.5);
                if (dot.Visibility != Visibility.Visible)
                    dot.Visibility = Visibility.Visible;
                dotCount++;
            }
        }

        for (var i = shown; i < _fieldRowPool.Count; i++)
        {
            if (_fieldRowPool[i].Root.Visibility != Visibility.Collapsed)
                _fieldRowPool[i].Root.Visibility = Visibility.Collapsed;
        }
        for (var i = dotCount; i < _fieldSnapDotPool.Count; i++)
        {
            if (_fieldSnapDotPool[i].Visibility != Visibility.Collapsed)
                _fieldSnapDotPool[i].Visibility = Visibility.Collapsed;
        }

        if (_fieldEmptyHintTb is not null)
        {
            if (shown == 0)
            {
                _fieldEmptyHintTb.Text = $"y = {coords.Y:G5}（暂无采样点）";
                _fieldEmptyHintTb.Visibility = Visibility.Visible;
            }
            else
            {
                _fieldEmptyHintTb.Visibility = Visibility.Collapsed;
            }
        }

        if (_fieldAnchorSec is { } a0)
        {
            var dt = t - a0;
            if (_fieldDeltaTb is not null)
            {
                _fieldDeltaTb.Text = $"Δt = {(dt >= 0 ? "+" : "-")}{FormatSpanSec(Math.Abs(dt))} · Esc 清锚点";
                _fieldDeltaTb.Visibility = Visibility.Visible;
            }
            if (_fieldHintTb is not null)
                _fieldHintTb.Visibility = Visibility.Collapsed;
        }
        else
        {
            if (_fieldDeltaTb is not null)
                _fieldDeltaTb.Visibility = Visibility.Collapsed;
            if (_fieldHintTb is not null)
                _fieldHintTb.Visibility = Visibility.Visible;
        }

        FieldReadoutCard.Visibility = Visibility.Visible;
        PositionReadoutCard(FieldReadoutCard, dataRect, dipPos);
    }

    private static int SampleWaveLevelAt(IReadOnlyList<WaveEdge> edges, double timeSec)
    {
        if (edges.Count == 0 || timeSec < edges[0].TimeSec) return 1; // UART 空闲高电平
        var lo = 0;
        var hi = edges.Count - 1;
        while (lo <= hi)
        {
            var mid = lo + ((hi - lo) >> 1);
            if (edges[mid].TimeSec <= timeSec) lo = mid + 1;
            else hi = mid - 1;
        }
        return hi >= 0 ? edges[hi].Level : 1;
    }

    private static DecodedByte? FindDecodedByteAt(IReadOnlyList<DecodedByte> decs, double timeSec, double byteSec)
    {
        if (decs.Count == 0) return null;
        var idx = LowerBoundDecoded(decs, timeSec);
        if (idx > 0)
        {
            var prev = decs[idx - 1];
            if (timeSec >= prev.StartSec && timeSec <= prev.StartSec + byteSec)
                return prev;
        }
        if (idx < decs.Count)
        {
            var cur = decs[idx];
            if (timeSec >= cur.StartSec && timeSec <= cur.StartSec + byteSec)
                return cur;
        }
        return null;
    }

    private static int FindNearestSampleIndex(double[] xs, double targetX)
    {
        if (xs.Length == 0) return -1;
        var idx = Array.BinarySearch(xs, targetX);
        if (idx >= 0) return idx;
        var ins = ~idx;
        if (ins == 0) return 0;
        if (ins >= xs.Length) return xs.Length - 1;
        return Math.Abs(xs[ins] - targetX) < Math.Abs(targetX - xs[ins - 1]) ? ins : ins - 1;
    }

    private TextBlock MakeReadoutHeader(string text)
    {
        var tb = new TextBlock
        {
            Text = text,
            FontFamily = (FontFamily)FindResource("MonoFont"),
            FontSize = 11.5,
            FontWeight = FontWeights.SemiBold,
            Margin = new Thickness(0, 0, 0, 3),
        };
        tb.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
        return tb;
    }

    private WaveChannelRowSlot CreateWaveChannelRowSlot(string label, string brushKey)
    {
        var g = new Grid { Margin = new Thickness(0, 1.5, 0, 0) };
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

        var left = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 8, 0) };
        var dot = new Border { Width = 7, Height = 7, CornerRadius = new CornerRadius(3.5), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 5, 0) };
        dot.SetResourceReference(Border.BackgroundProperty, brushKey);
        var nameTb = new TextBlock { Text = label, FontSize = 11, FontWeight = FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center };
        nameTb.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
        left.Children.Add(dot);
        left.Children.Add(nameTb);
        Grid.SetColumn(left, 0);

        var valTb = new TextBlock
        {
            FontFamily = (FontFamily)FindResource("MonoFont"),
            FontSize = 11,
            HorizontalAlignment = HorizontalAlignment.Right,
            VerticalAlignment = VerticalAlignment.Center,
        };
        valTb.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
        Grid.SetColumn(valTb, 1);

        g.Children.Add(left);
        g.Children.Add(valTb);
        return new WaveChannelRowSlot { Root = g, ValueTb = valTb };
    }

    private static void UpdateWaveChannelRowSlot(WaveChannelRowSlot slot, int level, DecodedByte? db, bool hexMode)
    {
        var valStr = level > 0 ? "高(1)" : "低(0)";
        var isFe = false;
        if (db is { } b)
        {
            isFe = b.FramingError;
            var fmt = UartWaveDecoder.FormatByte(b.Value, hexMode, b.FramingError);
            var alt = hexMode
                ? UartWaveDecoder.FormatByte(b.Value, hexMode: false, framingError: false)
                : $"0x{b.Value:X2}";
            valStr = $"{valStr} · {fmt} ({alt})";
        }
        slot.ValueTb.Text = valStr;
        if (slot.LastIsFe != isFe)
        {
            slot.LastIsFe = isFe;
            slot.ValueTb.SetResourceReference(TextBlock.ForegroundProperty, isFe ? "DangerBrush" : "TextBrush");
        }
    }

    private FieldChannelRowSlot GetOrCreateFieldRowSlot(int index)
    {
        while (_fieldRowPool.Count <= index)
        {
            var g = new Grid { Margin = new Thickness(0, 1.5, 0, 0) };
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            var left = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 10, 0) };
            var dot = new Border { Width = 7, Height = 7, CornerRadius = new CornerRadius(3.5), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 5, 0) };
            var nameTb = new TextBlock { FontSize = 11, FontWeight = FontWeights.Medium, MaxWidth = 92, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center };
            nameTb.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
            left.Children.Add(dot);
            left.Children.Add(nameTb);
            Grid.SetColumn(left, 0);

            var right = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center };
            var monoFont = (FontFamily)FindResource("MonoFont");
            var valTb = new TextBlock
            {
                FontFamily = monoFont,
                FontSize = 11,
                FontWeight = FontWeights.SemiBold,
                VerticalAlignment = VerticalAlignment.Center,
            };
            valTb.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
            right.Children.Add(valTb);

            var dyTb = new TextBlock
            {
                FontFamily = monoFont,
                FontSize = 10.5,
                VerticalAlignment = VerticalAlignment.Center,
                Visibility = Visibility.Collapsed,
            };
            dyTb.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
            right.Children.Add(dyTb);
            Grid.SetColumn(right, 1);

            g.Children.Add(left);
            g.Children.Add(right);

            var slot = new FieldChannelRowSlot
            {
                Root = g,
                Dot = dot,
                NameTb = nameTb,
                ValueTb = valTb,
                DeltaTb = dyTb,
            };
            _fieldRowPool.Add(slot);
            _fieldRowsPanel?.Children.Add(g);
        }
        return _fieldRowPool[index];
    }

    private static void UpdateFieldRowSlot(FieldChannelRowSlot slot, string name, string valText, string? deltaText, Brush dotBrush)
    {
        if (!ReferenceEquals(slot.Dot.Background, dotBrush))
            slot.Dot.Background = dotBrush;
        if (slot.NameTb.Text != name)
            slot.NameTb.Text = name;
        slot.ValueTb.Text = valText;
        if (!string.IsNullOrEmpty(deltaText))
        {
            slot.DeltaTb.Text = $" ({deltaText})";
            if (slot.DeltaTb.Visibility != Visibility.Visible)
                slot.DeltaTb.Visibility = Visibility.Visible;
        }
        else if (slot.DeltaTb.Visibility != Visibility.Collapsed)
        {
            slot.DeltaTb.Visibility = Visibility.Collapsed;
        }
        if (slot.Root.Visibility != Visibility.Visible)
            slot.Root.Visibility = Visibility.Visible;
    }

    private Ellipse GetOrCreateSnapDot(int index)
    {
        while (_fieldSnapDotPool.Count <= index)
        {
            var dot = new Ellipse
            {
                Width = 7,
                Height = 7,
                Stroke = Brushes.White,
                StrokeThickness = 1.5,
                Visibility = Visibility.Collapsed,
            };
            _fieldSnapDotPool.Add(dot);
            FieldSnapDotsCanvas.Children.Add(dot);
        }
        return _fieldSnapDotPool[index];
    }

    private TextBlock MakeReadoutDeltaRow(string text)
    {
        var tb = new TextBlock
        {
            Text = text,
            FontFamily = (FontFamily)FindResource("MonoFont"),
            FontSize = 10.5,
            FontWeight = FontWeights.SemiBold,
            Margin = new Thickness(0, 4, 0, 0),
        };
        tb.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
        return tb;
    }

    private TextBlock MakeReadoutHint(string text)
    {
        var tb = new TextBlock
        {
            Text = text,
            FontSize = 10,
            Opacity = 0.72,
            Margin = new Thickness(0, 4, 0, 0),
        };
        tb.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
        return tb;
    }

    // ---------- CSV / PNG 导出 ----------

    private void WaveExportCsv_Click(object sender, RoutedEventArgs e)
    {
        var (_, _, rxDec, txDec) = _vm.WaveDecodeSnapshot();
        if (rxDec.Count == 0 && txDec.Count == 0)
        {
            ShowChartMessage("当前时序图暂无可导出的解码字节数据。", "导出 CSV", MessageBoxImage.Information);
            return;
        }
        var dlg = new Microsoft.Win32.SaveFileDialog
        {
            Title = "导出时序图解码字节为 CSV",
            Filter = "CSV 文件 (*.csv)|*.csv|所有文件 (*.*)|*.*",
            FileName = $"waveform_{DateTime.Now:yyyyMMdd_HHmmss}.csv",
        };
        var owner = Window.GetWindow(this);
        if ((owner is not null ? dlg.ShowDialog(owner) : dlg.ShowDialog()) != true) return;
        try
        {
            var csv = ChartExport.BuildWaveCsv(rxDec, txDec, _lastDecodeBaud);
            File.WriteAllText(dlg.FileName, csv, new UTF8Encoding(encoderShouldEmitUTF8Identifier: true));
            _vm.StatusText = $"已导出时序图 CSV：{System.IO.Path.GetFileName(dlg.FileName)}";
            AppLog.Info($"时序图 CSV 导出成功：{dlg.FileName}（RX={rxDec.Count}, TX={txDec.Count}）");
        }
        catch (Exception ex)
        {
            ShowChartMessage($"导出 CSV 失败：{ex.Message}", "导出 CSV", MessageBoxImage.Warning);
        }
    }

    private void WaveExportPng_Click(object sender, RoutedEventArgs e)
        => ExportPlotPng(WavePlot, "waveform", "导出时序图为 PNG 图片");

    private void FieldExportCsv_Click(object sender, RoutedEventArgs e)
    {
        var snap = _vm.FieldPlotSeriesSnapshot();
        var list = new List<ChartExport.FieldSeriesSnapshot>();
        foreach (var c in snap)
        {
            if (c.Enabled && c.Xs.Length > 0)
                list.Add(new ChartExport.FieldSeriesSnapshot(c.Name, c.Unit, c.Xs, c.Ys));
        }
        if (list.Count == 0)
        {
            ShowChartMessage("当前字段曲线暂无可导出的采样数据。", "导出 CSV", MessageBoxImage.Information);
            return;
        }

        var dlg = new Microsoft.Win32.SaveFileDialog
        {
            Title = "导出字段曲线采样数据为 CSV",
            Filter = "CSV 文件 (*.csv)|*.csv|所有文件 (*.*)|*.*",
            FileName = $"fieldplot_{DateTime.Now:yyyyMMdd_HHmmss}.csv",
        };
        var owner = Window.GetWindow(this);
        if ((owner is not null ? dlg.ShowDialog(owner) : dlg.ShowDialog()) != true) return;
        try
        {
            var csv = ChartExport.BuildFieldCsv(list);
            File.WriteAllText(dlg.FileName, csv, new UTF8Encoding(encoderShouldEmitUTF8Identifier: true));
            _vm.StatusText = $"已导出曲线 CSV：{System.IO.Path.GetFileName(dlg.FileName)}";
            AppLog.Info($"字段曲线 CSV 导出成功：{dlg.FileName}（通道={list.Count}）");
        }
        catch (Exception ex)
        {
            ShowChartMessage($"导出 CSV 失败：{ex.Message}", "导出 CSV", MessageBoxImage.Warning);
        }
    }

    private void FieldExportPng_Click(object sender, RoutedEventArgs e)
        => ExportPlotPng(FieldPlotCtl, "fieldplot", "导出字段曲线为 PNG 图片");

    private void ExportPlotPng(ScottPlot.WPF.WpfPlot plot, string prefix, string dialogTitle)
    {
        var dlg = new Microsoft.Win32.SaveFileDialog
        {
            Title = dialogTitle,
            Filter = "PNG 图片 (*.png)|*.png|所有文件 (*.*)|*.*",
            FileName = $"{prefix}_{DateTime.Now:yyyyMMdd_HHmmss}.png",
        };
        var owner = Window.GetWindow(this);
        if ((owner is not null ? dlg.ShowDialog(owner) : dlg.ShowDialog()) != true) return;

        // 临时填充当前主题卡片不透明底色导出，避免透明背景在部分图片查看器中呈全黑
        var panelColor = ToScottColor(Appearance.Instance.PanelHex, Colors.White);
        var opaqueBg = new ScottPlot.Color(panelColor.R, panelColor.G, panelColor.B, 255);
        var prevFig = plot.Plot.FigureBackground.Color;
        var prevData = plot.Plot.DataBackground.Color;
        try
        {
            plot.Plot.FigureBackground.Color = opaqueBg;
            plot.Plot.DataBackground.Color = opaqueBg;
            var w = Math.Clamp((int)Math.Round(Math.Max(plot.ActualWidth, 800) * 2), 1200, 3200);
            var h = Math.Clamp((int)Math.Round(Math.Max(plot.ActualHeight, 400) * 2), 600, 2000);
            plot.Plot.SavePng(dlg.FileName, w, h);
            _vm.StatusText = $"已导出高清 PNG：{System.IO.Path.GetFileName(dlg.FileName)}";
            AppLog.Info($"图表 PNG 导出成功：{dlg.FileName}（{w}×{h}）");
        }
        catch (Exception ex)
        {
            ShowChartMessage($"导出 PNG 失败：{ex.Message}", dialogTitle, MessageBoxImage.Warning);
        }
        finally
        {
            plot.Plot.FigureBackground.Color = prevFig;
            plot.Plot.DataBackground.Color = prevData;
            plot.Refresh();
        }
    }

    private void ShowChartMessage(string text, string caption, MessageBoxImage icon)
    {
        var owner = Window.GetWindow(this);
        if (owner is not null)
            MessageBox.Show(owner, text, caption, MessageBoxButton.OK, icon);
        else
            MessageBox.Show(text, caption, MessageBoxButton.OK, icon);
    }

    private static string FormatTimeReadout(double sec)
    {
        var abs = Math.Abs(sec);
        if (abs < 1.0) return $"{sec * 1000.0:F3} ms";
        if (abs < 60.0) return $"{sec:F4} s";
        return $"{sec:F2} s";
    }

    private static string FormatFreq(double hz)
    {
        if (hz >= 1_000_000) return $"{hz / 1_000_000:F2} MHz";
        if (hz >= 1_000) return $"{hz / 1_000:F2} kHz";
        return $"{hz:F1} Hz";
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

    // ---------- 字段曲线工具栏自适应宽度约束 ----------

    private void FieldToolbarGrid_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (e.WidthChanged && e.NewSize.Width > 0 && Math.Abs(FieldToolbarWrap.MaxWidth - e.NewSize.Width) > 0.5)
            FieldToolbarWrap.MaxWidth = e.NewSize.Width;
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
