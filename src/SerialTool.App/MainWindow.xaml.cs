using System.Collections.Specialized;
using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;
using SerialTool.App.Controls;
using SerialTool.App.Services;
using SerialTool.App.ViewModels;
using SerialTool.App.Views;
using SerialTool.Core;
using SerialTool.Core.Framing;

namespace SerialTool.App;

public partial class MainWindow : Window
{
    private const int RxFindDebounceMs = 100;
    private const int RxFindHiddenCountThrottleMs = 500;
    private const int MaxTotalFindMatches = 10_000;
    private const int MaxFindMatchesPerLine = 128;
    private const int MaxFilterHighlightSpansPerLine = 16;
    private const int ForegroundFindBudgetMs = 20;
    private const int BackgroundFindBudgetMs = 280;
    private const int AppendFindBudgetMs = 8;
    private const int SlowRegexSingleLineThresholdMs = 25;
    private const int HiddenCountBudgetMs = 220;
    private const int SyncRegexLineLimit = 32;

    private static int EffectiveRxTrimThreshold => PerformanceProfile.Instance.RxTrimThreshold;
    private static int EffectiveRxTrimKeep => PerformanceProfile.Instance.RxTrimKeep;
    private static int EffectiveMaxRenderedParagraphs => PerformanceProfile.Instance.RxMaxLines;
    private static int EffectiveMaxRenderedParagraphsKeep => Math.Max(200, (EffectiveMaxRenderedParagraphs * 4) / 5);

    private static readonly CubicEase CubicOut = CreateFrozenCubicOut();
    private static readonly QuadraticEase QuadIn = CreateFrozenQuadIn();

    private static CubicEase CreateFrozenCubicOut()
    {
        var e = new CubicEase { EasingMode = EasingMode.EaseOut };
        e.Freeze();
        return e;
    }

    private static QuadraticEase CreateFrozenQuadIn()
    {
        var e = new QuadraticEase { EasingMode = EasingMode.EaseIn };
        e.Freeze();
        return e;
    }

    private const double SidebarExpandedWidth = 272;
    private const double SidebarCollapsedWidth = 60;
    private const double SidebarBtnExpandedRight = 10;
    private const double SidebarBtnCollapsedRight = 20;
    private const double SidebarIconFillExpandedOpacity = 0.24;
    private const double SidebarGapWidth = 2;
    private const double SplitterWidth = 6;
    private const double CenterColumnMinWidth = 440;
    private const double RxFilterColumnMinWidth = 122;
    private const double SendHeaderChromeSafety = 30;
    private const double RxHeaderChromeSafety = 28;
    private const double WindowChromeSafety = 36;
    private const double ToolsPanelMinWidth = 404;
    private const double DefaultToolsPanelWidth = 444;
    private const double ToolsColumnSafety = 2;

    private double _toolsPanelWidth = DefaultToolsPanelWidth;
    private bool _autoAdjustingPanels;
    private bool _restoringGeometry;
    private string? _pendingScrollCardTag;
    private bool _isDraggingToolsResize;
    private bool _isToolsResizeLoopActive;
    private bool _isAnimatingToolsResize;
    private int _toolsResizeAnimVersion;
    private double _dragGrabOffset;
    private double _dragStartToolsW;
    private double _dragTargetToolsW;
    private double _dragDisplayToolsW;
    private TimeSpan _lastResizeRenderTime = TimeSpan.MinValue;

    private enum RxBrushRole : byte
    {
        None = 0,
        Rx,
        Tx,
        Auto,
        Muted,
        Ok,
        Danger,
        DangerBg,
        Fill,
        Cmd,
        Tail,
        TintText,
        FilterMatchBg,
        FilterMatchRowBg,
        Accent,
    }

    /// <summary>接收区 Run 静态复用 Tag（零额外装箱分配，供调色盘实时换肤 O(1) 就地替换冻结画刷）。</summary>
    private sealed class RxRunRoleTag
    {
        public RxBrushRole Foreground { get; }
        public bool HasFilterBg { get; }

        public RxRunRoleTag(RxBrushRole foreground, bool hasFilterBg)
        {
            Foreground = foreground;
            HasFilterBg = hasFilterBg;
        }
    }

    private static readonly RxRunRoleTag TagFilterBgOnly = new(RxBrushRole.None, hasFilterBg: true);
    private static readonly RxRunRoleTag TagMuted = new(RxBrushRole.Muted, hasFilterBg: false);
    private static readonly RxRunRoleTag TagMutedFilter = new(RxBrushRole.Muted, hasFilterBg: true);
    private static readonly RxRunRoleTag TagOk = new(RxBrushRole.Ok, hasFilterBg: false);
    private static readonly RxRunRoleTag TagOkFilter = new(RxBrushRole.Ok, hasFilterBg: true);
    private static readonly RxRunRoleTag TagDanger = new(RxBrushRole.Danger, hasFilterBg: false);
    private static readonly RxRunRoleTag TagDangerFilter = new(RxBrushRole.Danger, hasFilterBg: true);
    private static readonly RxRunRoleTag TagCmd = new(RxBrushRole.Cmd, hasFilterBg: false);
    private static readonly RxRunRoleTag TagCmdFilter = new(RxBrushRole.Cmd, hasFilterBg: true);
    private static readonly RxRunRoleTag TagRx = new(RxBrushRole.Rx, hasFilterBg: false);
    private static readonly RxRunRoleTag TagRxFilter = new(RxBrushRole.Rx, hasFilterBg: true);
    private static readonly RxRunRoleTag TagTail = new(RxBrushRole.Tail, hasFilterBg: false);
    private static readonly RxRunRoleTag TagTailFilter = new(RxBrushRole.Tail, hasFilterBg: true);
    private static readonly RxRunRoleTag TagTintText = new(RxBrushRole.TintText, hasFilterBg: false);
    private static readonly RxRunRoleTag TagTintTextFilter = new(RxBrushRole.TintText, hasFilterBg: true);

    private static RxRunRoleTag? GetRunRoleTag(RxBrushRole fgRole, bool hasFilterBg)
    {
        if (fgRole == RxBrushRole.None)
            return hasFilterBg ? TagFilterBgOnly : null;

        return fgRole switch
        {
            RxBrushRole.Muted => hasFilterBg ? TagMutedFilter : TagMuted,
            RxBrushRole.Ok => hasFilterBg ? TagOkFilter : TagOk,
            RxBrushRole.Danger => hasFilterBg ? TagDangerFilter : TagDanger,
            RxBrushRole.Cmd => hasFilterBg ? TagCmdFilter : TagCmd,
            RxBrushRole.Rx => hasFilterBg ? TagRxFilter : TagRx,
            RxBrushRole.Tail => hasFilterBg ? TagTailFilter : TagTail,
            RxBrushRole.TintText => hasFilterBg ? TagTintTextFilter : TagTintText,
            _ => hasFilterBg ? TagFilterBgOnly : null,
        };
    }

    private readonly record struct RxBrushPalette(
        Brush Rx,
        Brush Tx,
        Brush Auto,
        Brush Muted,
        Brush Ok,
        Brush Danger,
        Brush DangerBg,
        Brush Fill,
        Brush Cmd,
        Brush Tail,
        Brush TintText,
        Brush FilterMatchBg,
        Brush FilterMatchRowBg,
        Brush Accent)
    {
        public Brush Resolve(RxBrushRole role) => role switch
        {
            RxBrushRole.Rx => Rx,
            RxBrushRole.Tx => Tx,
            RxBrushRole.Auto => Auto,
            RxBrushRole.Muted => Muted,
            RxBrushRole.Ok => Ok,
            RxBrushRole.Danger => Danger,
            RxBrushRole.DangerBg => DangerBg,
            RxBrushRole.Fill => Fill,
            RxBrushRole.Cmd => Cmd,
            RxBrushRole.Tail => Tail,
            RxBrushRole.TintText => TintText,
            RxBrushRole.FilterMatchBg => FilterMatchBg,
            RxBrushRole.FilterMatchRowBg => FilterMatchRowBg,
            RxBrushRole.Accent => Accent,
            _ => Rx,
        };
    }

    private readonly record struct RxSearchLineSnapshot(
        long LineId,
        string FullText,
        int BodyCharStart,
        int BodyCharLength,
        byte[]? RawBytes,
        bool IsHexBody,
        HexRenderSegment[]? HexSegments);

    private readonly record struct RxBackgroundMatchItem(long LineId, RxAdornerCharSpan[] Spans);

    private sealed class RxRenderedLineEntry
    {
        public long LineId { get; }
        public Paragraph Paragraph { get; }
        public string FullText { get; }
        public int CharCost { get; }
        public int BodyCharStart { get; }
        public int BodyCharLength { get; }
        public byte[]? RawBytes { get; }
        public bool IsHexBody { get; }
        public HexRenderSegment[]? HexSegments { get; }
        public string? ContinuationIndentPrefix { get; }
        public double BaseLeftPadding { get; }
        public RxBrushRole ParaFgRole { get; }
        public RxBrushRole ParaBgRole { get; }
        public RxBrushRole ParaBorderRole { get; }
        public bool HasTaggedRuns { get; }

        public RxRenderedLineEntry(
            long lineId,
            Paragraph paragraph,
            string fullText,
            int charCost,
            int bodyCharStart,
            int bodyCharLength,
            byte[]? rawBytes,
            bool isHexBody,
            HexRenderSegment[]? hexSegments,
            string? continuationIndentPrefix = null,
            double baseLeftPadding = 0.0,
            RxBrushRole paraFgRole = RxBrushRole.None,
            RxBrushRole paraBgRole = RxBrushRole.None,
            RxBrushRole paraBorderRole = RxBrushRole.None,
            bool hasTaggedRuns = false)
        {
            LineId = lineId;
            Paragraph = paragraph;
            FullText = fullText;
            CharCost = charCost;
            BodyCharStart = bodyCharStart;
            BodyCharLength = bodyCharLength;
            RawBytes = rawBytes;
            IsHexBody = isHexBody;
            HexSegments = hexSegments;
            ContinuationIndentPrefix = continuationIndentPrefix;
            BaseLeftPadding = baseLeftPadding;
            ParaFgRole = paraFgRole;
            ParaBgRole = paraBgRole;
            ParaBorderRole = paraBorderRole;
            HasTaggedRuns = hasTaggedRuns;
        }
    }

    private int _rxChars;
    private readonly List<RxRenderedLineEntry> _rxRenderedLines = new();
    private readonly List<RxFindMatchVisual> _rxFindMatches = new();
    private readonly Dictionary<(string FontSource, double FontSize, double Dpi, string Template), double> _continuationIndentCache = new();
    private RxBrushPalette _rxPalette;
    private bool _rxPaletteInitialized;
    private bool _rxPaletteRefreshScheduled;
    private bool _isWindowClosed;
    private long _nextRxLineId = 1;
    private int _rxCurrentMatchIndex = -1;
    private RxTextSearch _rxCurrentSearch = RxTextSearch.Compile(null);
    private RxFindHighlightAdorner? _rxFindAdorner;
    private DispatcherTimer? _rxFindDebounceTimer;
    private DispatcherTimer? _rxHiddenCountTimer;
    private bool _rxFindOpen;
    private bool _rxFindSuppressTextChanged;
    private bool _rxFindScrollOnNextFull;
    private int _rxFindScrollVersion;
    private int _rxFindGeneration;
    private CancellationTokenSource? _rxFindCts;
    private bool _rxFindMatchesCapped;
    private bool _rxFindTimedOut;
    private bool _rxFindSearching;
    private int _rxHiddenCountGeneration;
    private CancellationTokenSource? _rxHiddenCountCts;
    private bool _rxHiddenCountInFlight;
    private bool _rxHiddenCountPending;
    private long _lastHiddenCountTick;
    private int _cachedFullBufferMatchCount;
    private bool _cachedFullBufferCapped;
    private ScrollViewer? _rxScroll;
    private ScrollViewer? _multiFramesScroll;
    private bool _rxPinnedToBottom = true;
    private bool _rxSuppressScrollCheck;
    private bool _parseChipsDirty = true;
    private bool _isAnimatingView;
    private bool _rxPageWidthLocked;
    private readonly PopupToggleGuard _rxFilterHelpGuard;
    private readonly PopupToggleGuard _txHistoryGuard;

    // WM_DEVICECHANGE 串口热插拔 + WM_NCHITTEST HTMAXBUTTON (Win11 Snap Layouts)
    private const int WM_DEVICECHANGE = 0x0219;
    private const int DBT_DEVNODES_CHANGED = 0x0007;
    private const int DBT_DEVICEARRIVAL = 0x8000;
    private const int DBT_DEVICEREMOVECOMPLETE = 0x8004;
    private const int WM_NCHITTEST = 0x0084;
    private const int WM_NCLBUTTONDOWN = 0x00A1;
    private const int WM_NCLBUTTONUP = 0x00A2;
    private const int WM_NCMOUSELEAVE = 0x02A2;
    private const int HTMAXBUTTON = 9;
    private const int SM_CXSIZEFRAME = 32;
    private const int SM_CYSIZEFRAME = 33;
    private const int SM_CXPADDEDBORDER = 92;
    private bool _maxBtnNcPressed;
    private HwndSource? _wndHwndSource;
    private DispatcherTimer? _deviceChangeTimer;

    [DllImport("user32.dll")]
    private static extern int GetSystemMetrics(int nIndex);

    // 单窗内置子视图实例（首次访问懒加载，切换时常驻后台保活，关闭主窗时统一 Dispose）
    private TerminalViewPanel? _terminalPanel;
    private ChartViewPanel? _chartPanel;
    private TemplateViewPanel? _templatePanel;
    private ToolsViewPanel? _toolsPanel;

    // 侧栏卡片纵向拖拽状态（实时挤动让位 + 虚线圆角落位槽 + 抬起浮卡 + 归位回弹）
    private readonly record struct DragCardMetrics(Border Card, double BaseTop, double ActualH, double SlotH);

    private Border? _dragCard;
    private Point _cardDragStart;
    private double _cardDragGrabOffsetY;
    private bool _isDraggingCard;
    private int _dragOrigVisIdx = -1;
    private int _dragTargetVisIdx = -1;
    private double _dragBaseOriginY;
    private double _dragActualH;
    private double _dragSlotH;
    private List<DragCardMetrics> _dragVisibleCards = new();
    private List<DragCardMetrics> _dragOtherCards = new();
    private readonly Dictionary<Border, TranslateTransform> _cardDragTransforms = new();
    private readonly Dictionary<Border, double> _cardDragTargetY = new();
    private int _cardSettleVersion;

    // 信号线卡片方向挤出 / 挤入动画状态
    private bool _pinsShownState = true;
    private int _pinsAnimVersion;
    private double _lastPinsNaturalHeight = 106;

    // 可折叠侧栏卡片（帧解析 / 会话日志）下拉展开 / 收起动画状态
    private sealed class CollapsibleCardState
    {
        public bool IsExpanded;
        public int AnimVersion;
        public double LastNaturalHeight = 96;
        public bool FollowScrollOnExpand;
        public double ExpandHeaderHeight = 39.5;
    }

    private readonly CollapsibleCardState _parseCardState = new() { LastNaturalHeight = 116 };
    private readonly CollapsibleCardState _logCardState = new() { LastNaturalHeight = 82 };

    private double _colDragStartMouseX;
    private double _colDragStartContentW;
    private double _colDragStartTotalW;

    public static readonly DependencyProperty MultiFrameContentColWidthProperty =
        DependencyProperty.Register(nameof(MultiFrameContentColWidth), typeof(GridLength), typeof(MainWindow),
            new PropertyMetadata(new GridLength(1.6, GridUnitType.Star)));

    public GridLength MultiFrameContentColWidth
    {
        get => (GridLength)GetValue(MultiFrameContentColWidthProperty);
        set => SetValue(MultiFrameContentColWidthProperty, value);
    }

    public static readonly DependencyProperty MultiFrameNoteColWidthProperty =
        DependencyProperty.Register(nameof(MultiFrameNoteColWidth), typeof(GridLength), typeof(MainWindow),
            new PropertyMetadata(new GridLength(1.0, GridUnitType.Star)));

    public GridLength MultiFrameNoteColWidth
    {
        get => (GridLength)GetValue(MultiFrameNoteColWidthProperty);
        set => SetValue(MultiFrameNoteColWidthProperty, value);
    }

    // 右侧发送工具面板挤入 / 挤出动画状态与宽度驱动依赖属性
    private static readonly DependencyProperty ToolsAnimWidthProperty =
        DependencyProperty.Register(nameof(ToolsAnimWidth), typeof(double), typeof(MainWindow),
            new PropertyMetadata(0.0, OnToolsAnimWidthChanged));

    private double ToolsAnimWidth
    {
        get => (double)GetValue(ToolsAnimWidthProperty);
        set => SetValue(ToolsAnimWidthProperty, value);
    }

    private static readonly DependencyProperty ToolsResizeAnimWidthProperty =
        DependencyProperty.Register(nameof(ToolsResizeAnimWidth), typeof(double), typeof(MainWindow),
            new PropertyMetadata(DefaultToolsPanelWidth, OnToolsResizeAnimWidthChanged));

    private double ToolsResizeAnimWidth
    {
        get => (double)GetValue(ToolsResizeAnimWidthProperty);
        set => SetValue(ToolsResizeAnimWidthProperty, value);
    }

    private bool _toolsShownState = true;
    private bool _isAnimatingToolsPanel;
    private int _toolsAnimVersion;
    private double _toolsAnimTargetW = 444;

    // 左侧「会话配置」侧栏锁宽左缘挤出 / 挤入动画状态与宽度驱动依赖属性
    private static readonly DependencyProperty SidebarAnimWidthProperty =
        DependencyProperty.Register(nameof(SidebarAnimWidth), typeof(double), typeof(MainWindow),
            new PropertyMetadata(SidebarExpandedWidth, OnSidebarAnimWidthChanged));

    private double SidebarAnimWidth
    {
        get => (double)GetValue(SidebarAnimWidthProperty);
        set => SetValue(SidebarAnimWidthProperty, value);
    }

    private bool _sidebarCollapsedState;
    private bool _isAnimatingSidebar;
    private int _sidebarAnimVersion;

    private static readonly DependencyProperty SidebarScrollAnimOffsetProperty =
        DependencyProperty.Register(nameof(SidebarScrollAnimOffset), typeof(double), typeof(MainWindow),
            new PropertyMetadata(0.0, OnSidebarScrollAnimOffsetChanged));

    private double SidebarScrollAnimOffset
    {
        get => (double)GetValue(SidebarScrollAnimOffsetProperty);
        set => SetValue(SidebarScrollAnimOffsetProperty, value);
    }

    private static void OnSidebarScrollAnimOffsetChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is MainWindow win && win.SidebarScroll is not null)
            win.SidebarScroll.ScrollToVerticalOffset((double)e.NewValue);
    }

    private readonly Dictionary<string, Border> _cardMap;
    private readonly Dictionary<string, Button> _railBtnMap;

    public MainWindow()
    {
        InitializeComponent();
        _rxFilterHelpGuard = new PopupToggleGuard(RxFilterHelpPopup, this, () => RxFilterHelpBtn);
        _txHistoryGuard = new PopupToggleGuard(TxHistoryPopup, this, () => TxHistoryBtn);

        // 启用 Windows 11 DWM 原生圆角边框 + 投影 + 实时主题边框/深浅沉浸同步
        WindowChromeHelper.EnableRoundedCorners(this);

        _cardMap = new Dictionary<string, Border>(StringComparer.OrdinalIgnoreCase)
        {
            ["conn"] = CardConn,
            ["pins"] = CardPins,
            ["rxcfg"] = CardRxCfg,
            ["parse"] = CardParse,
            ["log"] = CardLog,
        };

        _railBtnMap = new Dictionary<string, Button>(StringComparer.OrdinalIgnoreCase)
        {
            ["conn"] = RailBtnConn,
            ["pins"] = RailBtnPins,
            ["rxcfg"] = RailBtnRxCfg,
            ["parse"] = RailBtnParse,
            ["log"] = RailBtnLog,
        };

        // 初始化各滑动分段切换器标签
        ConnModeSeg.ItemsSource = new[]
        {
            new SegmentItem("串口"),
            new SegmentItem("TCP"),
            new SegmentItem("SSH"),
        };
        SshAuthSeg.ItemsSource = new[]
        {
            new SegmentItem("密码"),
            new SegmentItem("私钥"),
        };
        RxFmtSeg.ItemsSource = new[]
        {
            new SegmentItem("文本"),
            new SegmentItem("HEX"),
        };
        TxFmtSeg.ItemsSource = new[]
        {
            new SegmentItem("文本"),
            new SegmentItem("HEX"),
        };
        ToolsTabSeg.ItemsSource = new[]
        {
            new SegmentItem("多帧发送"),
            new SegmentItem("自动应答"),
        };
        ToolsTabSeg.SelectionChanged += (_, idx) =>
        {
            MultiFrameView.Visibility = idx == 0 ? Visibility.Visible : Visibility.Collapsed;
            AutoReplyView.Visibility = idx == 1 ? Visibility.Visible : Visibility.Collapsed;
            if (idx == 0)
                UpdateMultiFramesMaxHeight();
        };

        // 清掉 RichTextBox 初始空段落并挂载现代圆角右键菜单、Adorner 查找高亮层与防抖/后台计数计时器
        RxOutput.Document.Blocks.Clear();
        RxOutput.ContextMenu = BuildRxContextMenu();
        RefreshRxBrushPalette();
        _rxFindDebounceTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(RxFindDebounceMs),
        };
        _rxFindDebounceTimer.Tick += (_, _) =>
        {
            _rxFindDebounceTimer.Stop();
            ExecuteRxFind(scrollToCurrent: true);
        };
        _rxHiddenCountTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(RxFindHiddenCountThrottleMs),
        };
        _rxHiddenCountTimer.Tick += (_, _) =>
        {
            _rxHiddenCountTimer.Stop();
            StartHiddenCountAsync();
        };
        RxOutput.Loaded += (_, _) =>
        {
            if (_rxScroll is null && RxOutput.Template?.FindName("PART_ContentHost", RxOutput) is ScrollViewer sv)
            {
                _rxScroll = sv;
                sv.ScrollChanged += RxScroll_Changed;
            }
            if (_rxFindAdorner is null && AdornerLayer.GetAdornerLayer(RxOutput) is { } layer)
            {
                _rxFindAdorner = new RxFindHighlightAdorner(RxOutput);
                layer.Add(_rxFindAdorner);
                if (_rxFindMatches.Count > 0)
                    _rxFindAdorner.UpdateMatches(_rxFindMatches, _rxCurrentMatchIndex, assumeOrdered: true);
            }
            if (_rxRenderedLines.Count > 0)
                RefreshContinuationIndents();
        };
        RxOutput.SizeChanged += (_, _) =>
        {
            if (_rxFindMatches.Count > 0)
                _rxFindAdorner?.ScheduleRender();
        };

        // 注册 WM_DEVICECHANGE 热插拔钩子（300ms 防抖静默刷新串口与可选自动重连）
        _deviceChangeTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(300),
        };
        _deviceChangeTimer.Tick += (_, _) =>
        {
            _deviceChangeTimer.Stop();
            if (DataContext is MainViewModel vmDev)
                _ = vmDev.HandleDeviceChangeAsync();
        };
        SourceInitialized += (_, _) =>
        {
            if (PresentationSource.FromVisual(this) is HwndSource src)
            {
                _wndHwndSource = src;
                src.AddHook(WndProcHook);
            }
            UpdateMaximizedFramePadding();
        };
        StateChanged += (_, _) => UpdateMaximizedFramePadding();
        DpiChanged += (_, _) =>
        {
            UpdateMaximizedFramePadding();
            RefreshContinuationIndents();
        };

        if (DataContext is MainViewModel vm)
        {
            SyncTxLineEndingImmediate(!vm.TxHexMode);
            SyncConnFormImmediate(vm.ConnTypeIndex);
            SyncSshAuthFormImmediate(vm.SshAuthIndex);
            RestoreWindowGeometry(vm);
            vm.RxRendered += OnRxRendered;
            vm.HostKeyChallenge += OnHostKeyChallenge;
            vm.PropertyChanged += OnVmPropertyChanged;
            vm.TemplatesChanged += OnTemplatesChanged;
            vm.Templates.CollectionChanged += OnTemplatesCollectionChanged;
            vm.CaptureRxText = () => new TextRange(RxOutput.Document.ContentStart, RxOutput.Document.ContentEnd).Text;
        }

        WindowCoordinator.Instance.ActiveViewChanged += OnActiveViewChanged;
        Appearance.Instance.PropertyChanged += OnAppearancePropertyChanged;
        Appearance.Instance.BatchCommitted += OnAppearanceBatchCommitted;
        PerformanceProfile.Instance.Changed += OnPerformanceProfileChanged;
        ApplyPerformanceShadowResources();

        Closing += (_, _) =>
        {
            // Closing 时 Win32 HWND 尚存活，Window.RestoreBounds 可读取最大化/最小化前的精确正常矩形
            if (DataContext is MainViewModel vmClosing)
                PersistWindowGeometry(vmClosing);
            if (ToolsSettings.IsInitialized)
                ToolsSettings.Instance.Flush();
            ConfigStorage.FlushAllPending();
        };

        Closed += (_, _) =>
        {
            _isWindowClosed = true;
            _deviceChangeTimer?.Stop();
            _rxFindDebounceTimer?.Stop();
            _rxHiddenCountTimer?.Stop();
            CancelRxFindTasks(resetHiddenCache: true);
            if (_rxFindAdorner is not null)
            {
                _rxFindAdorner.Detach();
                AdornerLayer.GetAdornerLayer(RxOutput)?.Remove(_rxFindAdorner);
                _rxFindAdorner = null;
            }
            if (_wndHwndSource is not null)
            {
                _wndHwndSource.RemoveHook(WndProcHook);
                _wndHwndSource = null;
            }
            BaudCombo.CloseDropDown();
            _txHistoryGuard.Close();
            _rxFilterHelpGuard.Close();
            _txHistoryGuard.Dispose();
            _rxFilterHelpGuard.Dispose();
            StopToolsResizeLoop(finalize: false);
            WindowCoordinator.Instance.ActiveViewChanged -= OnActiveViewChanged;
            Appearance.Instance.PropertyChanged -= OnAppearancePropertyChanged;
            Appearance.Instance.BatchCommitted -= OnAppearanceBatchCommitted;
            PerformanceProfile.Instance.Changed -= OnPerformanceProfileChanged;
            SupportStudio.UnreadCrashAcknowledged -= OnSupportUnreadCrashAcknowledged;

            (_terminalPanel as IDisposable)?.Dispose();
            (_chartPanel as IDisposable)?.Dispose();
            (_templatePanel as IDisposable)?.Dispose();
            (_toolsPanel as IDisposable)?.Dispose();
            _terminalPanel = null;
            _chartPanel = null;
            _templatePanel = null;
            _toolsPanel = null;

            if (DataContext is MainViewModel vm)
            {
                vm.RxRendered -= OnRxRendered;
                vm.HostKeyChallenge -= OnHostKeyChallenge;
                vm.PropertyChanged -= OnVmPropertyChanged;
                vm.TemplatesChanged -= OnTemplatesChanged;
                vm.Templates.CollectionChanged -= OnTemplatesCollectionChanged;
                vm.Dispose();
            }

            if (ToolsSettings.IsInitialized)
                ToolsSettings.Instance.Flush();
            ConfigStorage.FlushAllPending();
            AppLog.Flush();
        };

        // 实时平滑阻尼拉伸右侧多帧发送面板（与左侧「会话配置」同源缓动风格，零静态蓝框与硬跳变）
        FramesSplitter.DragStarted += (_, _) =>
        {
            if (_isAnimatingToolsPanel) return;
            StopToolsResizeLoop(finalize: false);
            CenterColDef.Width = new GridLength(1, GridUnitType.Star);
            var mouseInRoot = GetCursorXInRoot();
            var splitterLeft = FramesSplitter.TranslatePoint(new Point(0, 0), RootGrid).X;
            _dragGrabOffset = mouseInRoot - splitterLeft;
            _dragStartToolsW = ToolsColDef.ActualWidth > 1 ? ToolsColDef.ActualWidth : _toolsPanelWidth;
            _dragTargetToolsW = _dragStartToolsW;
            _dragDisplayToolsW = _dragStartToolsW;
            _isDraggingToolsResize = true;
            StartToolsResizeLoop();
        };
        FramesSplitter.DragDelta += (_, _) =>
        {
            if (!_isDraggingToolsResize) return;
            UpdateLiveToolsResizeTarget();
        };
        FramesSplitter.DragCompleted += (_, e) =>
        {
            if (!_isDraggingToolsResize) return;
            _isDraggingToolsResize = false;
            StopToolsResizeLoop(finalize: false);
            if (e.Canceled)
            {
                AnimateToolsResizeTo(_dragStartToolsW, durationMs: 220);
            }
            else
            {
                UpdateLiveToolsResizeTarget();
                var targetW = SnapWidth(ClampToolsWidth(_dragTargetToolsW));
                _toolsPanelWidth = targetW;
                AnimateToolsResizeTo(targetW, durationMs: 160);
                if (DataContext is MainViewModel vmResize)
                    PersistWindowGeometry(vmResize);
            }
        };

        Dispatcher.BeginInvoke(() =>
        {
            ApplySidebarCardOrder();
            RebuildParseChips();
            if (DataContext is MainViewModel vm)
            {
                SyncPinsCardImmediate(vm.IsSerial);
                SyncCollapsibleCardImmediate(_parseCardState, ParseBodyClip, ParseBodyContent, ParseBodyTranslate, vm.ParseEnabled);
                SyncCollapsibleCardImmediate(_logCardState, LogBodyClip, LogBodyContent, LogBodyTranslate, vm.LogEnabled);
                SyncTxLineEndingImmediate(!vm.TxHexMode);
                SyncConnFormImmediate(vm.ConnTypeIndex);
                SyncSshAuthFormImmediate(vm.SshAuthIndex);
            }
            ApplySidebarCollapsedStateImmediate();
            SwitchActiveView(WindowCoordinator.Instance.ActiveView);
            UpdateLayout();
            if (TxLineEndingHost.Visibility == Visibility.Visible && TxLineEndingInner.ActualWidth > 1)
                _lastTxLineEndingWidth = TxLineEndingInner.ActualWidth;
            RefreshCenterColumnConstraints(clampStoredToolsWidth: true);
            ApplyToolsPanelStateImmediate();
            UpdateMultiFramesMaxHeight();
            UpdateSendHeaderHint();
            TitleBar.BindUpdateFlyout(UpdateStudio);
            TitleBar.BindSupportFlyout(SupportStudio);
            SupportStudio.SetContextProvider(GetSupportEnvironmentContext);
            SupportStudio.UnreadCrashAcknowledged += OnSupportUnreadCrashAcknowledged;
            UpdateService.Instance.ScheduleStartupCheck();
            ScheduleStartupUnreadCrashCheck();
        }, DispatcherPriority.Loaded);
    }

    private (string ActiveViewName, string ConnectionSummary) GetSupportEnvironmentContext()
    {
        var activeViewName = WindowCoordinator.Instance.ActiveView switch
        {
            AppWindowKind.Debug => "调试",
            AppWindowKind.Terminal => "终端",
            AppWindowKind.Chart => "图表",
            AppWindowKind.Template => "模板",
            AppWindowKind.Tools => "工具",
            _ => "调试",
        };

        var parts = new List<string>(3);
        if (DataContext is MainViewModel vm)
        {
            if (vm.IsPortOpen)
            {
                var linkText = string.IsNullOrWhiteSpace(vm.MainLinkBadgeText) ? "已连接" : vm.MainLinkBadgeText.Trim();
                parts.Add(linkText);
            }
            else
            {
                parts.Add("未连接");
            }
            if (vm.LogEnabled)
                parts.Add("会话日志录制中");
        }
        else
        {
            parts.Add("未连接");
        }

        if (_terminalPanel is { ActiveStandaloneSessionCount: > 0 } tp)
            parts.Add($"独立终端 {tp.ActiveStandaloneSessionCount} 个");

        return (activeViewName, string.Join(" · ", parts));
    }

    private void ScheduleStartupUnreadCrashCheck()
    {
        _ = Task.Run(() =>
        {
            try
            {
                return DiagnosticSupportService.Default.DetectUnreadCrash();
            }
            catch (Exception ex)
            {
                AppLog.Warn("启动未读崩溃日志检测失败", ex);
                return null;
            }
        }).ContinueWith(t =>
        {
            if (_isWindowClosed || !t.IsCompletedSuccessfully)
                return;

            var summary = t.Result;
            Dispatcher.InvokeAsync(() =>
            {
                if (_isWindowClosed)
                    return;

                SupportStudio.SetUnreadCrashSummary(summary);
                TitleBar.SetUnreadCrashIndicator(
                    summary is { CrashCount: > 0 },
                    summary is { CrashCount: > 0 }
                        ? $"反馈与日志（检测到 {summary.CrashCount} 份未处理的异常/卡顿日志）"
                        : null);
            }, DispatcherPriority.Background);
        }, TaskScheduler.Default);
    }

    private void OnSupportUnreadCrashAcknowledged(object? sender, EventArgs e)
    {
        TitleBar.SetUnreadCrashIndicator(false);
    }

    /// <summary>检查当前是否存在活跃连接、日志录制或独立终端会话，供在线自更新重启前弹出友好二次确认。</summary>
    public string? GetActiveWorkSummaryForRestart()
    {
        var parts = new List<string>(3);
        if (DataContext is MainViewModel vm)
        {
            if (vm.IsPortOpen)
                parts.Add($"主连接已打开（{vm.MainLinkBadgeText}）");
            if (vm.LogEnabled)
                parts.Add("主会话日志正在录制");
        }
        if (_terminalPanel is { ActiveStandaloneSessionCount: > 0 } tp)
        {
            parts.Add($"{tp.ActiveStandaloneSessionCount} 个独立终端会话运行中");
        }
        return parts.Count > 0 ? string.Join("、", parts) : null;
    }

    // ==================== 窗口与关键面板几何恢复/持久化 + 动态 MinWidth ====================

    private void RestoreWindowGeometry(MainViewModel vm)
    {
        var g = vm.SavedWindowGeometry;
        _restoringGeometry = true;
        try
        {
            if (g.ToolsPanelWidth is { } tw && double.IsFinite(tw) && tw >= ToolsPanelMinWidth)
                _toolsPanelWidth = Math.Clamp(tw, ToolsPanelMinWidth, 900);

            if (g.ComposerHeight is { } ch && double.IsFinite(ch) && ch >= 136)
                ComposerRowDef.Height = new GridLength(Math.Clamp(ch, 136, 380));

            if (g.MultiFrameContentWeight is { } cw && g.MultiFrameNoteWeight is { } nw &&
                double.IsFinite(cw) && double.IsFinite(nw) && cw >= 0.1 && nw >= 0.1)
            {
                MultiFrameContentColWidth = new GridLength(cw, GridUnitType.Star);
                MultiFrameNoteColWidth = new GridLength(nw, GridUnitType.Star);
            }

            var narrowThreshold = EffectiveNarrowLayoutThreshold();
            var maxW = Math.Max(narrowThreshold, SystemParameters.VirtualScreenWidth);
            var maxH = Math.Max(640.0, SystemParameters.VirtualScreenHeight);
            var targetW = g.WindowWidth is { } sw && double.IsFinite(sw) ? Math.Clamp(sw, 680.0, maxW) : Width;
            var targetH = g.WindowHeight is { } sh && double.IsFinite(sh) ? Math.Clamp(sh, MinHeight, maxH) : Height;

            // 若恢复的窗口宽 < EffectiveNarrowLayoutThreshold() 且左右栏双开，启动前自动收起左栏为窄轨，支持 960px 半屏启动零裁切
            if (targetW < narrowThreshold && !vm.SidebarCollapsed && vm.ShowFramesPanel)
            {
                _autoAdjustingPanels = true;
                try { vm.SidebarCollapsed = true; }
                finally { _autoAdjustingPanels = false; }
            }

            UpdateDynamicMinWidth();
            targetW = Math.Max(targetW, MinWidth);

            if (g.WindowLeft is { } sl && g.WindowTop is { } st &&
                IsWindowRectVisibleOnAnyMonitor(sl, st, targetW, targetH))
            {
                WindowStartupLocation = WindowStartupLocation.Manual;
                Left = sl;
                Top = st;
                Width = targetW;
                Height = targetH;
            }
            else if (g.WindowWidth.HasValue && g.WindowHeight.HasValue)
            {
                WindowStartupLocation = WindowStartupLocation.CenterScreen;
                Width = Math.Min(targetW, Math.Max(MinWidth, SystemParameters.WorkArea.Width));
                Height = Math.Min(targetH, Math.Max(MinHeight, SystemParameters.WorkArea.Height));
            }

            if (g.WindowMaximized)
                WindowState = WindowState.Maximized;
        }
        finally
        {
            _restoringGeometry = false;
        }
    }

    private void PersistWindowGeometry(MainViewModel vm)
    {
        var isMax = WindowState == WindowState.Maximized;
        var bounds = WindowState == WindowState.Normal
            ? new Rect(Left, Top, Width, Height)
            : RestoreBounds;
        var hasValidBounds = !bounds.IsEmpty
                             && double.IsFinite(bounds.Left) && double.IsFinite(bounds.Top)
                             && bounds.Left > -20000 && bounds.Top > -20000
                             && bounds.Width >= 400 && bounds.Height >= 300;
        if (!hasValidBounds && WindowState == WindowState.Normal)
        {
            bounds = new Rect(
                Left, Top,
                ActualWidth > 0 ? ActualWidth : Width,
                ActualHeight > 0 ? ActualHeight : Height);
            hasValidBounds = double.IsFinite(bounds.Left) && double.IsFinite(bounds.Top)
                             && bounds.Left > -20000 && bounds.Top > -20000
                             && bounds.Width >= 400 && bounds.Height >= 300;
        }

        var toolsW = !_isAnimatingToolsPanel && vm.ShowFramesPanel &&
                     ToolsColDef.Width.IsAbsolute && ToolsColDef.Width.Value >= ToolsPanelMinWidth
            ? ToolsColDef.Width.Value
            : _toolsPanelWidth;

        var composerH = ComposerRowDef.Height.IsAbsolute
            ? ComposerRowDef.Height.Value
            : (ComposerRowDef.ActualHeight > 1 ? ComposerRowDef.ActualHeight : 168.0);
        composerH = Math.Clamp(composerH, 136, 380);

        vm.SaveWindowGeometry(
            hasValidBounds ? bounds.Left : double.NaN,
            hasValidBounds ? bounds.Top : double.NaN,
            hasValidBounds ? bounds.Width : double.NaN,
            hasValidBounds ? bounds.Height : double.NaN,
            isMax,
            toolsW, composerH,
            MultiFrameContentColWidth.Value, MultiFrameNoteColWidth.Value);
    }

    private double GetEffectiveCenterMinWidth()
    {
        var fontScale = Math.Max(1.0, Appearance.Instance.EffectiveFontSize / Appearance.DefaultUiFontSizeValue);
        var targetLineEndingW = Math.Max(70.0 * fontScale, _lastTxLineEndingWidth);

        var sendNeeded = 0.0;
        if (SendHeaderLeft is not null)
        {
            if (SendHeaderLeft.ActualWidth > 1.0)
            {
                var sendLeftW = SendHeaderLeft.ActualWidth;
                var curLineEndingW = TxLineEndingHost is { Visibility: Visibility.Visible }
                    ? TxLineEndingHost.ActualWidth
                    : 0.0;
                var extraLineEndingW = Math.Max(0.0, targetLineEndingW - curLineEndingW);
                sendNeeded = sendLeftW + extraLineEndingW + SendHeaderChromeSafety;
            }
            else if (SendHeaderLeft.DesiredSize.Width > 1.0)
            {
                var sendLeftW = SendHeaderLeft.DesiredSize.Width;
                var curLineEndingW = TxLineEndingHost is { Visibility: Visibility.Visible }
                    ? TxLineEndingHost.DesiredSize.Width
                    : 0.0;
                var extraLineEndingW = Math.Max(0.0, targetLineEndingW - curLineEndingW);
                sendNeeded = sendLeftW + extraLineEndingW + SendHeaderChromeSafety;
            }
            else
            {
                sendNeeded = 250.0 + Math.Max(68.0, 56.0 * fontScale) + targetLineEndingW + SendHeaderChromeSafety;
            }
        }

        var rxNeeded = 0.0;
        if (RxHeaderLeft is not null && RxHeaderRight is not null)
        {
            var rxLeftW = Math.Max(RxHeaderLeft.ActualWidth, RxHeaderLeft.DesiredSize.Width);
            var rxRightW = Math.Max(RxHeaderRight.ActualWidth, RxHeaderRight.DesiredSize.Width);
            if (rxLeftW > 1.0 && rxRightW > 1.0)
                rxNeeded = rxLeftW + rxRightW + RxFilterColumnMinWidth + RxHeaderChromeSafety;
        }

        return Math.Ceiling(Math.Max(CenterColumnMinWidth, Math.Max(sendNeeded, rxNeeded)));
    }

    private double SyncCenterColMinWidth()
    {
        var centerMin = GetEffectiveCenterMinWidth();
        if (CenterColDef is not null && Math.Abs(CenterColDef.MinWidth - centerMin) >= 0.5)
            CenterColDef.MinWidth = centerMin;
        return centerMin;
    }

    private double EffectiveNarrowLayoutThreshold()
    {
        var centerMin = GetEffectiveCenterMinWidth();
        return SidebarExpandedWidth + SidebarGapWidth + centerMin + SplitterWidth + DefaultToolsPanelWidth + WindowChromeSafety;
    }

    private void UpdateDynamicMinWidth()
    {
        var centerMin = SyncCenterColMinWidth();
        if (DataContext is not MainViewModel vm) return;
        var leftOpen = !vm.SidebarCollapsed;
        var rightOpen = vm.ShowFramesPanel;
        var targetMin = (leftOpen, rightOpen) switch
        {
            (true, true) => SidebarExpandedWidth + SidebarGapWidth + centerMin + SplitterWidth + ToolsPanelMinWidth + WindowChromeSafety,
            (false, true) => SidebarCollapsedWidth + SidebarGapWidth + centerMin + SplitterWidth + ToolsPanelMinWidth + WindowChromeSafety,
            (true, false) => Math.Max(860.0, SidebarExpandedWidth + SidebarGapWidth + centerMin + WindowChromeSafety),
            (false, false) => Math.Max(680.0, SidebarCollapsedWidth + SidebarGapWidth + centerMin + WindowChromeSafety),
        };
        if (TitleBar is not null)
        {
            var frameExtra = WindowState != WindowState.Maximized
                             && ActualWidth > 1.0
                             && TitleBar.ActualWidth > 1.0
                             && ActualWidth >= TitleBar.ActualWidth
                ? Math.Clamp(ActualWidth - TitleBar.ActualWidth, 0.0, 24.0)
                : 16.0;
            targetMin = Math.Max(targetMin, Math.Ceiling(TitleBar.GetMinimumRequiredWidth() + frameExtra));
        }
        if (Math.Abs(MinWidth - targetMin) >= 0.5)
            MinWidth = targetMin;
    }

    private void RefreshCenterColumnConstraints(bool clampStoredToolsWidth = false)
    {
        SyncCenterColMinWidth();

        if (IsLoaded && !_restoringGeometry && !_autoAdjustingPanels &&
            ActualWidth > 1 && ActualWidth < EffectiveNarrowLayoutThreshold() &&
            DataContext is MainViewModel vm && !vm.SidebarCollapsed && vm.ShowFramesPanel)
        {
            _autoAdjustingPanels = true;
            try { vm.SidebarCollapsed = true; }
            finally { _autoAdjustingPanels = false; }
        }

        UpdateDynamicMinWidth();

        if (clampStoredToolsWidth && (RootGrid is { ActualWidth: > 1 } || RootTargetWidth() > 1))
            _toolsPanelWidth = SnapWidth(ClampToolsWidth(_toolsPanelWidth));

        ClampToolsColumnOnLayoutChange();
    }

    private static double GetSystemDpiScale()
    {
        try
        {
            var dpi = GetDpiForSystem();
            if (dpi >= 96) return dpi / 96.0;
        }
        catch { /* 旧系统兜底 */ }
        return 1.0;
    }

    private static bool IsWindowRectVisibleOnAnyMonitor(double leftDip, double topDip, double widthDip, double heightDip)
    {
        if (!double.IsFinite(leftDip) || !double.IsFinite(topDip) ||
            !double.IsFinite(widthDip) || !double.IsFinite(heightDip) ||
            widthDip < 400 || heightDip < 300)
            return false;

        // 1. VirtualScreen DIP 边界校验
        var vLeft = SystemParameters.VirtualScreenLeft;
        var vTop = SystemParameters.VirtualScreenTop;
        var vRight = vLeft + SystemParameters.VirtualScreenWidth;
        var vBottom = vTop + SystemParameters.VirtualScreenHeight;
        var dipOverlapW = Math.Min(leftDip + widthDip, vRight) - Math.Max(leftDip, vLeft);
        var dipOverlapH = Math.Min(topDip + heightDip, vBottom) - Math.Max(topDip, vTop);
        if (dipOverlapW < 120 || dipOverlapH < 60)
            return false;

        // 2. Win32 MonitorFromRect + GetMonitorInfo 校验（防副屏拔出或异形屏空洞导致窗体离屏丢失）
        var scale = GetSystemDpiScale();
        var rc = new RECT
        {
            Left = (int)Math.Round(leftDip * scale),
            Top = (int)Math.Round(topDip * scale),
            Right = (int)Math.Round((leftDip + widthDip) * scale),
            Bottom = (int)Math.Round((topDip + heightDip) * scale),
        };
        var hMon = MonitorFromRect(ref rc, MONITOR_DEFAULTTONULL);
        if (hMon == IntPtr.Zero) return false;

        var mi = new MONITORINFO { cbSize = Marshal.SizeOf<MONITORINFO>() };
        if (!GetMonitorInfo(hMon, ref mi)) return true;

        var overlapX = Math.Min(rc.Right, mi.rcWork.Right) - Math.Max(rc.Left, mi.rcWork.Left);
        var titleVisible = rc.Top >= mi.rcWork.Top - (int)Math.Round(12 * scale)
                           && rc.Top <= mi.rcWork.Bottom - (int)Math.Round(44 * scale);
        return overlapX >= (int)Math.Round(120 * scale) && titleVisible;
    }

    private void ComposerSplitter_DragCompleted(object sender, DragCompletedEventArgs e)
    {
        if (DataContext is MainViewModel vm)
            PersistWindowGeometry(vm);
    }

    // ==================== 单窗五视图原地切换（零新窗口） ====================

    private static readonly AppWindowKind[] AllViewKinds =
    {
        AppWindowKind.Debug,
        AppWindowKind.Terminal,
        AppWindowKind.Chart,
        AppWindowKind.Template,
        AppWindowKind.Tools,
    };

    private AppWindowKind? _displayedView;
    private int _viewAnimVersion;

    private (FrameworkElement Host, TranslateTransform Translate) GetViewSlot(AppWindowKind view) => view switch
    {
        AppWindowKind.Terminal => (TerminalViewWrap, TerminalViewTranslate),
        AppWindowKind.Chart => (ChartViewWrap, ChartViewTranslate),
        AppWindowKind.Template => (TemplateViewWrap, TemplateViewTranslate),
        AppWindowKind.Tools => (ToolsViewWrap, ToolsViewTranslate),
        _ => (DebugViewHost, DebugViewTranslate),
    };

    private static int GetViewOrder(AppWindowKind view) => view switch
    {
        AppWindowKind.Debug => 0,
        AppWindowKind.Terminal => 1,
        AppWindowKind.Chart => 2,
        AppWindowKind.Template => 3,
        AppWindowKind.Tools => 4,
        _ => 0,
    };

    private BitmapCache? CreateHiDpiBitmapCache()
        => PerformanceProfile.Instance.AnimationsEnabled
            ? new(Math.Clamp(DeviceScale(), 1.0, 4.0))
            : null;

    private void SyncTransitionOptimizationState()
    {
        var squeezeActive = _isAnimatingSidebar || _isAnimatingToolsPanel || _isAnimatingToolsResize;
        if (squeezeActive != _rxPageWidthLocked)
        {
            _rxPageWidthLocked = squeezeActive;
            if (RxOutput?.Document is { } doc)
            {
                doc.PageWidth = squeezeActive
                    ? Math.Max(80.0, RxOutput.ViewportWidth > 1 ? RxOutput.ViewportWidth : Math.Max(80.0, RxOutput.ActualWidth - 24.0))
                    : double.NaN;
            }
            if (!squeezeActive && _rxFindMatches.Count > 0)
                _rxFindAdorner?.ScheduleRender();
        }

        if (DataContext is MainViewModel vm)
            vm.IsUiTransitioning = squeezeActive || _isAnimatingView;
    }

    private void ClearViewAnimation(FrameworkElement host, TranslateTransform tr)
    {
        host.BeginAnimation(OpacityProperty, null);
        tr.BeginAnimation(TranslateTransform.XProperty, null);
        host.CacheMode = null;
    }

    private void EnsureViewPanelCreated(AppWindowKind view, MainViewModel vm, out bool newlyCreated)
    {
        newlyCreated = false;
        switch (view)
        {
            case AppWindowKind.Terminal when _terminalPanel is null:
                _terminalPanel = new TerminalViewPanel(vm);
                TerminalViewHost.Content = _terminalPanel;
                newlyCreated = true;
                break;

            case AppWindowKind.Chart when _chartPanel is null:
                _chartPanel = new ChartViewPanel(vm);
                ChartViewHost.Content = _chartPanel;
                newlyCreated = true;
                break;

            case AppWindowKind.Template when _templatePanel is null:
                _templatePanel = new TemplateViewPanel(vm);
                TemplateViewHost.Content = _templatePanel;
                newlyCreated = true;
                break;

            case AppWindowKind.Tools when _toolsPanel is null:
                _toolsPanel = new ToolsViewPanel();
                ToolsViewHost.Content = _toolsPanel;
                newlyCreated = true;
                break;
        }
    }

    private void OnActiveViewChanged(AppWindowKind view)
        => Dispatcher.InvokeAsync(() => SwitchActiveView(view));

    private void SwitchActiveView(AppWindowKind view)
    {
        if (DataContext is not MainViewModel vm) return;

        if (view != AppWindowKind.Debug)
        {
            BaudCombo.CloseDropDown();
            RxColorPop.Close();
            _txHistoryGuard.Close();
            _rxFilterHelpGuard.Close();
            if (_isDraggingToolsResize || _isToolsResizeLoopActive || _isAnimatingToolsResize)
            {
                _isDraggingToolsResize = false;
                StopToolsResizeLoop(finalize: true);
            }
            if (_isAnimatingToolsPanel)
                ApplyToolsPanelStateImmediate();
            if (_isAnimatingSidebar)
                ApplySidebarCollapsedStateImmediate();
        }

        EnsureViewPanelCreated(view, vm, out var newlyCreated);

        // 离开图表视图时兜底关闭按需波形实时编码
        if (view != AppWindowKind.Chart)
            vm.IsWaveViewActive = false;

        // 「发送工具」按钮仅在调试视图显示
        TitleBar.ShowExtraContent = view == AppWindowKind.Debug;
        TitleBar.RefreshLayout();
        UpdateDynamicMinWidth();
        if (view == AppWindowKind.Debug)
            UpdateStatusBarLayout();
        ApplyActiveViewBackground(view);

        var prevView = _displayedView;
        _displayedView = view;
        var version = ++_viewAnimVersion;

        var canAnimate = IsLoaded
            && PerformanceProfile.Instance.AnimationsEnabled
            && prevView is AppWindowKind prev
            && prev != view
            && ViewHostGrid.ActualWidth > 40;

        if (!canAnimate)
        {
            _isAnimatingView = false;
            foreach (var kind in AllViewKinds)
            {
                var (h, tr) = GetViewSlot(kind);
                ClearViewAnimation(h, tr);
                tr.X = 0;
                h.Opacity = 1;
                h.IsHitTestVisible = kind == view;
                Panel.SetZIndex(h, kind == view ? 2 : 0);
                h.Visibility = kind == view ? Visibility.Visible : Visibility.Collapsed;
            }
            SyncTransitionOptimizationState();
        }
        else
        {
            var prevKind = prevView!.Value;
            var dir = GetViewOrder(view) > GetViewOrder(prevKind) ? 1.0 : -1.0;
            var travel = Math.Clamp(ViewHostGrid.ActualWidth * 0.22, 120.0, 260.0);
            var outTravel = travel * 0.65;

            // 先收起既非旧视图也非新视图的残留层，防止连点多页签叠层
            foreach (var kind in AllViewKinds)
            {
                if (kind == view || kind == prevKind) continue;
                var (h, tr) = GetViewSlot(kind);
                ClearViewAnimation(h, tr);
                tr.X = 0;
                h.Opacity = 1;
                h.IsHitTestVisible = false;
                Panel.SetZIndex(h, 0);
                h.Visibility = Visibility.Collapsed;
            }

            var (outHost, outTr) = GetViewSlot(prevKind);
            var (inHost, inTr) = GetViewSlot(view);

            var outStartX = outTr.X;
            var outStartOp = outHost.Opacity;

            var inWasVisible = inHost.Visibility == Visibility.Visible;
            var inStartX = inWasVisible ? inTr.X : dir * travel;
            var inStartOp = inWasVisible ? inHost.Opacity : 0.0;

            ClearViewAnimation(outHost, outTr);
            ClearViewAnimation(inHost, inTr);

            outHost.IsHitTestVisible = false;
            Panel.SetZIndex(outHost, 1);
            outHost.Visibility = Visibility.Visible;
            outTr.X = outStartX;
            outHost.Opacity = outStartOp;

            inHost.IsHitTestVisible = true;
            Panel.SetZIndex(inHost, 2);
            inHost.Visibility = Visibility.Visible;
            inTr.X = inStartX;
            inHost.Opacity = inStartOp;

            void StartTransition()
            {
                if (version != _viewAnimVersion) return;

                _isAnimatingView = true;
                outHost.CacheMode = CreateHiDpiBitmapCache();
                inHost.CacheMode = CreateHiDpiBitmapCache();
                SyncTransitionOptimizationState();

                var durIn = TimeSpan.FromMilliseconds(250);
                var durOut = TimeSpan.FromMilliseconds(230);

                var animOutX = new DoubleAnimation(outStartX, -dir * outTravel, durOut) { EasingFunction = CubicOut };
                var animOutO = new DoubleAnimation(outStartOp, 0.0, TimeSpan.FromMilliseconds(190)) { EasingFunction = CubicOut };

                var animInX = new DoubleAnimation(inStartX, 0.0, durIn) { EasingFunction = CubicOut };
                var animInO = new DoubleAnimation(inStartOp, 1.0, TimeSpan.FromMilliseconds(200)) { EasingFunction = CubicOut };

                animOutX.Completed += (_, _) =>
                {
                    if (version != _viewAnimVersion) return;
                    ClearViewAnimation(outHost, outTr);
                    outTr.X = 0;
                    outHost.Opacity = 1;
                    outHost.Visibility = Visibility.Collapsed;
                    Panel.SetZIndex(outHost, 0);
                };

                animInX.Completed += (_, _) =>
                {
                    if (version != _viewAnimVersion) return;
                    _isAnimatingView = false;
                    ClearViewAnimation(inHost, inTr);
                    inTr.X = 0;
                    inHost.Opacity = 1;
                    SyncTransitionOptimizationState();
                };

                outTr.BeginAnimation(TranslateTransform.XProperty, animOutX);
                outHost.BeginAnimation(OpacityProperty, animOutO);
                inTr.BeginAnimation(TranslateTransform.XProperty, animInX);
                inHost.BeginAnimation(OpacityProperty, animInO);
            }

            if (newlyCreated)
                Dispatcher.BeginInvoke(StartTransition, DispatcherPriority.Loaded);
            else
                StartTransition();
        }

        if (view == AppWindowKind.Debug)
        {
            RebuildParseChipsIfDirty();
            Dispatcher.BeginInvoke(() =>
            {
                RefreshCenterColumnConstraints();
                if (_rxFindMatches.Count > 0)
                    _rxFindAdorner?.ScheduleRender();
            }, DispatcherPriority.Loaded);
        }
    }

    private void OnAppearancePropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName is nameof(Appearance.MainBgHex)
            or nameof(Appearance.TerminalBgHex)
            or nameof(Appearance.ChartBgHex)
            or nameof(Appearance.TemplateBgHex)
            or nameof(Appearance.ToolsBgHex))
        {
            Dispatcher.InvokeAsync(() => ApplyActiveViewBackground(WindowCoordinator.Instance.ActiveView));
        }

        if (string.IsNullOrEmpty(e.PropertyName)
            || e.PropertyName is nameof(Appearance.UiFontSize) or nameof(Appearance.UiFontFamily))
        {
            var fontScale = Math.Max(1.0, Appearance.Instance.EffectiveFontSize / Appearance.DefaultUiFontSizeValue);
            _lastTxLineEndingWidth = 70.0 * fontScale;
            Dispatcher.BeginInvoke(() =>
            {
                if (!_isAnimatingTxLineEnding && TxLineEndingHost is { Visibility: Visibility.Visible } && TxLineEndingInner is { ActualWidth: > 1 })
                    _lastTxLineEndingWidth = TxLineEndingInner.ActualWidth;
                RefreshCenterColumnConstraints();
                UpdateSendHeaderHint();
                UpdateStatusBarLayout();
                RefreshContinuationIndents();
            }, DispatcherPriority.Loaded);
        }

        if (!Appearance.Instance.IsBatchUpdating
            && (string.IsNullOrEmpty(e.PropertyName)
                || e.PropertyName is nameof(Appearance.RxHex)
                or nameof(Appearance.TxHex)
                or nameof(Appearance.AutoHex)
                or nameof(Appearance.MutedHex)
                or nameof(Appearance.OkHex)
                or nameof(Appearance.ErrHex)
                or nameof(Appearance.DangerBgHex)
                or nameof(Appearance.FillHex)
                or nameof(Appearance.CmdHex)
                or nameof(Appearance.TailHex)
                or nameof(Appearance.TintTextHex)
                or nameof(Appearance.FilterMatchBgHex)
                or nameof(Appearance.FilterMatchRowBgHex)
                or nameof(Appearance.AccentHex)
                or nameof(Appearance.ActivePresetName)))
        {
            ScheduleRxPaletteBrushRefresh();
        }
    }

    private void OnAppearanceBatchCommitted()
        => ScheduleRxPaletteBrushRefresh();

    private void ApplyPerformanceShadowResources()
    {
        var profile = PerformanceProfile.Instance;
        profile.ApplyShadowResources(Application.Current?.Resources);
        profile.ApplyShadowResources(Resources);
    }

    private void OnPerformanceProfileChanged(object? sender, EventArgs e)
    {
        if (_isWindowClosed) return;
        Dispatcher.BeginInvoke(DispatcherPriority.Background, () =>
        {
            if (_isWindowClosed) return;
            ApplyPerformanceShadowResources();
            if (_rxChars > EffectiveRxTrimThreshold || _rxRenderedLines.Count > EffectiveMaxRenderedParagraphs)
            {
                RxOutput.BeginChange();
                bool matchesChanged;
                try { matchesChanged = TrimIfNeeded(); }
                finally { RxOutput.EndChange(); }
                if (_rxFindOpen && matchesChanged)
                {
                    _rxFindAdorner?.UpdateMatches(_rxFindMatches, _rxCurrentMatchIndex, assumeOrdered: true);
                    UpdateRxFindCounterUi();
                }
            }
        });
    }

    private void ApplyActiveViewBackground(AppWindowKind view)
    {
        var ap = Appearance.Instance;
        var hex = view switch
        {
            AppWindowKind.Terminal => ap.TerminalBgHex,
            AppWindowKind.Chart => ap.ChartBgHex,
            AppWindowKind.Template => ap.TemplateBgHex,
            AppWindowKind.Tools => ap.ToolsBgHex,
            _ => ap.MainBgHex,
        };
        var brush = new SolidColorBrush(Appearance.ParseColorOrDefault(hex, Colors.WhiteSmoke));
        brush.Freeze();
        Background = brush;
    }

    // ==================== VM 属性变化响应 ====================

    private void OnVmPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (!IsLoaded) return;

        switch (e.PropertyName)
        {
            case nameof(MainViewModel.IsSerial):
                if (DataContext is MainViewModel vm)
                    AnimatePinsCard(vm.IsSerial);
                break;
            case nameof(MainViewModel.ParseEnabled):
                if (DataContext is MainViewModel vmParse)
                    AnimateCollapsibleCard(_parseCardState, CardParse, ParseBodyClip, ParseBodyMeasureHost, ParseBodyContent, ParseBodyTranslate, vmParse.ParseEnabled);
                break;
            case nameof(MainViewModel.LogEnabled):
                if (DataContext is MainViewModel vmLog)
                    AnimateCollapsibleCard(_logCardState, CardLog, LogBodyClip, LogBodyMeasureHost, LogBodyContent, LogBodyTranslate, vmLog.LogEnabled);
                break;
            case nameof(MainViewModel.ShowFramesPanel):
                if (DataContext is MainViewModel vmTools)
                {
                    if (vmTools.ShowFramesPanel && !_autoAdjustingPanels &&
                        ActualWidth > 1 && ActualWidth < EffectiveNarrowLayoutThreshold() && !vmTools.SidebarCollapsed)
                    {
                        _autoAdjustingPanels = true;
                        try { vmTools.SidebarCollapsed = true; }
                        finally { _autoAdjustingPanels = false; }
                    }
                    UpdateDynamicMinWidth();
                    AnimateToolsPanel(vmTools.ShowFramesPanel);
                }
                break;
            case nameof(MainViewModel.SidebarCollapsed):
                if (DataContext is MainViewModel vmSide)
                {
                    if (!vmSide.SidebarCollapsed && !_autoAdjustingPanels &&
                        ActualWidth > 1 && ActualWidth < EffectiveNarrowLayoutThreshold() && vmSide.ShowFramesPanel)
                    {
                        _autoAdjustingPanels = true;
                        try { vmSide.ShowFramesPanel = false; }
                        finally { _autoAdjustingPanels = false; }
                    }
                    UpdateDynamicMinWidth();
                    AnimateSidebarCollapsed(vmSide.SidebarCollapsed);
                }
                break;
            case nameof(MainViewModel.SidebarCardOrder):
                ApplySidebarCardOrder();
                break;
            case nameof(MainViewModel.TxHexMode):
                if (DataContext is MainViewModel vmTxMode)
                    AnimateTxLineEnding(!vmTxMode.TxHexMode);
                break;
            case nameof(MainViewModel.ConnTypeIndex):
                if (DataContext is MainViewModel vmConn)
                    AnimateConnForm(vmConn.ConnTypeIndex);
                break;
            case nameof(MainViewModel.SshAuthIndex):
                if (DataContext is MainViewModel vmAuth)
                    AnimateSshAuthForm(vmAuth.SshAuthIndex);
                break;
            case nameof(MainViewModel.RxLineCount):
                if (_rxFindOpen && DataContext is MainViewModel vmLines
                    && vmLines.IsFilteringActive
                    && vmLines.FilterDisplayMode == RxFilterDisplayMode.MatchesOnly
                    && !_rxCurrentSearch.IsEmpty && _rxCurrentSearch.IsValid)
                {
                    ScheduleHiddenCountRefresh(immediate: false);
                }
                break;
        }
    }

    // ==================== 连接卡片（串口 / TCP / SSH）与 SSH 认证方式（密码 / 私钥）同款方向滑入滑出动效 ====================

    private int _displayedConnIndex = -1;
    private int _connFormAnimVersion;
    private int _displayedSshAuthIndex = -1;
    private int _sshAuthAnimVersion;

    private (FrameworkElement Form, TranslateTransform Translate) GetConnFormSlot(int idx) => idx switch
    {
        1 => (ConnTcpForm, ConnTcpTranslate),
        2 => (ConnSshForm, ConnSshTranslate),
        _ => (ConnSerialForm, ConnSerialTranslate),
    };

    private (FrameworkElement Form, TranslateTransform Translate) GetSshAuthFormSlot(int idx) => idx == 1
        ? (SshKeyForm, SshKeyTranslate)
        : (SshPwdForm, SshPwdTranslate);

    private void SyncConnFormImmediate(int idx)
    {
        idx = Math.Clamp(idx, 0, 2);
        _connFormAnimVersion++;
        _displayedConnIndex = idx;
        ConnFormHost.BeginAnimation(HeightProperty, null);
        ConnFormHost.Height = double.NaN;

        for (var i = 0; i < 3; i++)
        {
            var (f, tr) = GetConnFormSlot(i);
            ClearViewAnimation(f, tr);
            tr.X = 0;
            f.Opacity = 1;
            f.IsHitTestVisible = i == idx;
            Panel.SetZIndex(f, i == idx ? 2 : 0);
            f.Visibility = i == idx ? Visibility.Visible : Visibility.Collapsed;
        }
    }

    private void AnimateConnForm(int nextIdx)
    {
        nextIdx = Math.Clamp(nextIdx, 0, 2);
        var prevIdx = _displayedConnIndex;
        if (prevIdx == nextIdx) return;

        if (!IsLoaded || !PerformanceProfile.Instance.AnimationsEnabled || prevIdx < 0 || !DebugViewHost.IsVisible || !SidebarScroll.IsVisible || ConnFormHost.ActualWidth <= 20)
        {
            SyncConnFormImmediate(nextIdx);
            return;
        }

        _displayedConnIndex = nextIdx;
        var version = ++_connFormAnimVersion;
        var dir = nextIdx > prevIdx ? 1.0 : -1.0;
        var travel = Math.Clamp(ConnFormHost.ActualWidth * 0.36, 58.0, 110.0);
        var outTravel = travel * 0.72;

        // 清理既非旧页也非新页的中间层（连点 串口 → TCP → SSH 防叠层）
        for (var i = 0; i < 3; i++)
        {
            if (i == prevIdx || i == nextIdx) continue;
            var (f, tr) = GetConnFormSlot(i);
            ClearViewAnimation(f, tr);
            tr.X = 0;
            f.Opacity = 1;
            f.IsHitTestVisible = false;
            Panel.SetZIndex(f, 0);
            f.Visibility = Visibility.Collapsed;
        }

        var (outForm, outTr) = GetConnFormSlot(prevIdx);
        var (inForm, inTr) = GetConnFormSlot(nextIdx);

        var startH = ConnFormHost.ActualHeight > 1 ? ConnFormHost.ActualHeight : ConnFormHost.MinHeight;
        var outStartX = outTr.X;
        var outStartOp = outForm.Opacity;

        var inWasVisible = inForm.Visibility == Visibility.Visible;
        var inStartX = inWasVisible ? inTr.X : dir * travel;
        var inStartOp = inWasVisible ? inForm.Opacity : 0.0;

        ConnFormHost.BeginAnimation(HeightProperty, null);
        ClearViewAnimation(outForm, outTr);
        ClearViewAnimation(inForm, inTr);

        outForm.IsHitTestVisible = false;
        Panel.SetZIndex(outForm, 1);
        outForm.Visibility = Visibility.Visible;
        outTr.X = outStartX;
        outForm.Opacity = outStartOp;

        inForm.IsHitTestVisible = true;
        Panel.SetZIndex(inForm, 2);
        inForm.Visibility = Visibility.Visible;
        inForm.Measure(new Size(ConnFormHost.ActualWidth, double.PositiveInfinity));
        var targetH = Math.Max(ConnFormHost.MinHeight, inForm.DesiredSize.Height);
        inTr.X = inStartX;
        inForm.Opacity = inStartOp;

        var durIn = TimeSpan.FromMilliseconds(220);
        var durOut = TimeSpan.FromMilliseconds(200);
        var needHeightAnim = Math.Abs(targetH - startH) >= 0.5;

        ConnFormHost.Height = needHeightAnim ? startH : targetH;
        var animOutX = new DoubleAnimation(outStartX, -dir * outTravel, durOut) { EasingFunction = CubicOut };
        var animOutO = new DoubleAnimation(outStartOp, 0.0, TimeSpan.FromMilliseconds(165)) { EasingFunction = CubicOut };
        var animInX = new DoubleAnimation(inStartX, 0.0, durIn) { EasingFunction = CubicOut };
        var animInO = new DoubleAnimation(inStartOp, 1.0, TimeSpan.FromMilliseconds(185)) { EasingFunction = CubicOut };

        animOutX.Completed += (_, _) =>
        {
            if (version != _connFormAnimVersion) return;
            ClearViewAnimation(outForm, outTr);
            outTr.X = 0;
            outForm.Opacity = 1;
            outForm.Visibility = Visibility.Collapsed;
            Panel.SetZIndex(outForm, 0);
        };

        animInX.Completed += (_, _) =>
        {
            if (version != _connFormAnimVersion) return;
            ClearViewAnimation(inForm, inTr);
            inTr.X = 0;
            inForm.Opacity = 1;
            ConnFormHost.BeginAnimation(HeightProperty, null);
            ConnFormHost.Height = double.NaN;
        };

        if (needHeightAnim)
        {
            var animH = new DoubleAnimation(startH, targetH, durIn) { EasingFunction = CubicOut };
            ConnFormHost.BeginAnimation(HeightProperty, animH);
        }
        outTr.BeginAnimation(TranslateTransform.XProperty, animOutX);
        outForm.BeginAnimation(OpacityProperty, animOutO);
        inTr.BeginAnimation(TranslateTransform.XProperty, animInX);
        inForm.BeginAnimation(OpacityProperty, animInO);
    }

    private void SyncSshAuthFormImmediate(int idx)
    {
        idx = idx == 1 ? 1 : 0;
        _sshAuthAnimVersion++;
        _displayedSshAuthIndex = idx;

        for (var i = 0; i < 2; i++)
        {
            var (f, tr) = GetSshAuthFormSlot(i);
            ClearViewAnimation(f, tr);
            tr.X = 0;
            f.Opacity = 1;
            f.IsHitTestVisible = i == idx;
            Panel.SetZIndex(f, i == idx ? 2 : 0);
            f.Visibility = i == idx ? Visibility.Visible : Visibility.Collapsed;
        }
    }

    private void AnimateSshAuthForm(int nextIdx)
    {
        nextIdx = nextIdx == 1 ? 1 : 0;
        var prevIdx = _displayedSshAuthIndex;
        if (prevIdx == nextIdx) return;

        if (!IsLoaded || !PerformanceProfile.Instance.AnimationsEnabled || prevIdx < 0 || !ConnSshForm.IsVisible || SshAuthFormHost.ActualWidth <= 20)
        {
            SyncSshAuthFormImmediate(nextIdx);
            return;
        }

        _displayedSshAuthIndex = nextIdx;
        var version = ++_sshAuthAnimVersion;
        var dir = nextIdx > prevIdx ? 1.0 : -1.0;
        var travel = Math.Clamp(SshAuthFormHost.ActualWidth * 0.34, 48.0, 96.0);
        var outTravel = travel * 0.72;

        var (outForm, outTr) = GetSshAuthFormSlot(prevIdx);
        var (inForm, inTr) = GetSshAuthFormSlot(nextIdx);

        var outStartX = outTr.X;
        var outStartOp = outForm.Opacity;
        var inWasVisible = inForm.Visibility == Visibility.Visible;
        var inStartX = inWasVisible ? inTr.X : dir * travel;
        var inStartOp = inWasVisible ? inForm.Opacity : 0.0;

        ClearViewAnimation(outForm, outTr);
        ClearViewAnimation(inForm, inTr);

        outForm.IsHitTestVisible = false;
        Panel.SetZIndex(outForm, 1);
        outForm.Visibility = Visibility.Visible;
        outTr.X = outStartX;
        outForm.Opacity = outStartOp;

        inForm.IsHitTestVisible = true;
        Panel.SetZIndex(inForm, 2);
        inForm.Visibility = Visibility.Visible;
        inTr.X = inStartX;
        inForm.Opacity = inStartOp;

        var durIn = TimeSpan.FromMilliseconds(220);
        var durOut = TimeSpan.FromMilliseconds(195);

        var animOutX = new DoubleAnimation(outStartX, -dir * outTravel, durOut) { EasingFunction = CubicOut };
        var animOutO = new DoubleAnimation(outStartOp, 0.0, TimeSpan.FromMilliseconds(160)) { EasingFunction = CubicOut };
        var animInX = new DoubleAnimation(inStartX, 0.0, durIn) { EasingFunction = CubicOut };
        var animInO = new DoubleAnimation(inStartOp, 1.0, TimeSpan.FromMilliseconds(180)) { EasingFunction = CubicOut };

        animOutX.Completed += (_, _) =>
        {
            if (version != _sshAuthAnimVersion) return;
            ClearViewAnimation(outForm, outTr);
            outTr.X = 0;
            outForm.Opacity = 1;
            outForm.Visibility = Visibility.Collapsed;
            Panel.SetZIndex(outForm, 0);
        };

        animInX.Completed += (_, _) =>
        {
            if (version != _sshAuthAnimVersion) return;
            ClearViewAnimation(inForm, inTr);
            inTr.X = 0;
            inForm.Opacity = 1;
        };

        outTr.BeginAnimation(TranslateTransform.XProperty, animOutX);
        outForm.BeginAnimation(OpacityProperty, animOutO);
        inTr.BeginAnimation(TranslateTransform.XProperty, animInX);
        inForm.BeginAnimation(OpacityProperty, animInO);
    }

    // ==================== 文本模式行尾下拉框：从文本/HEX 滑块右侧滑出（右挤） / 滑入（左拉）动效 ====================

    private bool _txLineEndingShownState;
    private bool _isAnimatingTxLineEnding;
    private int _txLineEndingAnimVersion;
    private double _lastTxLineEndingWidth = 70.0;

    private void ClearTxLineEndingAnimations()
    {
        _isAnimatingTxLineEnding = false;
        TxLineEndingHost.BeginAnimation(WidthProperty, null);
        TxLineEndingTranslate.BeginAnimation(TranslateTransform.XProperty, null);
        TxLineEndingInner.BeginAnimation(OpacityProperty, null);
    }

    private void SyncTxLineEndingImmediate(bool show)
    {
        _txLineEndingAnimVersion++;
        _txLineEndingShownState = show;
        ClearTxLineEndingAnimations();
        TxLineEndingCombo.IsDropDownOpen = false;
        TxLineEndingHost.Width = show ? double.NaN : 0;
        TxLineEndingTranslate.X = 0;
        TxLineEndingInner.Opacity = show ? 1 : 0;
        TxLineEndingHost.IsHitTestVisible = show;
        TxLineEndingHost.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        if (show && TxLineEndingInner.ActualWidth > 1)
            _lastTxLineEndingWidth = TxLineEndingInner.ActualWidth;
    }

    private void AnimateTxLineEnding(bool show)
    {
        if (_txLineEndingShownState == show) return;
        if (!IsLoaded || !PerformanceProfile.Instance.AnimationsEnabled || !SendHeaderGrid.IsVisible)
        {
            SyncTxLineEndingImmediate(show);
            return;
        }

        _txLineEndingShownState = show;
        var version = ++_txLineEndingAnimVersion;
        var dur = TimeSpan.FromMilliseconds(220);
        var easeOut = CubicOut;

        if (show)
        {
            // HEX → 文本：从滑块右侧边缘滑出，右缘与 Host.Width 同步推进，平滑右挤「定时发送」等元素
            var wasVisible = TxLineEndingHost.Visibility == Visibility.Visible;
            var startW = wasVisible && TxLineEndingHost.ActualWidth > 0.5 ? TxLineEndingHost.ActualWidth : 0.0;
            var startOpacity = wasVisible ? TxLineEndingInner.Opacity : 0.0;

            TxLineEndingHost.Visibility = Visibility.Visible;
            TxLineEndingHost.IsHitTestVisible = true;
            TxLineEndingCombo.ApplyTemplate();
            TxLineEndingInner.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            var targetW = TxLineEndingInner.DesiredSize.Width;
            if (targetW < 10) targetW = _lastTxLineEndingWidth;
            else _lastTxLineEndingWidth = targetW;

            var startX = wasVisible ? TxLineEndingTranslate.X : -targetW;

            ClearTxLineEndingAnimations();
            TxLineEndingHost.Width = startW;
            TxLineEndingTranslate.X = startX;
            TxLineEndingInner.Opacity = startOpacity;

            var animW = new DoubleAnimation(startW, targetW, dur) { EasingFunction = easeOut };
            var animX = new DoubleAnimation(startX, 0, dur) { EasingFunction = easeOut };
            var animO = new DoubleAnimation(startOpacity, 1.0, TimeSpan.FromMilliseconds(190)) { EasingFunction = easeOut };

            animW.Completed += (_, _) =>
            {
                if (version != _txLineEndingAnimVersion) return;
                ClearTxLineEndingAnimations();
                TxLineEndingHost.Width = double.NaN;
                TxLineEndingTranslate.X = 0;
                TxLineEndingInner.Opacity = 1;
                if (TxLineEndingInner.ActualWidth > 1)
                    _lastTxLineEndingWidth = TxLineEndingInner.ActualWidth;
            };

            TxLineEndingHost.BeginAnimation(WidthProperty, animW);
            TxLineEndingTranslate.BeginAnimation(TranslateTransform.XProperty, animX);
            TxLineEndingInner.BeginAnimation(OpacityProperty, animO);
            _isAnimatingTxLineEnding = true;
        }
        else
        {
            // 文本 → HEX：先收起下拉菜单，完整宽度滑回滑块内部，同步左拉右侧「定时发送」等元素
            TxLineEndingCombo.IsDropDownOpen = false;
            TxLineEndingHost.IsHitTestVisible = false;

            var fullW = TxLineEndingInner.ActualWidth > 1 ? TxLineEndingInner.ActualWidth : _lastTxLineEndingWidth;
            if (fullW > 1) _lastTxLineEndingWidth = fullW;

            var startW = TxLineEndingHost.ActualWidth > 0.5 ? TxLineEndingHost.ActualWidth : fullW;
            var startX = TxLineEndingTranslate.X;
            var startOpacity = TxLineEndingInner.Opacity;

            ClearTxLineEndingAnimations();
            TxLineEndingHost.Width = startW;
            TxLineEndingTranslate.X = startX;
            TxLineEndingInner.Opacity = startOpacity;

            var animW = new DoubleAnimation(startW, 0, dur) { EasingFunction = easeOut };
            var animX = new DoubleAnimation(startX, -fullW, dur) { EasingFunction = easeOut };
            var animO = new DoubleAnimation(startOpacity, 0.0, TimeSpan.FromMilliseconds(160))
            {
                EasingFunction = QuadIn
            };

            animW.Completed += (_, _) =>
            {
                if (version != _txLineEndingAnimVersion) return;
                ClearTxLineEndingAnimations();
                TxLineEndingHost.Visibility = Visibility.Collapsed;
                TxLineEndingHost.Width = 0;
                TxLineEndingTranslate.X = 0;
                TxLineEndingInner.Opacity = 0;
            };

            TxLineEndingHost.BeginAnimation(WidthProperty, animW);
            TxLineEndingTranslate.BeginAnimation(TranslateTransform.XProperty, animX);
            TxLineEndingInner.BeginAnimation(OpacityProperty, animO);
            _isAnimatingTxLineEnding = true;
        }
    }

    // ==================== 信号线卡片左缘对称挤出（窗口内→窗口外） / 挤入（窗口外→窗口内）动效 ====================

    private void ClearPinsAnimations()
    {
        CardPins.BeginAnimation(HeightProperty, null);
        CardPins.BeginAnimation(MarginProperty, null);
        CardPinsTranslate.BeginAnimation(TranslateTransform.XProperty, null);
        CardPinsScale.BeginAnimation(ScaleTransform.ScaleXProperty, null);
        CardPinsInner.BeginAnimation(OpacityProperty, null);
        CardPins.CacheMode = null;
    }

    private void SyncPinsCardImmediate(bool show)
    {
        _pinsAnimVersion++;
        _pinsShownState = show;
        ClearPinsAnimations();
        CardPins.Height = double.NaN;
        CardPins.Margin = new Thickness(0, 0, 0, 7);
        CardPinsTranslate.X = 0;
        CardPinsScale.ScaleX = 1;
        CardPinsInner.Opacity = 1;
        CardPins.IsHitTestVisible = show;
        CardPins.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        if (show && CardPins.ActualHeight > 1)
            _lastPinsNaturalHeight = CardPins.ActualHeight;
    }

    private void AnimatePinsCard(bool show)
    {
        if (_pinsShownState == show) return;
        if (!IsLoaded || !PerformanceProfile.Instance.AnimationsEnabled || !SidebarScroll.IsVisible)
        {
            SyncPinsCardImmediate(show);
            return;
        }

        _pinsShownState = show;
        var version = ++_pinsAnimVersion;
        var dur = TimeSpan.FromMilliseconds(240);
        var easeOut = CubicOut;
        var availW = SideCards.ActualWidth > 10 ? SideCards.ActualWidth : SidebarExpandedWidth - 20;
        var slideW = Math.Max(180, availW);

        if (!show)
        {
            // 串口 → TCP / SSH：信号线从窗口内向左窗口外挤出，同步收起高度与底距
            CardPins.IsHitTestVisible = false;
            var startH = CardPins.ActualHeight > 0.5 ? CardPins.ActualHeight : _lastPinsNaturalHeight;
            if (startH > 1) _lastPinsNaturalHeight = startH;
            var startMargin = CardPins.Margin;
            var startX = CardPinsTranslate.X;
            var startScaleX = CardPinsScale.ScaleX;
            var startOpacity = CardPinsInner.Opacity;

            CardPins.CacheMode = CreateHiDpiBitmapCache();

            var animH = new DoubleAnimation(startH, 0, dur) { EasingFunction = easeOut };
            var animM = new ThicknessAnimation(startMargin, new Thickness(0), dur) { EasingFunction = easeOut };
            var animX = new DoubleAnimation(startX, -slideW, dur) { EasingFunction = easeOut };
            var animS = new DoubleAnimation(startScaleX, 0.92, dur) { EasingFunction = easeOut };
            var animO = new DoubleAnimation(startOpacity, 0, TimeSpan.FromMilliseconds(200))
            {
                EasingFunction = QuadIn
            };

            animH.Completed += (_, _) =>
            {
                if (version != _pinsAnimVersion) return;
                ClearPinsAnimations();
                CardPins.Visibility = Visibility.Collapsed;
                CardPins.Height = double.NaN;
                CardPins.Margin = new Thickness(0, 0, 0, 7);
                CardPinsTranslate.X = 0;
                CardPinsScale.ScaleX = 1;
                CardPinsInner.Opacity = 1;
            };

            CardPins.BeginAnimation(HeightProperty, animH);
            CardPins.BeginAnimation(MarginProperty, animM);
            CardPinsTranslate.BeginAnimation(TranslateTransform.XProperty, animX);
            CardPinsScale.BeginAnimation(ScaleTransform.ScaleXProperty, animS);
            CardPinsInner.BeginAnimation(OpacityProperty, animO);
        }
        else
        {
            // TCP / SSH → 串口：信号线从左窗口外向右平滑挤入窗口内，同步展开高度与底距
            // 退场与入场均在 [-slideW, 0] 同侧，中途切回时直接从当前实时状态无缝反向接力
            var wasVisible = CardPins.Visibility == Visibility.Visible;
            var wasMidFlight = wasVisible && CardPins.ActualHeight > 0.5;

            var startH = wasMidFlight ? CardPins.ActualHeight : 0;
            var startMargin = wasMidFlight ? CardPins.Margin : new Thickness(0);
            var startX = wasMidFlight ? CardPinsTranslate.X : -slideW;
            var startScaleX = wasMidFlight ? CardPinsScale.ScaleX : 0.92;
            var startOpacity = wasMidFlight ? CardPinsInner.Opacity : 0;

            ClearPinsAnimations();
            CardPins.Visibility = Visibility.Visible;
            CardPins.IsHitTestVisible = true;

            CardPinsInner.Measure(new Size(availW, double.PositiveInfinity));
            var targetH = CardPinsInner.DesiredSize.Height > 1
                ? CardPinsInner.DesiredSize.Height
                : _lastPinsNaturalHeight;
            _lastPinsNaturalHeight = targetH;

            // 先压至起始态，杜绝首帧闪现全高或 X=0
            CardPins.Height = startH;
            CardPins.Margin = startMargin;
            CardPinsTranslate.X = startX;
            CardPinsScale.ScaleX = startScaleX;
            CardPinsInner.Opacity = startOpacity;
            CardPins.CacheMode = CreateHiDpiBitmapCache();

            var animH = new DoubleAnimation(startH, targetH, dur) { EasingFunction = easeOut };
            var animM = new ThicknessAnimation(startMargin, new Thickness(0, 0, 0, 7), dur) { EasingFunction = easeOut };
            var animX = new DoubleAnimation(startX, 0, dur) { EasingFunction = easeOut };
            var animS = new DoubleAnimation(startScaleX, 1.0, dur) { EasingFunction = easeOut };
            var animO = new DoubleAnimation(startOpacity, 1.0, TimeSpan.FromMilliseconds(220)) { EasingFunction = easeOut };

            animH.Completed += (_, _) =>
            {
                if (version != _pinsAnimVersion) return;
                ClearPinsAnimations();
                CardPins.Height = double.NaN;
                CardPins.Margin = new Thickness(0, 0, 0, 7);
                CardPinsTranslate.X = 0;
                CardPinsScale.ScaleX = 1;
                CardPinsInner.Opacity = 1;
            };

            CardPins.BeginAnimation(HeightProperty, animH);
            CardPins.BeginAnimation(MarginProperty, animM);
            CardPinsTranslate.BeginAnimation(TranslateTransform.XProperty, animX);
            CardPinsScale.BeginAnimation(ScaleTransform.ScaleXProperty, animS);
            CardPinsInner.BeginAnimation(OpacityProperty, animO);
        }
    }

    // ==================== 帧解析 / 会话日志卡片下拉展开 & 收起动效 ====================

    private static void ClearCollapsibleCardAnimations(Border clip, Border content, TranslateTransform translate)
    {
        clip.BeginAnimation(HeightProperty, null);
        translate.BeginAnimation(TranslateTransform.YProperty, null);
        content.BeginAnimation(OpacityProperty, null);
    }

    private static void SyncCollapsibleCardImmediate(
        CollapsibleCardState state, Border clip, Border content, TranslateTransform translate, bool expanded)
    {
        state.AnimVersion++;
        state.IsExpanded = expanded;
        state.FollowScrollOnExpand = false;
        ClearCollapsibleCardAnimations(clip, content, translate);
        clip.Height = double.NaN;
        translate.Y = 0;
        content.Opacity = 1;
        clip.IsHitTestVisible = expanded;
        clip.Visibility = expanded ? Visibility.Visible : Visibility.Collapsed;
        if (expanded && clip.ActualHeight > 1)
            state.LastNaturalHeight = clip.ActualHeight;
    }

    private void ParseBodyClip_SizeChanged(object sender, SizeChangedEventArgs e)
        => HandleCollapsibleCardClipSizeChanged(_parseCardState, CardParse, ParseBodyClip);

    private void LogBodyClip_SizeChanged(object sender, SizeChangedEventArgs e)
        => HandleCollapsibleCardClipSizeChanged(_logCardState, CardLog, LogBodyClip);

    private void HandleCollapsibleCardClipSizeChanged(CollapsibleCardState state, Border card, Border clip)
    {
        if (!state.FollowScrollOnExpand || !SidebarScroll.IsVisible) return;
        var cardTop = card.TranslatePoint(new Point(0, 0), SideCards).Y;
        var curBottom = cardTop + state.ExpandHeaderHeight + clip.ActualHeight + 6;
        var neededOff = curBottom - SidebarScroll.ViewportHeight;
        if (neededOff > SidebarScroll.VerticalOffset)
            SidebarScroll.ScrollToVerticalOffset(Math.Min(SidebarScroll.ScrollableHeight, neededOff));
    }

    private void AnimateCollapsibleCard(
        CollapsibleCardState state,
        Border card,
        Border clip,
        StackPanel measureHost,
        Border content,
        TranslateTransform translate,
        bool expanded)
    {
        if (state.IsExpanded == expanded) return;
        if (!IsLoaded || !PerformanceProfile.Instance.AnimationsEnabled || !SidebarScroll.IsVisible)
        {
            SyncCollapsibleCardImmediate(state, clip, content, translate, expanded);
            return;
        }

        state.IsExpanded = expanded;
        state.FollowScrollOnExpand = false;
        var version = ++state.AnimVersion;
        var innerW = card.ActualWidth > 10
            ? Math.Max(100, card.ActualWidth - card.BorderThickness.Left - card.BorderThickness.Right)
            : Math.Max(100, (SideCards.ActualWidth > 10 ? SideCards.ActualWidth : SidebarExpandedWidth - 6) - 1.5);
        var easeOut = CubicOut;

        if (expanded)
        {
            // 下拉展开：从顶栏下方顺滑下移展开（Height: startH → targetH, Y: -12 → 0, Opacity: 0 → 1）
            var wasMidFlight = clip.Visibility == Visibility.Visible && clip.ActualHeight > 0.5;
            var startH = wasMidFlight ? clip.ActualHeight : 0;
            var startY = wasMidFlight ? translate.Y : -12.0;
            var startO = wasMidFlight ? content.Opacity : 0.0;
            var cardTop = card.TranslatePoint(new Point(0, 0), SideCards).Y;
            var headerH = Math.Max(38, card.ActualHeight - startH);

            ClearCollapsibleCardAnimations(clip, content, translate);
            clip.Visibility = Visibility.Visible;
            clip.IsHitTestVisible = true;

            // 以恒定内宽重新测量精确目标高度（零展开末帧跳变）
            measureHost.InvalidateMeasure();
            measureHost.Measure(new Size(innerW, double.PositiveInfinity));
            var targetH = measureHost.DesiredSize.Height > 1
                ? measureHost.DesiredSize.Height
                : state.LastNaturalHeight;
            state.LastNaturalHeight = targetH;

            // 仅当展开后底边会越过视口底部时，在展开动画逐帧中 1:1 跟随滚入（彻底消除末帧瞬移弹动）
            state.ExpandHeaderHeight = headerH;
            state.FollowScrollOnExpand = (cardTop + headerH + targetH + 6) > (SidebarScroll.VerticalOffset + SidebarScroll.ViewportHeight);

            clip.Height = startH;
            translate.Y = startY;
            content.Opacity = startO;

            var animH = new DoubleAnimation(startH, targetH, TimeSpan.FromMilliseconds(220)) { EasingFunction = easeOut };
            var animY = new DoubleAnimation(startY, 0, TimeSpan.FromMilliseconds(220)) { EasingFunction = easeOut };
            var animO = new DoubleAnimation(startO, 1.0, TimeSpan.FromMilliseconds(180)) { EasingFunction = easeOut };

            animH.Completed += (_, _) =>
            {
                if (version != state.AnimVersion) return;
                var wasFollowing = state.FollowScrollOnExpand;
                state.FollowScrollOnExpand = false;
                ClearCollapsibleCardAnimations(clip, content, translate);
                clip.Height = double.NaN;
                translate.Y = 0;
                content.Opacity = 1;
                if (wasFollowing && SidebarScroll.IsVisible)
                {
                    var finalBottom = card.TranslatePoint(new Point(0, 0), SideCards).Y + state.ExpandHeaderHeight + targetH + 6;
                    var finalNeeded = finalBottom - SidebarScroll.ViewportHeight;
                    var delta = finalNeeded - SidebarScroll.VerticalOffset;
                    if (delta > 0.5 && delta <= 12)
                        SidebarScroll.ScrollToVerticalOffset(Math.Min(SidebarScroll.ScrollableHeight, finalNeeded));
                }
            };

            clip.BeginAnimation(HeightProperty, animH);
            translate.BeginAnimation(TranslateTransform.YProperty, animY);
            content.BeginAnimation(OpacityProperty, animO);
        }
        else
        {
            // 下拉收起：顺滑上缩回顶栏下方（Height: startH → 0, Y: startY → -12, Opacity: startO → 0）
            var startH = clip.ActualHeight > 0.5 ? clip.ActualHeight : state.LastNaturalHeight;
            if (startH > 1) state.LastNaturalHeight = startH;
            var startY = translate.Y;
            var startO = content.Opacity;

            ClearCollapsibleCardAnimations(clip, content, translate);
            clip.IsHitTestVisible = false;
            clip.Height = startH;
            translate.Y = startY;
            content.Opacity = startO;

            var animH = new DoubleAnimation(startH, 0, TimeSpan.FromMilliseconds(200)) { EasingFunction = easeOut };
            var animY = new DoubleAnimation(startY, -12.0, TimeSpan.FromMilliseconds(200)) { EasingFunction = easeOut };
            var animO = new DoubleAnimation(startO, 0.0, TimeSpan.FromMilliseconds(160))
            {
                EasingFunction = QuadIn
            };

            animH.Completed += (_, _) =>
            {
                if (version != state.AnimVersion) return;
                ClearCollapsibleCardAnimations(clip, content, translate);
                clip.Visibility = Visibility.Collapsed;
                clip.Height = double.NaN;
                translate.Y = 0;
                content.Opacity = 1;
                clip.IsHitTestVisible = true;
            };

            clip.BeginAnimation(HeightProperty, animH);
            translate.BeginAnimation(TranslateTransform.YProperty, animY);
            content.BeginAnimation(OpacityProperty, animO);
        }
    }

    // ==================== 左侧侧栏折叠 + 5 张卡片纵向拖拽重排 ====================

    private void CollapseSidebarBtn_Click(object sender, RoutedEventArgs e)
    {
        if (DataContext is MainViewModel vm)
            vm.SidebarCollapsed = !vm.SidebarCollapsed;
    }

    private void ExpandSidebarFromRail_Click(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: string tag })
            _pendingScrollCardTag = tag;
        if (DataContext is MainViewModel vm)
        {
            if (vm.SidebarCollapsed)
                vm.SidebarCollapsed = false;
            else
                TryConsumePendingRailScroll();
        }
    }

    private void TryConsumePendingRailScroll()
    {
        var tag = _pendingScrollCardTag;
        _pendingScrollCardTag = null;
        if (!string.IsNullOrEmpty(tag))
            Dispatcher.BeginInvoke(() => ScrollSidebarCardIntoView(tag), DispatcherPriority.Loaded);
    }

    private void ScrollSidebarCardIntoView(string tag)
    {
        if (SidebarScroll is null || !SidebarScroll.IsVisible) return;
        if (!_cardMap.TryGetValue(tag, out var card) || card.Visibility != Visibility.Visible) return;
        SidebarScroll.UpdateLayout();
        if (SidebarScroll.ScrollableHeight <= 0.5) return;

        var cardTop = card.TranslatePoint(new Point(0, 0), SideCards).Y;
        var cardBottom = cardTop + card.ActualHeight;
        var curOff = SidebarScroll.VerticalOffset;
        var viewH = SidebarScroll.ViewportHeight;
        if (viewH <= 1) return;

        double targetOff;
        if (cardTop < curOff)
            targetOff = Math.Max(0, cardTop - 4);
        else if (cardBottom > curOff + viewH)
            targetOff = Math.Min(SidebarScroll.ScrollableHeight, cardBottom - viewH + 8);
        else
            return;

        targetOff = Math.Clamp(targetOff, 0, SidebarScroll.ScrollableHeight);
        if (Math.Abs(targetOff - curOff) < 1.0) return;

        BeginAnimation(SidebarScrollAnimOffsetProperty, null);
        SidebarScrollAnimOffset = curOff;
        var anim = new DoubleAnimation(curOff, targetOff, TimeSpan.FromMilliseconds(220))
        {
            EasingFunction = CubicOut,
        };
        anim.Completed += (_, _) =>
        {
            BeginAnimation(SidebarScrollAnimOffsetProperty, null);
            SidebarScroll.ScrollToVerticalOffset(targetOff);
        };
        BeginAnimation(SidebarScrollAnimOffsetProperty, anim);
    }

    private static void OnSidebarAnimWidthChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is not MainWindow win || !win._isAnimatingSidebar) return;
        var rawW = Math.Clamp((double)e.NewValue, SidebarCollapsedWidth, SidebarExpandedWidth);
        var w = win.SnapWidth(rawW);
        if (!win.SidebarColDef.Width.IsAbsolute || Math.Abs(win.SidebarColDef.Width.Value - w) >= 0.01)
            win.SidebarColDef.Width = new GridLength(w);
        Canvas.SetLeft(win.SidebarScroll, w - SidebarExpandedWidth);
        var t = Math.Clamp((SidebarExpandedWidth - rawW) / (SidebarExpandedWidth - SidebarCollapsedWidth), 0, 1);
        win.CollapseSidebarBtnTranslate.X = -(SidebarBtnCollapsedRight - SidebarBtnExpandedRight) * t;
    }

    private void SidebarScrollClipHost_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (SidebarScroll is null || SidebarScrollClipHost is null) return;
        var h = e.NewSize.Height > 0 ? e.NewSize.Height : SidebarScrollClipHost.ActualHeight;
        if (h > 0)
            SidebarScroll.Height = h;
        if (!_isAnimatingSidebar && !_sidebarCollapsedState)
        {
            var w = e.NewSize.Width > 0 ? e.NewSize.Width : SidebarScrollClipHost.ActualWidth;
            if (w > 0)
                SidebarScroll.Width = w;
            Canvas.SetLeft(SidebarScroll, 0);
        }
    }

    private void ClearSidebarAnimations()
    {
        BeginAnimation(SidebarAnimWidthProperty, null);
        BeginAnimation(SidebarScrollAnimOffsetProperty, null);
        SidebarScroll.BeginAnimation(OpacityProperty, null);
        SidebarCollapsedRail.BeginAnimation(OpacityProperty, null);
        SidebarRailTranslate.BeginAnimation(TranslateTransform.XProperty, null);
        SidebarTitleText.BeginAnimation(OpacityProperty, null);
        SidebarTitleTranslate.BeginAnimation(TranslateTransform.XProperty, null);
        SidebarIconPaneFill.BeginAnimation(OpacityProperty, null);
        SidebarScroll.CacheMode = null;
        SidebarCollapsedRail.CacheMode = null;
    }

    private void ApplySidebarCollapsedStateImmediate()
    {
        BaudCombo.CloseDropDown();
        RxColorPop.Close();
        ClearCardDragGhost(resetTransforms: true);
        var collapsed = DataContext is MainViewModel { SidebarCollapsed: true };
        _sidebarAnimVersion++;
        _isAnimatingSidebar = false;
        _sidebarCollapsedState = collapsed;
        ClearSidebarAnimations();
        SyncTransitionOptimizationState();

        var w = collapsed ? SidebarCollapsedWidth : SidebarExpandedWidth;
        SidebarAnimWidth = w;
        SidebarColDef.Width = new GridLength(w);
        CenterColDef.Width = new GridLength(1, GridUnitType.Star);

        SidebarTitleText.Visibility = collapsed ? Visibility.Collapsed : Visibility.Visible;
        SidebarTitleText.Opacity = collapsed ? 0 : 1;
        SidebarTitleTranslate.X = collapsed ? -14.0 : 0.0;

        CollapseSidebarBtn.ToolTip = collapsed ? "展开左侧会话配置栏" : "折叠左侧会话配置栏";
        CollapseSidebarBtnTranslate.X = collapsed ? -(SidebarBtnCollapsedRight - SidebarBtnExpandedRight) : 0.0;
        SidebarIconPaneFill.Opacity = collapsed ? 0.0 : SidebarIconFillExpandedOpacity;

        SidebarCollapsedRail.Visibility = collapsed ? Visibility.Visible : Visibility.Collapsed;
        SidebarCollapsedRail.IsHitTestVisible = collapsed;
        SidebarCollapsedRail.Opacity = collapsed ? 1 : 0;
        SidebarRailTranslate.X = collapsed ? 0.0 : -10.0;

        SidebarScrollClipHost.Visibility = collapsed ? Visibility.Collapsed : Visibility.Visible;
        SidebarScrollClipHost.IsHitTestVisible = !collapsed;
        SidebarScroll.IsHitTestVisible = !collapsed;
        SidebarScroll.Opacity = collapsed ? 0 : 1;
        Canvas.SetLeft(SidebarScroll, collapsed ? SidebarCollapsedWidth - SidebarExpandedWidth : 0);
        if (!collapsed)
        {
            var hostW = SidebarScrollClipHost.ActualWidth;
            var hostH = SidebarScrollClipHost.ActualHeight;
            SidebarScroll.Width = hostW > 1 ? hostW : SidebarExpandedWidth;
            if (hostH > 1)
                SidebarScroll.Height = hostH;
        }

        ClampToolsColumnOnLayoutChange();
        if (!collapsed)
            TryConsumePendingRailScroll();
    }

    private void AnimateSidebarCollapsed(bool collapsed)
    {
        if (!IsLoaded || !PerformanceProfile.Instance.AnimationsEnabled || !DebugViewHost.IsVisible)
        {
            ApplySidebarCollapsedStateImmediate();
            return;
        }
        if (_sidebarCollapsedState == collapsed && !_isAnimatingSidebar)
            return;

        BaudCombo.CloseDropDown();
        RxColorPop.Close();
        ClearCardDragGhost(resetTransforms: true);

        var startW = Math.Clamp(
            SidebarColDef.ActualWidth > 1 ? SidebarColDef.ActualWidth : (_sidebarCollapsedState ? SidebarCollapsedWidth : SidebarExpandedWidth),
            SidebarCollapsedWidth, SidebarExpandedWidth);
        var curScrollO = SidebarScrollClipHost.Visibility == Visibility.Visible ? SidebarScroll.Opacity : 0.0;
        var curRailO = SidebarCollapsedRail.Visibility == Visibility.Visible ? SidebarCollapsedRail.Opacity : 0.0;
        var curRailX = SidebarCollapsedRail.Visibility == Visibility.Visible ? SidebarRailTranslate.X : -10.0;
        var curTitleO = SidebarTitleText.Visibility == Visibility.Visible ? SidebarTitleText.Opacity : 0.0;
        var curTitleX = SidebarTitleText.Visibility == Visibility.Visible ? SidebarTitleTranslate.X : -14.0;
        var curIconFillO = SidebarIconPaneFill.Opacity;

        var version = ++_sidebarAnimVersion;
        _isAnimatingSidebar = true;
        _sidebarCollapsedState = collapsed;
        CenterColDef.Width = new GridLength(1, GridUnitType.Star);

        // 窄窗下展开左栏前先安全钳制右栏宽度，避免挤压中栏
        if (!collapsed && !_isAnimatingToolsPanel && DataContext is MainViewModel { ShowFramesPanel: true } && ToolsColDef.Width.IsAbsolute)
        {
            var maxRight = MaxToolsWidth();
            if (ToolsColDef.Width.Value > maxRight)
                ToolsColDef.Width = new GridLength(SnapWidth(maxRight));
        }

        ClearSidebarAnimations();
        SidebarScroll.CacheMode = CreateHiDpiBitmapCache();
        SidebarCollapsedRail.CacheMode = CreateHiDpiBitmapCache();
        SyncTransitionOptimizationState();

        var dur = TimeSpan.FromMilliseconds(260);
        var easeOut = CubicOut;
        var targetW = collapsed ? SidebarCollapsedWidth : SidebarExpandedWidth;
        var startT = Math.Clamp((SidebarExpandedWidth - startW) / (SidebarExpandedWidth - SidebarCollapsedWidth), 0, 1);

        // 同步帧 0 起始态（零首帧闪跳）
        SidebarAnimWidth = startW;
        SidebarColDef.Width = new GridLength(SnapWidth(startW));
        CollapseSidebarBtnTranslate.X = -(SidebarBtnCollapsedRight - SidebarBtnExpandedRight) * startT;
        CollapseSidebarBtn.ToolTip = collapsed ? "展开左侧会话配置栏" : "折叠左侧会话配置栏";
        SidebarIconPaneFill.Opacity = curIconFillO;

        SidebarScrollClipHost.Visibility = Visibility.Visible;
        SidebarScroll.Width = SidebarExpandedWidth;
        if (SidebarScrollClipHost.ActualHeight > 1)
            SidebarScroll.Height = SidebarScrollClipHost.ActualHeight;
        Canvas.SetLeft(SidebarScroll, startW - SidebarExpandedWidth);
        SidebarScroll.Opacity = curScrollO;

        SidebarCollapsedRail.Visibility = Visibility.Visible;
        SidebarCollapsedRail.Opacity = curRailO;
        SidebarRailTranslate.X = curRailX;

        SidebarTitleText.Visibility = Visibility.Visible;
        SidebarTitleText.Opacity = curTitleO;
        SidebarTitleTranslate.X = curTitleX;

        if (collapsed)
        {
            // 收起（276 → 54）：锁宽卡片先于 140ms 左缘挤出淡出，54px 左贴齐窄轨错峰延迟 95ms 轻滑淡入（零叠影）+ AGY 左栏填充淡出至空心轮廓
            SidebarScrollClipHost.IsHitTestVisible = false;
            SidebarScroll.IsHitTestVisible = false;
            SidebarCollapsedRail.IsHitTestVisible = true;

            var railDelay = curRailO > 0.05 ? TimeSpan.Zero : TimeSpan.FromMilliseconds(95);
            var animW = new DoubleAnimation(startW, targetW, dur) { EasingFunction = easeOut };
            var animScrollO = new DoubleAnimation(curScrollO, 0.0, TimeSpan.FromMilliseconds(140)) { EasingFunction = easeOut };
            var animRailO = new DoubleAnimation(curRailO, 1.0, TimeSpan.FromMilliseconds(165)) { BeginTime = railDelay, EasingFunction = easeOut };
            var animRailX = new DoubleAnimation(curRailX, 0.0, TimeSpan.FromMilliseconds(165)) { BeginTime = railDelay, EasingFunction = easeOut };
            var animTitleO = new DoubleAnimation(curTitleO, 0.0, TimeSpan.FromMilliseconds(140)) { EasingFunction = easeOut };
            var animTitleX = new DoubleAnimation(curTitleX, -14.0, TimeSpan.FromMilliseconds(180)) { EasingFunction = easeOut };
            var animIconFillO = new DoubleAnimation(curIconFillO, 0.0, TimeSpan.FromMilliseconds(200)) { EasingFunction = easeOut };

            animW.Completed += (_, _) =>
            {
                if (version != _sidebarAnimVersion) return;
                _isAnimatingSidebar = false;
                ClearSidebarAnimations();
                SyncTransitionOptimizationState();
                SidebarAnimWidth = SidebarCollapsedWidth;
                SidebarColDef.Width = new GridLength(SidebarCollapsedWidth);
                CollapseSidebarBtnTranslate.X = -(SidebarBtnCollapsedRight - SidebarBtnExpandedRight);
                SidebarIconPaneFill.Opacity = 0.0;
                SidebarScrollClipHost.Visibility = Visibility.Collapsed;
                SidebarScrollClipHost.IsHitTestVisible = false;
                SidebarScroll.Opacity = 0;
                Canvas.SetLeft(SidebarScroll, SidebarCollapsedWidth - SidebarExpandedWidth);
                SidebarTitleText.Visibility = Visibility.Collapsed;
                SidebarTitleText.Opacity = 0;
                SidebarTitleTranslate.X = -14.0;
                SidebarCollapsedRail.Visibility = Visibility.Visible;
                SidebarCollapsedRail.IsHitTestVisible = true;
                SidebarCollapsedRail.Opacity = 1.0;
                SidebarRailTranslate.X = 0.0;
                ClampToolsColumnOnLayoutChange();
            };

            BeginAnimation(SidebarAnimWidthProperty, animW);
            SidebarScroll.BeginAnimation(OpacityProperty, animScrollO);
            SidebarCollapsedRail.BeginAnimation(OpacityProperty, animRailO);
            SidebarRailTranslate.BeginAnimation(TranslateTransform.XProperty, animRailX);
            SidebarTitleText.BeginAnimation(OpacityProperty, animTitleO);
            SidebarTitleTranslate.BeginAnimation(TranslateTransform.XProperty, animTitleX);
            SidebarIconPaneFill.BeginAnimation(OpacityProperty, animIconFillO);
        }
        else
        {
            // 展开（54 → 276）：54px 窄轨 90ms 快速淡出，锁宽卡片略错峰（40ms）左缘挤入淡入 + 标题右移淡入 + AGY 左栏微填充平滑淡入
            SidebarScrollClipHost.IsHitTestVisible = true;
            SidebarScroll.IsHitTestVisible = true;
            SidebarCollapsedRail.IsHitTestVisible = false;

            var scrollDelay = curScrollO < 0.05 ? TimeSpan.FromMilliseconds(40) : TimeSpan.Zero;
            var animW = new DoubleAnimation(startW, targetW, dur) { EasingFunction = easeOut };
            var animScrollO = new DoubleAnimation(curScrollO, 1.0, TimeSpan.FromMilliseconds(200)) { BeginTime = scrollDelay, EasingFunction = easeOut };
            var animRailO = new DoubleAnimation(curRailO, 0.0, TimeSpan.FromMilliseconds(90)) { EasingFunction = easeOut };
            var animRailX = new DoubleAnimation(curRailX, -10.0, TimeSpan.FromMilliseconds(120)) { EasingFunction = easeOut };
            var animTitleO = new DoubleAnimation(curTitleO, 1.0, TimeSpan.FromMilliseconds(200)) { EasingFunction = easeOut };
            var animTitleX = new DoubleAnimation(curTitleX, 0.0, dur) { EasingFunction = easeOut };
            var animIconFillO = new DoubleAnimation(curIconFillO, SidebarIconFillExpandedOpacity, TimeSpan.FromMilliseconds(200)) { EasingFunction = easeOut };

            animW.Completed += (_, _) =>
            {
                if (version != _sidebarAnimVersion) return;
                _isAnimatingSidebar = false;
                ClearSidebarAnimations();
                SyncTransitionOptimizationState();
                SidebarAnimWidth = SidebarExpandedWidth;
                SidebarColDef.Width = new GridLength(SidebarExpandedWidth);
                CollapseSidebarBtnTranslate.X = 0.0;
                SidebarIconPaneFill.Opacity = SidebarIconFillExpandedOpacity;
                SidebarCollapsedRail.Visibility = Visibility.Collapsed;
                SidebarCollapsedRail.IsHitTestVisible = false;
                SidebarCollapsedRail.Opacity = 0;
                SidebarRailTranslate.X = -10.0;
                SidebarScrollClipHost.Visibility = Visibility.Visible;
                SidebarScrollClipHost.IsHitTestVisible = true;
                SidebarScroll.IsHitTestVisible = true;
                SidebarScroll.Opacity = 1.0;
                Canvas.SetLeft(SidebarScroll, 0);
                var hostW = SidebarScrollClipHost.ActualWidth;
                SidebarScroll.Width = hostW > 1 ? hostW : SidebarExpandedWidth;
                if (SidebarScrollClipHost.ActualHeight > 1)
                    SidebarScroll.Height = SidebarScrollClipHost.ActualHeight;
                SidebarTitleText.Visibility = Visibility.Visible;
                SidebarTitleText.Opacity = 1.0;
                SidebarTitleTranslate.X = 0.0;
                ClampToolsColumnOnLayoutChange();
                TryConsumePendingRailScroll();
            };

            BeginAnimation(SidebarAnimWidthProperty, animW);
            SidebarScroll.BeginAnimation(OpacityProperty, animScrollO);
            SidebarCollapsedRail.BeginAnimation(OpacityProperty, animRailO);
            SidebarRailTranslate.BeginAnimation(TranslateTransform.XProperty, animRailX);
            SidebarTitleText.BeginAnimation(OpacityProperty, animTitleO);
            SidebarTitleTranslate.BeginAnimation(TranslateTransform.XProperty, animTitleX);
            SidebarIconPaneFill.BeginAnimation(OpacityProperty, animIconFillO);
        }
    }

    private void ApplySidebarCardOrder()
    {
        if (DataContext is not MainViewModel vm) return;
        var order = vm.SidebarCardOrder;
        if (order is null || order.Length == 0) return;

        var desiredCards = new List<Border>(_cardMap.Count);
        var desiredRailBtns = new List<Button>(_railBtnMap.Count);
        foreach (var id in order)
        {
            if (_cardMap.TryGetValue(id, out var card) && !desiredCards.Contains(card))
                desiredCards.Add(card);
            if (_railBtnMap.TryGetValue(id, out var btn) && !desiredRailBtns.Contains(btn))
                desiredRailBtns.Add(btn);
        }
        foreach (var card in _cardMap.Values)
        {
            if (!desiredCards.Contains(card))
                desiredCards.Add(card);
        }
        foreach (var btn in _railBtnMap.Values)
        {
            if (!desiredRailBtns.Contains(btn))
                desiredRailBtns.Add(btn);
        }

        // 独立同步展开卡片栈与折叠窄轨图标栈（拖拽松手时会先重排 SideCards 再触发本方法，切勿因卡片已同序而提前返回）
        SyncPanelChildrenOrder(SideCards, desiredCards);
        SyncPanelChildrenOrder(SidebarRailButtons, desiredRailBtns);
    }

    private static void SyncPanelChildrenOrder<T>(Panel panel, IReadOnlyList<T> desired) where T : UIElement
    {
        if (desired.Count == panel.Children.Count)
        {
            var same = true;
            for (int i = 0; i < desired.Count; i++)
            {
                if (!ReferenceEquals(panel.Children[i], desired[i]))
                {
                    same = false;
                    break;
                }
            }
            if (same) return;
        }

        panel.Children.Clear();
        foreach (var item in desired)
            panel.Children.Add(item);
    }

    private TranslateTransform EnsureCardDragTransform(Border card)
    {
        if (_cardDragTransforms.TryGetValue(card, out var tt))
            return tt;
        tt = new TranslateTransform(0, 0);
        card.RenderTransform = tt;
        _cardDragTransforms[card] = tt;
        _cardDragTargetY[card] = 0;
        return tt;
    }

    private void ResetAllCardDragTransforms()
    {
        _cardSettleVersion++;
        foreach (var card in _cardMap.Values)
        {
            var tt = EnsureCardDragTransform(card);
            tt.BeginAnimation(TranslateTransform.YProperty, null);
            tt.Y = 0;
            _cardDragTargetY[card] = 0;
            card.ClearValue(Panel.ZIndexProperty);
        }
        CardDropSlotTranslate.BeginAnimation(TranslateTransform.YProperty, null);
        CardDropSlotTranslate.Y = 0;
    }

    private double ComputeTargetSlotTop(int targetVisIdx)
    {
        double y = _dragBaseOriginY;
        for (int j = 0; j < targetVisIdx && j < _dragOtherCards.Count; j++)
            y += _dragOtherCards[j].SlotH;
        return y;
    }

    private void AnimateCardDisplacements(int targetVisIdx, double slotTop)
    {
        var dur = TimeSpan.FromMilliseconds(200);
        var ease = CubicOut;

        for (int k = 0; k < _dragVisibleCards.Count; k++)
        {
            if (k == _dragOrigVisIdx) continue;
            var c = _dragVisibleCards[k].Card;
            double desiredY = 0;
            if (targetVisIdx > _dragOrigVisIdx && k > _dragOrigVisIdx && k <= targetVisIdx)
                desiredY = -_dragSlotH;
            else if (targetVisIdx < _dragOrigVisIdx && k >= targetVisIdx && k < _dragOrigVisIdx)
                desiredY = _dragSlotH;

            _cardDragTargetY.TryGetValue(c, out var prevTargetY);
            if (Math.Abs(desiredY - prevTargetY) < 0.1) continue;

            _cardDragTargetY[c] = desiredY;
            var tt = EnsureCardDragTransform(c);
            var curY = tt.Y;
            tt.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(curY, desiredY, dur)
            {
                EasingFunction = ease
            });
        }

        var curSlotY = CardDropSlotTranslate.Y;
        CardDropSlotTranslate.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(curSlotY, slotTop, dur)
        {
            EasingFunction = ease
        });
    }

    private void CardHeader_MouseDown(object sender, MouseButtonEventArgs e)
    {
        if (IsInsideInteractiveChild(e.OriginalSource as DependencyObject))
            return;

        if (sender is not FrameworkElement hd) return;
        var card = FindAncestorCard(hd);
        if (card is null) return;

        // 立即结束上次可能残留的 150ms 归位动画，确保快照与抓点偏移 100% 精准
        ResetAllCardDragTransforms();

        _dragCard = card;
        _cardDragStart = e.GetPosition(SideCards);
        _cardDragGrabOffsetY = e.GetPosition(card).Y;
        _isDraggingCard = false;
        _dragOrigVisIdx = -1;
        _dragTargetVisIdx = -1;
        hd.CaptureMouse();
        Mouse.OverrideCursor = DragCursors.Grabbing;
    }

    private void CardHeader_MouseMove(object sender, MouseEventArgs e)
    {
        if (_dragCard is null || e.LeftButton != MouseButtonState.Pressed) return;
        var pos = e.GetPosition(SideCards);
        var scrollH = SidebarScroll.ActualHeight;

        if (!_isDraggingCard)
        {
            if (Math.Abs(pos.Y - _cardDragStart.Y) < 5) return;
            _isDraggingCard = true;
            RxColorPop.Close();

            // 1. 隐藏原卡之前原生 DPI 截取完整卡片快照并抬起
            ShowCardDragGhost(_dragCard, e.GetPosition(CardDragGhostCanvas));

            // 2. 收集全部可见且可交互卡片，以不受 RenderTransform 影响的 VisualTreeHelper.GetOffset 记录纯净基线布局
            _dragVisibleCards = new List<DragCardMetrics>(SideCards.Children.Count);
            _dragOtherCards = new List<DragCardMetrics>(SideCards.Children.Count);
            _dragOrigVisIdx = -1;

            foreach (var child in SideCards.Children)
            {
                if (child is not Border b || b.Visibility != Visibility.Visible || !b.IsHitTestVisible)
                    continue;
                EnsureCardDragTransform(b);
                var baseTop = VisualTreeHelper.GetOffset(b).Y - b.Margin.Top;
                var actualH = b.ActualHeight;
                var slotH = actualH + b.Margin.Top + b.Margin.Bottom;
                var m = new DragCardMetrics(b, baseTop, actualH, slotH);
                if (ReferenceEquals(b, _dragCard))
                    _dragOrigVisIdx = _dragVisibleCards.Count;
                else
                    _dragOtherCards.Add(m);
                _dragVisibleCards.Add(m);
            }

            if (_dragOrigVisIdx < 0)
            {
                ClearCardDragGhost();
                return;
            }

            var self = _dragVisibleCards[_dragOrigVisIdx];
            _dragBaseOriginY = _dragVisibleCards[0].BaseTop;
            _dragTargetVisIdx = _dragOrigVisIdx;
            _dragActualH = self.ActualH;
            _dragSlotH = self.SlotH;

            // 3. 原卡透明占位保持 ScrollViewer 总高恒定，虚线圆角槽就位
            _dragCard.Opacity = 0;
            CardDropSlot.Height = _dragActualH;
            CardDropSlotTranslate.BeginAnimation(TranslateTransform.YProperty, null);
            CardDropSlotTranslate.Y = self.BaseTop;
            CardDropSlot.Visibility = Visibility.Visible;
        }

        // 悬浮完整卡片平滑跟手（轻度夹限防遮盖标题栏/底栏）+ 靠近顶/底 28px 自动滚动
        var ghostPos = e.GetPosition(CardDragGhostCanvas);
        var clampedGhostTop = Math.Clamp(ghostPos.Y - _cardDragGrabOffsetY, -12, Math.Max(0, scrollH - 28));
        Canvas.SetTop(CardDragGhost, clampedGhostTop);

        if (ghostPos.Y < 28 && SidebarScroll.VerticalOffset > 0)
            SidebarScroll.ScrollToVerticalOffset(Math.Max(0, SidebarScroll.VerticalOffset - 8));
        else if (ghostPos.Y > scrollH - 28 && SidebarScroll.VerticalOffset < SidebarScroll.ScrollableHeight)
            SidebarScroll.ScrollToVerticalOffset(Math.Min(SidebarScroll.ScrollableHeight, SidebarScroll.VerticalOffset + 8));

        // 滚动后重取坐标，按不等高卡片「边缘过中线 + 7px 自然迟滞带」判定实时挤动让位
        pos = e.GetPosition(SideCards);
        var dragTopY = pos.Y - _cardDragGrabOffsetY;
        var dragBottomY = dragTopY + _dragActualH;
        var prevTargetIdx = _dragTargetVisIdx;
        var slotTop = ComputeTargetSlotTop(_dragTargetVisIdx);

        while (_dragTargetVisIdx < _dragOtherCards.Count)
        {
            var below = _dragOtherCards[_dragTargetVisIdx];
            var belowMid = slotTop + _dragSlotH + below.ActualH / 2.0;
            if (dragBottomY > belowMid)
            {
                _dragTargetVisIdx++;
                slotTop += below.SlotH;
            }
            else
            {
                break;
            }
        }

        while (_dragTargetVisIdx > 0)
        {
            var above = _dragOtherCards[_dragTargetVisIdx - 1];
            var aboveMid = slotTop - above.SlotH + above.ActualH / 2.0;
            if (dragTopY < aboveMid)
            {
                _dragTargetVisIdx--;
                slotTop -= above.SlotH;
            }
            else
            {
                break;
            }
        }

        if (_dragTargetVisIdx != prevTargetIdx)
            AnimateCardDisplacements(_dragTargetVisIdx, slotTop);
    }

    private void ShowCardDragGhost(Border card, Point cursorInGhostCanvas)
    {
        var w = card.ActualWidth;
        var h = card.ActualHeight;
        if (w <= 1 || h <= 1) return;

        var dpi = VisualTreeHelper.GetDpi(card);
        var pw = Math.Max(1, (int)Math.Ceiling(w * dpi.DpiScaleX));
        var ph = Math.Max(1, (int)Math.Ceiling(h * dpi.DpiScaleY));
        var rtb = new System.Windows.Media.Imaging.RenderTargetBitmap(
            pw, ph, dpi.PixelsPerInchX, dpi.PixelsPerInchY, PixelFormats.Pbgra32);

        var dv = new DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            // 不设 Absolute Viewbox：默认 RelativeToBoundingBox 自动补偿 VisualTreeHelper.GetOffset(card)，
            // 避免非首张卡片（CardPins/CardRxCfg/CardParse/CardLog）因父级 Y 偏移采样为空白
            var vb = new VisualBrush(card)
            {
                Stretch = Stretch.None,
                AlignmentX = AlignmentX.Left,
                AlignmentY = AlignmentY.Top,
            };
            dc.DrawRectangle(vb, null, new Rect(0, 0, w, h));
        }
        rtb.Render(dv);
        rtb.Freeze();

        CardDragGhostImage.Source = rtb;
        CardDragGhost.Width = w;
        CardDragGhost.Height = h;
        var clampedTop = Math.Clamp(cursorInGhostCanvas.Y - _cardDragGrabOffsetY, -12, Math.Max(0, SidebarScroll.ActualHeight - 28));
        Canvas.SetLeft(CardDragGhost, card.TranslatePoint(new Point(0, 0), CardDragGhostCanvas).X);
        Canvas.SetTop(CardDragGhost, clampedTop);
        CardDragGhost.CacheMode = CreateHiDpiBitmapCache();
        CardDragGhostCanvas.Visibility = Visibility.Visible;

        if (PerformanceProfile.Instance.AnimationsEnabled)
        {
            // 轻微「抬起」缩放质感：1.0 → 1.015（120ms CubicEase EaseOut）
            var liftDur = TimeSpan.FromMilliseconds(120);
            CardDragGhostScale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(1.0, 1.015, liftDur) { EasingFunction = CubicOut });
            CardDragGhostScale.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(1.0, 1.015, liftDur) { EasingFunction = CubicOut });
        }
        else
        {
            CardDragGhostScale.ScaleX = 1.015;
            CardDragGhostScale.ScaleY = 1.015;
        }
    }

    private void ClearCardDragGhost(bool resetTransforms = true)
    {
        if (_dragCard is not null)
            _dragCard.ClearValue(OpacityProperty);
        _dragCard = null;
        _isDraggingCard = false;
        _dragOrigVisIdx = -1;
        _dragTargetVisIdx = -1;
        _dragVisibleCards.Clear();
        _dragOtherCards.Clear();

        CardDragGhostScale.BeginAnimation(ScaleTransform.ScaleXProperty, null);
        CardDragGhostScale.BeginAnimation(ScaleTransform.ScaleYProperty, null);
        CardDragGhostScale.ScaleX = 1.0;
        CardDragGhostScale.ScaleY = 1.0;
        CardDragGhost.CacheMode = null;

        CardDragGhostCanvas.Visibility = Visibility.Collapsed;
        CardDragGhostImage.Source = null;
        CardDropSlot.Visibility = Visibility.Collapsed;

        if (resetTransforms)
            ResetAllCardDragTransforms();

        if (ReferenceEquals(Mouse.OverrideCursor, DragCursors.Grabbing))
            Mouse.OverrideCursor = null;
    }

    private void CardHeader_LostMouseCapture(object sender, MouseEventArgs e)
    {
        if (_dragCard is not null)
            ClearCardDragGhost(resetTransforms: true);
        else if (ReferenceEquals(Mouse.OverrideCursor, DragCursors.Grabbing))
            Mouse.OverrideCursor = null;
    }

    private void CardHeader_MouseUp(object sender, MouseButtonEventArgs e)
    {
        var card = _dragCard;
        var wasDragging = _isDraggingCard;
        var origVisIdx = _dragOrigVisIdx;
        var targetVisIdx = _dragTargetVisIdx;
        var finalSlotTop = wasDragging && targetVisIdx >= 0 ? ComputeTargetSlotTop(targetVisIdx) : 0;
        var anchorCard = wasDragging && targetVisIdx >= 0 && targetVisIdx < _dragVisibleCards.Count
            ? _dragVisibleCards[targetVisIdx].Card
            : null;
        var ghostTopInSideCards = wasDragging && CardDragGhostCanvas.Visibility == Visibility.Visible
            ? CardDragGhostCanvas.TranslatePoint(new Point(0, Canvas.GetTop(CardDragGhost)), SideCards).Y
            : finalSlotTop;

        // 捕获非拖拽卡片松手瞬间的视觉顶边，支持极速轻拂（含拖出后快速拉回原位）时剩余位移无缝收口（已就位卡片误差 0.00px）
        List<(Border Card, double RemDeltaY)>? midFlightSettles = null;
        if (wasDragging && targetVisIdx >= 0 && _dragOtherCards.Count > 0)
        {
            double cursorY = _dragBaseOriginY;
            for (int j = 0; j < _dragOtherCards.Count; j++)
            {
                if (j == targetVisIdx) cursorY += _dragSlotH;
                var m = _dragOtherCards[j];
                var curVisualY = m.BaseTop + EnsureCardDragTransform(m.Card).Y;
                var rem = curVisualY - cursorY;
                if (Math.Abs(rem) > 0.5)
                    (midFlightSettles ??= new()).Add((m.Card, rem));
                cursorY += m.SlotH;
            }
        }

        ClearCardDragGhost(resetTransforms: true);

        if (sender is FrameworkElement hd && hd.IsMouseCaptured)
            hd.ReleaseMouseCapture();

        if (card is null || !wasDragging || origVisIdx < 0 || targetVisIdx < 0)
            return;

        // 按可见锚点重排 SideCards.Children，完美兼容 TCP/SSH 模式下隐藏的 CardPins
        if (targetVisIdx != origVisIdx && anchorCard is not null && !ReferenceEquals(anchorCard, card))
        {
            SideCards.Children.Remove(card);
            var anchorIdx = SideCards.Children.IndexOf(anchorCard);
            if (anchorIdx >= 0)
            {
                var insertIdx = targetVisIdx > origVisIdx ? anchorIdx + 1 : anchorIdx;
                insertIdx = Math.Clamp(insertIdx, 0, SideCards.Children.Count);
                SideCards.Children.Insert(insertIdx, card);
            }
            else
            {
                SideCards.Children.Add(card);
            }

            if (DataContext is MainViewModel vm)
            {
                var newOrder = SideCards.Children.OfType<FrameworkElement>()
                    .Select(el => el.Tag as string)
                    .Where(s => !string.IsNullOrEmpty(s))
                    .Cast<string>()
                    .ToArray();
                vm.SetSidebarCardOrder(newOrder);
            }
        }

        // 被拖卡片（及极速松手时尚在滑行中的邻卡）150ms 平滑回弹归位，完成后释放动画锁
        var settleDeltaY = ghostTopInSideCards - finalSlotTop;
        var hasCardSettle = Math.Abs(settleDeltaY) > 0.5;
        if (hasCardSettle || midFlightSettles is not null)
        {
            var settleVer = ++_cardSettleVersion;
            var settleDur = TimeSpan.FromMilliseconds(150);
            var settleEase = CubicOut;

            void StartSettle(Border targetCard, double deltaY, bool elevateZ)
            {
                if (elevateZ)
                    Panel.SetZIndex(targetCard, 10);
                var tt = EnsureCardDragTransform(targetCard);
                tt.Y = deltaY;
                var anim = new DoubleAnimation(deltaY, 0, settleDur) { EasingFunction = settleEase };
                anim.Completed += (_, _) =>
                {
                    if (settleVer != _cardSettleVersion) return;
                    tt.BeginAnimation(TranslateTransform.YProperty, null);
                    tt.Y = 0;
                    _cardDragTargetY[targetCard] = 0;
                    if (elevateZ)
                        targetCard.ClearValue(Panel.ZIndexProperty);
                };
                tt.BeginAnimation(TranslateTransform.YProperty, anim);
            }

            if (hasCardSettle)
                StartSettle(card, settleDeltaY, elevateZ: true);
            if (midFlightSettles is not null)
            {
                foreach (var (other, rem) in midFlightSettles)
                    StartSettle(other, rem, elevateZ: false);
            }
        }
    }

    private static bool IsInsideInteractiveChild(DependencyObject? d)
    {
        while (d is not null)
        {
            if (d is ButtonBase or TextBox or ComboBox or PasswordBox) return true;
            if (d is Grid g && (ReferenceEquals(g.Cursor, DragCursors.Grab) || ReferenceEquals(g.Cursor, DragCursors.Grabbing)))
                return false;
            d = VisualTreeHelper.GetParent(d);
        }
        return false;
    }

    private Border? FindAncestorCard(DependencyObject? d)
    {
        while (d is not null)
        {
            if (d is Border b && b.Tag is string k && _cardMap.ContainsKey(k))
                return b;
            d = VisualTreeHelper.GetParent(d);
        }
        return null;
    }

    private void SidebarScroll_ScrollChanged(object sender, ScrollChangedEventArgs e)
    {
        if (Math.Abs(e.VerticalChange) <= 0.5) return;
        if (BaudCombo.IsDropDownOpen)
            BaudCombo.CloseDropDown();
        if (RxColorPop.IsOpen)
            RxColorPop.Close();
    }

    // ==================== 端口刷新旋动 & TCP/SSH 失焦/回车热切换 ====================

    private void RefreshPortsBtn_Click(object sender, RoutedEventArgs e)
    {
        var anim = new DoubleAnimation(0, 360, TimeSpan.FromMilliseconds(420))
        {
            EasingFunction = CubicOut
        };
        RefreshSpin.BeginAnimation(RotateTransform.AngleProperty, anim);
    }

    private void HotEndpoint_KeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key is Key.Enter or Key.Return && DataContext is MainViewModel { IsPortOpen: true } vm)
        {
            e.Handled = true;
            if (vm.CommitHotEndpointCommand.CanExecute(null))
                vm.CommitHotEndpointCommand.Execute(null);
        }
    }

    private void HotEndpoint_LostFocus(object sender, KeyboardFocusChangedEventArgs e)
    {
        if (DataContext is MainViewModel { IsPortOpen: true } vm && vm.CommitHotEndpointCommand.CanExecute(null))
            vm.CommitHotEndpointCommand.Execute(null);
    }

    // ==================== 接收设置：TX / RX 快捷 HSV 取色浮层 ====================

    private void TxColorBtn_Click(object sender, RoutedEventArgs e)
    {
        if (DataContext is not MainViewModel vm) return;
        UiProps.SetIsLive(RxColorBtn, false);
        var opened = RxColorPop.Open(
            anchor: TxColorBtn,
            title: "发送行 (TX) 颜色",
            currentHex: vm.TxColorHex,
            defaultHex: Appearance.Instance.BasePreset.Tx,
            onColorChanged: hex => vm.TxColorHex = hex,
            onClosed: () => UiProps.SetIsLive(TxColorBtn, false),
            alignRightOf: SidebarRoot);
        UiProps.SetIsLive(TxColorBtn, opened);
    }

    private void RxColorBtn_Click(object sender, RoutedEventArgs e)
    {
        if (DataContext is not MainViewModel vm) return;
        UiProps.SetIsLive(TxColorBtn, false);
        var opened = RxColorPop.Open(
            anchor: RxColorBtn,
            title: "接收行 (RX) 颜色",
            currentHex: vm.RxColorHex,
            defaultHex: Appearance.Instance.BasePreset.Rx,
            onColorChanged: hex => vm.RxColorHex = hex,
            onClosed: () => UiProps.SetIsLive(RxColorBtn, false),
            alignRightOf: SidebarRoot);
        UiProps.SetIsLive(RxColorBtn, opened);
    }

    // ==================== 帧解析：并行仲裁可点击胶囊 ====================

    private void OnTemplatesChanged(object? sender, EventArgs e)
    {
        _parseChipsDirty = true;
        if (_displayedView == AppWindowKind.Debug)
            Dispatcher.InvokeAsync(RebuildParseChipsIfDirty);
    }

    private void OnTemplatesCollectionChanged(object? sender, NotifyCollectionChangedEventArgs e)
    {
        _parseChipsDirty = true;
        if (_displayedView == AppWindowKind.Debug)
            Dispatcher.InvokeAsync(RebuildParseChipsIfDirty);
    }

    private void RebuildParseChipsIfDirty()
    {
        if (_parseChipsDirty)
            RebuildParseChips();
    }

    private void RebuildParseChips()
    {
        if (DataContext is not MainViewModel vm) return;
        _parseChipsDirty = false;
        string? focusedTplName = null;
        foreach (var existing in ParseChipsWrap.Children)
        {
            if (existing is Border b && b.IsKeyboardFocused && b.Tag is string name)
            {
                focusedTplName = name;
                break;
            }
        }

        ParseChipsWrap.Children.Clear();
        Border? refocusChip = null;

        foreach (var tpl in vm.Templates)
        {
            var t = tpl;
            var active = t.Enabled;
            var tb = new TextBlock
            {
                Text = (active ? "● " : "○ ") + t.Name,
                FontSize = 11,
                FontWeight = active ? FontWeights.SemiBold : FontWeights.Normal,
                VerticalAlignment = VerticalAlignment.Center
            };
            tb.SetResourceReference(TextBlock.ForegroundProperty, active ? "TintTextBrush" : "MutedBrush");

            var chip = new Border
            {
                Tag = t.Name,
                Focusable = true,
                CornerRadius = new CornerRadius(11),
                Padding = new Thickness(8, 3, 8, 3),
                Margin = new Thickness(0, 0, 5, 5),
                BorderThickness = new Thickness(1),
                Cursor = Cursors.Hand,
                ToolTip = active ? "点击或按空格/回车停用此模板并行仲裁" : "点击或按空格/回车启用此模板并行仲裁",
                Child = tb
            };
            chip.SetResourceReference(FocusVisualStyleProperty, "PillFocusVisual");
            chip.SetResourceReference(Border.BackgroundProperty, active ? "TintBgBrush" : "FillBrush");
            chip.SetResourceReference(Border.BorderBrushProperty, active ? "AccentBrush" : "SeparatorBrush");

            chip.MouseLeftButtonDown += (_, args) =>
            {
                args.Handled = true;
                vm.ToggleTemplateEnabledCommand.Execute(t);
            };
            chip.KeyDown += (_, args) =>
            {
                if (args.Key is Key.Enter or Key.Return or Key.Space)
                {
                    args.Handled = true;
                    vm.ToggleTemplateEnabledCommand.Execute(t);
                }
            };
            ParseChipsWrap.Children.Add(chip);
            if (focusedTplName is not null && string.Equals(focusedTplName, t.Name, StringComparison.Ordinal))
                refocusChip = chip;
        }

        if (refocusChip is not null)
            Dispatcher.BeginInvoke(() => refocusChip.Focus(), DispatcherPriority.Input);
    }

    // ==================== 右侧工具面板展开/收起 & DPI 安全宽度钳制 ====================

    private void CloseToolsPanel_Click(object sender, RoutedEventArgs e)
    {
        if (DataContext is MainViewModel vm)
            vm.ShowFramesPanel = false;
    }

    private void FramesPanel_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (!e.HeightChanged) return;
        UpdateMultiFramesMaxHeight(e.NewSize.Height);
    }

    private void MultiFramesChrome_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (!e.HeightChanged) return;
        UpdateMultiFramesMaxHeight();
    }

    private void MultiFramesInnerScroll_Loaded(object sender, RoutedEventArgs e)
    {
        if (sender is ScrollViewer sv)
        {
            _multiFramesScroll = sv;
            if (MultiFrameHeaderScrollSpacer is not null)
                MultiFrameHeaderScrollSpacer.Tag = sv;
        }
    }

    private void UpdateMultiFramesMaxHeight(double? panelHeight = null)
    {
        if (MultiFramesList is null || FramesPanel is null) return;
        var panelH = panelHeight ?? FramesPanel.ActualHeight;
        if (panelH <= 1) return;
        var headerH = MultiFramesHeader is not null && MultiFramesHeader.ActualHeight > 1
            ? MultiFramesHeader.ActualHeight + MultiFramesHeader.Margin.Top + MultiFramesHeader.Margin.Bottom
            : 32.0;
        var addBarH = MultiFrameAddBar is not null && MultiFrameAddBar.ActualHeight > 1
            ? MultiFrameAddBar.ActualHeight + MultiFrameAddBar.Margin.Top + MultiFrameAddBar.Margin.Bottom
            : 46.0;
        // 46 (46px 顶栏) + 2 (外框上下边框) + headerH (固定表头) + addBarH (底部「+ 添加」区) + 2 (余量)
        // 基于外部刚性受限的 FramesPanel 高度计算，彻底杜绝 MultiFrameView 自增长回路
        var nextMaxH = Math.Max(100, Math.Floor(panelH - (50 + headerH + addBarH)));
        if (Math.Abs(MultiFramesList.MaxHeight - nextMaxH) >= 0.5)
            MultiFramesList.MaxHeight = nextMaxH;
    }

    private void MultiFrameColResizeThumb_DragStarted(object sender, DragStartedEventArgs e)
    {
        if (MultiFramesHeaderCols is null || MultiFrameHeaderContentCol is null || MultiFrameHeaderNoteCol is null) return;
        _colDragStartMouseX = Mouse.GetPosition(MultiFramesHeaderCols).X;
        _colDragStartContentW = MultiFrameHeaderContentCol.ActualWidth;
        _colDragStartTotalW = _colDragStartContentW + MultiFrameHeaderNoteCol.ActualWidth;
    }

    private void MultiFrameColResizeThumb_DragDelta(object sender, DragDeltaEventArgs e)
    {
        if (MultiFramesHeaderCols is null || _colDragStartTotalW <= 144) return;
        var dx = Mouse.GetPosition(MultiFramesHeaderCols).X - _colDragStartMouseX;
        var nextContentW = Math.Clamp(_colDragStartContentW + dx, 90, _colDragStartTotalW - 54);
        var nextNoteW = Math.Max(54, _colDragStartTotalW - nextContentW);
        MultiFrameContentColWidth = new GridLength(nextContentW, GridUnitType.Star);
        MultiFrameNoteColWidth = new GridLength(nextNoteW, GridUnitType.Star);
    }

    private void MultiFrameColResizeThumb_PreviewMouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (e.ClickCount != 2) return;
        e.Handled = true;
        MultiFrameContentColWidth = new GridLength(1.6, GridUnitType.Star);
        MultiFrameNoteColWidth = new GridLength(1.0, GridUnitType.Star);
    }

    private void AddMultiFrameBtn_Click(object sender, RoutedEventArgs e)
    {
        Dispatcher.BeginInvoke(() =>
        {
            var sv = _multiFramesScroll
                     ?? (MultiFramesList?.Template?.FindName("PART_ScrollViewer", MultiFramesList) as ScrollViewer);
            sv?.ScrollToEnd();
        }, DispatcherPriority.Loaded);
    }

    private void EnableParseFromReply_Click(object sender, RoutedEventArgs e)
    {
        if (DataContext is MainViewModel vm)
            vm.ParseEnabled = true;
    }

    private void ClearFilter_Click(object sender, RoutedEventArgs e)
    {
        if (DataContext is MainViewModel vm)
            vm.ClearFilter();
    }

    private void RxFilterToggleBtn_Click(object sender, RoutedEventArgs e)
    {
        if (DataContext is not MainViewModel vm) return;
        if (!vm.HasFilterText)
        {
            RxFilterToggleBtn.GetBindingExpression(ToggleButton.IsCheckedProperty)?.UpdateTarget();
            RxFilterBox.Focus();
        }
    }

    private void RxFilterBox_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (DataContext is not MainViewModel vm) return;
        if (e.Key is Key.Enter or Key.Return)
        {
            e.Handled = true;
            vm.ApplyFilterImmediate();
            return;
        }
        if (e.Key == Key.Escape)
        {
            e.Handled = true;
            if (!string.IsNullOrEmpty(vm.RxFilterText))
                vm.ClearFilter();
            else
                RxOutput.Focus();
        }
    }

    private void RxFilterHelpBtn_Click(object sender, RoutedEventArgs e)
    {
        if (!_rxFilterHelpGuard.TryBeginOpen(RxFilterHelpBtn))
            return;

        RxFilterHelpPopup.HorizontalOffset = RxFilterHelpBtn.ActualWidth - 404;
        RxFilterHelpPopup.IsOpen = true;
    }

    private void RxFilterHelpPopup_Opened(object? sender, EventArgs e)
        => UiProps.SetIsLive(RxFilterHelpBtn, true);

    private void RxFilterHelpPopup_Closed(object? sender, EventArgs e)
        => UiProps.SetIsLive(RxFilterHelpBtn, false);

    private void RxFilterHelpClose_Click(object sender, RoutedEventArgs e)
        => _rxFilterHelpGuard.Close();

    private void RxFilterExampleChip_Click(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement fe && fe.Tag is string sample && DataContext is MainViewModel vm)
        {
            vm.RxFilterText = sample;
            _rxFilterHelpGuard.Close();
            RxFilterBox.Focus();
            RxFilterBox.CaretIndex = RxFilterBox.Text.Length;
        }
    }

    private void ClearRepliesBtn_Click(object sender, RoutedEventArgs e)
    {
        if (DataContext is not MainViewModel vm || vm.AutoReplies.Count == 0) return;
        var res = MessageBox.Show(
            this,
            $"确定清空全部 {vm.AutoReplies.Count} 条自动应答规则？此操作不可撤销。",
            "清空自动应答规则",
            MessageBoxButton.OKCancel,
            MessageBoxImage.Warning,
            MessageBoxResult.Cancel);
        if (res == MessageBoxResult.OK)
            vm.ClearRepliesCommand.Execute(null);
    }

    private void UpdateMaximizedFramePadding()
    {
        if (WindowFrameBorder is null) return;
        if (WindowState != WindowState.Maximized)
        {
            WindowFrameBorder.Padding = new Thickness(0);
        }
        else
        {
            try
            {
                var dpi = VisualTreeHelper.GetDpi(this);
                var padPx = GetSystemMetrics(SM_CXPADDEDBORDER);
                var bx = (GetSystemMetrics(SM_CXSIZEFRAME) + padPx) / Math.Max(0.5, dpi.DpiScaleX);
                var by = (GetSystemMetrics(SM_CYSIZEFRAME) + padPx) / Math.Max(0.5, dpi.DpiScaleY);
                WindowFrameBorder.Padding = new Thickness(Math.Clamp(bx, 4, 14), Math.Clamp(by, 4, 14), Math.Clamp(bx, 4, 14), Math.Clamp(by, 4, 14));
            }
            catch
            {
                WindowFrameBorder.Padding = new Thickness(7);
            }
        }

        if (IsLoaded)
            RefreshCenterColumnConstraints();
    }

    private IntPtr WndProcHook(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == WM_DEVICECHANGE)
        {
            var evt = wParam.ToInt32();
            if (evt is DBT_DEVNODES_CHANGED or DBT_DEVICEARRIVAL or DBT_DEVICEREMOVECOMPLETE)
            {
                _deviceChangeTimer?.Stop();
                _deviceChangeTimer?.Start();
            }
            return IntPtr.Zero;
        }

        // Windows 11 Snap Layouts：向 DWM 暴露最大化按钮的 HTMAXBUTTON 命中区，悬停即唤起原生分屏布局浮窗
        if (msg == WM_NCHITTEST)
        {
            var screenX = (short)(lParam.ToInt64() & 0xFFFF);
            var screenY = (short)((lParam.ToInt64() >> 16) & 0xFFFF);
            if (TitleBar is not null && TitleBar.TryGetMaxButtonScreenBounds(out var maxRect)
                && maxRect.Contains(new Point(screenX, screenY)))
            {
                TitleBar.SetMaxButtonNcState(hovered: true, pressed: _maxBtnNcPressed);
                handled = true;
                return new IntPtr(HTMAXBUTTON);
            }
            if (_maxBtnNcPressed) _maxBtnNcPressed = false;
            TitleBar?.SetMaxButtonNcState(hovered: false, pressed: false);
            return IntPtr.Zero;
        }

        if (msg == WM_NCLBUTTONDOWN && wParam.ToInt32() == HTMAXBUTTON)
        {
            _maxBtnNcPressed = true;
            TitleBar?.SetMaxButtonNcState(hovered: true, pressed: true);
            handled = true; // 阻断系统绘制旧式 Win32 最大化按钮覆盖自绘图标
            return IntPtr.Zero;
        }

        if (msg == WM_NCLBUTTONUP && wParam.ToInt32() == HTMAXBUTTON)
        {
            var wasPressed = _maxBtnNcPressed;
            _maxBtnNcPressed = false;
            TitleBar?.SetMaxButtonNcState(hovered: false, pressed: false);
            if (wasPressed)
                TitleBar?.ToggleMaximizeFromHost();
            handled = true;
            return IntPtr.Zero;
        }

        if (msg == WM_NCMOUSELEAVE)
        {
            _maxBtnNcPressed = false;
            TitleBar?.SetMaxButtonNcState(hovered: false, pressed: false);
        }

        return IntPtr.Zero;
    }

    private void RxHeaderEdge_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (!e.WidthChanged || !IsLoaded) return;
        RefreshCenterColumnConstraints();
    }

    private void SendHeaderGrid_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (!e.WidthChanged) return;
        UpdateSendHeaderHint();
    }

    private void SendHeaderLeft_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (!e.WidthChanged) return;
        if (!_isAnimatingTxLineEnding && TxLineEndingHost is { Visibility: Visibility.Visible } && TxLineEndingInner is { ActualWidth: > 1 })
            _lastTxLineEndingWidth = TxLineEndingInner.ActualWidth;
        UpdateSendHeaderHint();
        if (IsLoaded)
            RefreshCenterColumnConstraints();
    }

    private void UpdateSendHeaderHint()
    {
        if (SendHeaderGrid is null || SendHeaderLeft is null || TxShortcutHint is null) return;
        var avail = SendHeaderGrid.ActualWidth - SendHeaderLeft.ActualWidth - 10;
        if (avail >= 164)
        {
            if (TxShortcutHint.Text != "Enter 发送 · Shift+Enter 换行")
                TxShortcutHint.Text = "Enter 发送 · Shift+Enter 换行";
            if (TxShortcutHint.Visibility != Visibility.Visible)
                TxShortcutHint.Visibility = Visibility.Visible;
        }
        else if (avail >= 64)
        {
            if (TxShortcutHint.Text != "Enter 发送")
                TxShortcutHint.Text = "Enter 发送";
            if (TxShortcutHint.Visibility != Visibility.Visible)
                TxShortcutHint.Visibility = Visibility.Visible;
        }
        else
        {
            if (TxShortcutHint.Visibility != Visibility.Collapsed)
                TxShortcutHint.Visibility = Visibility.Collapsed;
        }
    }

    private double _cachedStatTxWidth = 54.0;
    private double _cachedStatRateWidth = 82.0;
    private double _cachedStatFrameWidth = 96.0;
    private double _cachedStatElapsedWidth = 84.0;
    private bool _updatingStatusBar;

    private void StatusBarBorder_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (e.WidthChanged)
            UpdateStatusBarLayout();
    }

    private void StatusBarGrid_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (e.WidthChanged)
            UpdateStatusBarLayout();
    }

    private void StatusStatsStack_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (e.WidthChanged)
            UpdateStatusBarLayout();
    }

    private void StatusBarItem_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (e.WidthChanged)
            UpdateStatusBarLayout();
    }

    private void StatElapsedItem_IsVisibleChanged(object sender, DependencyPropertyChangedEventArgs e)
    {
        UpdateStatusBarLayout();
    }

    private void UpdateStatusBarLayout()
    {
        if (_updatingStatusBar || StatusBarBorder is null || StatusBarGrid is null || StatusStatsStack is null)
            return;

        var outerW = StatusBarBorder.ActualWidth;
        if (outerW <= 1.0)
            return;

        var innerW = Math.Max(0.0, outerW - StatusBarBorder.Padding.Left - StatusBarBorder.Padding.Right);
        if (innerW <= 1.0)
            return;

        _updatingStatusBar = true;
        try
        {
            if (StatTxItem.Visibility == Visibility.Visible && StatTxItem.ActualWidth > 1.0)
                _cachedStatTxWidth = StatTxItem.ActualWidth;
            if (StatRateItem.Visibility == Visibility.Visible && StatRateItem.ActualWidth > 1.0)
                _cachedStatRateWidth = StatRateItem.ActualWidth;
            if (StatFrameItem.Visibility == Visibility.Visible && StatFrameItem.ActualWidth > 1.0)
                _cachedStatFrameWidth = StatFrameItem.ActualWidth;
            if (StatElapsedHost.Visibility == Visibility.Visible
                && StatElapsedItem.Visibility == Visibility.Visible
                && StatElapsedItem.ActualWidth > 1.0)
            {
                _cachedStatElapsedWidth = StatElapsedItem.ActualWidth;
            }

            var rxW = StatRxItem.ActualWidth > 1.0 ? StatRxItem.ActualWidth : 54.0;
            var txW = _cachedStatTxWidth;
            var rateW = _cachedStatRateWidth;
            var frameW = _cachedStatFrameWidth;
            var hasElapsedData = StatElapsedItem.Visibility == Visibility.Visible;
            var elapsedW = hasElapsedData ? _cachedStatElapsedWidth : 0.0;

            // Col 0 保留 MinWidth="108"，再留 2 DIP 像素舍入安全余量，确保 StatusStatsStack 右缘绝不越过 innerW
            var availStatsW = Math.Max(0.0, innerW - 108.0 - 2.0);

            const double hysteresis = 4.0;
            var txHyst = StatTxItem.Visibility == Visibility.Collapsed ? hysteresis : 0.0;
            var rateHyst = StatRateItem.Visibility == Visibility.Collapsed ? hysteresis : 0.0;
            var frameHyst = StatFrameItem.Visibility == Visibility.Collapsed ? hysteresis : 0.0;
            var elHyst = hasElapsedData && StatElapsedHost.Visibility == Visibility.Collapsed ? hysteresis : 0.0;

            var fullW = rxW + 12.0 + txW + 12.0 + rateW + 12.0 + frameW + (hasElapsedData ? 12.0 + elapsedW : 0.0)
                        + txHyst + rateHyst + frameHyst + elHyst;
            var tightAllW = rxW + 8.0 + txW + 8.0 + rateW + 8.0 + frameW + (hasElapsedData ? 8.0 + elapsedW : 0.0)
                            + txHyst + rateHyst + frameHyst + elHyst;
            var noFrameW = rxW + 8.0 + txW + 8.0 + rateW + (hasElapsedData ? 8.0 + elapsedW : 0.0)
                           + txHyst + rateHyst + elHyst;
            var noRateW = rxW + 8.0 + txW + (hasElapsedData ? 8.0 + elapsedW : 0.0)
                          + txHyst + elHyst;
            var noElapsedW = rxW + 8.0 + txW + txHyst;

            bool showTx = true;
            bool showRate = true;
            bool showFrame = true;
            bool showElapsed = hasElapsedData;
            double gap = 12.0;

            if (fullW <= availStatsW)
            {
                gap = 12.0;
            }
            else if (tightAllW <= availStatsW)
            {
                gap = 8.0;
            }
            else if (noFrameW <= availStatsW)
            {
                gap = 8.0;
                showFrame = false;
            }
            else if (noRateW <= availStatsW)
            {
                gap = 8.0;
                showFrame = false;
                showRate = false;
            }
            else if (noElapsedW <= availStatsW)
            {
                gap = 8.0;
                showFrame = false;
                showRate = false;
                showElapsed = false;
            }
            else
            {
                gap = 8.0;
                showFrame = false;
                showRate = false;
                showElapsed = false;
                showTx = false;
            }

            var targetTxVis = showTx ? Visibility.Visible : Visibility.Collapsed;
            var targetRateVis = showRate ? Visibility.Visible : Visibility.Collapsed;
            var targetFrameVis = showFrame ? Visibility.Visible : Visibility.Collapsed;
            var targetElapsedHostVis = showElapsed ? Visibility.Visible : Visibility.Collapsed;

            if (StatTxItem.Visibility != targetTxVis)
                StatTxItem.Visibility = targetTxVis;
            if (StatRateItem.Visibility != targetRateVis)
                StatRateItem.Visibility = targetRateVis;
            if (StatFrameItem.Visibility != targetFrameVis)
                StatFrameItem.Visibility = targetFrameVis;
            if (StatElapsedHost.Visibility != targetElapsedHostVis)
                StatElapsedHost.Visibility = targetElapsedHostVis;

            SetRightMarginIfNeeded(StatRxItem, showTx || showRate || showFrame || showElapsed ? gap : 0.0);
            SetRightMarginIfNeeded(StatTxItem, showRate || showFrame || showElapsed ? gap : 0.0);
            SetRightMarginIfNeeded(StatRateItem, showFrame || showElapsed ? gap : 0.0);
            SetRightMarginIfNeeded(StatFrameItem, showElapsed ? gap : 0.0);

            if (!showFrame || !showRate || (hasElapsedData && !showElapsed) || !showTx)
            {
                if (DataContext is MainViewModel vm)
                    StatusStatsStack.ToolTip = $"RX {vm.RxCount} B · TX {vm.TxCount} B · 速率 {vm.RxRateText} · 帧 {vm.FrameOkCount} ✓ / {vm.FrameErrCount} ✗{(string.IsNullOrEmpty(vm.ElapsedText) ? string.Empty : $" · 时长 {vm.ElapsedText}")}";
            }
            else if (StatusStatsStack.ToolTip is not null)
            {
                StatusStatsStack.ToolTip = null;
            }
        }
        finally
        {
            _updatingStatusBar = false;
        }
    }

    private static void SetRightMarginIfNeeded(FrameworkElement el, double right)
    {
        if (Math.Abs(el.Margin.Right - right) >= 0.1)
            el.Margin = new Thickness(0, 0, right, 0);
    }

    private double ActiveSidebarTotalWidth()
        => (DataContext is MainViewModel { SidebarCollapsed: true } ? SidebarCollapsedWidth : SidebarExpandedWidth) + SidebarGapWidth;

    private double MaxToolsWidth()
    {
        var centerMin = SyncCenterColMinWidth();
        var rootW = RootGrid is { ActualWidth: > 1 } ? RootGrid.ActualWidth : RootTargetWidth();
        return Math.Max(ToolsPanelMinWidth,
            rootW - ActiveSidebarTotalWidth() - SplitterWidth - centerMin - ToolsColumnSafety);
    }

    private double ClampToolsWidth(double width)
        => Math.Max(ToolsPanelMinWidth, Math.Min(width, MaxToolsWidth()));

    private double DeviceScale()
    {
        var m = PresentationSource.FromVisual(this)?.CompositionTarget?.TransformToDevice.M11;
        return m is > 0 ? m.Value : 1;
    }

    private double SnapWidth(double dip)
    {
        var s = DeviceScale();
        return Math.Round(dip * s) / s;
    }

    private static void OnToolsResizeAnimWidthChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is not MainWindow win || !win._isAnimatingToolsResize) return;
        win.ApplyLiveToolsWidth((double)e.NewValue);
    }

    private void FramesSplitter_PreviewMouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (e.ClickCount != 2 || _isAnimatingToolsPanel) return;
        e.Handled = true;
        _isDraggingToolsResize = false;
        StopToolsResizeLoop(finalize: false);
        var targetW = SnapWidth(ClampToolsWidth(DefaultToolsPanelWidth));
        _toolsPanelWidth = targetW;
        AnimateToolsResizeTo(targetW, durationMs: 260);
    }

    private double GetCursorXInRoot()
    {
        if (PresentationSource.FromVisual(RootGrid) is not null && GetCursorPos(out var pt))
            return RootGrid.PointFromScreen(new Point(pt.X, pt.Y)).X;
        return Mouse.GetPosition(RootGrid).X;
    }

    private void UpdateLiveToolsResizeTarget()
    {
        var rootW = RootGrid.ActualWidth;
        var minW = ToolsPanelMinWidth;
        var maxW = Math.Max(minW, MaxToolsWidth());
        var splitterLeft = GetCursorXInRoot() - _dragGrabOffset;
        _dragTargetToolsW = Math.Clamp(rootW - SplitterWidth - splitterLeft, minW, maxW);
    }

    private void StartToolsResizeLoop()
    {
        ClearToolsResizeAnimation();
        _lastResizeRenderTime = TimeSpan.MinValue;
        if (_isToolsResizeLoopActive) return;
        _isToolsResizeLoopActive = true;
        CompositionTarget.Rendering += OnToolsResizeRendering;
    }

    private void ClearToolsResizeAnimation()
    {
        _toolsResizeAnimVersion++;
        _isAnimatingToolsResize = false;
        BeginAnimation(ToolsResizeAnimWidthProperty, null);
        SyncTransitionOptimizationState();
    }

    private void StopToolsResizeLoop(bool finalize)
    {
        ClearToolsResizeAnimation();
        if (_isToolsResizeLoopActive)
        {
            CompositionTarget.Rendering -= OnToolsResizeRendering;
            _isToolsResizeLoopActive = false;
        }
        _lastResizeRenderTime = TimeSpan.MinValue;
        if (finalize && !_isAnimatingToolsPanel && DataContext is MainViewModel { ShowFramesPanel: true })
        {
            var finalW = SnapWidth(ClampToolsWidth(_dragTargetToolsW));
            _dragDisplayToolsW = finalW;
            _dragTargetToolsW = finalW;
            _toolsPanelWidth = finalW;
            CenterColDef.Width = new GridLength(1, GridUnitType.Star);
            ToolsColDef.Width = new GridLength(finalW);
            UpdateMultiFramesMaxHeight();
        }
    }

    private void AnimateToolsResizeTo(double targetWidth, int durationMs)
    {
        if (_isAnimatingToolsPanel || DataContext is not MainViewModel { ShowFramesPanel: true }) return;
        var targetW = SnapWidth(ClampToolsWidth(targetWidth));
        var curW = ToolsColDef.ActualWidth > 1 ? ToolsColDef.ActualWidth : _dragDisplayToolsW;
        _dragTargetToolsW = targetW;

        if (!IsLoaded || !DebugViewHost.IsVisible || Math.Abs(targetW - curW) < 0.5)
        {
            StopToolsResizeLoop(finalize: true);
            return;
        }

        if (_isToolsResizeLoopActive)
        {
            CompositionTarget.Rendering -= OnToolsResizeRendering;
            _isToolsResizeLoopActive = false;
        }
        _lastResizeRenderTime = TimeSpan.MinValue;

        var version = ++_toolsResizeAnimVersion;
        _isAnimatingToolsResize = true;
        CenterColDef.Width = new GridLength(1, GridUnitType.Star);
        BeginAnimation(ToolsResizeAnimWidthProperty, null);
        ToolsResizeAnimWidth = curW;
        SyncTransitionOptimizationState();

        var anim = new DoubleAnimation(curW, targetW, TimeSpan.FromMilliseconds(durationMs))
        {
            EasingFunction = CubicOut
        };
        anim.Completed += (_, _) =>
        {
            if (version != _toolsResizeAnimVersion) return;
            _isAnimatingToolsResize = false;
            BeginAnimation(ToolsResizeAnimWidthProperty, null);
            ToolsResizeAnimWidth = targetW;
            _dragDisplayToolsW = targetW;
            _dragTargetToolsW = targetW;
            _toolsPanelWidth = targetW;
            ToolsColDef.Width = new GridLength(targetW);
            SyncTransitionOptimizationState();
            UpdateMultiFramesMaxHeight();
        };
        BeginAnimation(ToolsResizeAnimWidthProperty, anim);
    }

    private void OnToolsResizeRendering(object? sender, EventArgs e)
    {
        if (!_isDraggingToolsResize || _isAnimatingToolsPanel || DataContext is not MainViewModel { ShowFramesPanel: true })
        {
            _isDraggingToolsResize = false;
            StopToolsResizeLoop(finalize: false);
            return;
        }

        // 去重同帧多次 Rendering 回调，以严格帧时间步进避免高刷/离屏加速
        double dt;
        if (e is RenderingEventArgs re)
        {
            if (re.RenderingTime == _lastResizeRenderTime) return;
            dt = _lastResizeRenderTime == TimeSpan.MinValue
                ? 1.0 / 60.0
                : Math.Clamp((re.RenderingTime - _lastResizeRenderTime).TotalSeconds, 0.0, 0.05);
            _lastResizeRenderTime = re.RenderingTime;
            if (dt <= 0.0001) return;
        }
        else
        {
            dt = 1.0 / 60.0;
        }

        // 每渲染帧直采 Win32 实时光标坐标，消除 Render(7) 优先级饿死 Input(5) 消息队列造成的步进顿挫
        if (FramesSplitter.IsDragging)
            UpdateLiveToolsResizeTarget();

        var diff = _dragTargetToolsW - _dragDisplayToolsW;
        if (Math.Abs(diff) < 0.4)
        {
            _dragDisplayToolsW = _dragTargetToolsW;
            ApplyLiveToolsWidth(_dragDisplayToolsW);
            return;
        }

        // 帧率无关指数缓出（26ms 阻尼常数：跟手利落且柔和吸收鼠标阶梯毛刺，无尾段慢速爬行）
        var alpha = 1.0 - Math.Exp(-dt / 0.026);
        _dragDisplayToolsW += diff * alpha;
        ApplyLiveToolsWidth(_dragDisplayToolsW);
    }

    private void ApplyLiveToolsWidth(double width)
    {
        var snapped = SnapWidth(ClampToolsWidth(width));
        if (!ToolsColDef.Width.IsAbsolute || Math.Abs(ToolsColDef.Width.Value - snapped) >= 0.01)
            ToolsColDef.Width = new GridLength(snapped);
    }

    private void MainWindow_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (SupportStudio.IsOpen)
            SupportStudio.RefreshLayoutForHostResize();
        if (!e.WidthChanged) return;
        if (IsLoaded && !_restoringGeometry && !_autoAdjustingPanels &&
            e.NewSize.Width > 1 && e.NewSize.Width < EffectiveNarrowLayoutThreshold() &&
            DataContext is MainViewModel vm && !vm.SidebarCollapsed && vm.ShowFramesPanel)
        {
            _autoAdjustingPanels = true;
            try { vm.SidebarCollapsed = true; }
            finally { _autoAdjustingPanels = false; }
        }
        ClampToolsColumnOnLayoutChange();
    }

    private void ClampToolsColumnOnLayoutChange()
    {
        var centerMin = SyncCenterColMinWidth();
        if (_isAnimatingToolsPanel || _isAnimatingSidebar || _isDraggingToolsResize || _isToolsResizeLoopActive || _isAnimatingToolsResize ||
            ToolsColDef is null || DataContext is not MainViewModel { ShowFramesPanel: true }) return;
        var s = DeviceScale();
        var rootT = RootTargetWidth();
        var avail = Math.Max(centerMin + SplitterWidth + ToolsPanelMinWidth, rootT - ActiveSidebarTotalWidth());
        var max = SnapWidth(Math.Max(ToolsPanelMinWidth, avail - SplitterWidth - centerMin - ToolsColumnSafety));
        var curRight = ToolsColDef.Width.IsAbsolute ? ToolsColDef.Width.Value : _toolsPanelWidth;
        var right = Math.Min(curRight, max);
        if (CenterColDef.Width.IsAbsolute)
        {
            var rightDev = Math.Round(right * s);
            var centerDev = Math.Max(Math.Round(centerMin * s),
                Math.Round(avail * s) - Math.Round(SplitterWidth * s) - rightDev);
            var nextCenter = centerDev / s;
            if (Math.Abs(CenterColDef.Width.Value - nextCenter) >= 0.01)
                CenterColDef.Width = new GridLength(nextCenter);
            right = rightDev / s;
        }
        var nextRight = Math.Max(ToolsPanelMinWidth, right);
        if (!ToolsColDef.Width.IsAbsolute || Math.Abs(ToolsColDef.Width.Value - nextRight) >= 0.01)
            ToolsColDef.Width = new GridLength(nextRight);
    }

    private double RootTargetWidth()
    {
        var framePad = WindowFrameBorder is not null
            ? WindowFrameBorder.Padding.Left + WindowFrameBorder.Padding.Right
            : 0.0;
        var rootMargin = RootGrid is not null
            ? RootGrid.Margin.Left + RootGrid.Margin.Right
            : 16.0;
        var hwnd = new WindowInteropHelper(this).Handle;
        if (hwnd != IntPtr.Zero && GetClientRect(hwnd, out var r) && r.Right > 0)
            return Math.Max(0.0, r.Right / DeviceScale() - framePad - rootMargin);
        return RootGrid?.ActualWidth ?? 0.0;
    }

    private const uint MONITOR_DEFAULTTONULL = 0;

    [StructLayout(LayoutKind.Sequential)]
    private struct CLIENTRECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    private struct RECT { public int Left, Top, Right, Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    private struct MONITORINFO
    {
        public int cbSize;
        public RECT rcMonitor;
        public RECT rcWork;
        public uint dwFlags;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct POINT { public int X, Y; }

    [DllImport("user32.dll")]
    private static extern bool GetClientRect(IntPtr hwnd, out CLIENTRECT rect);

    [DllImport("user32.dll")]
    private static extern bool GetCursorPos(out POINT pt);

    [DllImport("user32.dll")]
    private static extern IntPtr MonitorFromRect([In] ref RECT lprc, uint dwFlags);

    [DllImport("user32.dll")]
    private static extern bool GetMonitorInfo(IntPtr hMonitor, ref MONITORINFO lpmi);

    [DllImport("user32.dll")]
    private static extern uint GetDpiForSystem();

    private static void OnToolsAnimWidthChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is not MainWindow win || !win._isAnimatingToolsPanel) return;
        var rawW = Math.Max(0, (double)e.NewValue);
        var w = win.SnapWidth(rawW);
        if (!win.ToolsColDef.Width.IsAbsolute || Math.Abs(win.ToolsColDef.Width.Value - w) >= 0.01)
            win.ToolsColDef.Width = new GridLength(w);
        var ratio = win._toolsAnimTargetW > 1 ? Math.Clamp(rawW / win._toolsAnimTargetW, 0, 1) : 0;
        var splitW = win.SnapWidth(SplitterWidth * ratio);
        if (!win.SplitterColDef.Width.IsAbsolute || Math.Abs(win.SplitterColDef.Width.Value - splitW) >= 0.01)
            win.SplitterColDef.Width = new GridLength(splitW);
    }

    private void ClearToolsPanelAnimations()
    {
        BeginAnimation(ToolsAnimWidthProperty, null);
        FramesPanelTranslate.BeginAnimation(TranslateTransform.XProperty, null);
        FramesPanel.BeginAnimation(OpacityProperty, null);
        FramesPanel.CacheMode = null;
    }

    private void ApplyToolsPanelStateImmediate()
    {
        _isDraggingToolsResize = false;
        StopToolsResizeLoop(finalize: false);
        var show = DataContext is MainViewModel { ShowFramesPanel: true };
        _toolsAnimVersion++;
        _isAnimatingToolsPanel = false;
        _toolsShownState = show;
        ClearToolsPanelAnimations();
        SyncTransitionOptimizationState();

        if (show)
        {
            var targetW = SnapWidth(ClampToolsWidth(_toolsPanelWidth));
            if (RootGrid is { ActualWidth: > 1 } || RootTargetWidth() > 1)
                _toolsPanelWidth = targetW;
            _toolsAnimTargetW = targetW;
            ToolsAnimWidth = targetW;
            ToolsColDef.MinWidth = ToolsPanelMinWidth;
            ToolsColDef.Width = new GridLength(targetW);
        }
        else
        {
            if (ToolsColDef.Width.IsAbsolute && ToolsColDef.Width.Value >= ToolsPanelMinWidth)
                _toolsPanelWidth = ToolsColDef.Width.Value;
            ToolsAnimWidth = 0;
            ToolsColDef.MinWidth = 0;
            ToolsColDef.Width = new GridLength(0);
        }

        CenterColDef.Width = new GridLength(1, GridUnitType.Star);
        SplitterColDef.Width = new GridLength(show ? SplitterWidth : 0);
        FramesPanelClipHost.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        FramesPanel.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        FramesSplitter.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        FramesPanel.HorizontalAlignment = HorizontalAlignment.Stretch;
        FramesPanel.Width = double.NaN;
        FramesPanelTranslate.X = 0;
        FramesPanel.Opacity = 1;
        FramesPanel.IsHitTestVisible = true;
    }

    private void AnimateToolsPanel(bool show)
    {
        if (_isDraggingToolsResize || _isToolsResizeLoopActive || _isAnimatingToolsResize)
        {
            _isDraggingToolsResize = false;
            StopToolsResizeLoop(finalize: false);
        }
        if (!IsLoaded || !PerformanceProfile.Instance.AnimationsEnabled || !DebugViewHost.IsVisible)
        {
            ApplyToolsPanelStateImmediate();
            return;
        }
        if (_toolsShownState == show && !_isAnimatingToolsPanel)
            return;

        // 仅在稳定展开态关闭时记录用户拖动后的宽度，避免动画中途快速连点污染 _toolsPanelWidth
        if (!show && !_isAnimatingToolsPanel && ToolsColDef.Width.IsAbsolute && ToolsColDef.Width.Value >= ToolsPanelMinWidth)
            _toolsPanelWidth = ToolsColDef.Width.Value;

        var targetW = Math.Max(ToolsPanelMinWidth, SnapWidth(ClampToolsWidth(_toolsPanelWidth)));
        var version = ++_toolsAnimVersion;
        var dur = TimeSpan.FromMilliseconds(260);
        var easeOut = CubicOut;

        if (show)
        {
            // 从右侧挤入：宽度 0 → targetW，同时卡片左对齐锁宽滑入（TranslateX 28 → 0，Opacity 0.25 → 1）
            var startW = FramesPanelClipHost.Visibility == Visibility.Visible ? ToolsColDef.ActualWidth : 0;
            var startX = startW > 0.5 ? FramesPanelTranslate.X : 28.0;
            var startO = startW > 0.5 ? FramesPanel.Opacity : 0.25;

            _isAnimatingToolsPanel = true;
            _toolsShownState = true;
            _toolsAnimTargetW = targetW;
            CenterColDef.Width = new GridLength(1, GridUnitType.Star);

            ClearToolsPanelAnimations();
            FramesPanel.CacheMode = CreateHiDpiBitmapCache();
            SyncTransitionOptimizationState();
            ToolsColDef.MinWidth = 0;
            FramesPanelClipHost.Visibility = Visibility.Visible;
            FramesPanel.Visibility = Visibility.Visible;
            FramesSplitter.Visibility = Visibility.Visible;
            FramesPanel.IsHitTestVisible = true;
            FramesPanel.HorizontalAlignment = HorizontalAlignment.Left;
            FramesPanel.Width = targetW;
            FramesPanelTranslate.X = startX;
            FramesPanel.Opacity = startO;
            ToolsAnimWidth = startW;
            ToolsColDef.Width = new GridLength(SnapWidth(startW));
            SplitterColDef.Width = new GridLength(SnapWidth(SplitterWidth * (targetW > 1 ? Math.Clamp(startW / targetW, 0, 1) : 0)));

            var animW = new DoubleAnimation(startW, targetW, dur) { EasingFunction = easeOut };
            var animX = new DoubleAnimation(startX, 0, dur) { EasingFunction = easeOut };
            var animO = new DoubleAnimation(startO, 1.0, TimeSpan.FromMilliseconds(220)) { EasingFunction = easeOut };

            animW.Completed += (_, _) =>
            {
                if (version != _toolsAnimVersion) return;
                _isAnimatingToolsPanel = false;
                ClearToolsPanelAnimations();
                SyncTransitionOptimizationState();
                ToolsAnimWidth = targetW;
                _toolsPanelWidth = targetW;
                ToolsColDef.MinWidth = ToolsPanelMinWidth;
                ToolsColDef.Width = new GridLength(targetW);
                SplitterColDef.Width = new GridLength(SplitterWidth);
                FramesPanel.HorizontalAlignment = HorizontalAlignment.Stretch;
                FramesPanel.Width = double.NaN;
                FramesPanelTranslate.X = 0;
                FramesPanel.Opacity = 1;
                UpdateMultiFramesMaxHeight();
                ClampToolsColumnOnLayoutChange();
            };

            BeginAnimation(ToolsAnimWidthProperty, animW);
            FramesPanelTranslate.BeginAnimation(TranslateTransform.XProperty, animX);
            FramesPanel.BeginAnimation(OpacityProperty, animO);
        }
        else
        {
            // 从右侧挤出：宽度 startW → 0，同时卡片锁宽右移淡出（TranslateX startX → 28，Opacity startO → 0.20）
            var startW = ToolsColDef.ActualWidth > 0.5 ? ToolsColDef.ActualWidth : targetW;
            var startX = FramesPanelTranslate.X;
            var startO = FramesPanel.Opacity;

            _isAnimatingToolsPanel = true;
            _toolsShownState = false;
            _toolsAnimTargetW = targetW;
            CenterColDef.Width = new GridLength(1, GridUnitType.Star);

            ClearToolsPanelAnimations();
            FramesPanel.CacheMode = CreateHiDpiBitmapCache();
            SyncTransitionOptimizationState();
            ToolsColDef.MinWidth = 0;
            FramesPanel.IsHitTestVisible = false;
            FramesSplitter.Visibility = Visibility.Collapsed;
            FramesPanel.HorizontalAlignment = HorizontalAlignment.Left;
            FramesPanel.Width = Math.Max(targetW, startW);
            FramesPanelTranslate.X = startX;
            FramesPanel.Opacity = startO;
            ToolsAnimWidth = startW;
            ToolsColDef.Width = new GridLength(SnapWidth(startW));
            SplitterColDef.Width = new GridLength(SnapWidth(SplitterWidth * (targetW > 1 ? Math.Clamp(startW / targetW, 0, 1) : 0)));

            var animW = new DoubleAnimation(startW, 0, dur) { EasingFunction = easeOut };
            var animX = new DoubleAnimation(startX, 28.0, dur) { EasingFunction = easeOut };
            var animO = new DoubleAnimation(startO, 0.20, TimeSpan.FromMilliseconds(220))
            {
                EasingFunction = QuadIn
            };

            animW.Completed += (_, _) =>
            {
                if (version != _toolsAnimVersion) return;
                _isAnimatingToolsPanel = false;
                ClearToolsPanelAnimations();
                SyncTransitionOptimizationState();
                ToolsAnimWidth = 0;
                ToolsColDef.MinWidth = 0;
                ToolsColDef.Width = new GridLength(0);
                SplitterColDef.Width = new GridLength(0);
                FramesPanelClipHost.Visibility = Visibility.Collapsed;
                FramesPanel.Visibility = Visibility.Collapsed;
                FramesPanel.HorizontalAlignment = HorizontalAlignment.Stretch;
                FramesPanel.Width = double.NaN;
                FramesPanelTranslate.X = 0;
                FramesPanel.Opacity = 1;
                FramesPanel.IsHitTestVisible = true;
            };

            BeginAnimation(ToolsAnimWidthProperty, animW);
            FramesPanelTranslate.BeginAnimation(TranslateTransform.XProperty, animX);
            FramesPanel.BeginAnimation(OpacityProperty, animO);
        }
    }

    // ==================== 接收框精细语义着色渲染 + 滚底锁定 + 现代右键菜单 ====================

    private bool FollowLatest()
        => DataContext is MainViewModel { AutoScroll: true } && _rxPinnedToBottom;

    private void UpdateRxJumpBottomVisibility(ScrollViewer? sv)
    {
        if (RxJumpBottomBtn is null) return;
        var show = !_rxPinnedToBottom && sv is { ScrollableHeight: > 16.0 };
        RxJumpBottomBtn.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
    }

    private void RxScroll_Changed(object sender, ScrollChangedEventArgs e)
    {
        var sv = (ScrollViewer)sender;
        if (_rxFindMatches.Count > 0)
            _rxFindAdorner?.ScheduleRender();

        if (e.ExtentHeightChange != 0 || e.ViewportHeightChange != 0)
        {
            if (FollowLatest())
            {
                _rxSuppressScrollCheck = true;
                try { sv.ScrollToBottom(); }
                finally { _rxSuppressScrollCheck = false; }
            }
            if (sv.ScrollableHeight <= 1.0)
                _rxPinnedToBottom = true;
            UpdateRxJumpBottomVisibility(sv);
            return;
        }

        if (_rxSuppressScrollCheck) return;

        var dist = sv.ExtentHeight - (sv.VerticalOffset + sv.ViewportHeight);
        _rxPinnedToBottom = sv.ScrollableHeight <= 1.0 || dist <= 16.0;
        UpdateRxJumpBottomVisibility(sv);
    }

    private void ScrollRxToEnd()
        => Dispatcher.BeginInvoke(DispatcherPriority.Loaded, new Action(() =>
        {
            if (!FollowLatest()) return;
            _rxSuppressScrollCheck = true;
            try
            {
                _rxScroll?.ScrollToBottom();
                RxOutput.ScrollToEnd();
            }
            finally { _rxSuppressScrollCheck = false; }
            UpdateRxJumpBottomVisibility(_rxScroll);
        }));

    private void JumpRxToBottom()
    {
        _rxFindScrollVersion++;
        _rxPinnedToBottom = true;
        RxJumpBottomBtn.Visibility = Visibility.Collapsed;
        if (DataContext is MainViewModel vm && !vm.AutoScroll)
            vm.AutoScroll = true;

        _rxSuppressScrollCheck = true;
        try
        {
            _rxScroll?.ScrollToBottom();
            RxOutput.ScrollToEnd();
        }
        finally { _rxSuppressScrollCheck = false; }
        UpdateRxJumpBottomVisibility(_rxScroll);
    }

    private void RxJumpBottomBtn_Click(object sender, RoutedEventArgs e) => JumpRxToBottom();

    private FlowDocument CreateRxFlowDocument()
    {
        var pad = RxOutput.Document?.PagePadding ?? new Thickness(double.NaN);
        return new FlowDocument
        {
            PagePadding = pad,
            IsOptimalParagraphEnabled = false,
            IsHyphenationEnabled = false,
        };
    }

    private Brush ResolveFrozenBrush(string key, Brush fallback)
        => TryFindResource(key) as Brush ?? fallback;

    private RxBrushPalette ReadRxBrushPalette() => new(
        Rx: ResolveFrozenBrush("RxBrush", Brushes.Black),
        Tx: ResolveFrozenBrush("TxBrush", Brushes.DodgerBlue),
        Auto: ResolveFrozenBrush("AutoBrush", Brushes.MediumPurple),
        Muted: ResolveFrozenBrush("MutedBrush", Brushes.Gray),
        Ok: ResolveFrozenBrush("OkBrush", Brushes.SeaGreen),
        Danger: ResolveFrozenBrush("DangerBrush", Brushes.Crimson),
        DangerBg: ResolveFrozenBrush("DangerBgBrush", Brushes.MistyRose),
        Fill: ResolveFrozenBrush("FillBrush", Brushes.WhiteSmoke),
        Cmd: ResolveFrozenBrush("CmdBrush", Brushes.RoyalBlue),
        Tail: ResolveFrozenBrush("TailBrush", Brushes.Teal),
        TintText: ResolveFrozenBrush("TintTextBrush", Brushes.DodgerBlue),
        FilterMatchBg: ResolveFrozenBrush("FilterMatchBgBrush", Brushes.LightSkyBlue),
        FilterMatchRowBg: ResolveFrozenBrush("FilterMatchRowBgBrush", Brushes.AliceBlue),
        Accent: ResolveFrozenBrush("AccentBrush", Brushes.DodgerBlue));

    private void RefreshRxBrushPalette()
    {
        _rxPalette = ReadRxBrushPalette();
        _rxPaletteInitialized = true;
    }

    private void ScheduleRxPaletteBrushRefresh()
    {
        if (_isWindowClosed || _rxPaletteRefreshScheduled) return;
        _rxPaletteRefreshScheduled = true;
        Dispatcher.BeginInvoke(DispatcherPriority.Render, () =>
        {
            _rxPaletteRefreshScheduled = false;
            if (!_isWindowClosed)
                ApplyUpdatedRxPaletteBrushes();
        });
    }

    private void ApplyUpdatedRxPaletteBrushes()
    {
        var prev = _rxPalette;
        var next = ReadRxBrushPalette();
        _rxPalette = next;
        var hadPrev = _rxPaletteInitialized;
        _rxPaletteInitialized = true;

        if (!hadPrev || _rxRenderedLines.Count == 0)
            return;

        var rxChg = !ReferenceEquals(prev.Rx, next.Rx);
        var txChg = !ReferenceEquals(prev.Tx, next.Tx);
        var autoChg = !ReferenceEquals(prev.Auto, next.Auto);
        var mutedChg = !ReferenceEquals(prev.Muted, next.Muted);
        var okChg = !ReferenceEquals(prev.Ok, next.Ok);
        var dangerChg = !ReferenceEquals(prev.Danger, next.Danger);
        var dangerBgChg = !ReferenceEquals(prev.DangerBg, next.DangerBg);
        var fillChg = !ReferenceEquals(prev.Fill, next.Fill);
        var cmdChg = !ReferenceEquals(prev.Cmd, next.Cmd);
        var tailChg = !ReferenceEquals(prev.Tail, next.Tail);
        var tintTextChg = !ReferenceEquals(prev.TintText, next.TintText);
        var filterBgChg = !ReferenceEquals(prev.FilterMatchBg, next.FilterMatchBg);
        var filterRowChg = !ReferenceEquals(prev.FilterMatchRowBg, next.FilterMatchRowBg);
        var accentChg = !ReferenceEquals(prev.Accent, next.Accent);

        if (!(rxChg || txChg || autoChg || mutedChg || okChg || dangerChg || dangerBgChg
              || fillChg || cmdChg || tailChg || tintTextChg || filterBgChg || filterRowChg || accentChg))
            return;

        var anyRunBrushChanged = mutedChg || okChg || dangerChg || cmdChg || rxChg || tailChg || tintTextChg || filterBgChg;

        bool RoleChanged(RxBrushRole role) => role switch
        {
            RxBrushRole.Rx => rxChg,
            RxBrushRole.Tx => txChg,
            RxBrushRole.Auto => autoChg,
            RxBrushRole.Muted => mutedChg,
            RxBrushRole.Ok => okChg,
            RxBrushRole.Danger => dangerChg,
            RxBrushRole.DangerBg => dangerBgChg,
            RxBrushRole.Fill => fillChg,
            RxBrushRole.Cmd => cmdChg,
            RxBrushRole.Tail => tailChg,
            RxBrushRole.TintText => tintTextChg,
            RxBrushRole.FilterMatchBg => filterBgChg,
            RxBrushRole.FilterMatchRowBg => filterRowChg,
            RxBrushRole.Accent => accentChg,
            _ => false,
        };

        var doc = RxOutput.Document;
        for (var i = 0; i < _rxRenderedLines.Count; i++)
        {
            var entry = _rxRenderedLines[i];
            var p = entry.Paragraph;
            if (!ReferenceEquals(p.Parent, doc))
                continue;

            if (entry.ParaFgRole != RxBrushRole.None && RoleChanged(entry.ParaFgRole))
                p.Foreground = next.Resolve(entry.ParaFgRole);
            if (entry.ParaBgRole != RxBrushRole.None && RoleChanged(entry.ParaBgRole))
                p.Background = next.Resolve(entry.ParaBgRole);
            if (entry.ParaBorderRole != RxBrushRole.None && RoleChanged(entry.ParaBorderRole))
                p.BorderBrush = next.Resolve(entry.ParaBorderRole);

            if (anyRunBrushChanged && entry.HasTaggedRuns)
            {
                for (var inl = p.Inlines.FirstInline; inl is not null; inl = inl.NextInline)
                {
                    if (inl is Run run && run.Tag is RxRunRoleTag tag)
                    {
                        if (tag.Foreground != RxBrushRole.None && RoleChanged(tag.Foreground))
                            run.Foreground = next.Resolve(tag.Foreground);
                        if (tag.HasFilterBg && filterBgChg)
                            run.Background = next.FilterMatchBg;
                    }
                }
            }
        }
    }

    private static int ComputeFullRenderTailStartIndex(IReadOnlyList<RxSeg> segs, int charLimit, int paraLimit)
    {
        if (segs.Count == 0)
            return 0;

        var estChars = 0;
        var estParas = 0;
        var startIdx = segs.Count;

        for (var i = segs.Count - 1; i >= 0; i--)
        {
            var seg = segs[i];
            int cost;
            int lines;
            if (seg.Frame is { } f)
            {
                cost = Math.Max(32, f.Raw.Length * 3 + 48 + (seg.SubFieldSummary?.Length ?? 0));
                lines = 1;
            }
            else
            {
                var len = seg.Text.Length;
                if (len == 0) continue;
                cost = len + 1;
                lines = 1;
            }

            if (estParas > 0 && (estParas + lines > paraLimit || estChars + cost > charLimit))
                break;

            estChars += cost;
            estParas += lines;
            startIdx = i;
        }

        return Math.Min(startIdx, segs.Count - 1);
    }

    private void OnRxRendered(object? sender, RxRender r)
    {
        switch (r.Kind)
        {
            case RxRenderKind.Clear:
                CancelRxFindTasks(resetHiddenCache: true);
                _rxFindScrollVersion++;
                _rxSuppressScrollCheck = false;
                _rxRenderedLines.Clear();
                _rxChars = 0;
                RxOutput.Document = CreateRxFlowDocument();
                _rxFindMatches.Clear();
                _rxCurrentMatchIndex = -1;
                _rxFindMatchesCapped = false;
                _rxFindTimedOut = false;
                _rxFindAdorner?.Clear();
                if (_rxFindOpen)
                    UpdateRxFindCounterUi();
                _rxPinnedToBottom = true;
                RxJumpBottomBtn.Visibility = Visibility.Collapsed;
                break;

            case RxRenderKind.Append:
                var prevLineCount = _rxRenderedLines.Count;
                var matchesChanged = false;
                var timedOutChanged = false;
                RxOutput.BeginChange();
                try
                {
                    AppendSegments(RxOutput.Document, r.Segments, startIndex: 0);
                    if (_rxFindOpen
                        && !_rxCurrentSearch.IsEmpty
                        && _rxCurrentSearch.IsValid
                        && !_rxFindSearching
                        && !_rxFindTimedOut
                        && !_rxFindMatchesCapped)
                    {
                        var sw = Stopwatch.StartNew();
                        var isRegex = _rxCurrentSearch.Options.UseRegex;
                        for (var i = prevLineCount; i < _rxRenderedLines.Count; i++)
                        {
                            if (_rxFindMatches.Count >= MaxTotalFindMatches)
                            {
                                _rxFindMatchesCapped = true;
                                matchesChanged = true;
                                break;
                            }
                            if (sw.ElapsedMilliseconds >= AppendFindBudgetMs)
                            {
                                if (isRegex)
                                {
                                    _rxFindTimedOut = true;
                                    timedOutChanged = true;
                                }
                                break;
                            }

                            var lineStartMs = isRegex ? sw.ElapsedMilliseconds : 0;
                            if (AppendMatchesForLine(_rxRenderedLines[i], _rxCurrentSearch, out var hitCap))
                                matchesChanged = true;
                            if (hitCap)
                            {
                                _rxFindMatchesCapped = true;
                                matchesChanged = true;
                                break;
                            }
                            if (isRegex && sw.ElapsedMilliseconds - lineStartMs >= SlowRegexSingleLineThresholdMs)
                            {
                                _rxFindTimedOut = true;
                                timedOutChanged = true;
                                break;
                            }
                        }
                        if (_rxCurrentMatchIndex < 0 && _rxFindMatches.Count > 0)
                            _rxCurrentMatchIndex = 0;
                    }
                    if (TrimIfNeeded())
                        matchesChanged = true;
                }
                finally { RxOutput.EndChange(); }

                if (_rxFindOpen)
                {
                    if (matchesChanged)
                        _rxFindAdorner?.UpdateMatches(_rxFindMatches, _rxCurrentMatchIndex, assumeOrdered: true);

                    if (matchesChanged || timedOutChanged)
                        UpdateRxFindCounterUi();

                    if (IsMatchesOnlyFilterActive())
                        ScheduleHiddenCountRefresh(immediate: false);
                }
                break;

            case RxRenderKind.Full:
                string? anchorText = null;
                var anchorCharStart = -1;
                if (_rxFindOpen && _rxCurrentMatchIndex >= 0 && _rxCurrentMatchIndex < _rxFindMatches.Count)
                {
                    var curVisual = _rxFindMatches[_rxCurrentMatchIndex];
                    var entry = FindRenderedEntryByLineId(curVisual.LineId);
                    if (entry is not null)
                    {
                        anchorText = entry.FullText;
                        anchorCharStart = curVisual.Spans.Count > 0 ? curVisual.Spans[0].CharStart : 0;
                    }
                }

                var scrollAfterFull = _rxFindOpen && _rxFindScrollOnNextFull;
                _rxFindScrollOnNextFull = false;
                _rxFindScrollVersion++;
                CancelRxFindTasks(resetHiddenCache: false);

                var wasPinned = _rxPinnedToBottom;
                var offset = _rxScroll?.VerticalOffset ?? RxOutput.VerticalOffset;
                var segCount = r.Segments.Count;
                var trimCharLimit = segCount > EffectiveMaxRenderedParagraphs ? EffectiveRxTrimKeep : EffectiveRxTrimThreshold;
                var trimParaLimit = segCount > EffectiveMaxRenderedParagraphs ? EffectiveMaxRenderedParagraphsKeep : EffectiveMaxRenderedParagraphs;
                var startSegIdx = ComputeFullRenderTailStartIndex(r.Segments, trimCharLimit, trimParaLimit);

                var newDoc = CreateRxFlowDocument();
                _rxRenderedLines.Clear();
                _rxChars = 0;
                AppendSegments(newDoc, r.Segments, startSegIdx);

                _rxSuppressScrollCheck = true;
                try
                {
                    RxOutput.Document = newDoc;
                    if (!scrollAfterFull)
                    {
                        if (wasPinned && DataContext is MainViewModel { AutoScroll: true })
                        {
                            _rxPinnedToBottom = true;
                            _rxScroll?.ScrollToBottom();
                        }
                        else
                        {
                            _rxScroll?.ScrollToVerticalOffset(offset);
                        }
                    }
                }
                finally { _rxSuppressScrollCheck = false; }
                UpdateRxJumpBottomVisibility(_rxScroll);

                if (_rxFindOpen)
                {
                    StartRxFindOnRenderedLines(scrollToCurrent: scrollAfterFull, anchorText: anchorText, anchorCharStart: anchorCharStart);
                }
                else if (_rxFindMatches.Count > 0)
                {
                    _rxFindMatches.Clear();
                    _rxCurrentMatchIndex = -1;
                    _rxFindMatchesCapped = false;
                    _rxFindTimedOut = false;
                    _rxFindAdorner?.Clear();
                }
                break;
        }
    }

    private LineIcon MakeRxMenuIcon(string resourceKey)
    {
        var icon = new LineIcon
        {
            Size = 14.5,
            StrokeThickness = 1.65,
        };
        icon.SetResourceReference(LineIcon.DataProperty, resourceKey);
        return icon;
    }

    private void CopyRxSelectionSafe()
    {
        var text = RxOutput.Selection?.Text;
        if (string.IsNullOrEmpty(text)) return;
        for (var attempt = 0; attempt < 3; attempt++)
        {
            try
            {
                Clipboard.SetText(text);
                return;
            }
            catch
            {
                if (attempt < 2)
                    Thread.Sleep(20);
            }
        }
        AppLog.Warn("接收区复制失败：剪贴板被其他进程占用");
    }

    private ContextMenu BuildRxContextMenu()
    {
        var menu = new ContextMenu();

        var copyItem = new MenuItem
        {
            Icon = MakeRxMenuIcon("IcoCopy"),
            Header = "复制",
            InputGestureText = "Ctrl+C",
        };
        copyItem.Click += (_, _) => CopyRxSelectionSafe();

        var selectAllItem = new MenuItem
        {
            Icon = MakeRxMenuIcon("IcoSelectAll"),
            Header = "全选",
            InputGestureText = "Ctrl+A",
        };
        selectAllItem.Click += (_, _) => RxOutput.SelectAll();

        var findItem = new MenuItem
        {
            Icon = MakeRxMenuIcon("IcoSearch"),
            Header = "查找",
            InputGestureText = "Ctrl+F",
        };
        findItem.Click += (_, _) => OpenRxFindBar();

        var toggleFmtItem = new MenuItem
        {
            Icon = MakeRxMenuIcon("IcoSwap"),
            Header = "切换为文本显示",
        };
        toggleFmtItem.Click += (_, _) =>
        {
            if (DataContext is MainViewModel vm)
                vm.ShowHex = !vm.ShowHex;
        };

        var bottomItem = new MenuItem
        {
            Icon = MakeRxMenuIcon("IcoFollow"),
            Header = "回到底部",
        };
        bottomItem.Click += (_, _) => JumpRxToBottom();

        var clearItem = new MenuItem
        {
            Icon = MakeRxMenuIcon("IcoTrash"),
            Header = "清空接收",
        };
        clearItem.Click += (_, _) =>
        {
            if (DataContext is MainViewModel vm)
                vm.ClearRxCommand.Execute(null);
        };

        menu.Items.Add(copyItem);
        menu.Items.Add(selectAllItem);
        menu.Items.Add(findItem);
        menu.Items.Add(new Separator());
        menu.Items.Add(toggleFmtItem);
        menu.Items.Add(bottomItem);
        menu.Items.Add(new Separator());
        menu.Items.Add(clearItem);

        menu.Opened += (_, _) =>
        {
            var vm = DataContext as MainViewModel;
            copyItem.IsEnabled = RxOutput.Selection is not null && !RxOutput.Selection.IsEmpty;
            selectAllItem.IsEnabled = vm is { HasRxLines: true };
            if (vm is not null)
                toggleFmtItem.Header = vm.ShowHex ? "切换为文本显示" : "切换为 HEX 显示";
            bottomItem.IsEnabled = !_rxPinnedToBottom && _rxScroll is { ScrollableHeight: > 1.0 };
            clearItem.IsEnabled = vm is { HasRxLines: true };
        };

        return menu;
    }

    /// <summary>直接向已加入文档的 Paragraph 尾部写入冻结画刷 Run（零临时 TextContainer、零 DynamicResource 树遍历）。</summary>
    private static void AddDirectRun(
        Paragraph p,
        string text,
        Brush? foreground = null,
        Brush? background = null,
        FontWeight? fontWeight = null,
        RxRunRoleTag? tag = null)
    {
        if (string.IsNullOrEmpty(text))
            return;
        var run = new Run(text, p.ContentEnd);
        if (foreground is not null)
            run.Foreground = foreground;
        if (background is not null)
            run.Background = background;
        if (fontWeight.HasValue)
            run.FontWeight = fontWeight.Value;
        if (tag is not null)
            run.Tag = tag;
    }

    private void AppendSegments(FlowDocument doc, IReadOnlyList<RxSeg> segs, int startIndex)
    {
        if (DataContext is not MainViewModel vm) return;
        if (!_rxPaletteInitialized)
            RefreshRxBrushPalette();

        var pal = _rxPalette;
        var filtering = vm.IsFilteringActive;
        var filter = vm.ActiveCompiledFilter;
        var highlightAll = filtering && vm.FilterDisplayMode == RxFilterDisplayMode.HighlightAll;

        for (var idx = Math.Max(0, startIndex); idx < segs.Count; idx++)
        {
            var seg = segs[idx];
            if (seg.Kind is RxSegKind.FrameOk or RxSegKind.FrameErr && seg.Frame is { } frame)
            {
                var lineId = _nextRxLineId++;
                var entry = BuildParsedFrameParagraph(
                    doc, lineId, frame, seg.SubFieldSummary, seg.IsFilterMatch, vm, seg.Timestamp, in pal);
                _rxRenderedLines.Add(entry);
                _rxChars += entry.CharCost;
                continue;
            }

            var text = seg.Text;
            if (text.Length == 0) continue;

            if (seg.Kind is RxSegKind.SystemInfo or RxSegKind.SystemError)
            {
                var isErr = seg.Kind == RxSegKind.SystemError;
                var sysFgRole = isErr ? RxBrushRole.Danger : RxBrushRole.Muted;
                var sysBgRole = isErr ? RxBrushRole.DangerBg : RxBrushRole.Fill;
                var sysBorderRole = RxBrushRole.None;
                var p = new Paragraph
                {
                    TextAlignment = TextAlignment.Center,
                    Margin = new Thickness(16, 4, 16, 4),
                    Padding = new Thickness(10, 3, 10, 3),
                    FontSize = Math.Max(11, FontSize - 1),
                    Background = pal.Resolve(sysBgRole),
                    Foreground = pal.Resolve(sysFgRole),
                };

                if (highlightAll && seg.IsFilterMatch && !isErr)
                {
                    sysBorderRole = RxBrushRole.Accent;
                    p.BorderBrush = pal.Accent;
                    p.BorderThickness = new Thickness(2.5, 0, 0, 0);
                }

                doc.Blocks.Add(p);

                var bodyStart = Math.Clamp(seg.SystemBodyOffset, 0, text.Length);
                var bodyLen = Math.Clamp(seg.SystemBodyLength, 0, text.Length - bodyStart);
                var hasTaggedRuns = false;
                if (filtering && seg.IsFilterMatch && bodyLen > 0)
                {
                    var body = text.Substring(bodyStart, bodyLen);
                    var spans = filter.FindTextSpans(body, MaxFilterHighlightSpansPerLine);
                    if (bodyStart > 0)
                        AddDirectRun(p, text[..bodyStart]);
                    hasTaggedRuns = AddHighlightedRuns(p, body, spans, pal.FilterMatchBg, overrideFgRole: RxBrushRole.None, in pal);
                    var tailPos = bodyStart + bodyLen;
                    if (tailPos < text.Length)
                        AddDirectRun(p, text[tailPos..]);
                }
                else
                {
                    AddDirectRun(p, text);
                }

                var sysCost = Math.Max(1, text.Length + 1);
                _rxRenderedLines.Add(new RxRenderedLineEntry(
                    lineId: _nextRxLineId++,
                    paragraph: p,
                    fullText: text,
                    charCost: sysCost,
                    bodyCharStart: bodyStart,
                    bodyCharLength: bodyLen,
                    rawBytes: null,
                    isHexBody: false,
                    hexSegments: null,
                    paraFgRole: sysFgRole,
                    paraBgRole: sysBgRole,
                    paraBorderRole: sysBorderRole,
                    hasTaggedRuns: hasTaggedRuns));
                _rxChars += sysCost;
                continue;
            }

            var lineFgRole = seg.Kind == RxSegKind.AutoReply
                ? RxBrushRole.Auto
                : (seg.IsTx ? RxBrushRole.Tx : RxBrushRole.Rx);
            var lineFgBrush = pal.Resolve(lineFgRole);

            // 标准分段为单行（不含 \n），仍兼容防御性拆分以保证单段落模型绝对稳健
            var start = 0;
            for (var i = 0; i <= text.Length; i++)
            {
                if (i != text.Length && text[i] != '\n') continue;
                if (i > start)
                {
                    var line = start == 0 && i == text.Length ? text : text[start..i];
                    var tsLen = Math.Clamp(seg.TimestampLength, 0, line.Length);
                    var prefixLen = Math.Clamp(seg.PrefixLength, tsLen, line.Length);
                    var body = line[prefixLen..];

                    IReadOnlyList<TextSpan> bodySpans = Array.Empty<TextSpan>();
                    var applyFilter = filtering && seg.IsFilterMatch;
                    if (applyFilter && body.Length > 0)
                    {
                        if (seg.IsHexBody && seg.RawBytes is { Length: > 0 } raw)
                        {
                            var byteSpans = filter.FindAllMatchingByteSpans(raw, vm.CurrentTextEncodingMode);
                            if (byteSpans.Count > 0)
                                bodySpans = RxFilter.ProjectByteSpansToHexCharSpans(byteSpans, raw.Length, MaxFilterHighlightSpansPerLine);
                        }
                        else
                        {
                            bodySpans = filter.FindTextSpans(body, MaxFilterHighlightSpansPerLine);
                        }
                    }

                    var hasLeftAccent = false;
                    var paraBgRole = RxBrushRole.None;
                    var paraBorderRole = RxBrushRole.None;
                    var p = new Paragraph { Foreground = lineFgBrush };
                    if (highlightAll && seg.IsFilterMatch)
                    {
                        paraBgRole = RxBrushRole.FilterMatchRowBg;
                        paraBorderRole = RxBrushRole.Accent;
                        p.Background = pal.FilterMatchRowBg;
                        p.BorderBrush = pal.Accent;
                        p.BorderThickness = new Thickness(2.5, 0, 0, 0);
                        hasLeftAccent = true;
                    }
                    else if (applyFilter && bodySpans.Count == 0 && !seg.HasFrameInlineMatch)
                    {
                        // 跨模式回退指示：文本视图命中原始 HEX 字节或 HEX 视图跨包汉字命中时保留左侧强调竖边
                        paraBorderRole = RxBrushRole.Accent;
                        p.BorderBrush = pal.Accent;
                        p.BorderThickness = new Thickness(2.5, 0, 0, 0);
                        hasLeftAccent = true;
                    }

                    var baseLeftPad = hasLeftAccent ? 6.0 : 0.0;
                    var indentTpl = seg.ContinuationIndentPrefix;
                    if (!string.IsNullOrEmpty(indentTpl))
                    {
                        var indentW = MeasureContinuationIndentWidth(indentTpl);
                        p.Padding = new Thickness(baseLeftPad + indentW, 0, 0, 0);
                        p.Margin = new Thickness(0, 0, 0, 1.5);
                    }
                    else if (hasLeftAccent)
                    {
                        p.Padding = new Thickness(baseLeftPad, 0, 0, 0);
                    }

                    doc.Blocks.Add(p);

                    var hasTaggedRuns = false;
                    if (tsLen > 0)
                    {
                        AddDirectRun(p, line[..tsLen], foreground: pal.Muted, tag: TagMuted);
                        hasTaggedRuns = true;
                    }
                    if (bodySpans.Count == 0)
                    {
                        if (tsLen < line.Length)
                            AddDirectRun(p, tsLen == 0 ? line : line[tsLen..]);
                    }
                    else
                    {
                        if (prefixLen > tsLen)
                            AddDirectRun(p, line[tsLen..prefixLen]);
                        if (AddHighlightedRuns(p, body, bodySpans, pal.FilterMatchBg, overrideFgRole: RxBrushRole.None, in pal))
                            hasTaggedRuns = true;
                    }

                    var paraCost = line.Length + 1;
                    _rxRenderedLines.Add(new RxRenderedLineEntry(
                        lineId: _nextRxLineId++,
                        paragraph: p,
                        fullText: line,
                        charCost: paraCost,
                        bodyCharStart: prefixLen,
                        bodyCharLength: body.Length,
                        rawBytes: seg.RawBytes,
                        isHexBody: seg.IsHexBody,
                        hexSegments: null,
                        continuationIndentPrefix: indentTpl,
                        baseLeftPadding: baseLeftPad,
                        paraFgRole: lineFgRole,
                        paraBgRole: paraBgRole,
                        paraBorderRole: paraBorderRole,
                        hasTaggedRuns: hasTaggedRuns));
                    _rxChars += paraCost;
                }
                start = i + 1;
            }
        }
    }

    private static readonly NumberSubstitution DefaultNumberSubstitution = new();

    private double MeasureContinuationIndentWidth(string indentTemplate)
    {
        var fontFamily = RxOutput.FontFamily;
        var fontSize = RxOutput.FontSize;
        var dpi = VisualTreeHelper.GetDpi(RxOutput).PixelsPerDip;
        if (!double.IsFinite(dpi) || dpi <= 0) dpi = 1.0;

        var key = (fontFamily.Source ?? string.Empty, fontSize, dpi, indentTemplate);
        if (_continuationIndentCache.TryGetValue(key, out var cached))
            return cached;

        if (_continuationIndentCache.Count >= 32)
            _continuationIndentCache.Clear();

        var typeface = new Typeface(fontFamily, RxOutput.FontStyle, RxOutput.FontWeight, RxOutput.FontStretch);
        var ft = new FormattedText(
            indentTemplate,
            System.Globalization.CultureInfo.CurrentUICulture,
            FlowDirection.LeftToRight,
            typeface,
            fontSize,
            Brushes.Black,
            DefaultNumberSubstitution,
            TextOptions.GetTextFormattingMode(RxOutput),
            pixelsPerDip: dpi);

        var width = ft.WidthIncludingTrailingWhitespace;
        _continuationIndentCache[key] = width;
        return width;
    }

    private void RefreshContinuationIndents()
    {
        _continuationIndentCache.Clear();
        var updated = false;
        for (var i = 0; i < _rxRenderedLines.Count; i++)
        {
            var entry = _rxRenderedLines[i];
            if (string.IsNullOrEmpty(entry.ContinuationIndentPrefix))
                continue;
            var indentW = MeasureContinuationIndentWidth(entry.ContinuationIndentPrefix);
            entry.Paragraph.Padding = new Thickness(entry.BaseLeftPadding + indentW, 0, 0, 0);
            updated = true;
        }
        if (updated && _rxFindMatches.Count > 0)
            _rxFindAdorner?.ScheduleRender();
    }

    /// <summary>
    /// 将正文拆分为普通/命中高亮 Run 直接写入 Paragraph 尾部，合并紧邻高亮片段并限制每行拆分数以杜绝 FlowDocument Run 爆炸。
    /// 返回是否写入了带自定义画刷 Tag 的 Run。
    /// </summary>
    private static bool AddHighlightedRuns(
        Paragraph p,
        string text,
        IReadOnlyList<TextSpan>? spans,
        Brush filterBgBrush,
        RxBrushRole overrideFgRole,
        in RxBrushPalette pal,
        FontWeight? fontWeight = null)
    {
        if (string.IsNullOrEmpty(text))
            return false;

        Brush? fgBrush = overrideFgRole != RxBrushRole.None ? pal.Resolve(overrideFgRole) : null;
        var normalTag = GetRunRoleTag(overrideFgRole, hasFilterBg: false);

        if (spans is null || spans.Count == 0)
        {
            AddDirectRun(p, text, foreground: fgBrush, fontWeight: fontWeight, tag: normalTag);
            return normalTag is not null;
        }

        var hitTag = GetRunRoleTag(overrideFgRole, hasFilterBg: true);
        var cursor = 0;
        var emittedHits = 0;
        var anyTagged = normalTag is not null;

        for (var i = 0; i < spans.Count && emittedHits < MaxFilterHighlightSpansPerLine; i++)
        {
            var sp = spans[i];
            if (sp.Length <= 0) continue;
            var s = Math.Clamp(sp.Start, cursor, text.Length);
            var e = Math.Clamp(sp.Start + sp.Length, s, text.Length);
            if (e <= s) continue;

            // 合并相邻/重叠的筛选命中片段，减少 Run 拆分数量
            while (i + 1 < spans.Count)
            {
                var next = spans[i + 1];
                if (next.Length <= 0) { i++; continue; }
                var ns = Math.Clamp(next.Start, 0, text.Length);
                var ne = Math.Clamp(next.Start + next.Length, ns, text.Length);
                if (ns <= e)
                {
                    if (ne > e) e = ne;
                    i++;
                    continue;
                }
                break;
            }

            if (s > cursor)
                AddDirectRun(p, text[cursor..s], foreground: fgBrush, fontWeight: fontWeight, tag: normalTag);

            AddDirectRun(p, text[s..e], foreground: fgBrush, background: filterBgBrush, fontWeight: fontWeight, tag: hitTag);
            anyTagged = true;
            emittedHits++;
            cursor = e;
        }

        if (cursor < text.Length)
            AddDirectRun(p, text[cursor..], foreground: fgBrush, fontWeight: fontWeight, tag: normalTag);

        return anyTagged;
    }

    private static IReadOnlyList<TextSpan> SliceLocalSpans(
        IReadOnlyList<TextSpan> globalSpans,
        int segmentCharStart,
        int segmentCharLength)
    {
        var segEnd = segmentCharStart + segmentCharLength;
        List<TextSpan>? local = null;
        for (var i = 0; i < globalSpans.Count; i++)
        {
            var sp = globalSpans[i];
            var spEnd = sp.Start + sp.Length;
            if (spEnd <= segmentCharStart) continue;
            if (sp.Start >= segEnd) break;
            var oStart = Math.Max(sp.Start, segmentCharStart);
            var oEnd = Math.Min(spEnd, segEnd);
            if (oEnd > oStart)
            {
                local ??= new List<TextSpan>(4);
                local.Add(new TextSpan(oStart - segmentCharStart, oEnd - oStart));
            }
        }
        return local is { Count: > 0 } ? local : Array.Empty<TextSpan>();
    }

    private static RxRenderedLineEntry BuildParsedFrameParagraph(
        FlowDocument doc,
        long lineId,
        ParsedFrame frame,
        string? precomputedSubSummary,
        bool isFilterMatch,
        MainViewModel vm,
        DateTime ts,
        in RxBrushPalette pal)
    {
        var summary = frame.Ok ? (precomputedSubSummary ?? vm.GetFrameSubFieldSummary(frame)) : string.Empty;
        var spec = MainViewModel.BuildParsedFrameDisplaySpec(frame, ts, vm.ShowTimestamp, summary);
        var filtering = vm.IsFilteringActive;
        var filter = vm.ActiveCompiledFilter;
        var highlightAll = filtering && vm.FilterDisplayMode == RxFilterDisplayMode.HighlightAll;
        var applyFilter = filtering && isFilterMatch;

        var paraBgRole = RxBrushRole.None;
        var paraBorderRole = RxBrushRole.None;
        var p = new Paragraph();
        if (!frame.Ok)
        {
            paraBgRole = RxBrushRole.DangerBg;
            paraBorderRole = RxBrushRole.Danger;
            p.Background = pal.DangerBg;
            p.BorderBrush = pal.Danger;
            p.BorderThickness = new Thickness(2.5, 0, 0, 0);
            p.Padding = new Thickness(6, 2, 4, 2);
        }
        else if (highlightAll && isFilterMatch)
        {
            paraBgRole = RxBrushRole.FilterMatchRowBg;
            paraBorderRole = RxBrushRole.Accent;
            p.Background = pal.FilterMatchRowBg;
            p.BorderBrush = pal.Accent;
            p.BorderThickness = new Thickness(2.5, 0, 0, 0);
            p.Padding = new Thickness(6, 0, 0, 0);
        }

        doc.Blocks.Add(p);

        if (spec.TimestampText.Length > 0)
            AddDirectRun(p, spec.TimestampText, foreground: pal.Muted, tag: TagMuted);

        var statusRole = frame.Ok ? RxBrushRole.Ok : RxBrushRole.Danger;
        var statusBrush = pal.Resolve(statusRole);
        var statusTag = GetRunRoleTag(statusRole, hasFilterBg: false);
        AddDirectRun(p, spec.StatusPrefix, foreground: statusBrush, fontWeight: FontWeights.SemiBold, tag: statusTag);

        var anyInlineHighlight = false;
        if (spec.TemplateText.Length > 0)
        {
            var bracketed = spec.TemplateText[..^1];
            if (applyFilter)
            {
                var tplSpans = filter.FindTextSpans(bracketed, MaxFilterHighlightSpansPerLine);
                if (tplSpans.Count > 0) anyInlineHighlight = true;
                AddHighlightedRuns(p, bracketed, tplSpans, pal.FilterMatchBg, statusRole, in pal, FontWeights.SemiBold);
                AddDirectRun(p, " ", foreground: statusBrush, fontWeight: FontWeights.SemiBold, tag: statusTag);
            }
            else
            {
                AddDirectRun(p, spec.TemplateText, foreground: statusBrush, fontWeight: FontWeights.SemiBold, tag: statusTag);
            }
        }

        IReadOnlyList<TextSpan> segCharSpans = Array.Empty<TextSpan>();
        if (applyFilter && frame.Raw.Length > 0 && spec.HexSegments.Length > 0)
        {
            var byteSpans = filter.FindAllMatchingByteSpans(frame.Raw, vm.CurrentTextEncodingMode);
            if (byteSpans.Count > 0)
            {
                segCharSpans = RxFilter.ProjectByteSpansToSegmentedHexCharSpans(
                    byteSpans, frame.Raw.Length, spec.HexSegments, MaxFilterHighlightSpansPerLine);
                if (segCharSpans.Count > 0)
                    anyInlineHighlight = true;
            }
        }

        var ranges = spec.Ranges;
        var raw = frame.Raw;
        Span<(int Start, int End, int StyleIdx)> parts = stackalloc (int, int, int)[4];
        parts[0] = (0, Math.Clamp(ranges.HeaderEnd, 0, raw.Length), 0);
        parts[1] = (Math.Clamp(ranges.CmdStart, 0, raw.Length), Math.Clamp(ranges.CmdEnd, 0, raw.Length), 1);
        parts[2] = (Math.Clamp(ranges.PayloadStart, 0, raw.Length), Math.Clamp(ranges.PayloadEnd, 0, raw.Length), 2);
        parts[3] = (Math.Clamp(ranges.TailStart, 0, raw.Length), raw.Length, 3);

        var segIdx = 0;
        for (var i = 0; i < 4; i++)
        {
            var (s, e, styleIdx) = parts[i];
            if (e <= s) continue;
            if (segIdx > 0)
                AddDirectRun(p, " │ ", foreground: pal.Muted, tag: TagMuted);

            var hex = Hex.Encode(raw.AsSpan(s, e - s));
            var role = styleIdx switch
            {
                0 => RxBrushRole.Muted,
                1 => RxBrushRole.Cmd,
                2 => RxBrushRole.Rx,
                _ => frame.Ok ? RxBrushRole.Tail : RxBrushRole.Danger,
            };
            var weight = styleIdx is 1 or 2 ? FontWeights.SemiBold : FontWeights.Normal;

            if (segCharSpans.Count > 0 && segIdx < spec.HexSegments.Length)
            {
                var hs = spec.HexSegments[segIdx];
                var localSpans = SliceLocalSpans(segCharSpans, hs.CharStart, hex.Length);
                AddHighlightedRuns(p, hex, localSpans, pal.FilterMatchBg, role, in pal, weight);
            }
            else
            {
                AddDirectRun(p, hex, foreground: pal.Resolve(role), fontWeight: weight, tag: GetRunRoleTag(role, hasFilterBg: false));
            }
            segIdx++;
        }

        if (spec.ErrorText.Length > 0)
        {
            AddDirectRun(p, spec.ErrorPrefix, foreground: pal.Danger, fontWeight: FontWeights.SemiBold, tag: TagDanger);
            if (applyFilter)
            {
                var errSpans = filter.FindTextSpans(spec.ErrorText, MaxFilterHighlightSpansPerLine);
                if (errSpans.Count > 0) anyInlineHighlight = true;
                AddHighlightedRuns(p, spec.ErrorText, errSpans, pal.FilterMatchBg, RxBrushRole.Danger, in pal, FontWeights.SemiBold);
            }
            else
            {
                AddDirectRun(p, spec.ErrorText, foreground: pal.Danger, fontWeight: FontWeights.SemiBold, tag: TagDanger);
            }
        }
        else if (spec.SummaryText.Length > 0)
        {
            AddDirectRun(p, spec.SummaryPrefix, foreground: pal.Muted, tag: TagMuted);
            if (applyFilter)
            {
                var sumSpans = filter.FindTextSpans(spec.SummaryText, MaxFilterHighlightSpansPerLine);
                if (sumSpans.Count > 0) anyInlineHighlight = true;
                AddHighlightedRuns(p, spec.SummaryText, sumSpans, pal.FilterMatchBg, RxBrushRole.TintText, in pal, FontWeights.Medium);
            }
            else
            {
                AddDirectRun(p, spec.SummaryText, foreground: pal.TintText, fontWeight: FontWeights.Medium, tag: TagTintText);
            }
        }

        if (applyFilter && !anyInlineHighlight && frame.Ok && !highlightAll)
        {
            paraBorderRole = RxBrushRole.Accent;
            p.BorderBrush = pal.Accent;
            p.BorderThickness = new Thickness(2.5, 0, 0, 0);
            p.Padding = new Thickness(6, 0, 0, 0);
        }

        return new RxRenderedLineEntry(
            lineId: lineId,
            paragraph: p,
            fullText: spec.FullText,
            charCost: Math.Max(1, spec.FullText.Length + 1),
            bodyCharStart: spec.FirstHexCharStart,
            bodyCharLength: spec.HexBodyLength,
            rawBytes: frame.Raw,
            isHexBody: true,
            hexSegments: spec.HexSegments,
            paraFgRole: RxBrushRole.None,
            paraBgRole: paraBgRole,
            paraBorderRole: paraBorderRole,
            hasTaggedRuns: true);
    }

    private bool TrimIfNeeded()
    {
        var charThreshold = EffectiveRxTrimThreshold;
        var paraThreshold = EffectiveMaxRenderedParagraphs;
        if (_rxChars <= charThreshold && _rxRenderedLines.Count <= paraThreshold)
            return false;

        var charKeep = EffectiveRxTrimKeep;
        var paraKeep = EffectiveMaxRenderedParagraphsKeep;
        var blocks = RxOutput.Document.Blocks;
        var removedLines = 0;
        while ((_rxChars > charKeep || _rxRenderedLines.Count - removedLines > paraKeep)
               && blocks.Count > 1
               && blocks.FirstBlock is Block first
               && removedLines < _rxRenderedLines.Count)
        {
            blocks.Remove(first);
            _rxChars = Math.Max(0, _rxChars - _rxRenderedLines[removedLines].CharCost);
            removedLines++;
        }

        if (removedLines > 0)
            _rxRenderedLines.RemoveRange(0, removedLines);

        if (removedLines == 0 || _rxFindMatches.Count == 0)
            return false;

        var firstKeptLineId = _rxRenderedLines.Count > 0 ? _rxRenderedLines[0].LineId : long.MaxValue;
        var pruned = 0;
        while (pruned < _rxFindMatches.Count && _rxFindMatches[pruned].LineId < firstKeptLineId)
            pruned++;

        if (pruned == 0)
            return false;

        _rxFindMatches.RemoveRange(0, pruned);
        if (_rxFindMatches.Count < MaxTotalFindMatches)
            _rxFindMatchesCapped = false;

        if (_rxFindMatches.Count == 0)
        {
            _rxCurrentMatchIndex = -1;
        }
        else if (_rxCurrentMatchIndex >= 0)
        {
            _rxCurrentMatchIndex = Math.Clamp(_rxCurrentMatchIndex - pruned, 0, _rxFindMatches.Count - 1);
        }
        return true;
    }

    // ==================== 接收区 Ctrl+F 浮动快速查找 + Adorner 覆盖层 + 视口 40% 平滑定位 ====================

    private bool IsMatchesOnlyFilterActive()
        => DataContext is MainViewModel { IsFilteringActive: true, FilterDisplayMode: RxFilterDisplayMode.MatchesOnly };

    private void CancelRxFindTasks(bool resetHiddenCache)
    {
        _rxFindGeneration++;
        _rxFindSearching = false;
        if (_rxFindCts is not null)
        {
            try { _rxFindCts.Cancel(); } catch { /* 忽略已取消异常 */ }
            _rxFindCts.Dispose();
            _rxFindCts = null;
        }

        _rxHiddenCountGeneration++;
        _rxHiddenCountInFlight = false;
        _rxHiddenCountPending = false;
        _rxHiddenCountTimer?.Stop();
        if (_rxHiddenCountCts is not null)
        {
            try { _rxHiddenCountCts.Cancel(); } catch { /* 忽略已取消异常 */ }
            _rxHiddenCountCts.Dispose();
            _rxHiddenCountCts = null;
        }

        if (resetHiddenCache)
        {
            _cachedFullBufferMatchCount = 0;
            _cachedFullBufferCapped = false;
        }
    }

    private RxRenderedLineEntry? FindRenderedEntryByLineId(long lineId)
    {
        int lo = 0, hi = _rxRenderedLines.Count - 1;
        while (lo <= hi)
        {
            var mid = lo + ((hi - lo) >> 1);
            var id = _rxRenderedLines[mid].LineId;
            if (id == lineId) return _rxRenderedLines[mid];
            if (id < lineId) lo = mid + 1;
            else hi = mid - 1;
        }
        return null;
    }

    private bool AppendMatchesForLine(RxRenderedLineEntry entry, RxTextSearch search, out bool hitGlobalCap)
    {
        hitGlobalCap = false;
        var remaining = MaxTotalFindMatches - _rxFindMatches.Count;
        if (remaining <= 0)
        {
            hitGlobalCap = true;
            return false;
        }

        var lineCap = Math.Min(MaxFindMatchesPerLine, remaining);
        var rawSpan = entry.RawBytes is { Length: > 0 } rb ? rb.AsSpan() : ReadOnlySpan<byte>.Empty;
        var hexSegs = entry.HexSegments is { Length: > 0 } hs ? hs.AsSpan() : ReadOnlySpan<HexRenderSegment>.Empty;
        var found = search.FindMatchesInLine(
            entry.FullText,
            entry.BodyCharStart,
            entry.BodyCharLength,
            rawSpan,
            entry.IsHexBody,
            hexSegs,
            maxMatches: lineCap);

        if (found.Count == 0)
            return false;

        for (var i = 0; i < found.Count; i++)
        {
            var m = found[i];
            var vSpans = m.VisualSpans;
            var adornerSpans = new RxAdornerCharSpan[vSpans.Count];
            for (var s = 0; s < vSpans.Count; s++)
                adornerSpans[s] = new RxAdornerCharSpan(vSpans[s].Start, vSpans[s].Length);
            _rxFindMatches.Add(new RxFindMatchVisual(entry.LineId, entry.Paragraph, adornerSpans));
        }

        if (_rxFindMatches.Count >= MaxTotalFindMatches)
            hitGlobalCap = true;
        return true;
    }

    private void OpenRxFindBar()
    {
        var sel = RxOutput.Selection?.Text;
        if (!string.IsNullOrEmpty(sel)
            && sel.Length <= 200
            && sel.IndexOfAny(['\r', '\n']) < 0)
        {
            _rxFindSuppressTextChanged = true;
            try { RxFindBox.Text = sel; }
            finally { _rxFindSuppressTextChanged = false; }
        }

        var wasClosed = !_rxFindOpen;
        _rxFindOpen = true;
        RxFindBar.Visibility = Visibility.Visible;

        _rxFindDebounceTimer?.Stop();
        ExecuteRxFind(scrollToCurrent: !string.IsNullOrEmpty(RxFindBox.Text));

        void FocusFindBox()
        {
            if (!_rxFindOpen) return;
            RxFindBox.Focus();
            RxFindBox.SelectAll();
        }

        if (wasClosed)
            Dispatcher.BeginInvoke(FocusFindBox, DispatcherPriority.Input);
        else
            FocusFindBox();
    }

    private void CloseRxFindBar(bool refocusRxOutput)
    {
        _rxFindDebounceTimer?.Stop();
        CancelRxFindTasks(resetHiddenCache: true);
        _rxFindScrollVersion++;
        _rxSuppressScrollCheck = false;
        _rxFindOpen = false;
        RxFindBar.Visibility = Visibility.Collapsed;
        _rxFindMatches.Clear();
        _rxCurrentMatchIndex = -1;
        _rxFindMatchesCapped = false;
        _rxFindTimedOut = false;
        _rxFindAdorner?.Clear();
        RxFindExpandAllBtn.Visibility = Visibility.Collapsed;
        UpdateRxJumpBottomVisibility(_rxScroll);
        if (refocusRxOutput)
            RxOutput.Focus();
    }

    private void ExecuteRxFind(bool scrollToCurrent)
    {
        if (!_rxFindOpen) return;

        var query = RxFindBox.Text ?? string.Empty;
        var options = new RxSearchOptions(
            MatchCase: RxFindCaseBtn.IsChecked == true,
            UseRegex: RxFindRegexBtn.IsChecked == true,
            SmartHexBytes: true);

        _rxCurrentSearch = RxTextSearch.Compile(query, options);
        UpdateRxFindBoxValidationVisual();
        StartRxFindOnRenderedLines(scrollToCurrent: scrollToCurrent, anchorText: null, anchorCharStart: -1);
    }

    private void UpdateRxFindBoxValidationVisual()
    {
        if (!_rxCurrentSearch.IsValid)
        {
            RxFindBox.Tag = "Invalid";
            RxFindBox.ToolTip = _rxCurrentSearch.ErrorMessage;
        }
        else
        {
            RxFindBox.Tag = null;
            RxFindBox.ToolTip = null;
        }
    }

    private void StartRxFindOnRenderedLines(bool scrollToCurrent, string? anchorText, int anchorCharStart)
    {
        CancelRxFindTasks(resetHiddenCache: true);
        var gen = _rxFindGeneration;

        _rxFindMatches.Clear();
        _rxCurrentMatchIndex = -1;
        _rxFindMatchesCapped = false;
        _rxFindTimedOut = false;
        _rxFindSearching = false;

        var search = _rxCurrentSearch;
        if (search.IsEmpty || !search.IsValid || _rxRenderedLines.Count == 0)
        {
            _rxFindAdorner?.Clear();
            UpdateRxFindCounterUi();
            if (!search.IsEmpty && search.IsValid && IsMatchesOnlyFilterActive())
                ScheduleHiddenCountRefresh(immediate: true);
            return;
        }

        // 正则大缓冲直接走后台线程池并带共享总时间预算，杜绝灾难性回溯（100ms×2000行=200s）冻结 UI 线程；
        // 普通文本 / 小缓冲走 20ms 前台快路径，绝大多数搜索 1~5ms 内同步出结果无闪烁，超时则无缝接力后台。
        var runOnBackground = search.Options.UseRegex && _rxRenderedLines.Count > SyncRegexLineLimit;
        var matchedAnchorIdx = -1;
        var fallbackLineAnchorIdx = -1;
        var resumeFromIndex = 0;

        if (!runOnBackground)
        {
            var sw = Stopwatch.StartNew();
            var isRegex = search.Options.UseRegex;
            for (var i = 0; i < _rxRenderedLines.Count; i++)
            {
                if (_rxFindMatches.Count >= MaxTotalFindMatches)
                {
                    _rxFindMatchesCapped = true;
                    resumeFromIndex = _rxRenderedLines.Count;
                    break;
                }
                if ((isRegex || (i & 15) == 0) && sw.ElapsedMilliseconds >= ForegroundFindBudgetMs)
                {
                    runOnBackground = true;
                    resumeFromIndex = i;
                    break;
                }

                var entry = _rxRenderedLines[i];
                var beforeCount = _rxFindMatches.Count;
                if (AppendMatchesForLine(entry, search, out var hitCap))
                {
                    if (anchorText is not null && matchedAnchorIdx < 0 && string.Equals(entry.FullText, anchorText, StringComparison.Ordinal))
                    {
                        if (fallbackLineAnchorIdx < 0)
                            fallbackLineAnchorIdx = beforeCount;
                        for (var m = beforeCount; m < _rxFindMatches.Count; m++)
                        {
                            var spans = _rxFindMatches[m].Spans;
                            if (spans.Count > 0 && spans[0].CharStart == anchorCharStart)
                            {
                                matchedAnchorIdx = m;
                                break;
                            }
                        }
                    }
                }
                if (hitCap)
                {
                    _rxFindMatchesCapped = true;
                    resumeFromIndex = _rxRenderedLines.Count;
                    break;
                }
                resumeFromIndex = i + 1;
            }
        }

        if (!runOnBackground || resumeFromIndex >= _rxRenderedLines.Count)
        {
            if (_rxFindMatches.Count > 0)
                _rxCurrentMatchIndex = matchedAnchorIdx >= 0 ? matchedAnchorIdx : (fallbackLineAnchorIdx >= 0 ? fallbackLineAnchorIdx : 0);

            _rxFindAdorner?.UpdateMatches(_rxFindMatches, _rxCurrentMatchIndex, assumeOrdered: true);
            UpdateRxFindCounterUi();
            if (IsMatchesOnlyFilterActive())
                ScheduleHiddenCountRefresh(immediate: true);

            if (scrollToCurrent && _rxCurrentMatchIndex >= 0 && _rxCurrentMatchIndex < _rxFindMatches.Count)
                ScrollMatchIntoView(_rxFindMatches[_rxCurrentMatchIndex]);
            return;
        }

        // 后台接力扫描剩余行（只拷贝轻量不可变行元数据，不触碰任何 WPF Paragraph 对象）
        var remainingLines = _rxRenderedLines.Count - resumeFromIndex;
        var snapshot = new RxSearchLineSnapshot[remainingLines];
        for (var k = 0; k < remainingLines; k++)
        {
            var e = _rxRenderedLines[resumeFromIndex + k];
            snapshot[k] = new RxSearchLineSnapshot(
                e.LineId, e.FullText, e.BodyCharStart, e.BodyCharLength, e.RawBytes, e.IsHexBody, e.HexSegments);
        }
        var lastSnapshotLineId = snapshot[^1].LineId;
        var existingCount = _rxFindMatches.Count;

        var cts = new CancellationTokenSource();
        _rxFindCts = cts;
        _rxFindSearching = true;
        var token = cts.Token;

        if (_rxFindMatches.Count > 0)
        {
            _rxCurrentMatchIndex = matchedAnchorIdx >= 0 ? matchedAnchorIdx : (fallbackLineAnchorIdx >= 0 ? fallbackLineAnchorIdx : 0);
            _rxFindAdorner?.UpdateMatches(_rxFindMatches, _rxCurrentMatchIndex, assumeOrdered: true);
        }
        else
        {
            _rxFindAdorner?.Clear();
        }
        UpdateRxFindCounterUi();

        _ = Task.Run(() =>
        {
            var bgMatches = new List<RxBackgroundMatchItem>(Math.Min(512, Math.Max(0, MaxTotalFindMatches - existingCount)));
            var capped = false;
            var timedOut = false;
            var sw = Stopwatch.StartNew();
            var isRegex = search.Options.UseRegex;
            var remainingBudget = MaxTotalFindMatches - existingCount;

            try
            {
                for (var i = 0; i < snapshot.Length; i++)
                {
                    if (token.IsCancellationRequested)
                        return;
                    if (remainingBudget <= 0)
                    {
                        capped = true;
                        break;
                    }
                    if ((isRegex || (i & 15) == 0) && sw.ElapsedMilliseconds >= BackgroundFindBudgetMs)
                    {
                        timedOut = true;
                        break;
                    }

                    var line = snapshot[i];
                    var rawSpan = line.RawBytes is { Length: > 0 } rb ? rb.AsSpan() : ReadOnlySpan<byte>.Empty;
                    var hexSegs = line.HexSegments is { Length: > 0 } hs ? hs.AsSpan() : ReadOnlySpan<HexRenderSegment>.Empty;
                    var found = search.FindMatchesInLine(
                        line.FullText,
                        line.BodyCharStart,
                        line.BodyCharLength,
                        rawSpan,
                        line.IsHexBody,
                        hexSegs,
                        maxMatches: Math.Min(MaxFindMatchesPerLine, remainingBudget));

                    for (var m = 0; m < found.Count; m++)
                    {
                        var vSpans = found[m].VisualSpans;
                        var adornerSpans = new RxAdornerCharSpan[vSpans.Count];
                        for (var s = 0; s < vSpans.Count; s++)
                            adornerSpans[s] = new RxAdornerCharSpan(vSpans[s].Start, vSpans[s].Length);
                        bgMatches.Add(new RxBackgroundMatchItem(line.LineId, adornerSpans));
                        remainingBudget--;
                        if (remainingBudget <= 0)
                        {
                            capped = true;
                            break;
                        }
                    }
                }
            }
            catch (OperationCanceledException)
            {
                return;
            }
            catch (Exception ex)
            {
                AppLog.Warn("接收区后台查找异常", ex);
                timedOut = true;
            }

            if (token.IsCancellationRequested)
                return;

            Dispatcher.BeginInvoke(DispatcherPriority.Background, () =>
            {
                if (_isWindowClosed || gen != _rxFindGeneration || !_rxFindOpen)
                    return;

                _rxFindSearching = false;
                var localMatchedAnchor = matchedAnchorIdx;
                var localFallbackAnchor = fallbackLineAnchorIdx;

                long cachedLineId = -1;
                RxRenderedLineEntry? cachedEntry = null;
                for (var i = 0; i < bgMatches.Count && _rxFindMatches.Count < MaxTotalFindMatches; i++)
                {
                    var item = bgMatches[i];
                    if (item.LineId != cachedLineId)
                    {
                        cachedLineId = item.LineId;
                        cachedEntry = FindRenderedEntryByLineId(item.LineId);
                    }
                    if (cachedEntry is null || !ReferenceEquals(cachedEntry.Paragraph.Parent, RxOutput.Document))
                        continue;

                    var idxAdded = _rxFindMatches.Count;
                    _rxFindMatches.Add(new RxFindMatchVisual(item.LineId, cachedEntry.Paragraph, item.Spans));
                    if (anchorText is not null && localMatchedAnchor < 0 && string.Equals(cachedEntry.FullText, anchorText, StringComparison.Ordinal))
                    {
                        if (localFallbackAnchor < 0)
                            localFallbackAnchor = idxAdded;
                        if (item.Spans.Length > 0 && item.Spans[0].CharStart == anchorCharStart)
                            localMatchedAnchor = idxAdded;
                    }
                }

                // 若后台命中的旧行在流式滚动期间已全部被头部裁剪（例如 '.' 命中集中在最旧 80 行），自动在存活行上重试一次
                if (bgMatches.Count > 0 && _rxFindMatches.Count == 0 && _rxRenderedLines.Count > 0 && !timedOut)
                {
                    StartRxFindOnRenderedLines(scrollToCurrent: scrollToCurrent, anchorText: anchorText, anchorCharStart: anchorCharStart);
                    return;
                }

                // 补扫后台执行期间新追加的行（受 8ms 预算与全局上限约束，确保流式数据零漏检）
                if (!capped && !timedOut && _rxFindMatches.Count < MaxTotalFindMatches && _rxRenderedLines.Count > 0)
                {
                    var tailSw = Stopwatch.StartNew();
                    var firstNew = _rxRenderedLines.Count;
                    for (var i = _rxRenderedLines.Count - 1; i >= 0; i--)
                    {
                        if (_rxRenderedLines[i].LineId <= lastSnapshotLineId)
                            break;
                        firstNew = i;
                    }
                    for (var i = firstNew; i < _rxRenderedLines.Count; i++)
                    {
                        if (_rxFindMatches.Count >= MaxTotalFindMatches)
                        {
                            capped = true;
                            break;
                        }
                        if (tailSw.ElapsedMilliseconds >= AppendFindBudgetMs)
                            break;
                        AppendMatchesForLine(_rxRenderedLines[i], search, out var hitCap);
                        if (hitCap) { capped = true; break; }
                    }
                }

                _rxFindMatchesCapped = _rxFindMatches.Count >= MaxTotalFindMatches || (capped && _rxFindMatches.Count > 0);
                _rxFindTimedOut = timedOut;

                if (_rxFindMatches.Count > 0)
                    _rxCurrentMatchIndex = localMatchedAnchor >= 0
                        ? localMatchedAnchor
                        : (localFallbackAnchor >= 0 ? localFallbackAnchor : Math.Clamp(_rxCurrentMatchIndex, 0, _rxFindMatches.Count - 1));
                else
                    _rxCurrentMatchIndex = -1;

                _rxFindAdorner?.UpdateMatches(_rxFindMatches, _rxCurrentMatchIndex, assumeOrdered: true);
                UpdateRxFindCounterUi();
                if (IsMatchesOnlyFilterActive())
                    ScheduleHiddenCountRefresh(immediate: true);

                if (scrollToCurrent && _rxCurrentMatchIndex >= 0 && _rxCurrentMatchIndex < _rxFindMatches.Count)
                    ScrollMatchIntoView(_rxFindMatches[_rxCurrentMatchIndex]);
            });
        }, token);
    }

    private bool HasFilterHiddenLines()
        => DataContext is MainViewModel vm
           && vm.IsFilteringActive
           && vm.FilterDisplayMode == RxFilterDisplayMode.MatchesOnly
           && vm.RxMatchedLines < vm.RxTotalLines;

    private void ScheduleHiddenCountRefresh(bool immediate)
    {
        if (_isWindowClosed || !_rxFindOpen || _rxCurrentSearch.IsEmpty || !_rxCurrentSearch.IsValid)
            return;

        if (!HasFilterHiddenLines())
        {
            _rxHiddenCountTimer?.Stop();
            _rxHiddenCountPending = false;
            _cachedFullBufferMatchCount = 0;
            _cachedFullBufferCapped = false;
            if (RxFindExpandAllBtn.Visibility == Visibility.Visible)
                RxFindExpandAllBtn.Visibility = Visibility.Collapsed;
            return;
        }

        if (_rxHiddenCountInFlight)
        {
            _rxHiddenCountPending = true;
            return;
        }

        var elapsed = Environment.TickCount64 - _lastHiddenCountTick;
        if (immediate || elapsed >= RxFindHiddenCountThrottleMs)
        {
            _rxHiddenCountTimer?.Stop();
            StartHiddenCountAsync();
            return;
        }

        if (_rxHiddenCountTimer is not null && !_rxHiddenCountTimer.IsEnabled)
        {
            var waitMs = Math.Max(50, RxFindHiddenCountThrottleMs - elapsed);
            _rxHiddenCountTimer.Interval = TimeSpan.FromMilliseconds(waitMs);
            _rxHiddenCountTimer.Start();
        }
    }

    private void StartHiddenCountAsync()
    {
        if (_isWindowClosed || !_rxFindOpen || _rxCurrentSearch.IsEmpty || !_rxCurrentSearch.IsValid)
            return;
        if (DataContext is not MainViewModel vm || !HasFilterHiddenLines())
        {
            _cachedFullBufferMatchCount = 0;
            _cachedFullBufferCapped = false;
            if (RxFindExpandAllBtn.Visibility == Visibility.Visible)
                RxFindExpandAllBtn.Visibility = Visibility.Collapsed;
            return;
        }

        var search = _rxCurrentSearch;
        var snapshot = vm.CaptureSearchCountSnapshot();
        var gen = ++_rxHiddenCountGeneration;
        if (_rxHiddenCountCts is not null)
        {
            try { _rxHiddenCountCts.Cancel(); } catch { /* 忽略已取消异常 */ }
            _rxHiddenCountCts.Dispose();
        }
        var cts = new CancellationTokenSource();
        _rxHiddenCountCts = cts;
        _rxHiddenCountInFlight = true;
        _rxHiddenCountPending = false;
        _lastHiddenCountTick = Environment.TickCount64;
        var token = cts.Token;

        _ = Task.Run(() =>
        {
            MainViewModel.RxSearchCountResult res;
            try
            {
                res = MainViewModel.CountSearchMatchesInSnapshot(
                    snapshot,
                    search,
                    maxTotalMatches: MaxTotalFindMatches,
                    maxMatchesPerLine: MaxFindMatchesPerLine,
                    timeBudgetMs: HiddenCountBudgetMs,
                    cancellationToken: token);
            }
            catch (OperationCanceledException)
            {
                return;
            }
            catch (Exception ex)
            {
                AppLog.Warn("接收区后台全量计数异常", ex);
                res = new MainViewModel.RxSearchCountResult(0, Capped: false, TimedOut: true);
            }

            if (token.IsCancellationRequested)
                return;

            Dispatcher.BeginInvoke(DispatcherPriority.Background, () =>
            {
                if (_isWindowClosed || gen != _rxHiddenCountGeneration)
                    return;

                _rxHiddenCountInFlight = false;
                _lastHiddenCountTick = Environment.TickCount64;
                _cachedFullBufferMatchCount = res.Count;
                _cachedFullBufferCapped = res.Capped || res.TimedOut;

                if (_rxFindOpen)
                    UpdateRxFindCounterUi();

                if (_rxHiddenCountPending && _rxFindOpen && IsMatchesOnlyFilterActive())
                {
                    _rxHiddenCountPending = false;
                    ScheduleHiddenCountRefresh(immediate: false);
                }
            });
        }, token);
    }

    private void UpdateRxFindCounterUi()
    {
        if (_rxCurrentSearch.IsEmpty)
        {
            RxFindCountText.Text = string.Empty;
            RxFindCountText.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
            RxFindCountText.ToolTip = null;
            RxFindExpandAllBtn.Visibility = Visibility.Collapsed;
            return;
        }

        if (!_rxCurrentSearch.IsValid)
        {
            RxFindCountText.Text = "正则错误";
            RxFindCountText.SetResourceReference(TextBlock.ForegroundProperty, "DangerBrush");
            RxFindCountText.ToolTip = _rxCurrentSearch.ErrorMessage;
            RxFindExpandAllBtn.Visibility = Visibility.Collapsed;
            return;
        }

        var total = _rxFindMatches.Count;
        var cur = total > 0 && _rxCurrentMatchIndex >= 0 ? _rxCurrentMatchIndex + 1 : 0;
        if (_rxFindTimedOut && total == 0)
        {
            RxFindCountText.Text = "0/0";
            RxFindCountText.ToolTip = "正则表达式耗时过长，已提前终止以保持界面流畅";
            RxFindCountText.SetResourceReference(TextBlock.ForegroundProperty, "DangerBrush");
        }
        else if (_rxFindSearching && total == 0)
        {
            RxFindCountText.Text = "…";
            RxFindCountText.ToolTip = "正在后台查找…";
            RxFindCountText.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
        }
        else
        {
            var suffix = (_rxFindMatchesCapped || _rxFindTimedOut) ? "+" : string.Empty;
            RxFindCountText.Text = $"{cur}/{total}{suffix}";
            RxFindCountText.ToolTip = _rxFindTimedOut
                ? "正则表达式耗时过长，仅展示前段结果以保持界面流畅"
                : (_rxFindMatchesCapped ? $"命中超过 {MaxTotalFindMatches} 处，仅保留前 {MaxTotalFindMatches} 处以保持流畅" : null);
            RxFindCountText.SetResourceReference(TextBlock.ForegroundProperty, total == 0 ? "DangerBrush" : "MutedBrush");
        }

        var hasHiddenMatches = HasFilterHiddenLines()
            && (_cachedFullBufferMatchCount > total
                || (_rxFindMatchesCapped && _cachedFullBufferCapped));

        if (hasHiddenMatches)
        {
            var fullSuffix = _cachedFullBufferCapped ? "+" : string.Empty;
            RxFindExpandAllBtn.Content = $"全量 {_cachedFullBufferMatchCount}{fullSuffix} · 展开";
            RxFindExpandAllBtn.Visibility = Visibility.Visible;
        }
        else
        {
            RxFindExpandAllBtn.Visibility = Visibility.Collapsed;
        }
    }

    private void NavigateRxFindMatch(int delta)
    {
        if (!_rxFindOpen) return;

        if (_rxFindDebounceTimer is { IsEnabled: true })
        {
            _rxFindDebounceTimer.Stop();
            ExecuteRxFind(scrollToCurrent: true);
            return;
        }

        if (_rxFindMatches.Count == 0)
            return;

        if (_rxCurrentMatchIndex < 0)
            _rxCurrentMatchIndex = delta >= 0 ? 0 : _rxFindMatches.Count - 1;
        else
            _rxCurrentMatchIndex = (_rxCurrentMatchIndex + delta + _rxFindMatches.Count) % _rxFindMatches.Count;

        _rxFindAdorner?.SetCurrentIndex(_rxCurrentMatchIndex);
        UpdateRxFindCounterUi();
        ScrollMatchIntoView(_rxFindMatches[_rxCurrentMatchIndex]);
    }

    private void ScrollMatchIntoView(RxFindMatchVisual match)
    {
        if (_isWindowClosed || !ReferenceEquals(match.Paragraph.Parent, RxOutput.Document))
            return;

        var scrollVersion = ++_rxFindScrollVersion;
        _rxPinnedToBottom = false;
        UpdateRxJumpBottomVisibility(_rxScroll);

        // 若目标段落已在当前布局中有效，直接一步定位至视口 ~40% 处，避免先 BringIntoView 再二次跳动
        if (_rxScroll is { ViewportHeight: > 1.0 } sv && _rxFindAdorner is not null)
        {
            var existingRect = _rxFindAdorner.TryGetMatchViewportRect(match);
            if (existingRect is { } r)
            {
                ApplyMatchViewportScroll(sv, r, scrollVersion);
                return;
            }
        }

        // 段落尚未布局（离屏较远）：先 BringIntoView 触发局部布局，再在 Loaded 阶段精确定位至 ~40% 视口处
        _rxSuppressScrollCheck = true;
        try
        {
            match.Paragraph.BringIntoView();
        }
        catch
        {
            _rxSuppressScrollCheck = false;
            return;
        }

        Dispatcher.BeginInvoke(DispatcherPriority.Loaded, new Action(() =>
        {
            if (_isWindowClosed || scrollVersion != _rxFindScrollVersion)
                return;

            try
            {
                if (_rxFindOpen && _rxScroll is { ViewportHeight: > 1.0 } svLater && _rxFindAdorner is not null
                    && ReferenceEquals(match.Paragraph.Parent, RxOutput.Document))
                {
                    var rect = _rxFindAdorner.TryGetMatchViewportRect(match);
                    if (rect is null)
                    {
                        RxOutput.UpdateLayout();
                        rect = _rxFindAdorner.TryGetMatchViewportRect(match);
                    }
                    if (rect is { } rLater)
                    {
                        ApplyMatchViewportScroll(svLater, rLater, scrollVersion);
                        return;
                    }
                }
            }
            catch (Exception ex)
            {
                AppLog.Warn("查找定位滚动异常", ex);
            }

            _rxSuppressScrollCheck = false;
            UpdateRxJumpBottomVisibility(_rxScroll);
            _rxFindAdorner?.ScheduleRender();
        }));
    }

    private void ApplyMatchViewportScroll(ScrollViewer sv, Rect matchViewportRect, int scrollVersion)
    {
        var targetY = sv.ViewportHeight * 0.40;
        var matchCenterY = matchViewportRect.Top + matchViewportRect.Height * 0.5;
        var delta = matchCenterY - targetY;

        _rxSuppressScrollCheck = true;
        if (Math.Abs(delta) > 2.0 && sv.ScrollableHeight > 0.5)
        {
            var nextOffset = Math.Clamp(sv.VerticalOffset + delta, 0.0, sv.ScrollableHeight);
            sv.ScrollToVerticalOffset(nextOffset);
        }

        _rxFindAdorner?.ScheduleRender();
        Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() =>
        {
            if (scrollVersion != _rxFindScrollVersion) return;
            _rxSuppressScrollCheck = false;
            UpdateRxJumpBottomVisibility(_rxScroll);
            _rxFindAdorner?.ScheduleRender();
        }));
    }

    private void RxFindBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_rxFindSuppressTextChanged || !_rxFindOpen) return;
        if (string.IsNullOrEmpty(RxFindBox.Text))
        {
            _rxFindDebounceTimer?.Stop();
            ExecuteRxFind(scrollToCurrent: false);
            return;
        }
        _rxFindDebounceTimer?.Stop();
        _rxFindDebounceTimer?.Start();
    }

    private void RxFindBox_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        var mods = Keyboard.Modifiers;

        if (key is Key.Enter or Key.Return)
        {
            e.Handled = true;
            if (_rxFindDebounceTimer is { IsEnabled: true })
            {
                _rxFindDebounceTimer.Stop();
                ExecuteRxFind(scrollToCurrent: true);
                return;
            }
            NavigateRxFindMatch(mods == ModifierKeys.Shift ? -1 : +1);
            return;
        }

        if (key == Key.Escape)
        {
            e.Handled = true;
            CloseRxFindBar(refocusRxOutput: true);
        }
    }

    private void RxFindOption_Changed(object sender, RoutedEventArgs e)
    {
        if (!_rxFindOpen) return;
        _rxFindDebounceTimer?.Stop();
        ExecuteRxFind(scrollToCurrent: true);
    }

    private void RxFindPrev_Click(object sender, RoutedEventArgs e) => NavigateRxFindMatch(-1);

    private void RxFindNext_Click(object sender, RoutedEventArgs e) => NavigateRxFindMatch(+1);

    private void RxFindClose_Click(object sender, RoutedEventArgs e) => CloseRxFindBar(refocusRxOutput: true);

    private void RxFindExpandAllBtn_Click(object sender, RoutedEventArgs e)
    {
        if (DataContext is not MainViewModel vm) return;
        _rxFindScrollOnNextFull = true;
        vm.FilterDisplayMode = RxFilterDisplayMode.HighlightAll;
    }

    private void AutoScroll_OnChecked(object sender, RoutedEventArgs e)
    {
        if (RxOutput is null) return;
        _rxFindScrollVersion++;
        _rxSuppressScrollCheck = false;
        _rxPinnedToBottom = true;
        RxJumpBottomBtn.Visibility = Visibility.Collapsed;
        ScrollRxToEnd();
    }

    // ==================== SSH 凭据桥接 & 主机指纹弹窗 ====================

    private void SshPasswordBox_PasswordChanged(object sender, RoutedEventArgs e)
    {
        if (DataContext is MainViewModel vm)
            vm.SshPassword = SshPasswordBox.Password;
    }

    private void SshKeyPassBox_PasswordChanged(object sender, RoutedEventArgs e)
    {
        if (DataContext is MainViewModel vm)
            vm.SshKeyPassphrase = SshKeyPassBox.Password;
    }

    private void BrowseSshKey_Click(object sender, RoutedEventArgs e)
    {
        var dlg = new Microsoft.Win32.OpenFileDialog
        {
            Title = "选择私钥文件",
            Filter = "私钥文件|id_*;*.pem;*.key;*.openssh|所有文件|*.*",
        };
        if (dlg.ShowDialog(this) == true && DataContext is MainViewModel vm)
        {
            vm.SshKeyPath = dlg.FileName;
            if (vm.IsPortOpen && vm.CommitHotEndpointCommand.CanExecute(null))
                vm.CommitHotEndpointCommand.Execute(null);
        }
    }

    private void OnHostKeyChallenge(object? sender, SerialTool.Backends.Ssh.SshHostKeyChallenge e)
    {
        var win = new HostKeyConfirmWindow(e) { Owner = this };
        win.ShowDialog();
    }

    // ==================== 发送区 Enter 发送 / Shift+Enter 换行 / 发送历史回溯 & 崩溃自检快捷键 ====================

    private void TxHistoryBtn_Click(object sender, RoutedEventArgs e)
    {
        if (!_txHistoryGuard.TryBeginOpen(TxHistoryBtn))
            return;

        TxHistoryPopup.HorizontalOffset = TxHistoryBtn.ActualWidth - 340;
        TxHistoryPopup.IsOpen = true;
    }

    private void TxHistoryPopup_Closed(object? sender, EventArgs e)
    {
    }

    private void TxHistoryItem_Click(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { DataContext: SendHistoryItem item } && DataContext is MainViewModel vm)
        {
            vm.ApplyHistoryItemCommand.Execute(item);
            _txHistoryGuard.Close();
            TxInputBox.Focus();
            TxInputBox.CaretIndex = TxInputBox.Text.Length;
        }
    }

    private void TxInput_KeyDown(object sender, KeyEventArgs e)
    {
        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        var mods = Keyboard.Modifiers;

        if (key is Key.Enter or Key.Return && mods != ModifierKeys.Shift)
        {
            e.Handled = true;
            if (DataContext is MainViewModel vm)
            {
                if (vm.SendCommand.CanExecute(null))
                    vm.SendCommand.Execute(null);
                else if (vm.IsTxInvalidHex)
                    vm.StatusText = vm.TxInfoText;
                else if (vm.IsTxIncompleteHex)
                    vm.StatusText = "HEX 末尾还差 1 位（奇数位），请补齐后再发送";
            }
            return;
        }

        if (DataContext is MainViewModel vmHist && key is Key.Up or Key.Down)
        {
            var isAltNav = mods == ModifierKeys.Alt;
            var isPlainSingleLine = mods == ModifierKeys.None
                && !TxInputBox.Text.Contains('\n')
                && (string.IsNullOrEmpty(TxInputBox.Text) || vmHist.IsBrowsingHistory);

            if (isAltNav || isPlainSingleLine)
            {
                var delta = key == Key.Up ? +1 : -1;
                if (vmHist.NavigateHistory(delta))
                {
                    e.Handled = true;
                    TxInputBox.CaretIndex = TxInputBox.Text.Length;
                }
            }
        }
    }

    protected override void OnPreviewKeyDown(KeyEventArgs e)
    {
        base.OnPreviewKeyDown(e);
        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        var mods = Keyboard.Modifiers;

        // Esc 优先关闭主窗顶层内嵌浮层（反馈与日志 / 在线更新）
        if (key == Key.Escape && mods == ModifierKeys.None)
        {
            if (SupportStudio.IsOpen)
            {
                e.Handled = true;
                SupportStudio.Close();
                return;
            }
            if (UpdateStudio.IsOpen)
            {
                e.Handled = true;
                UpdateStudio.Close();
                return;
            }
        }

        // 反馈与日志浮层内输入文字时拦截主视图快捷键穿透（避免 Ctrl+L 清空接收区等误触）
        if (SupportStudio.IsOpen && SupportStudio.IsKeyboardFocusWithin)
            return;

        // Alt + 1~5：全应用快速切换五视图（调试 / 终端 / 图表 / 模板 / 工具）
        if (mods == ModifierKeys.Alt)
        {
            AppWindowKind? navTarget = key switch
            {
                Key.D1 or Key.NumPad1 => AppWindowKind.Debug,
                Key.D2 or Key.NumPad2 => AppWindowKind.Terminal,
                Key.D3 or Key.NumPad3 => AppWindowKind.Chart,
                Key.D4 or Key.NumPad4 => AppWindowKind.Template,
                Key.D5 or Key.NumPad5 => AppWindowKind.Tools,
                _ => null,
            };
            if (navTarget is { } target)
            {
                e.Handled = true;
                WindowCoordinator.Instance.NavigateTo(target);
                return;
            }
        }

        var activeView = WindowCoordinator.Instance.ActiveView;
        var inTerminalCanvas = activeView == AppWindowKind.Terminal && _terminalPanel?.IsTerminalViewFocused == true;

        // 终端视图搜索：Ctrl+Shift+F 无条件打开；非终端画布内或非备屏下 Ctrl+F 打开
        if (activeView == AppWindowKind.Terminal)
        {
            if (key == Key.F && mods == (ModifierKeys.Control | ModifierKeys.Shift))
            {
                e.Handled = true;
                _terminalPanel?.OpenSearchBar();
                return;
            }
            if (key == Key.F && mods == ModifierKeys.Control && (!inTerminalCanvas || _terminalPanel?.IsActiveTerminalAltBuffer != true))
            {
                e.Handled = true;
                _terminalPanel?.OpenSearchBar();
                return;
            }
        }

        // 严格避让 TerminalView（放行 Ctrl+B tmux 前缀 / Ctrl+L 清屏等所有终端控制键）
        if (inTerminalCanvas) return;

        if (activeView == AppWindowKind.Debug && DataContext is MainViewModel vm)
        {
            // Ctrl + Shift + F：聚焦接收筛选框并全选
            if (key == Key.F && mods == (ModifierKeys.Control | ModifierKeys.Shift))
            {
                e.Handled = true;
                RxFilterBox.Focus();
                RxFilterBox.SelectAll();
                return;
            }
            // Ctrl + F：打开/聚焦接收区浮动快速查找条
            if (key == Key.F && mods == ModifierKeys.Control)
            {
                e.Handled = true;
                OpenRxFindBar();
                return;
            }
            // F3 / Shift + F3：查找条打开期间全局跳转下一处/上一处（焦点在正文时同样生效）
            if (_rxFindOpen && key == Key.F3 && mods is ModifierKeys.None or ModifierKeys.Shift)
            {
                e.Handled = true;
                NavigateRxFindMatch(mods == ModifierKeys.Shift ? -1 : +1);
                return;
            }
            // Esc：无弹层打开且焦点不在筛选输入框时，关闭浮动查找条并还焦接收区
            if (_rxFindOpen && key == Key.Escape && mods == ModifierKeys.None
                && !RxFilterBox.IsKeyboardFocusWithin
                && !RxFilterHelpPopup.IsOpen && !TxHistoryPopup.IsOpen
                && !BaudCombo.IsDropDownOpen && !RxColorPop.IsOpen)
            {
                e.Handled = true;
                CloseRxFindBar(refocusRxOutput: true);
                return;
            }
            // Ctrl + L：清空接收区
            if (key == Key.L && mods == ModifierKeys.Control)
            {
                e.Handled = true;
                if (vm.ClearRxCommand.CanExecute(null))
                    vm.ClearRxCommand.Execute(null);
                return;
            }
            // Ctrl + B：折叠 / 展开左侧会话配置栏
            if (key == Key.B && mods == ModifierKeys.Control)
            {
                e.Handled = true;
                vm.SidebarCollapsed = !vm.SidebarCollapsed;
                return;
            }
        }
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        base.OnKeyDown(e);
        var mods = Keyboard.Modifiers;
        if (e.Key == Key.F12 && mods == (ModifierKeys.Control | ModifierKeys.Alt))
        {
            e.Handled = true;
            if (!App.CrashTestEnabled)
            {
                var confirm = MessageBox.Show(
                    this,
                    "检测到崩溃诊断自检快捷键（Ctrl+Alt+F12）。\n\n此操作将主动抛出受控异常并退出，以验证 Logs/crash/ 日志与转储生成。\n（启动时传入 --enable-crash-test 可跳过此确认）\n\n确定立即触发崩溃自检？",
                    "崩溃日志自检确认",
                    MessageBoxButton.OKCancel,
                    MessageBoxImage.Warning,
                    MessageBoxResult.Cancel);
                if (confirm != MessageBoxResult.OK) return;
            }
            throw new InvalidOperationException("崩溃日志自检测试（Ctrl+Alt+F12 手动触发，非真实故障）");
        }
        if (e.Key == Key.F12 && mods == (ModifierKeys.Control | ModifierKeys.Alt | ModifierKeys.Shift))
        {
            e.Handled = true;
            if (!App.CrashTestEnabled)
            {
                var confirm = MessageBox.Show(
                    this,
                    "检测到 UI 卡死看门狗自检快捷键（Ctrl+Alt+Shift+F12）。\n\n此操作将阻塞 UI 线程 20 秒以触发挂起转储诊断。\n（启动时传入 --enable-crash-test 可跳过此确认）\n\n确定立即触发卡死自检？",
                    "挂起转储自检确认",
                    MessageBoxButton.OKCancel,
                    MessageBoxImage.Warning,
                    MessageBoxResult.Cancel);
                if (confirm != MessageBoxResult.OK) return;
            }
            Thread.Sleep(20_000);
        }
    }
}
