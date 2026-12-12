using System;
using System.Buffers;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Globalization;
using System.Text;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using SerialTool.App.Services;
using XTerm;
using XTerm.Options;
using XCursorStyle = XTerm.Common.CursorStyle;
using XKey = XTerm.Input.Key;
using XMods = XTerm.Input.KeyModifiers;
using XMouseButton = XTerm.Input.MouseButton;
using XMouseEventType = XTerm.Input.MouseEventType;

namespace SerialTool.App.Controls;

/// <summary>
/// VT100/xterm 终端渲染视图：XTerm.NET 引擎（纯逻辑）的 WPF 自绘前端。
/// 线程模型：引擎实例只在 UI 线程触碰——任意线程 <see cref="EnqueueBytes"/> 入队，
/// 16ms UI 泵合帧喂 <c>terminal.Write</c> 并失效重绘（输出高峰每帧最多一次全视口重绘）。
/// 坐标语义（实证）：渲染行 r ↔ <c>Buffer.Lines[Buffer.ViewportY + r]</c>；
/// 游标视口行 = <c>YBase + Y - ViewportY</c>；<c>IsCellSelected(col, 视口行)</c> 内部自行加 ViewportY。
/// </summary>
public class TerminalView : Grid
{
    /// <summary>终端字号（DIP）。默认 14；外观设置选了全局字号后由 SetFont 跟随，Ctrl+滚轮叠加局部缩放偏移。</summary>
    private double _baseFontSize = 14.0;
    private double _zoomDelta;
    private double _fontSize = 14.0;
    private const double MinZoomFontSize = 9.0;
    private const double MaxZoomFontSize = 28.0;
    private const double PadH = 3.0;   // 左右内边距（DIP）
    private const double PadV = 3.0;
    private const int ScrollWheelLines = 3;
    private const int ScrollKeyLines = 20;   // Shift+PgUp/PgDn 步进
    private const int MaxPumpBytesPerFrame = 64 * 1024;    // 单 16ms 渲染帧最多喂入 64 KB，防止高吞吐持续输出卡死 UI
    private const long MaxInboxBytes = 4L * 1024 * 1024;   // 队列积压总字节上限 4 MB，超限丢弃最旧块保内存与实时性
    private const long DropWarnIntervalMs = 5000;          // 溢出丢包告警限流间隔（5 秒至多一次）

    private static readonly Lazy<Encoding> GbkEncodingLazy = new(() =>
    {
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
        return Encoding.GetEncoding("GB18030");
    });

    private readonly Terminal _terminal;
    private readonly ConcurrentQueue<byte[]> _inbox = new();
    private long _inboxBytes;
    private long _pendingDroppedBytes;
    private long _lastDropLogTick;
    private long _uiPendingDroppedBytes;
    private long _lastDropUiNoticeTick;
    private readonly DispatcherTimer _pump;    // 字节泵 + 重绘合帧（按需唤醒，队列排空即停）
    private readonly DispatcherTimer _blink;   // 光标闪烁（仅可见+聚焦+窗口激活时运行）
    private readonly DispatcherTimer _dragScrollTimer; // 边缘拖选自动滚屏
    private readonly DispatcherTimer _resizeTimer;     // 窗口拖拽缩放 80ms 防抖 Reflow
    private readonly TerminalVisualHost _visualHost;
    private readonly TranslateTransform _imeTranslate = new();
    private int _pumpWakeScheduled;
    private bool _needsRepaintOnVisible;
    private bool _hasInitialSized;
    private bool _scrolledEventFired;
    private int _themeVersion = 1;
    private bool _cursorOn = true;
    private bool _disposed;
    private double _pixelsPerDip = 1.0;
    private volatile bool _isAltBufferCached;
    private volatile bool _useGbkEncoding;
    private Decoder? _rxGbkDecoder;

    private sealed class TerminalVisualHost : FrameworkElement
    {
        public readonly DrawingVisual TextVisual = new();
        public readonly DrawingVisual OverlayVisual = new();
        public readonly DrawingVisual CursorVisual = new();

        public TerminalVisualHost()
        {
            IsHitTestVisible = false;
            SnapsToDevicePixels = true;
            AddVisualChild(TextVisual);
            AddVisualChild(OverlayVisual);
            AddVisualChild(CursorVisual);
        }

        protected override int VisualChildrenCount => 3;

        protected override Visual GetVisualChild(int index) => index switch
        {
            0 => TextVisual,
            1 => OverlayVisual,
            2 => CursorVisual,
            _ => throw new ArgumentOutOfRangeException(nameof(index)),
        };
    }

    private sealed record CachedRowDrawing(
        DrawingGroup Group,
        int Cols,
        double FontSize,
        double PixelsPerDip,
        int ThemeVersion);

    /// <summary>滚回搜索匹配项（缓冲绝对行号 + 起止列）。</summary>
    public readonly record struct TerminalSearchMatch(int BufferLine, int StartCol, int EndCol);

    private readonly List<TerminalSearchMatch> _searchMatches = new();
    private string _searchQuery = "";
    private bool _searchCaseSensitive;
    private int _currentSearchMatchIndex = -1;

    // 默认 VS Code 终端方案（2026-09-19 用户对比选定）：英文 Cascadia Mono（等宽，字距天然均匀），中文宋体回退（GB2312 字符集标准字体）；
    // 用户在外观设置选了全局字体后由 SetFont 运行时更换
    private FontFamily _font = new("Cascadia Mono, SimSun");
    private Typeface _typeface = null!;
    private Typeface _typefaceBold = null!;
    private Typeface _typefaceItalic = null!;
    private Typeface _typefaceBoldItalic = null!;
    private double _cellW = 8.0, _cellH = 18.0;  // 实测格宽/行高（DIP）
    private bool _metricsReady;

    private readonly Dictionary<uint, SolidColorBrush> _brushCache = new();
    private readonly Dictionary<uint, Pen> _penCache = new();
    private HashSet<XTerm.Buffer.BufferLine> _renderedRowCacheSet = new(ReferenceEqualityComparer.Instance);
    private HashSet<XTerm.Buffer.BufferLine> _nextRowCacheSet = new(ReferenceEqualityComparer.Instance);
    private bool _perfProfileSubscribed;
    private TranslateTransform[] _rowTransforms = Array.Empty<TranslateTransform>();
    private double _rowTransformsCellH;
    private Color _cachedSelColor;
    private SolidColorBrush? _cachedSelBrush;
    private Color _cachedSearchOtherColor;
    private SolidColorBrush? _cachedSearchOtherBrush;
    private Color _cachedSearchCurColor;
    private SolidColorBrush? _cachedSearchCurBrush;
    private Color _cachedSearchBorderColor;
    private Pen? _cachedSearchCurPen;
    private uint _cachedHollowCursorArgb;
    private bool _hasCachedHollowCursor;
    private Pen? _cachedHollowCursorPen;
    private bool _suppressColorChangedRedraw;

    /// <summary>键入/粘贴/引擎回话（DA/DSR 应答）字节，UI 线程抛出 → 宿主转发后端。</summary>
    public event Action<byte[]>? InputEmitted;

    /// <summary>网格行列变化（窗口 resize 引起）→ 宿主通知后端（SSH 通道窗口变更；串口忽略）。</summary>
    public event Action<int, int>? Resized;

    /// <summary>视口移动/滚回总量变化（滚动、新输出）→ 宿主同步滚动条。</summary>
    public event Action? ViewportChanged;

    /// <summary>OSC 0/2 窗口标题变化。</summary>
    public event Action? TitleChanged;

    /// <summary>终端内触发滚回搜索（Ctrl+Shift+F、普通缓冲 Ctrl+F 或右键菜单）。</summary>
    public event Action? SearchRequested;

    /// <summary>Ctrl+滚轮缩放或重置字号后触发（参数为当前字号 DIP）。</summary>
    public event Action<double>? FontSizeChanged;

    /// <summary>多行粘贴安全确认回调（返回 true 允许粘贴；未设时使用默认带预览的确认弹窗）。</summary>
    public Func<string, bool>? ConfirmMultiLinePaste { get; set; }

    /// <summary>分帧结束自动补发换行的哨兵字节块（在 UI 泵中若处于全屏 TUI 备用缓冲则自动忽略，且不与半截多字节编码粘连）。</summary>
    public static readonly byte[] FrameBreakCrLf = "\r\n"u8.ToArray();

    public Terminal Terminal => _terminal;

    public bool IsAltBuffer => Dispatcher.CheckAccess() ? _terminal.IsAlternateBufferActive : _isAltBufferCached;

    /// <summary>是否将裸 LF (<c>\n</c>) 自动折算为 CRLF (<c>\r\n</c>) 归位行首（串口/TCP/RTT 开启防阶梯缩进，SSH/ConPTY/Telnet 关闭保持原生 PTY 行为）。</summary>
    public bool ConvertEol
    {
        get => _terminal.Options.ConvertEol;
        set => _terminal.Options.ConvertEol = value;
    }
    public int ViewportY => _terminal.Buffer.ViewportY;
    public int MaxViewportY => Math.Max(0, _terminal.Buffer.Length - _terminal.Buffer.Rows);
    public int ViewportRows => _terminal.Buffer.Rows;
    public bool HasSelection => _terminal.Selection.HasSelection;
    public bool IsInputFocused => _imeBox.IsKeyboardFocused;
    public double CurrentFontSize => _fontSize;

    /// <summary>当前会话是否使用 GBK（GB18030）收发编码；false 为 UTF-8。</summary>
    public bool UseGbkEncoding
    {
        get => _useGbkEncoding;
        set
        {
            if (_useGbkEncoding == value) return;
            _useGbkEncoding = value;
            _rxGbkDecoder = value ? GbkEncodingLazy.Value.GetDecoder() : null;
        }
    }

    /// <summary>当前激活的文本编码（UTF-8 或 GB18030）。</summary>
    public Encoding ActiveTextEncoding => _useGbkEncoding ? GbkEncodingLazy.Value : Encoding.UTF8;

    public int SearchMatchCount => _searchMatches.Count;
    public int CurrentSearchMatchIndex => _currentSearchMatchIndex;

    public TerminalView(int? scrollback = null)
    {
        var initBg = ThemeBackground;
        var initFg = ThemeForeground;
        var initMuted = ThemeMuted;
        var initCursor = ThemeCursor;
        var initBrightWhite = DeriveAnsiBrightWhite(initFg, initBg);
        _themeBgArgb = ToArgb(initBg);
        _themeFgArgb = ToArgb(initFg);
        _themeWhiteArgb = _themeFgArgb;
        _themeBrightWhiteArgb = ToArgb(initBrightWhite);
        _themeMutedArgb = ToArgb(initMuted);
        _themeCursorArgb = ToArgb(initCursor);

        _terminal = new Terminal(new TerminalOptions
        {
            Cols = 80,
            Rows = 24,
            Scrollback = Math.Max(0, scrollback ?? PerformanceProfile.Instance.TerminalScrollback),
            CursorBlink = true,
            Theme = BuildTheme(initBg, initFg, initMuted, initCursor, initBrightWhite),
        });
        _terminal.DataReceived += (_, e) => InputEmitted?.Invoke(ActiveTextEncoding.GetBytes(e.Data));
        _terminal.TitleChanged += (_, _) => TitleChanged?.Invoke();
        _terminal.Scrolled += (_, _) =>
        {
            _scrolledEventFired = true;
            RequestRedrawAll();
            ViewportChanged?.Invoke();
        };
        _terminal.Selection.SelectionChanged += () => RequestRedrawOverlay();
        _terminal.Colors.ColorChanged += (_, _) =>
        {
            if (_suppressColorChangedRedraw) return;
            _brushCache.Clear();
            _penCache.Clear();
            _ftCache.Clear();
            _hasCachedHollowCursor = false;
            _cachedHollowCursorPen = null;
            _themeVersion++;
            RequestRedrawAll();
        };

        _typeface = new Typeface(_font, FontStyles.Normal, FontWeights.Normal, FontStretches.Normal);
        _typefaceBold = new Typeface(_font, FontStyles.Normal, FontWeights.Bold, FontStretches.Normal);
        _typefaceItalic = new Typeface(_font, FontStyles.Italic, FontWeights.Normal, FontStretches.Normal);
        _typefaceBoldItalic = new Typeface(_font, FontStyles.Italic, FontWeights.Bold, FontStretches.Normal);

        Background = Brushes.Transparent; // 确保鼠标点击/拖选/滚轮/右键菜单全区域命中
        Cursor = Cursors.IBeam;
        ClipToBounds = true;
        SnapsToDevicePixels = true;

        ContextMenu = BuildContextMenu();

        // 底层三层 DrawingVisual 宿主（正文脏行缓存层 + 选区/搜索覆盖层 + 单格光标层）
        _visualHost = new TerminalVisualHost();
        Children.Add(_visualHost);

        // 隐藏输入框（xterm.js 同款 IME 架构）：置于视觉宿主上层，使用 TranslateTransform 定位零布局重排
        _imeBox = BuildImeBox();
        Children.Add(_imeBox);

        _pump = new DispatcherTimer(DispatcherPriority.Background) { Interval = TimeSpan.FromMilliseconds(16) };
        _pump.Tick += (_, _) => PumpBytes();

        _blink = new DispatcherTimer(DispatcherPriority.Background) { Interval = TimeSpan.FromMilliseconds(530) };
        _blink.Tick += (_, _) =>
        {
            if (!_terminal.CursorVisible || !IsVisible || !_imeBox.IsKeyboardFocused || !(_hostWindow?.IsActive ?? true))
            {
                _cursorOn = true;
                _blink.Stop();
                if (IsVisible) RenderCursorLayer();
                return;
            }
            _cursorOn = !_cursorOn;
            RenderCursorLayer();
        };

        _dragScrollTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(45) };
        _dragScrollTimer.Tick += (_, _) => OnDragScrollTick();

        _resizeTimer = new DispatcherTimer(DispatcherPriority.Background) { Interval = TimeSpan.FromMilliseconds(80) };
        _resizeTimer.Tick += (_, _) => OnResizeDebounceTick();

        var (initFont, initSize) = ResolveFont(); // 构造即对齐外观设置当前字体
        SetFont(initFont, initSize);
        SubscribePerformanceProfile();

        Loaded += (_, _) =>
        {
            SubscribePerformanceProfile();
            ApplyPerformanceProfile();
            AttachImeHook();
            AttachHostWindowEvents();
            UpdateBlinkTimerState();
            if (!_inbox.IsEmpty)
                WakePumpOnUi();
            RequestRedrawAll();
        };
        Unloaded += (_, _) =>
        {
            UnsubscribePerformanceProfile();
            _pump.Stop();
            _blink.Stop();
            _dragScrollTimer.Stop();
            _resizeTimer.Stop();
            DetachImeHook();
            DetachHostWindowEvents();
            EvictAllRowCaches();
        };
        IsVisibleChanged += (_, _) =>
        {
            if (_disposed) return;
            UpdateBlinkTimerState();
            if (!IsVisible)
            {
                EvictAllRowCaches();
                _needsRepaintOnVisible = true;
                return;
            }
            if (_needsRepaintOnVisible)
            {
                _needsRepaintOnVisible = false;
                RedrawAllLayers();
                ViewportChanged?.Invoke();
            }
        };
        SizeChanged += OnTerminalSizeChanged;
    }

    /// <summary>任意线程调用：原始字节入队（读取线程 RX / 其他来源），UI 泵统一消费。
    /// 队列积压超过 4 MB 时丢弃最旧数据块并温和限流告警，避免无限内存增长。</summary>
    public void EnqueueBytes(byte[] data)
    {
        if (data.Length == 0 || _disposed) return;
        var queued = Interlocked.Add(ref _inboxBytes, data.Length);
        _inbox.Enqueue(data);

        if (queued > MaxInboxBytes)
        {
            long droppedNow = 0;
            while (Volatile.Read(ref _inboxBytes) > MaxInboxBytes && _inbox.TryDequeue(out var old))
            {
                Interlocked.Add(ref _inboxBytes, -old.Length);
                droppedNow += old.Length;
            }
            if (droppedNow > 0)
            {
                var totalDropped = Interlocked.Add(ref _pendingDroppedBytes, droppedNow);
                var now = Environment.TickCount64;
                var prev = Volatile.Read(ref _lastDropLogTick);
                if ((prev == 0 || now - prev >= DropWarnIntervalMs)
                    && Interlocked.CompareExchange(ref _lastDropLogTick, now, prev) == prev)
                {
                    AppLog.Warn($"终端输出积压超过 {MaxInboxBytes / (1024 * 1024)} MB，已丢弃较早数据 {totalDropped / 1024.0:F1} KB 以保持流畅");
                }
            }
        }

        if (Interlocked.CompareExchange(ref _pumpWakeScheduled, 1, 0) == 0)
        {
            var d = Dispatcher;
            if (!d.HasShutdownStarted)
                d.BeginInvoke(WakePumpOnUi, DispatcherPriority.Background);
        }
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        UnsubscribePerformanceProfile();
        DetachImeHook();
        DetachHostWindowEvents();
        _pump.Stop();
        _blink.Stop();
        _dragScrollTimer.Stop();
        _resizeTimer.Stop();
        while (_inbox.TryDequeue(out _)) { }
        Interlocked.Exchange(ref _inboxBytes, 0);
        EvictAllRowCaches();
        _ftCache.Clear();
        _brushCache.Clear();
        _penCache.Clear();
        _searchMatches.Clear();
        _cachedSelBrush = null;
        _cachedSearchOtherBrush = null;
        _cachedSearchCurBrush = null;
        _cachedSearchCurPen = null;
        _hasCachedHollowCursor = false;
        _cachedHollowCursorPen = null;
        if (_visualHost is not null)
        {
            using (_visualHost.TextVisual.RenderOpen()) { }
            using (_visualHost.OverlayVisual.RenderOpen()) { }
            using (_visualHost.CursorVisual.RenderOpen()) { }
        }
        _terminal.Dispose();
    }

    private void WakePumpOnUi()
    {
        Interlocked.Exchange(ref _pumpWakeScheduled, 0);
        if (_disposed) return;
        if (!IsLoaded)
        {
            // 尚未挂载到视觉树时如果在后台收到字节（如主连接旁路或刚创建的独立会话），仍直接消费进引擎缓冲保全历史
            PumpBytes();
            return;
        }
        PumpBytes();
        if (!_inbox.IsEmpty && !_pump.IsEnabled)
            _pump.Start();
    }

    // ---------- 字节泵 ----------

    private void PumpBytes()
    {
        if (_disposed) return;

        var newlyDropped = Interlocked.Exchange(ref _pendingDroppedBytes, 0);
        if (newlyDropped > 0)
            _uiPendingDroppedBytes += newlyDropped;

        var any = false;
        var now = Environment.TickCount64;
        if (_uiPendingDroppedBytes > 0 && (_lastDropUiNoticeTick == 0 || now - _lastDropUiNoticeTick >= DropWarnIntervalMs))
        {
            var report = _uiPendingDroppedBytes;
            _uiPendingDroppedBytes = 0;
            _lastDropUiNoticeTick = now;
            try
            {
                _terminal.Write($"\r\n\x1b[2;33m[输出积压超过 4 MB，已跳过 {report / 1024.0:F1} KB 较早内容]\x1b[0m\r\n");
                any = true;
            }
            catch { /* 引擎已释放等：忽略 */ }
        }

        // 单帧处理预算 64 KB，剩余数据留待下一 16ms 帧平滑续吐
        Span<char> stackChars = _useGbkEncoding ? stackalloc char[512] : default;
        var budget = MaxPumpBytesPerFrame;
        while (budget > 0 && _inbox.TryDequeue(out var bytes))
        {
            Interlocked.Add(ref _inboxBytes, -bytes.Length);
            if (ReferenceEquals(bytes, FrameBreakCrLf))
            {
                budget -= bytes.Length;
                if (_terminal.IsAlternateBufferActive)
                    continue;
                try
                {
                    if (_useGbkEncoding && _rxGbkDecoder is not null)
                    {
                        var flushed = _rxGbkDecoder.GetChars(ReadOnlySpan<byte>.Empty, stackChars, flush: true);
                        if (flushed > 0)
                            _terminal.Write(new string(stackChars[..flushed]));
                    }
                    _terminal.Write("\r\n");
                }
                catch
                {
                    /* 引擎已释放等：丢弃后续 */
                }
                any = true;
                continue;
            }

            try
            {
                if (_useGbkEncoding)
                {
                    _rxGbkDecoder ??= GbkEncodingLazy.Value.GetDecoder();
                    var maxChars = bytes.Length + 4;
                    char[]? rented = null;
                    try
                    {
                        Span<char> charBuf = maxChars <= stackChars.Length
                            ? stackChars
                            : (rented = ArrayPool<char>.Shared.Rent(maxChars));
                        var written = _rxGbkDecoder.GetChars(bytes, charBuf, false);
                        if (written > 0)
                            _terminal.Write(new string(charBuf[..written]));
                    }
                    finally
                    {
                        if (rented is not null)
                            ArrayPool<char>.Shared.Return(rented);
                    }
                }
                else
                {
                    _terminal.Write(bytes);
                }
            }
            catch
            {
                /* 引擎已释放等：丢弃后续 */
            }
            budget -= bytes.Length;
            any = true;
        }

        if (any)
        {
            _isAltBufferCached = _terminal.IsAlternateBufferActive;
            if (IsVisible)
            {
                RedrawAllLayers();
                ViewportChanged?.Invoke();
            }
            else
            {
                _needsRepaintOnVisible = true;
            }
        }

        if (_inbox.IsEmpty)
        {
            _pump.Stop();
            if (!_inbox.IsEmpty && !_disposed && !_pump.IsEnabled)
                _pump.Start();
        }
        else if (!_pump.IsEnabled && !_disposed)
        {
            _pump.Start();
        }
    }

    // ---------- 度量 ----------

    private void EnsureMetrics()
    {
        if (_metricsReady) return;
        // 格宽 = max(数字 "0" 字宽, CJK 全角/2)：Cascadia Mono 等宽字体单字符宽即格宽基准（"0"≈8.2 DIP @14pt），
        // 中文宋体全角 14 → 两格 16.4 留白仅 2.4。超格字符（如个别更宽字形/合成斜体溢出）
        // 仍由 DrawCell 水平压缩兜底（比例字体时期引入，保留作防御）。
        var ftDigit = MakeText("0", _typeface, Brushes.Black);
        var ftCjk = MakeText("中", _typeface, Brushes.Black);
        if (ftDigit.Width > 0 && ftCjk.Width > 0)
        {
            _cellW = Math.Max(ftDigit.Width, ftCjk.Width / 2);
            _cellH = Math.Ceiling(Math.Max(MakeText("W", _typefaceBold, Brushes.Black).Height, ftCjk.Height) * 1.08); // 行间微余量：终端观感 + 选区/下划线空间
        }
        _metricsReady = true;
    }

    private FormattedText MakeText(string text, Typeface face, Brush brush)
        => new(text, CultureInfo.InvariantCulture, FlowDirection.LeftToRight,
               face, _fontSize, brush, _pixelsPerDip);

    // ---------- 尺寸防抖重排与三层 DrawingVisual 渲染 ----------

    private void OnTerminalSizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (_disposed) return;
        EnsureMetrics();
        var size = e.NewSize;
        if (size.Width < 1 || size.Height < 1) return;

        var cols = Math.Max(10, (int)((size.Width - PadH * 2) / _cellW));
        var rows = Math.Max(2, (int)((size.Height - PadV * 2) / _cellH));

        if (!_hasInitialSized)
        {
            _hasInitialSized = true;
            if (cols != _terminal.Cols || rows != _terminal.Rows)
            {
                _terminal.Resize(cols, rows);
                var c = cols;
                var r = rows;
                Dispatcher.BeginInvoke(() =>
                {
                    if (_disposed) return;
                    Resized?.Invoke(c, r);
                    ViewportChanged?.Invoke();
                }, DispatcherPriority.Loaded);
            }
            RequestRedrawAll();
            return;
        }

        if (cols != _terminal.Cols || rows != _terminal.Rows)
        {
            _resizeTimer.Stop();
            _resizeTimer.Start();
        }

        // 拖拽期间立即按新视口尺寸铺满底色并裁剪现有行，80ms 防抖停顿后再执行高开销历史行 Reflow
        RequestRedrawAll();
    }

    private void OnResizeDebounceTick()
    {
        _resizeTimer.Stop();
        if (_disposed) return;
        EnsureMetrics();
        var size = RenderSize;
        if (size.Width < 1 || size.Height < 1) return;

        var cols = Math.Max(10, (int)((size.Width - PadH * 2) / _cellW));
        var rows = Math.Max(2, (int)((size.Height - PadV * 2) / _cellH));
        if (cols != _terminal.Cols || rows != _terminal.Rows)
        {
            _terminal.Resize(cols, rows);
            RequestRedrawAll();
            Resized?.Invoke(cols, rows);
            ViewportChanged?.Invoke();
        }
    }

    private void RequestRedrawAll()
    {
        if (_disposed || _visualHost is null) return;
        if (!IsVisible)
        {
            _needsRepaintOnVisible = true;
            return;
        }
        RedrawAllLayers();
    }

    private void RequestRedrawOverlay()
    {
        if (_disposed || _visualHost is null) return;
        if (!IsVisible)
        {
            _needsRepaintOnVisible = true;
            return;
        }
        RenderOverlayLayer();
    }

    private void RequestRedrawCursor()
    {
        if (_disposed || _visualHost is null) return;
        if (!IsVisible)
        {
            _needsRepaintOnVisible = true;
            return;
        }
        RenderCursorLayer();
    }

    private void RedrawAllLayers()
    {
        if (_disposed || _visualHost is null) return;
        RenderTextLayer();
        RenderOverlayLayer();
        RenderCursorLayer();
        UpdateImeBoxPosition();
    }

    protected override void OnRender(DrawingContext dc)
    {
        base.OnRender(dc);
        if (!_disposed && IsVisible && _visualHost is not null)
            RedrawAllLayers();
    }

    private void EnsureRowTransforms(int count)
    {
        if (_rowTransforms.Length >= count && Math.Abs(_rowTransformsCellH - _cellH) < 1e-6)
            return;
        var cap = Math.Max(count, 64);
        var arr = new TranslateTransform[cap];
        for (var i = 0; i < cap; i++)
        {
            var tr = new TranslateTransform(0.0, PadV + i * _cellH);
            tr.Freeze();
            arr[i] = tr;
        }
        _rowTransforms = arr;
        _rowTransformsCellH = _cellH;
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

    /// <summary>响应全局性能档案切换：同步更新终端滚回配置、收紧字形缓存上限并在隐藏态释放行缓存。</summary>
    public void ApplyPerformanceProfile()
    {
        if (_disposed) return;
        if (!Dispatcher.CheckAccess())
        {
            if (!Dispatcher.HasShutdownStarted)
                Dispatcher.BeginInvoke(ApplyPerformanceProfile);
            return;
        }

        var profile = PerformanceProfile.Instance;
        _terminal.Options.Scrollback = Math.Max(0, profile.TerminalScrollback);
        var maxFt = profile.IsLowPower ? 1000 : 4000;
        if (_ftCache.Count > maxFt)
            _ftCache.Clear();
        if (!IsVisible)
            EvictAllRowCaches();
    }

    private void EvictAllRowCaches()
    {
        if (_renderedRowCacheSet.Count > 0)
        {
            foreach (var line in _renderedRowCacheSet)
                line.Cache = null;
            _renderedRowCacheSet.Clear();
        }
        _nextRowCacheSet.Clear();
    }

    private void RenderTextLayer()
    {
        EnsureMetrics();
        var m = PresentationSource.FromVisual(this)?.CompositionTarget?.TransformToDevice.M11;
        if (m is > 0 && Math.Abs(m.Value - _pixelsPerDip) > 1e-9)
        {
            _pixelsPerDip = m.Value;
            _ftCache.Clear(); // FormattedText 与 pixelsPerDip 绑定，跨 DPI 屏拖窗后必须重建
            _themeVersion++;
            _metricsReady = false;
            EnsureMetrics();
        }

        using var dc = _visualHost.TextVisual.RenderOpen();
        var size = RenderSize;
        if (size.Width < 1 || size.Height < 1)
        {
            EvictAllRowCaches();
            return;
        }

        var bgDef = ResolveColor(EffectiveDefaultBgArgb());
        dc.DrawRectangle(bgDef, null, new Rect(0, 0, size.Width, size.Height));

        var buf = _terminal.Buffer;
        var width = _terminal.Cols;
        var rows = _terminal.Rows;
        EnsureRowTransforms(rows);
        _nextRowCacheSet.Clear();

        for (var r = 0; r < rows; r++)
        {
            var lineIdx = buf.ViewportY + r;
            if (lineIdx < 0 || lineIdx >= buf.Length) continue;
            var line = buf.Lines[lineIdx];
            if (line is null) continue;

            if (line.Cache is not CachedRowDrawing cached
                || cached.Cols != width
                || Math.Abs(cached.FontSize - _fontSize) > 1e-6
                || Math.Abs(cached.PixelsPerDip - _pixelsPerDip) > 1e-6
                || cached.ThemeVersion != _themeVersion)
            {
                var grp = new DrawingGroup();
                using (var rowDc = grp.Open())
                {
                    RenderLine(rowDc, line, 0.0, width);
                }
                grp.Freeze();
                cached = new CachedRowDrawing(grp, width, _fontSize, _pixelsPerDip, _themeVersion);
                line.Cache = cached;
            }

            _nextRowCacheSet.Add(line);

            if (cached.Group.Children.Count > 0)
            {
                dc.PushTransform(_rowTransforms[r]);
                dc.DrawDrawing(cached.Group);
                dc.Pop();
            }
        }

        // 及时淘汰滑出视口的历史行 DrawingGroup 缓存，避免 5000 行滚回 × 多标签长期钉住大量图形对象
        if (_renderedRowCacheSet.Count > 0)
        {
            foreach (var prevLine in _renderedRowCacheSet)
            {
                if (!_nextRowCacheSet.Contains(prevLine))
                    prevLine.Cache = null;
            }
            _renderedRowCacheSet.Clear();
        }
        (_renderedRowCacheSet, _nextRowCacheSet) = (_nextRowCacheSet, _renderedRowCacheSet);
    }

    private void RenderOverlayLayer()
    {
        using var dc = _visualHost.OverlayVisual.RenderOpen();
        var size = RenderSize;
        if (size.Width < 1 || size.Height < 1) return;
        RenderSearchHighlights(dc);
        RenderSelection(dc);
    }

    private void RenderCursorLayer()
    {
        using var dc = _visualHost.CursorVisual.RenderOpen();
        var size = RenderSize;
        if (size.Width < 1 || size.Height < 1) return;
        RenderCursor(dc);
    }

    /// <summary>逐行局部坐标渲染（top=0）：XTerm.NET 修改单元格会自动将 BufferLine.Cache 置空，
    /// 未改动行跨滚动/闪烁/选区变化直接复用已冻结 DrawingGroup。</summary>
    private void RenderLine(DrawingContext dc, XTerm.Buffer.BufferLine line, double top, int width)
    {
        var defaultBgArgb = EffectiveDefaultBgArgb();
        var length = Math.Min(line.Length, width);
        var col = 0;
        while (col < length)
        {
            var cell = line[col];
            if (cell.Width == 0) { col++; continue; } // 宽字符续格：由首格覆盖
            var cellW2 = Math.Max(1, cell.Width);

            var (_, bgVal) = ResolveCellColors(cell.Attributes);

            // 背景段合并：同底色（含反显折算后）的连续格 → 一个矩形
            var bgEnd = col + cellW2;
            while (bgEnd < length)
            {
                var c2 = line[bgEnd];
                if (c2.Width == 0) { bgEnd++; continue; }
                var (_, b2) = ResolveCellColors(c2.Attributes);
                if (b2 != bgVal) break;
                bgEnd += Math.Max(1, c2.Width);
            }
            if (cell.Attributes.IsInverse() || bgVal != defaultBgArgb)
                dc.DrawRectangle(ResolveColor(bgVal), null,
                    new Rect(PadH + col * _cellW, top, (bgEnd - col) * _cellW, _cellH));

            // 文字：段内逐格绘制（缓存 FormattedText；用 CodePoint/IsSpace 预筛避免空白格 CJK Content 分配）
            var i = col;
            while (i < bgEnd)
            {
                var cc = line[i];
                if (cc.Width == 0) { i++; continue; }
                var cw = Math.Max(1, cc.Width);
                if (!cc.IsEmpty() && !cc.IsSpace() && !(cc.ClusterId == 0 && cc.CodePoint <= 32))
                {
                    var content = cc.Content;
                    if (!string.IsNullOrEmpty(content))
                    {
                        var hasText = false;
                        for (var k = 0; k < content.Length; k++)
                        {
                            if (!char.IsWhiteSpace(content[k])) { hasText = true; break; }
                        }
                        if (hasText) DrawCell(dc, content, cc.Attributes, i, top, cw);
                    }
                }
                i += cw;
            }
            col = bgEnd;
        }
    }

    /// <summary>单元格属性 → (前景, 背景) 0xAARRGGBB（反显已折算，完整保留 Alpha 与纯黑 #FF000000）。</summary>
    private (uint fg, uint bg) ResolveCellColors(XTerm.Buffer.AttributeData attr)
    {
        var fg = ResolveAttrColor(attr.GetFgColorMode(), attr.GetFgColor(), EffectiveDefaultFgArgb());
        var bg = ResolveAttrColor(attr.GetBgColorMode(), attr.GetBgColor(), EffectiveDefaultBgArgb());
        if (attr.IsInverse()) (fg, bg) = (bg, fg);
        return (fg, bg);
    }

    // FormattedText 缓存：比例字体逐格绘制每帧构造量大，按 (文本,粗,斜,ARGB前景色) 缓存；
    // DPI 变化（跨屏拖窗）或外观改色时整体失效
    private readonly Dictionary<(string text, bool bold, bool italic, uint fg), FormattedText> _ftCache = new();

    private FormattedText GetCellText(string text, bool bold, bool italic, uint fg, Brush brush)
    {
        var key = (text, bold, italic, fg);
        if (_ftCache.TryGetValue(key, out var cached)) return cached;
        var maxFt = PerformanceProfile.Instance.IsLowPower ? 1000 : 4000;
        if (_ftCache.Count > maxFt) _ftCache.Clear(); // 防御：长会话组合爆炸时从头再来
        var face = bold
            ? (italic ? _typefaceBoldItalic : _typefaceBold)
            : (italic ? _typefaceItalic : _typeface);
        var ft = MakeText(text, face, brush);
        _ftCache[key] = ft;
        return ft;
    }

    private void DrawCell(DrawingContext dc, string text, XTerm.Buffer.AttributeData attr,
        int col, double top, int cells)
    {
        var x = PadH + col * _cellW;
        var w = cells * _cellW;
        var (fgVal, _) = ResolveCellColors(attr);
        var fgBrush = ResolveColor(fgVal);
        var bold = attr.IsBold();
        var italic = attr.IsItalic();
        var ft = GetCellText(text, bold, italic, fgVal, fgBrush);
        var y = top + (_cellH - ft.Height) / 2;

        // 比例字体格宽折中：比格宽的字符（TNR 的 M/W/m/w、粗体大写）水平压缩进格，
        // 以格左为原点（格内左对齐语义不变）；CJK 全角 14 ≤ 两格 18 不会触发
        var squeeze = ft.Width > w;
        var dim = attr.IsDim();
        if (dim) dc.PushOpacity(0.55);
        if (squeeze)
        {
            var st = new ScaleTransform(w / ft.Width, 1.0, x, y);
            st.Freeze();
            dc.PushTransform(st);
        }
        dc.DrawText(ft, new Point(x, y));

        // 仅在存在修饰线时才从冻结缓存取 Pen（彻底消除每格无条件 new Pen 分配）
        var hasUnderline = attr.IsUnderline();
        var hasStrike = attr.IsStrikethrough();
        var hasOverline = attr.IsOverline();
        if (hasUnderline || hasStrike || hasOverline)
        {
            var pen = ResolvePen(fgVal);
            if (hasUnderline)
            {
                var baseline = y + ft.Baseline;
                dc.DrawLine(pen, new Point(x, baseline + 1), new Point(x + w, baseline + 1));
            }
            if (hasStrike)
                dc.DrawLine(pen, new Point(x, top + _cellH * 0.45), new Point(x + w, top + _cellH * 0.45));
            if (hasOverline)
                dc.DrawLine(pen, new Point(x, top + 1), new Point(x + w, top + 1));
        }
        if (squeeze) dc.Pop();
        if (dim) dc.Pop();
    }

    private SolidColorBrush GetSelectionBrush()
    {
        var sel = ThemeSelection;
        var alpha = sel.A == 255 ? (byte)115 : (byte)Math.Clamp((int)sel.A, 24, 210);
        var effective = Color.FromArgb(alpha, sel.R, sel.G, sel.B);
        if (_cachedSelBrush is not null && _cachedSelColor == effective)
            return _cachedSelBrush;
        var b = new SolidColorBrush(effective);
        b.Freeze();
        _cachedSelColor = effective;
        _cachedSelBrush = b;
        return b;
    }

    private SolidColorBrush GetSearchOtherBrush()
    {
        var c = ThemeFindMatchBg;
        if (_cachedSearchOtherBrush is not null && _cachedSearchOtherColor == c)
            return _cachedSearchOtherBrush;
        var b = new SolidColorBrush(c);
        b.Freeze();
        _cachedSearchOtherColor = c;
        _cachedSearchOtherBrush = b;
        return b;
    }

    private SolidColorBrush GetSearchCurrentBrush()
    {
        var c = ThemeFindCurrentBg;
        if (_cachedSearchCurBrush is not null && _cachedSearchCurColor == c)
            return _cachedSearchCurBrush;
        var b = new SolidColorBrush(c);
        b.Freeze();
        _cachedSearchCurColor = c;
        _cachedSearchCurBrush = b;
        return b;
    }

    private Pen GetSearchCurrentPen()
    {
        var c = ThemeFindCurrentBorder;
        if (_cachedSearchCurPen is not null && _cachedSearchBorderColor == c)
            return _cachedSearchCurPen;
        var b = new SolidColorBrush(c);
        b.Freeze();
        var p = new Pen(b, 1.4) { LineJoin = PenLineJoin.Round };
        p.Freeze();
        _cachedSearchBorderColor = c;
        _cachedSearchCurPen = p;
        return p;
    }

    private void RenderSelection(DrawingContext dc)
    {
        if (!_terminal.Selection.HasSelection) return;
        var selBrush = GetSelectionBrush();
        for (var r = 0; r < _terminal.Rows; r++)
        {
            var runStart = -1;
            for (var c = 0; c <= _terminal.Cols; c++)
            {
                // IsCellSelected 收视口相对行（内部加 ViewportY），实证见类注释
                var selected = c < _terminal.Cols && _terminal.Selection.IsCellSelected(c, r);
                if (selected && runStart < 0) runStart = c;
                if (!selected && runStart >= 0)
                {
                    dc.DrawRectangle(selBrush, null,
                        new Rect(PadH + runStart * _cellW, PadV + r * _cellH, (c - runStart) * _cellW, _cellH));
                    runStart = -1;
                }
            }
        }
    }

    private void RenderSearchHighlights(DrawingContext dc)
    {
        if (_searchMatches.Count == 0) return;
        var buf = _terminal.Buffer;
        var viewStart = buf.ViewportY;
        var viewEnd = viewStart + _terminal.Rows;
        var otherBrush = GetSearchOtherBrush();
        Rect? currentRect = null;

        for (var i = 0; i < _searchMatches.Count; i++)
        {
            var m = _searchMatches[i];
            if (m.BufferLine < viewStart || m.BufferLine >= viewEnd) continue;
            var r = m.BufferLine - viewStart;
            var c0 = Math.Clamp(m.StartCol, 0, _terminal.Cols);
            var c1 = Math.Clamp(m.EndCol, c0 + 1, _terminal.Cols);
            var rect = new Rect(PadH + c0 * _cellW, PadV + r * _cellH, (c1 - c0) * _cellW, _cellH);
            if (i == _currentSearchMatchIndex)
                currentRect = rect;
            else
                dc.DrawRoundedRectangle(otherBrush, null, rect, 2.0, 2.0);
        }

        if (currentRect is { } activeRect)
            dc.DrawRoundedRectangle(GetSearchCurrentBrush(), GetSearchCurrentPen(), activeRect, 2.5, 2.5);
    }

    private Pen GetHollowCursorPen(uint cursorArgb, SolidColorBrush cursorBrush)
    {
        if (_cachedHollowCursorPen is not null && _hasCachedHollowCursor && _cachedHollowCursorArgb == cursorArgb)
            return _cachedHollowCursorPen;
        var p = new Pen(cursorBrush, 1.25);
        p.Freeze();
        _cachedHollowCursorArgb = cursorArgb;
        _hasCachedHollowCursor = true;
        _cachedHollowCursorPen = p;
        return p;
    }

    private void RenderCursor(DrawingContext dc)
    {
        if (!_terminal.CursorVisible) return;
        var hostActive = _hostWindow?.IsActive ?? true;
        var focused = _imeBox.IsKeyboardFocused && hostActive;
        if (focused && !_cursorOn) return;
        // IME 组合期：终端光标让位给内联预编辑串（框叠在游标格上，Windows Terminal 同款观感）
        if (_imeComposing && focused) return;
        var buf = _terminal.Buffer;
        var row = buf.YBase + buf.Y - buf.ViewportY;
        if (row < 0 || row >= _terminal.Rows || buf.X >= _terminal.Cols) return;

        var lineIdx = buf.ViewportY + row;
        var line = lineIdx >= 0 && lineIdx < buf.Length ? buf.Lines[lineIdx] : null;
        var cellWidth = 1;
        string? cellText = null;
        XTerm.Buffer.AttributeData cellAttr = default;
        if (line is not null && buf.X < line.Length)
        {
            var cell = line[buf.X];
            cellWidth = Math.Max(1, cell.Width);
            if (!cell.IsEmpty() && !cell.IsSpace() && !(cell.ClusterId == 0 && cell.CodePoint <= 32))
            {
                cellText = cell.Content;
                cellAttr = cell.Attributes;
            }
        }

        var x = PadH + buf.X * _cellW;
        var y = PadV + row * _cellH;
        var w = cellWidth * _cellW;
        var cursorArgb = EffectiveCursorArgb();
        var cursorBrush = ResolveColor(cursorArgb);

        // 失焦态：绘制现代终端标准空心线框光标（不闪烁、清晰区分焦点归属）
        if (!focused)
        {
            var hollowPen = GetHollowCursorPen(cursorArgb, cursorBrush);
            dc.DrawRectangle(null, hollowPen,
                new Rect(x + 0.65, y + 0.65, Math.Max(2.0, w - 1.3), Math.Max(2.0, _cellH - 1.3)));
            return;
        }

        switch (_terminal.Options.CursorStyle)
        {
            case XCursorStyle.Underline:
                dc.DrawRectangle(cursorBrush, null, new Rect(x, y + _cellH - 2, w, 2));
                break;
            case XCursorStyle.Bar:
                dc.DrawRectangle(cursorBrush, null, new Rect(x, y, 2, _cellH));
                break;
            default: // Block：整格反色 + 原字符用底色重画（复用 _ftCache）
                dc.DrawRectangle(cursorBrush, null, new Rect(x, y, w, _cellH));
                if (!string.IsNullOrEmpty(cellText))
                {
                    var hasNonSpace = false;
                    for (var k = 0; k < cellText.Length; k++)
                        if (!char.IsWhiteSpace(cellText[k])) { hasNonSpace = true; break; }
                    if (hasNonSpace)
                    {
                        var underArgb = cellAttr.IsInverse()
                            ? ResolveAttrColor(cellAttr.GetFgColorMode(), cellAttr.GetFgColor(), EffectiveDefaultFgArgb())
                            : ResolveAttrColor(cellAttr.GetBgColorMode(), cellAttr.GetBgColor(), EffectiveDefaultBgArgb());
                        var fg = ResolveColor(underArgb);
                        var ft = GetCellText(cellText, cellAttr.IsBold(), cellAttr.IsItalic(), underArgb, fg);
                        var ty = y + (_cellH - ft.Height) / 2;
                        if (ft.Width > w)
                        {
                            var st = new ScaleTransform(w / ft.Width, 1.0, x, ty);
                            st.Freeze();
                            dc.PushTransform(st);
                            dc.DrawText(ft, new Point(x, ty));
                            dc.Pop();
                        }
                        else dc.DrawText(ft, new Point(x, ty));
                    }
                }
                break;
        }
    }

    // ---------- 颜色 ----------

    /// <summary>终端背景色（与主题 Background 一致；宿主边框、遮罩同步用此色）。
    /// 读外观设置单例（默认 #16161A），每次访问取当前值——改色后新建/更新即用新值。</summary>
    public static Color ThemeBackground =>
        Appearance.ParseColorOrDefault(Appearance.Instance.TermContentBgHex, Color.FromRgb(0x16, 0x16, 0x1A));

    /// <summary>终端正文前景色（读外观设置单例 TermTextHex，默认 #D6D9E0）。</summary>
    public static Color ThemeForeground =>
        Appearance.ParseColorOrDefault(Appearance.Instance.TermTextHex, Color.FromRgb(0xD6, 0xD9, 0xE0));

    /// <summary>终端弱化字颜色（读外观设置单例 TermMutedHex，默认 #8E8E93）。</summary>
    public static Color ThemeMuted =>
        Appearance.ParseColorOrDefault(Appearance.Instance.TermMutedHex, Color.FromRgb(0x8E, 0x8E, 0x93));

    /// <summary>终端选区高亮色（读外观设置单例 SelectedHex）。</summary>
    public static Color ThemeSelection =>
        Appearance.ParseColorOrDefault(Appearance.Instance.SelectedHex, Color.FromRgb(0x26, 0x4F, 0x78));

    /// <summary>终端光标色（读外观设置单例 TermCursorHex，默认跟随终端正文色）。</summary>
    public static Color ThemeCursor =>
        Appearance.ParseColorOrDefault(Appearance.Instance.TermCursorHex, ThemeForeground);

    /// <summary>终端查找其他命中叠层色（与接收区 FindMatchBgHex 统一联动）。</summary>
    public static Color ThemeFindMatchBg =>
        Appearance.ParseColorOrDefault(Appearance.Instance.FindMatchBgHex, Color.FromArgb(0x42, 0xF4, 0xB3, 0x17));

    /// <summary>终端查找当前命中叠层色（与接收区 FindCurrentBgHex 统一联动）。</summary>
    public static Color ThemeFindCurrentBg =>
        Appearance.ParseColorOrDefault(Appearance.Instance.FindCurrentBgHex, Color.FromArgb(0x5A, 0xEE, 0x89, 0x00));

    /// <summary>终端查找当前命中描边色（与接收区 FindCurrentBorderHex 统一联动）。</summary>
    public static Color ThemeFindCurrentBorder =>
        Appearance.ParseColorOrDefault(Appearance.Instance.FindCurrentBorderHex, Color.FromRgb(0xC9, 0x69, 0x00));

    private static int ToRgb(Color c) => (c.R << 16) | (c.G << 8) | c.B;

    private static uint ToArgb(Color c) => ((uint)c.A << 24) | ((uint)c.R << 16) | ((uint)c.G << 8) | c.B;

    private static uint OpaqueArgb(int rgb) => 0xFF000000u | ((uint)rgb & 0x00FFFFFFu);

    private static Color FromArgb(uint argb) => Color.FromArgb(
        (byte)(argb >> 24),
        (byte)(argb >> 16),
        (byte)(argb >> 8),
        (byte)argb);

    /// <summary>派生 ANSI BrightWhite（\x1b[97m，索引 15）：保留终端正文色相与 Alpha，
    /// 深色底向纯白柔和提亮以保持层次，浅色底向纯黑微调加深避免浅底白字不可读。</summary>
    internal static Color DeriveAnsiBrightWhite(Color fg, Color bg)
    {
        var bgLuma = 0.299 * bg.R + 0.587 * bg.G + 0.114 * bg.B;
        var adjusted = bgLuma < 128.0
            ? Appearance.Lighten(fg, 0.22)
            : Appearance.Darken(fg, 0.18);
        return Color.FromArgb(fg.A, adjusted.R, adjusted.G, adjusted.B);
    }

    /// <summary>外观设置改终端底色时调用：同步更新引擎默认背景、BrightWhite 浅/深底适配与 ARGB 缓存，单次全量重绘。</summary>
    public void SetContentBackground(Color c)
    {
        var fg = FromArgb(_themeFgArgb);
        var brightWhite = DeriveAnsiBrightWhite(fg, c);
        _themeBgArgb = ToArgb(c);
        _themeBrightWhiteArgb = ToArgb(brightWhite);
        _suppressColorChangedRedraw = true;
        try
        {
            _terminal.Colors.SetBackground(ToRgb(c));
            _terminal.Colors.SetColor(15, ToRgb(brightWhite));
        }
        finally
        {
            _suppressColorChangedRedraw = false;
        }
        _brushCache.Clear();
        _penCache.Clear();
        _ftCache.Clear();
        _themeVersion++;
        RequestRedrawAll();
    }

    /// <summary>外观设置改终端正文色时调用：同步更新引擎默认前景、ANSI 白/亮白（索引 7/15）与 ARGB 透明度，清缓存并单次重绘（不覆盖独立光标色）。</summary>
    public void SetContentForeground(Color fg)
    {
        var bg = FromArgb(_themeBgArgb);
        var brightWhite = DeriveAnsiBrightWhite(fg, bg);
        var fgRgb = ToRgb(fg);
        _themeFgArgb = ToArgb(fg);
        _themeWhiteArgb = _themeFgArgb;
        _themeBrightWhiteArgb = ToArgb(brightWhite);
        _suppressColorChangedRedraw = true;
        try
        {
            _terminal.Colors.SetForeground(fgRgb);
            _terminal.Colors.SetColor(7, fgRgb);
            _terminal.Colors.SetColor(15, ToRgb(brightWhite));
        }
        finally
        {
            _suppressColorChangedRedraw = false;
        }
        _brushCache.Clear();
        _penCache.Clear();
        _ftCache.Clear();
        _themeVersion++;
        RequestRedrawAll();
    }

    /// <summary>外观设置改终端光标色时调用：完整保留 Alpha，仅刷新光标层，正文与覆盖层零重绘。</summary>
    public void SetCursorColor(Color cursor)
    {
        _themeCursorArgb = ToArgb(cursor);
        _suppressColorChangedRedraw = true;
        try
        {
            _terminal.Colors.SetCursor(ToRgb(cursor));
        }
        finally
        {
            _suppressColorChangedRedraw = false;
        }
        _brushCache.Clear();
        _hasCachedHollowCursor = false;
        _cachedHollowCursorPen = null;
        RequestRedrawCursor();
    }

    /// <summary>外观设置改终端弱化字颜色时调用：同步更新 ANSI BrightBlack（索引 8，常见于 shell 提示/注释）与 Alpha 并单次重绘。</summary>
    public void SetContentMuted(Color muted)
    {
        _themeMutedArgb = ToArgb(muted);
        _suppressColorChangedRedraw = true;
        try
        {
            _terminal.Colors.SetColor(8, ToRgb(muted));
        }
        finally
        {
            _suppressColorChangedRedraw = false;
        }
        _brushCache.Clear();
        _penCache.Clear();
        _ftCache.Clear();
        _themeVersion++;
        RequestRedrawAll();
    }

    /// <summary>外观设置改选区高亮色时调用：仅刷新覆盖层，正文零重绘。</summary>
    public void RefreshSelectionVisual()
    {
        _cachedSelBrush = null;
        RequestRedrawOverlay();
    }

    /// <summary>外观设置改查找高亮色时调用：清查找缓存并刷新覆盖层，正文零重绘。</summary>
    public void RefreshSearchHighlightVisual()
    {
        _cachedSearchOtherBrush = null;
        _cachedSearchCurBrush = null;
        _cachedSearchCurPen = null;
        RequestRedrawOverlay();
    }

    /// <summary>外观设置当前应使用的终端字体：用户选了字体族/字号则跟随，否则维持等宽默认链 + 全局生效字号。
    /// 构造与 TerminalWindow 广播字体变化时都经此解析（任何路径 new 的实例都一致）。</summary>
    public static (FontFamily family, double size) ResolveFont()
    {
        var ap = Appearance.Instance;
        var name = ap.UiFontFamily.Trim();
        var size = ap.EffectiveFontSize;
        var family = name.Length > 0 ? new FontFamily(name) : new FontFamily("Cascadia Mono, SimSun");
        return (family, size);
    }

    /// <summary>运行时换字体（外观设置）：重建 4 个字形面 + 度量失效 + 文字缓存整清 + IME 框跟随 + 重绘。
    /// 格宽/行高重算后 OnRender 按新度量反推 cols/rows 自动 Resize（reflow）并发 Resized（PTY 窗口变更联动）。</summary>
    public void SetFont(FontFamily family, double size)
    {
        _font = family;
        _baseFontSize = size;
        ApplyEffectiveFontSize(Math.Clamp(_baseFontSize + _zoomDelta, MinZoomFontSize, MaxZoomFontSize));
    }

    /// <summary>按相对步进调整当前终端字号（Ctrl+滚轮缩放，范围 9–28 DIP，不影响其他界面字号）。</summary>
    public void AdjustFontZoom(double delta)
    {
        var next = Math.Clamp(_fontSize + delta, MinZoomFontSize, MaxZoomFontSize);
        if (Math.Abs(next - _fontSize) < 0.1) return;
        _zoomDelta = next - _baseFontSize;
        ApplyEffectiveFontSize(next);
        FontSizeChanged?.Invoke(_fontSize);
    }

    /// <summary>重置当前终端局部缩放（Ctrl+0）。</summary>
    public void ResetFontZoom()
    {
        if (Math.Abs(_zoomDelta) < 0.1) return;
        _zoomDelta = 0;
        ApplyEffectiveFontSize(Math.Clamp(_baseFontSize, MinZoomFontSize, MaxZoomFontSize));
        FontSizeChanged?.Invoke(_fontSize);
    }

    private void ApplyEffectiveFontSize(double effectiveSize)
    {
        _fontSize = effectiveSize;
        _typeface = new Typeface(_font, FontStyles.Normal, FontWeights.Normal, FontStretches.Normal);
        _typefaceBold = new Typeface(_font, FontStyles.Normal, FontWeights.Bold, FontStretches.Normal);
        _typefaceItalic = new Typeface(_font, FontStyles.Italic, FontWeights.Normal, FontStretches.Normal);
        _typefaceBoldItalic = new Typeface(_font, FontStyles.Italic, FontWeights.Bold, FontStretches.Normal);
        _metricsReady = false;
        _ftCache.Clear();              // FormattedText 与 Typeface 绑定，必须整清
        _themeVersion++;
        EnsureMetrics();
        if (_imeBox is not null)
        {
            _imeBox.FontFamily = _font;
            _imeBox.FontSize = _fontSize;
            _imeBox.Width = _cellW * 2;
            _imeBox.Height = _cellH;
        }
        if (RenderSize.Width >= 1 && RenderSize.Height >= 1)
        {
            _resizeTimer.Stop();
            _resizeTimer.Start();
        }
        RequestRedrawAll();
    }

    /// <summary>终端主题：Campbell 调色板（Windows Terminal 默认）+ 外观设置的实时底色/正文/ANSI白与亮白/光标/选区/弱化字色。
    /// 每实例新建——仅引擎默认色，对端 OSC 4/10/11/12/104 仍可运行时改写。</summary>
    private static ThemeOptions BuildTheme(Color bg, Color fg, Color muted, Color cursor, Color brightWhite) => new()
    {
        Background = Appearance.FormatRgb(bg),
        Foreground = Appearance.FormatRgb(fg),
        Cursor = Appearance.FormatRgb(cursor),
        Selection = Appearance.FormatRgb(ThemeSelection),
        Black = "#0C0C0C",
        Red = "#C50F1F",
        Green = "#13A10E",
        Yellow = "#C19C00",
        Blue = "#0037DA",
        Magenta = "#881798",
        Cyan = "#3A96DD",
        White = Appearance.FormatRgb(fg),
        BrightBlack = Appearance.FormatRgb(muted),
        BrightRed = "#E74856",
        BrightGreen = "#16C60C",
        BrightYellow = "#F9F1A5",
        BrightBlue = "#3B78FF",
        BrightMagenta = "#B4009E",
        BrightCyan = "#61D6D6",
        BrightWhite = Appearance.FormatRgb(brightWhite),
    };

    private uint _themeBgArgb;
    private uint _themeFgArgb;
    private uint _themeWhiteArgb;
    private uint _themeBrightWhiteArgb;
    private uint _themeMutedArgb;
    private uint _themeCursorArgb;

    private uint EffectiveDefaultBgArgb()
    {
        var rgb = _terminal.Colors.Background;
        return rgb == (int)(_themeBgArgb & 0x00FFFFFFu) ? _themeBgArgb : OpaqueArgb(rgb);
    }

    private uint EffectiveDefaultFgArgb()
    {
        var rgb = _terminal.Colors.Foreground;
        return rgb == (int)(_themeFgArgb & 0x00FFFFFFu) ? _themeFgArgb : OpaqueArgb(rgb);
    }

    private uint EffectiveCursorArgb()
    {
        var rgb = _terminal.Colors.Cursor;
        return rgb == (int)(_themeCursorArgb & 0x00FFFFFFu) ? _themeCursorArgb : OpaqueArgb(rgb);
    }

    /// <summary>0xAARRGGBB → 冻结画刷（缓存；准确区分纯黑 #FF000000 与任意透明度）。OSC 104/10/11 或外观调色时整缓存失效。</summary>
    private SolidColorBrush ResolveColor(uint argb)
    {
        if (_brushCache.TryGetValue(argb, out var cached)) return cached;
        var b = new SolidColorBrush(FromArgb(argb));
        b.Freeze();
        _brushCache[argb] = b;
        return b;
    }

    /// <summary>0xAARRGGBB → 冻结画笔（缓存，仅修饰线按需取用）。</summary>
    private Pen ResolvePen(uint argb)
    {
        if (_penCache.TryGetValue(argb, out var cached)) return cached;
        var p = new Pen(ResolveColor(argb), 1.0);
        p.Freeze();
        _penCache[argb] = p;
        return p;
    }

    /// <summary>单元格属性颜色 → 0xAARRGGBB。mode 0 = 256 色调色板索引（256=默认前景 / 257=默认背景标记），
    /// mode 1 = 真彩直出（实证：AttributeData.GetFgColorMode 返回 XTerm.Common.ColorMode 原值）。</summary>
    private uint ResolveAttrColor(int mode, int val, uint defaultArgb)
    {
        if (mode == 1) return OpaqueArgb(val);         // 24-bit RGB（含纯黑 0x000000 → 0xFF000000）
        if (val is 256 or 257) return defaultArgb;     // 默认色标记（完整保留 Alpha）
        return PaletteColor(val);                      // 0-255 调色板
    }

    /// <summary>256 色索引 → 0xAARRGGBB：0-15 取主题调色板（可被 OSC 改写，其中 7/15 联动终端正文、8 联动弱化字并保留 Alpha），
    /// 16-255 按 xterm 标准 6×6×6 立方体 + 灰阶公式。</summary>
    private uint PaletteColor(int index)
    {
        var colors = _terminal.Colors;
        if (index == 7)
        {
            var rgb = colors[7];
            return rgb == (int)(_themeWhiteArgb & 0x00FFFFFFu) ? _themeWhiteArgb : OpaqueArgb(rgb);
        }
        if (index == 8)
        {
            var rgb = colors[8];
            return rgb == (int)(_themeMutedArgb & 0x00FFFFFFu) ? _themeMutedArgb : OpaqueArgb(rgb);
        }
        if (index == 15)
        {
            var rgb = colors[15];
            return rgb == (int)(_themeBrightWhiteArgb & 0x00FFFFFFu) ? _themeBrightWhiteArgb : OpaqueArgb(rgb);
        }
        if (index is >= 0 and <= 15) return OpaqueArgb(colors[index]);
        if (index is >= 16 and <= 231)
        {
            var i = index - 16;
            Span<int> lv = stackalloc int[] { 0, 95, 135, 175, 215, 255 };
            return OpaqueArgb((lv[i / 36] << 16) | (lv[i / 6 % 6] << 8) | lv[i % 6]);
        }
        if (index is >= 232 and <= 255)
        {
            var g = 8 + (index - 232) * 10;
            return OpaqueArgb((g << 16) | (g << 8) | g);
        }
        return EffectiveDefaultFgArgb();
    }

    // ---------- 键盘输入 ----------

    protected override void OnPreviewKeyDown(KeyEventArgs e)
    {
        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        var mods = ToMods(Keyboard.Modifiers);

        // Shift+PgUp/PgDn：终端视口滚动（不发给应用）
        if (mods == XMods.Shift && key is Key.Prior or Key.Next)
        {
            e.Handled = true;
            ScrollViewportLines(key == Key.Prior ? -ScrollKeyLines : ScrollKeyLines);
            return;
        }

        // Ctrl+Shift+C/V/F 复制粘贴与滚回查找（终端标准键）；Ctrl+C 无选区时发 ^C，有选区时复制
        if (mods == (XMods.Control | XMods.Shift))
        {
            if (key == Key.C) { e.Handled = true; CopySelection(); return; }
            if (key == Key.V) { e.Handled = true; PasteFromClipboard(); return; }
            if (key == Key.F) { e.Handled = true; SearchRequested?.Invoke(); return; }
        }
        // 非备屏下支持 Ctrl+F 打开滚回搜索；备屏（vim/less/htop）放行 Ctrl+F 给 TUI 应用，保留 Ctrl+Shift+F 触发搜索
        if (key == Key.F && mods == XMods.Control && !_terminal.IsAlternateBufferActive)
        {
            e.Handled = true;
            SearchRequested?.Invoke();
            return;
        }
        // Ctrl+0 重置缩放；Ctrl+OemPlus/Minus 缩放字号
        if (mods == XMods.Control && key is Key.D0 or Key.NumPad0)
        {
            e.Handled = true;
            ResetFontZoom();
            return;
        }
        if (key == Key.C && mods == XMods.Control && _terminal.Selection.HasSelection
            && !string.IsNullOrEmpty(_terminal.Selection.GetSelectionText()))
        {
            e.Handled = true;
            CopySelection();
            return;
        }
        // Ctrl+V 粘贴（Windows 用户习惯；原 \x16 literal next 极少使用）
        if (key == Key.V && mods == XMods.Control)
        {
            e.Handled = true;
            PasteFromClipboard();
            return;
        }

        // 特殊键 → 引擎编码
        if (MapKey(key) is { } xk)
        {
            e.Handled = true;
            Emit(_terminal.GenerateKeyInput(xk, mods));
            return;
        }

        // Ctrl/Alt + 字符键：字符路径合成控制序列（Ctrl+C=\x03 等）；Shift 决定大小写
        if ((mods & (XMods.Control | XMods.Alt)) != 0)
        {
            var c = CharFromKey(key, (mods & XMods.Shift) != 0);
            if (c.HasValue)
            {
                e.Handled = true;
                Emit(_terminal.GenerateCharInput(c.Value, mods));
                return;
            }
        }
        // 其余留给 TextInput（可打印字符 / IME 提交）
    }

    // ---------- 隐藏输入框（IME 支持） ----------

    private readonly TextBox _imeBox;
    private bool _imeComposing;     // IME 组合中（预编辑未上屏，TextChanged 不转发）
    private bool _imeClearing;      // Flush 清空防重入
    private double _imeBoxX = -1, _imeBoxY = -1;
    private System.Windows.Interop.HwndSource? _hwndSource;
    private System.Windows.Interop.HwndSourceHook? _imeHook;  // AddHook 持弱引用，委托必须自持
    private Window? _hostWindow;

    private void AttachHostWindowEvents()
    {
        var w = Window.GetWindow(this);
        if (ReferenceEquals(w, _hostWindow)) return;
        DetachHostWindowEvents();
        _hostWindow = w;
        if (_hostWindow is not null)
        {
            _hostWindow.Activated += OnHostWindowActivationChanged;
            _hostWindow.Deactivated += OnHostWindowActivationChanged;
        }
    }

    private void DetachHostWindowEvents()
    {
        if (_hostWindow is not null)
        {
            _hostWindow.Activated -= OnHostWindowActivationChanged;
            _hostWindow.Deactivated -= OnHostWindowActivationChanged;
            _hostWindow = null;
        }
    }

    private void OnHostWindowActivationChanged(object? sender, EventArgs e)
    {
        if (_disposed) return;
        UpdateBlinkTimerState();
        RequestRedrawCursor();
    }

    private void UpdateBlinkTimerState()
    {
        var shouldBlink = !_disposed
            && IsLoaded
            && IsVisible
            && _imeBox is { IsKeyboardFocused: true }
            && (_hostWindow?.IsActive ?? true)
            && _terminal.CursorVisible;
        if (shouldBlink)
        {
            if (!_blink.IsEnabled)
            {
                _cursorOn = true;
                _blink.Start();
            }
        }
        else
        {
            if (_blink.IsEnabled)
                _blink.Stop();
            _cursorOn = true;
        }
    }

    private const int WM_IME_STARTCOMPOSITION = 0x010D;
    private const int WM_IME_ENDCOMPOSITION = 0x010E;

    /// <summary>宿主焦点语义不变：焦点转给隐藏输入框（键盘输入与 IME 都在它身上）。</summary>
    public new bool Focus() => _imeBox.Focus();

    private TextBox BuildImeBox()
    {
        var box = new TextBox
        {
            // 不吃 App 级隐式 TextBox 样式（圆角模板 + IsKeyboardFocusWithin 蓝色 1.5px 边框触发器——
            // 该触发器直接改模板 Border，局部 BorderThickness=0 拦不住，焦点态常驻显形成蓝框）
            Style = null,
            // Windows Terminal 式内联预编辑：背景/光标全透明（空框时完全不可见，不挡终端光标），
            // 组合期由 IME 在框文档里画预编辑文字（带下划线）——框体叠在游标格上即等于画在终端里
            Background = null,
            CaretBrush = Brushes.Transparent,
            // WPF 组合期用 SelectionBrush 画预编辑高亮（默认系统蓝，深色终端上成蓝块）——
            // 透明化，预编辑文字色（SelectionTextBrush）每帧跟终端前景（UpdateImeBoxPosition）
            SelectionBrush = Brushes.Transparent,
            SelectionTextBrush = Brushes.White,
            BorderThickness = new Thickness(0),
            Padding = new Thickness(0),
            Margin = new Thickness(0),
            FontFamily = _font,
            FontSize = _fontSize,
            HorizontalAlignment = HorizontalAlignment.Left,
            VerticalAlignment = VerticalAlignment.Top,
            IsHitTestVisible = false,
            FocusVisualStyle = null,
            Width = _cellW * 2,
            Height = _cellH,
            RenderTransform = _imeTranslate,
        };
        // 直打字符：直发对端 + handled 阻断插入（框内永不存字）
        box.PreviewTextInput += (_, e) =>
        {
            if (string.IsNullOrEmpty(e.Text)) return;
            e.Handled = true;
            var mods = ToMods(Keyboard.Modifiers);
            foreach (var ch in e.Text)
                Emit(_terminal.GenerateCharInput(ch, mods));
        };
        // 组合状态跟踪（handledEventsToo：TextBox 内部会先标 handled）；起止仅刷新光标层——
        // 组合期隐藏终端自己的光标（预编辑串顶替其位置，Windows Terminal 同款观感）
        box.AddHandler(TextCompositionManager.PreviewTextInputStartEvent,
            (TextCompositionEventHandler)((_, _) => { _imeComposing = true; RequestRedrawCursor(); }), true);
        box.AddHandler(TextCompositionManager.PreviewTextInputUpdateEvent,
            (TextCompositionEventHandler)((_, _) => _imeComposing = true), true);
        // 关键时序：微信输入法上屏时最终文字先进框（TextChanged 时 composing 仍 true），
        // Final 事件晚几毫秒才到——复位后必须补冲刷（见 ScheduleImeFlush）
        box.AddHandler(TextCompositionManager.PreviewTextInputEvent,
            (TextCompositionEventHandler)((_, _) => { _imeComposing = false; ScheduleImeFlush(); RequestRedrawCursor(); }), true);
        // IME 上屏（及任何漏网插入）：转发对端后清空
        box.TextChanged += (_, _) => FlushImeBoxText();
        box.GotKeyboardFocus += (_, _) => { UpdateBlinkTimerState(); RequestRedrawCursor(); };
        box.LostKeyboardFocus += (_, _) => { UpdateBlinkTimerState(); RequestRedrawCursor(); };
        return box;
    }

    /// <summary>上屏文字转发对端并清空。预编辑阶段（_imeComposing）不转发——
    /// 那是未上屏的拼音，提交后 TextChanged / ENDCOMPOSITION 再来。</summary>
    /// <summary>组合结束（Final / WM_IME_ENDCOMPOSITION）后的补冲刷。Background 优先级推迟：
    /// 上屏时 TSF 写入文档与结束事件的时序不定（实测微信输入法 TextChanged 先于 Final），
    /// 推迟到输入队列排空后冲刷——TextChanged 先行则框内已是最终文字，Final 先行则等写入落定，
    /// 两种时序都取到上屏文字且不会误发预编辑串（冲刷与 TextChanged 路径幂等，先到先发）。</summary>
    private void ScheduleImeFlush() =>
        Dispatcher.BeginInvoke(DispatcherPriority.Background, (Action)(() => FlushImeBoxText()));

    private void FlushImeBoxText()
    {
        if (_imeClearing || _imeComposing) return;
        var t = _imeBox.Text;
        if (t.Length == 0) return;
        _imeClearing = true;
        _imeBox.Clear();
        _imeClearing = false;
        foreach (var ch in t)
            Emit(_terminal.GenerateCharInput(ch, XMods.None));
        RequestRedrawCursor();
    }

    /// <summary>隐藏框叠到游标格上（OnRender 末尾调用）：候选框锚的是框内光标，
    /// 框在哪候选框就在哪；宽取到右缘——预编辑串内联显示在光标行（Windows Terminal 式）。
    /// 前景色随终端主题（OSC 10 运行时可改），空框无字无光标完全不可见。
    /// **组合期冻结锚点**：TUI 应用（Claude Code 等）高频重绘会让引擎光标抖动，框跟着挪的话
    /// 输入法会弃用内联组合、改画自己的蓝色悬浮面板（实测 Claude Code 复现、纯 PS 不现）——
    /// 组合开始时框已在游标处，冻结到组合结束。</summary>
    private void UpdateImeBoxPosition()
    {
        if (_imeComposing || _imeBox is null) return;
        var buf = _terminal.Buffer;
        var row = Math.Clamp(buf.YBase + buf.Y - buf.ViewportY, 0, Math.Max(0, _terminal.Rows - 1));
        var col = Math.Clamp(buf.X, 0, Math.Max(0, _terminal.Cols - 1));
        var x = PadH + col * _cellW;
        var y = PadV + row * _cellH;
        if (Math.Abs(x - _imeBoxX) > 0.1 || Math.Abs(y - _imeBoxY) > 0.1)
        {
            _imeBoxX = x;
            _imeBoxY = y;
            _imeTranslate.X = x;
            _imeTranslate.Y = y;
        }
        var w = Math.Max(_cellW * 2, RenderSize.Width - x);
        if (Math.Abs(_imeBox.Width - w) > 0.5) _imeBox.Width = w;
        if (Math.Abs(_imeBox.Height - _cellH) > 0.5) _imeBox.Height = _cellH;
        var fgBrush = ResolveColor(EffectiveDefaultFgArgb());
        if (!ReferenceEquals(_imeBox.Foreground, fgBrush))
            _imeBox.Foreground = fgBrush;
        if (!ReferenceEquals(_imeBox.SelectionTextBrush, fgBrush))
            _imeBox.SelectionTextBrush = fgBrush;
    }

    private void AttachImeHook()
    {
        if (_hwndSource is not null) return;
        if (PresentationSource.FromVisual(this) is not System.Windows.Interop.HwndSource src) return;
        _imeHook ??= ImeWndProc;
        src.AddHook(_imeHook);
        _hwndSource = src;
    }

    private void DetachImeHook()
    {
        if (_hwndSource is not null && _imeHook is not null)
            _hwndSource.RemoveHook(_imeHook);
        _hwndSource = null;
    }

    /// <summary>组合起止的兜底通道（组合事件若被 TextBox 内部吞掉也能复位 _imeComposing；
    /// WPF 官方 ImmComposition 证明 TextBox 输入会话下这些消息会投递到 HWND）。
    /// 消息按 HWND 投递、多标签共享 HWND，只响应本框握焦点的。</summary>
    private IntPtr ImeWndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (!_imeBox.IsKeyboardFocused) return IntPtr.Zero;
        if (msg == WM_IME_STARTCOMPOSITION) { _imeComposing = true; RequestRedrawCursor(); }
        else if (msg == WM_IME_ENDCOMPOSITION) { _imeComposing = false; ScheduleImeFlush(); RequestRedrawCursor(); }
        return IntPtr.Zero;
    }

    private void Emit(string seq)
    {
        if (string.IsNullOrEmpty(seq)) return;
        InputEmitted?.Invoke(ActiveTextEncoding.GetBytes(seq));
    }

    private static XMods ToMods(ModifierKeys m)
    {
        var r = XMods.None;
        if (m.HasFlag(ModifierKeys.Shift)) r |= XMods.Shift;
        if (m.HasFlag(ModifierKeys.Control)) r |= XMods.Control;
        if (m.HasFlag(ModifierKeys.Alt)) r |= XMods.Alt;
        return r;
    }

    /// <summary>WPF 键 → 引擎特殊键；null = 非特殊键（数字小键盘 NumLock 开时走 TextInput 数字）。</summary>
    private static XKey? MapKey(Key key) => key switch
    {
        Key.Enter or Key.Return => XKey.Enter,
        Key.Tab => XKey.Tab,
        Key.Back => XKey.Backspace,
        Key.Escape => XKey.Escape,
        Key.Up => XKey.UpArrow,
        Key.Down => XKey.DownArrow,
        Key.Left => XKey.LeftArrow,
        Key.Right => XKey.RightArrow,
        Key.Home => XKey.Home,
        Key.End => XKey.End,
        Key.Prior => XKey.PageUp,
        Key.Next => XKey.PageDown,
        Key.Insert => XKey.Insert,
        Key.Delete => XKey.Delete,
        Key.F1 => XKey.F1,
        Key.F2 => XKey.F2,
        Key.F3 => XKey.F3,
        Key.F4 => XKey.F4,
        Key.F5 => XKey.F5,
        Key.F6 => XKey.F6,
        Key.F7 => XKey.F7,
        Key.F8 => XKey.F8,
        Key.F9 => XKey.F9,
        Key.F10 => XKey.F10,
        Key.F11 => XKey.F11,
        Key.F12 => XKey.F12,
        Key.Decimal when !IsNumLockOn() => XKey.KeypadDecimal,
        Key.Add when !IsNumLockOn() => XKey.KeypadAdd,
        Key.Subtract when !IsNumLockOn() => XKey.KeypadSubtract,
        Key.Multiply when !IsNumLockOn() => XKey.KeypadMultiply,
        Key.Divide when !IsNumLockOn() => XKey.KeypadDivide,
        Key.NumPad0 when !IsNumLockOn() => XKey.Keypad0,
        Key.NumPad1 when !IsNumLockOn() => XKey.Keypad1,
        Key.NumPad2 when !IsNumLockOn() => XKey.Keypad2,
        Key.NumPad3 when !IsNumLockOn() => XKey.Keypad3,
        Key.NumPad4 when !IsNumLockOn() => XKey.Keypad4,
        Key.NumPad5 when !IsNumLockOn() => XKey.Keypad5,
        Key.NumPad6 when !IsNumLockOn() => XKey.Keypad6,
        Key.NumPad7 when !IsNumLockOn() => XKey.Keypad7,
        Key.NumPad8 when !IsNumLockOn() => XKey.Keypad8,
        Key.NumPad9 when !IsNumLockOn() => XKey.Keypad9,
        _ => null,
    };

    private static bool IsNumLockOn()
        => Keyboard.IsKeyToggled(Key.NumLock);

    private static char? CharFromKey(Key key, bool shift)
        => key switch
        {
            >= Key.A and <= Key.Z => (char)((shift ? 'A' : 'a') + (key - Key.A)),
            >= Key.D0 and <= Key.D9 => (char)('0' + (key - Key.D0)),
            Key.Space => ' ',
            Key.OemMinus => shift ? '_' : '-',
            Key.OemOpenBrackets => shift ? '{' : '[',
            Key.OemCloseBrackets => shift ? '}' : ']',
            Key.OemSemicolon => shift ? ':' : ';',
            Key.OemQuotes => shift ? '"' : '\'',
            Key.OemComma => shift ? '<' : ',',
            Key.OemPeriod => shift ? '>' : '.',
            Key.OemQuestion => shift ? '?' : '/',
            Key.OemPipe => shift ? '|' : '\\',
            Key.OemTilde => shift ? '~' : '`',
            Key.OemPlus => shift ? '+' : '=',
            _ => null,
        };

    // ---------- 鼠标 ----------

    private Point? _selAnchor;
    private XTerm.Selection.SelectionMode _selMode = XTerm.Selection.SelectionMode.Normal;
    private bool _forceSelecting;     // Shift 强制选择中（绕过应用鼠标跟踪）
    private bool _mouseDownForwarded; // 左键按下已作为鼠标事件转发（跟踪模式下抬起也要转发）
    private Point _lastDragPos;

    private (int col, int row) CellFromPoint(Point p)
    {
        var col = (int)((p.X - PadH) / _cellW);
        var row = (int)((p.Y - PadV) / _cellH);
        return (Math.Clamp(col, 0, _terminal.Cols - 1), Math.Clamp(row, 0, _terminal.Rows - 1));
    }

    private static XTerm.Selection.SelectionMode ModeFromClickCount(int clickCount) => clickCount switch
    {
        2 => XTerm.Selection.SelectionMode.Word,
        >= 3 => XTerm.Selection.SelectionMode.Line,
        _ => XTerm.Selection.SelectionMode.Normal,
    };

    private void BeginSelectionAt(Point pos, int clickCount, bool force)
    {
        var (col, row) = CellFromPoint(pos);
        _forceSelecting = force;
        _mouseDownForwarded = false;
        _selMode = ModeFromClickCount(clickCount);
        _selAnchor = new Point(col, row);
        _lastDragPos = pos;
        Mouse.Capture(this);
        _terminal.Selection.StartSelection(col, row, _selMode);
        RequestRedrawOverlay();
    }

    private void UpdateDragAutoScroll(Point pos)
    {
        _lastDragPos = pos;
        if (_terminal.IsAlternateBufferActive)
        {
            _dragScrollTimer.Stop();
            return;
        }
        var outside = pos.Y < PadV || pos.Y > Math.Max(PadV, RenderSize.Height - PadV);
        if (outside)
        {
            if (!_dragScrollTimer.IsEnabled)
                _dragScrollTimer.Start();
        }
        else if (_dragScrollTimer.IsEnabled)
        {
            _dragScrollTimer.Stop();
        }
    }

    private void OnDragScrollTick()
    {
        if (_selAnchor is null || Mouse.LeftButton != MouseButtonState.Pressed || _terminal.IsAlternateBufferActive)
        {
            _dragScrollTimer.Stop();
            return;
        }
        var topEdge = PadV;
        var botEdge = Math.Max(PadV, RenderSize.Height - PadV);
        int deltaLines = 0;
        if (_lastDragPos.Y < topEdge)
            deltaLines = -Math.Clamp((int)Math.Ceiling((topEdge - _lastDragPos.Y) / Math.Max(12.0, _cellH)), 1, 4);
        else if (_lastDragPos.Y > botEdge)
            deltaLines = Math.Clamp((int)Math.Ceiling((_lastDragPos.Y - botEdge) / Math.Max(12.0, _cellH)), 1, 4);

        if (deltaLines == 0)
        {
            _dragScrollTimer.Stop();
            return;
        }

        ScrollViewportLines(deltaLines);
        var (col, row) = CellFromPoint(_lastDragPos);
        _terminal.Selection.UpdateSelection(col, row);
        RequestRedrawOverlay();
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        Focus();
        var pos = e.GetPosition(this);
        var (col, row) = CellFromPoint(pos);
        var shift = Keyboard.Modifiers.HasFlag(ModifierKeys.Shift);

        // Shift + 左键：强制进入文字选择（支持单击/双击选词/三击选行，绕过应用鼠标跟踪）
        if (shift)
        {
            BeginSelectionAt(pos, e.ClickCount, force: true);
            e.Handled = true;
            return;
        }

        // 应用开启鼠标跟踪：左键按下作为鼠标事件转发
        if (_terminal.MouseTrackingMode != XTerm.Input.MouseTrackingMode.None)
        {
            _mouseDownForwarded = true;
            Emit(_terminal.GenerateMouseEvent(
                XMouseButton.Left, col, row, XMouseEventType.Down, ToMods(Keyboard.Modifiers)));
            e.Handled = true;
            return;
        }

        // 普通选择：单击字符 / 双击选词 / 三击选行
        BeginSelectionAt(pos, e.ClickCount, force: false);
        e.Handled = true;
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        var pos = e.GetPosition(this);
        var (col, row) = CellFromPoint(pos);

        // 强制选择中：始终更新选区并支持边缘自动滚屏（仅重绘覆盖层，正文零重绘）
        if (_forceSelecting && _selAnchor.HasValue && e.LeftButton == MouseButtonState.Pressed)
        {
            UpdateDragAutoScroll(pos);
            _terminal.Selection.UpdateSelection(col, row);
            RequestRedrawOverlay();
            e.Handled = true;
            return;
        }

        // 鼠标跟踪模式 + 左键拖动：作为 Drag 事件转发
        if (_mouseDownForwarded && e.LeftButton == MouseButtonState.Pressed
            && _terminal.MouseTrackingMode != XTerm.Input.MouseTrackingMode.None)
        {
            if (_terminal.MouseTrackingMode == XTerm.Input.MouseTrackingMode.AnyEvent
                || _terminal.MouseTrackingMode == XTerm.Input.MouseTrackingMode.ButtonEvent)
            {
                Emit(_terminal.GenerateMouseEvent(
                    XMouseButton.Left, col, row, XMouseEventType.Drag, ToMods(Keyboard.Modifiers)));
            }
            e.Handled = true;
            return;
        }

        // 普通选区拖动（含边缘自动滚屏）
        if (_selAnchor is null || e.LeftButton != MouseButtonState.Pressed) return;
        UpdateDragAutoScroll(pos);
        _terminal.Selection.UpdateSelection(col, row);
        RequestRedrawOverlay();
        e.Handled = true;
    }

    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
    {
        var (col, row) = CellFromPoint(e.GetPosition(this));

        // 鼠标跟踪模式抬起：转发 Up 事件
        if (_mouseDownForwarded)
        {
            _mouseDownForwarded = false;
            if (_terminal.MouseTrackingMode != XTerm.Input.MouseTrackingMode.None)
            {
                Emit(_terminal.GenerateMouseEvent(
                    XMouseButton.Left, col, row, XMouseEventType.Up, ToMods(Keyboard.Modifiers)));
            }
            e.Handled = true;
            return;
        }

        if (_selAnchor is null) { e.Handled = true; return; }
        var anchor = _selAnchor.Value;
        var mode = _selMode;
        _dragScrollTimer.Stop();
        _selAnchor = null;
        _forceSelecting = false;
        _selMode = XTerm.Selection.SelectionMode.Normal;
        if (ReferenceEquals(Mouse.Captured, this))
            Mouse.Capture(null);
        _terminal.Selection.EndSelection();
        // 普通单击（未拖动）留下的是零宽选区，清空以还原 Ctrl+C 发 ^C 惯例；
        // 双击选词 / 三击选行必须保留选区！
        if (mode == XTerm.Selection.SelectionMode.Normal && col == (int)anchor.X && row == (int)anchor.Y)
            _terminal.Selection.ClearSelection();
        RequestRedrawOverlay();
        e.Handled = true;
    }

    protected override void OnLostMouseCapture(MouseEventArgs e)
    {
        base.OnLostMouseCapture(e);
        _dragScrollTimer.Stop();
        if (_selAnchor is not null)
        {
            _selAnchor = null;
            _forceSelecting = false;
            _selMode = XTerm.Selection.SelectionMode.Normal;
            _terminal.Selection.EndSelection();
            RequestRedrawOverlay();
        }
    }

    protected override void OnMouseRightButtonDown(MouseButtonEventArgs e)
    {
        Focus();
        var shift = Keyboard.Modifiers.HasFlag(ModifierKeys.Shift);

        // Shift + 右键：强制弹上下文菜单（绕过鼠标跟踪）
        // 无 Shift 且应用开鼠标跟踪：右键转发给应用
        if (!shift && _terminal.MouseTrackingMode != XTerm.Input.MouseTrackingMode.None)
        {
            var (col, row) = CellFromPoint(e.GetPosition(this));
            Emit(_terminal.GenerateMouseEvent(
                XMouseButton.Right, col, row, XMouseEventType.Down, ToMods(Keyboard.Modifiers)));
            e.Handled = true;
            return;
        }

        // 普通 / Shift 强制：上下文菜单由 WPF 原生弹出（ContextMenu 已在构造函数绑定）
        // 不设 e.Handled = true，让 WPF 继续冒泡触发 ContextMenuOpening
        base.OnMouseRightButtonDown(e);
    }

    protected override void OnMouseRightButtonUp(MouseButtonEventArgs e)
    {
        if (_terminal.MouseTrackingMode != XTerm.Input.MouseTrackingMode.None
            && !Keyboard.Modifiers.HasFlag(ModifierKeys.Shift))
        {
            var (col, row) = CellFromPoint(e.GetPosition(this));
            Emit(_terminal.GenerateMouseEvent(
                XMouseButton.Right, col, row, XMouseEventType.Up, ToMods(Keyboard.Modifiers)));
            e.Handled = true;
            return;
        }
        base.OnMouseRightButtonUp(e);
    }

    protected override void OnMouseWheel(MouseWheelEventArgs e)
    {
        e.Handled = true;
        var (col, row) = CellFromPoint(e.GetPosition(this));
        var ctrl = Keyboard.Modifiers.HasFlag(ModifierKeys.Control);
        var shift = Keyboard.Modifiers.HasFlag(ModifierKeys.Shift);
        var linesPerWheel = 3;  // 每滚轮格（Delta=120）模拟 3 行，对齐 Windows Terminal 默认
        var steps = Math.Abs(e.Delta) / 120;
        if (steps < 1) steps = 1;
        var up = e.Delta > 0;

        // Ctrl + 滚轮：平滑缩放终端字号（9–28 DIP，Ctrl+0 还原）
        if (ctrl && !shift)
        {
            AdjustFontZoom(up ? steps : -steps);
            return;
        }

        // Shift + 滚轮：始终由终端自己处理（绕过鼠标跟踪）
        //   - 非备屏：滚回滚缓冲区（滚轮版 Shift+PgUp/PgDn，速度与普通滚回一致）
        //   - 备屏：模拟 PageUp/PageDown 发给应用（整页翻动，适合看大段内容）
        if (shift)
        {
            if (_terminal.IsAlternateBufferActive)
            {
                var key = up ? XKey.PageUp : XKey.PageDown;
                for (var i = 0; i < steps; i++)
                    Emit(_terminal.GenerateKeyInput(key, XMods.None));
            }
            else
            {
                ScrollViewportLines(up ? -ScrollWheelLines * steps : ScrollWheelLines * steps);
            }
            return;
        }

        // 应用开启鼠标跟踪（vim/htop 等）：滚轮作为鼠标事件转发
        if (_terminal.MouseTrackingMode != XTerm.Input.MouseTrackingMode.None)
        {
            var ev = up ? XMouseEventType.WheelUp : XMouseEventType.WheelDown;
            var btn = up ? XMouseButton.WheelUp : XMouseButton.WheelDown;
            // 滚轮多分格：每格发一次
            for (var i = 0; i < steps; i++)
                Emit(_terminal.GenerateMouseEvent(btn, col, row, ev, ToMods(Keyboard.Modifiers)));
            return;
        }

        // 备屏 + 无鼠标跟踪（less/man/vim 鼠标关 等）：模拟 Up/Down 按键
        if (_terminal.IsAlternateBufferActive)
        {
            var key = up ? XKey.UpArrow : XKey.DownArrow;
            var n = linesPerWheel * steps;
            for (var i = 0; i < n; i++)
                Emit(_terminal.GenerateKeyInput(key, XMods.None));
            return;
        }

        // 普通缓冲区：滚回滚
        ScrollViewportLines(up ? -ScrollWheelLines * steps : ScrollWheelLines * steps);
    }

    // ---------- 滚动 / 公共操作 ----------

    private void ScrollViewportLines(int lines)
    {
        _scrolledEventFired = false;
        var prevY = _terminal.Buffer.ViewportY;
        _terminal.ScrollLines(lines);
        if (!_scrolledEventFired && _terminal.Buffer.ViewportY != prevY)
        {
            RequestRedrawAll();
            ViewportChanged?.Invoke();
        }
    }

    /// <summary>滚动到指定视口顶部行（滚动条驱动；引擎在底部时新输出自动跟随，滚上去则冻结查看）。</summary>
    public void ScrollViewport(int topLine)
    {
        var target = Math.Clamp(topLine, 0, MaxViewportY);
        if (_terminal.Buffer.ViewportY == target) return;
        _terminal.Buffer.ViewportY = target;
        RequestRedrawAll();
        ViewportChanged?.Invoke();
    }

    public void ScrollToBottom() => ScrollViewportLines(int.MaxValue / 4); // ScrollLines 钳制到底

    public void CopySelection()
    {
        var text = _terminal.Selection.GetSelectionText();
        if (!string.IsNullOrEmpty(text))
        {
            for (var attempt = 0; attempt < 3; attempt++)
            {
                try
                {
                    Clipboard.SetText(text);
                    break;
                }
                catch (Exception) when (attempt < 2)
                {
                    System.Threading.Thread.Sleep(20);
                }
                catch (Exception ex)
                {
                    AppLog.Warn("终端复制写入剪贴板失败（剪贴板被其他进程占用）", ex);
                }
            }
        }
        // 复制后清除选区（Windows Terminal / xterm.js 惯例）：引擎不会因新输出自动清选区，
        // 留着会让后续 Ctrl+C 永远进复制分支、再也发不出 ^C（实测 GetSelectionText 对零宽
        // 选区也返回非空字符，光靠"空文本"判断挡不住）
        _terminal.Selection.ClearSelection();
        RequestRedrawOverlay();
    }

    public void PasteFromClipboard()
    {
        string text;
        try
        {
            if (!Clipboard.ContainsText()) return;
            text = Clipboard.GetText();
        }
        catch
        {
            // 剪贴板被其他进程短暂占用时静默忽略
            return;
        }
        if (string.IsNullOrEmpty(text)) return;

        // 多行 / 含换行符粘贴安全确认：防止误贴多行脚本立即执行危险命令
        if (text.Contains('\n') || text.Contains('\r'))
        {
            var approved = ConfirmMultiLinePaste is not null
                ? ConfirmMultiLinePaste(text)
                : ShowDefaultMultiLinePasteConfirm(text);
            if (!approved) return;
        }

        _terminal.Paste(text); // 括号粘贴模式由引擎处理，经 DataReceived → InputEmitted 发后端
    }

    private bool ShowDefaultMultiLinePasteConfirm(string text)
    {
        var normalized = text.Replace("\r\n", "\n").Replace('\r', '\n');
        var lines = normalized.Split('\n');
        var lineCount = lines.Length;
        var previewLines = new List<string>(6);
        for (var i = 0; i < Math.Min(6, lines.Length); i++)
        {
            var l = lines[i];
            if (l.Length > 72) l = l[..72] + "…";
            previewLines.Add(l);
        }
        var preview = string.Join("\n", previewLines);
        if (lines.Length > 6)
            preview += $"\n…（其余 {lines.Length - 6} 行已省略）";

        var msg = $"剪贴板包含换行符（共 {lineCount} 行），粘贴到终端可能会立即执行命令。\n\n{preview}\n\n确定继续粘贴？";
        var owner = Window.GetWindow(this);
        var res = owner is not null
            ? MessageBox.Show(owner, msg, "确认多行粘贴", MessageBoxButton.OKCancel, MessageBoxImage.Warning, MessageBoxResult.Cancel)
            : MessageBox.Show(msg, "确认多行粘贴", MessageBoxButton.OKCancel, MessageBoxImage.Warning, MessageBoxResult.Cancel);
        return res == MessageBoxResult.OK;
    }

    // ---------- 滚回搜索（Ctrl+F / Ctrl+Shift+F） ----------

    /// <summary>在全部滚回缓冲区中搜索关键词，支持大小写开关与宽字符列精准对齐，返回匹配总数。</summary>
    public int Search(string query, bool caseSensitive = false)
    {
        _searchQuery = query ?? "";
        _searchCaseSensitive = caseSensitive;
        _searchMatches.Clear();
        _currentSearchMatchIndex = -1;

        if (string.IsNullOrEmpty(_searchQuery))
        {
            RequestRedrawOverlay();
            return 0;
        }

        var comparison = caseSensitive ? StringComparison.Ordinal : StringComparison.OrdinalIgnoreCase;
        var querySpan = _searchQuery.AsSpan();
        var buf = _terminal.Buffer;
        var initCap = Math.Max(256, _terminal.Cols * 2);
        var charBuf = ArrayPool<char>.Shared.Rent(initCap);
        var charStartCols = ArrayPool<int>.Shared.Rent(initCap);
        var charEndCols = ArrayPool<int>.Shared.Rent(initCap);

        try
        {
            for (var lineIdx = 0; lineIdx < buf.Length; lineIdx++)
            {
                var line = buf.Lines[lineIdx];
                if (line is null) continue;

                var len = 0;
                var limit = Math.Min(line.Length, _terminal.Cols);
                for (var c = 0; c < limit; c++)
                {
                    var cell = line[c];
                    if (cell.Width == 0) continue;
                    var cw = Math.Max(1, cell.Width);

                    if (len + 4 >= charBuf.Length)
                    {
                        var nextSize = charBuf.Length * 2;
                        var nextChars = ArrayPool<char>.Shared.Rent(nextSize);
                        var nextStarts = ArrayPool<int>.Shared.Rent(nextSize);
                        var nextEnds = ArrayPool<int>.Shared.Rent(nextSize);
                        Array.Copy(charBuf, nextChars, len);
                        Array.Copy(charStartCols, nextStarts, len);
                        Array.Copy(charEndCols, nextEnds, len);
                        ArrayPool<char>.Shared.Return(charBuf);
                        ArrayPool<int>.Shared.Return(charStartCols);
                        ArrayPool<int>.Shared.Return(charEndCols);
                        charBuf = nextChars;
                        charStartCols = nextStarts;
                        charEndCols = nextEnds;
                    }

                    if (cell.IsEmpty() || cell.IsSpace() || (cell.ClusterId == 0 && cell.CodePoint <= 32))
                    {
                        charBuf[len] = ' ';
                        charStartCols[len] = c;
                        charEndCols[len] = c + cw;
                        len++;
                    }
                    else if (cell.ClusterId == 0 && cell.CodePoint is > 32 and < 0x10000)
                    {
                        // BMP 单码点字符（含全部常用中文与西文）直转 UTF-16 char，彻底零字符串分配
                        charBuf[len] = (char)cell.CodePoint;
                        charStartCols[len] = c;
                        charEndCols[len] = c + cw;
                        len++;
                    }
                    else
                    {
                        var content = string.IsNullOrEmpty(cell.Content) ? " " : cell.Content;
                        for (var k = 0; k < content.Length; k++)
                        {
                            charBuf[len] = content[k];
                            charStartCols[len] = c;
                            charEndCols[len] = c + cw;
                            len++;
                        }
                    }
                }

                // 原地去除尾随空白，零 Substring / ToString 分配
                while (len > 0 && char.IsWhiteSpace(charBuf[len - 1]))
                    len--;
                if (len < querySpan.Length) continue;

                var rawSpan = charBuf.AsSpan(0, len);
                var pos = 0;
                while (pos <= len - querySpan.Length)
                {
                    var rel = rawSpan[pos..].IndexOf(querySpan, comparison);
                    if (rel < 0) break;
                    var found = pos + rel;
                    var endChar = Math.Min(found + querySpan.Length - 1, len - 1);
                    _searchMatches.Add(new TerminalSearchMatch(lineIdx, charStartCols[found], charEndCols[endChar]));
                    pos = found + Math.Max(1, querySpan.Length);
                }
            }
        }
        finally
        {
            ArrayPool<char>.Shared.Return(charBuf);
            ArrayPool<int>.Shared.Return(charStartCols);
            ArrayPool<int>.Shared.Return(charEndCols);
        }

        if (_searchMatches.Count > 0)
        {
            var viewStart = buf.ViewportY;
            var viewEnd = viewStart + _terminal.Rows;
            var picked = -1;
            for (var i = _searchMatches.Count - 1; i >= 0; i--)
            {
                var ln = _searchMatches[i].BufferLine;
                if (ln >= viewStart && ln < viewEnd) { picked = i; break; }
            }
            if (picked < 0) picked = _searchMatches.Count - 1;
            _currentSearchMatchIndex = picked;
            ScrollMatchIntoView(_searchMatches[picked]);
        }
        else
        {
            RequestRedrawOverlay();
        }
        return _searchMatches.Count;
    }

    /// <summary>跳转到下一条 (+1) 或上一条 (-1) 搜索匹配，支持循环回绕。</summary>
    public (int currentIndex, int total) NavigateSearchMatch(int delta)
    {
        if (_searchMatches.Count == 0) return (-1, 0);
        if (_currentSearchMatchIndex < 0)
            _currentSearchMatchIndex = delta >= 0 ? 0 : _searchMatches.Count - 1;
        else
            _currentSearchMatchIndex = (_currentSearchMatchIndex + delta % _searchMatches.Count + _searchMatches.Count) % _searchMatches.Count;

        ScrollMatchIntoView(_searchMatches[_currentSearchMatchIndex]);
        return (_currentSearchMatchIndex, _searchMatches.Count);
    }

    /// <summary>清除全部搜索高亮。</summary>
    public void ClearSearch()
    {
        if (_searchMatches.Count == 0 && _searchQuery.Length == 0) return;
        _searchQuery = "";
        _searchMatches.Clear();
        _currentSearchMatchIndex = -1;
        RequestRedrawOverlay();
    }

    private void ScrollMatchIntoView(TerminalSearchMatch match)
    {
        var buf = _terminal.Buffer;
        if (match.BufferLine < buf.ViewportY || match.BufferLine >= buf.ViewportY + _terminal.Rows)
        {
            var targetTop = Math.Clamp(match.BufferLine - _terminal.Rows / 2, 0, MaxViewportY);
            _terminal.Buffer.ViewportY = targetTop;
            RequestRedrawAll();
            ViewportChanged?.Invoke();
        }
        else
        {
            RequestRedrawOverlay();
        }
    }

    public void SelectAll()
    {
        _terminal.Selection.SelectAll();
        RequestRedrawOverlay();
    }

    public void ClearScreen()
    {
        EvictAllRowCaches();
        _terminal.Write("\x1b[H\x1b[2J\x1b[3J"); // 光标归位 + 清屏 + 清滚回
        _terminal.Buffer.ClearScrollback();
        _isAltBufferCached = _terminal.IsAlternateBufferActive;
        RequestRedrawAll();
        ViewportChanged?.Invoke();
    }

    /// <summary>导出整个缓冲（含滚回）为多行文本——逐行 TranslateToString 右去空白，
    /// 行尾按实际内容保留（RTT 日志导出用）。</summary>
    public string ExportAllText()
    {
        var sb = new System.Text.StringBuilder();
        var buf = _terminal.Buffer;
        for (var i = 0; i < buf.Length; i++)
        {
            sb.AppendLine(buf.GetLine(i)?.TranslateToString(true, 0, buf.Cols) ?? string.Empty);
        }
        return sb.ToString();
    }

    private static LineIcon MakeMenuIcon(string resourceKey)
    {
        var icon = new LineIcon
        {
            Size = 14.5,
            StrokeThickness = 1.65,
        };
        icon.SetResourceReference(LineIcon.DataProperty, resourceKey);
        return icon;
    }

    private static bool HasClipboardTextSafe()
    {
        try { return Clipboard.ContainsText(); }
        catch { return true; }
    }

    private ContextMenu BuildContextMenu()
    {
        var menu = new ContextMenu();
        var copy = new MenuItem
        {
            Icon = MakeMenuIcon("IcoCopy"),
            Header = "复制",
            InputGestureText = "Ctrl+Shift+C",
        };
        copy.Click += (_, _) => CopySelection();

        var paste = new MenuItem
        {
            Icon = MakeMenuIcon("IcoPaste"),
            Header = "粘贴",
            InputGestureText = "Ctrl+V",
        };
        paste.Click += (_, _) => PasteFromClipboard();

        var selectAll = new MenuItem
        {
            Icon = MakeMenuIcon("IcoSelectAll"),
            Header = "全选",
        };
        selectAll.Click += (_, _) => SelectAll();

        var find = new MenuItem
        {
            Icon = MakeMenuIcon("IcoSearch"),
            Header = "查找",
            InputGestureText = "Ctrl+Shift+F",
        };
        find.Click += (_, _) => SearchRequested?.Invoke();

        var clear = new MenuItem
        {
            Icon = MakeMenuIcon("IcoEraser"),
            Header = "清屏",
        };
        clear.Click += (_, _) => ClearScreen();

        var bottom = new MenuItem
        {
            Icon = MakeMenuIcon("IcoFollow"),
            Header = "回到底部",
        };
        bottom.Click += (_, _) => ScrollToBottom();

        menu.Items.Add(copy);
        menu.Items.Add(paste);
        menu.Items.Add(selectAll);
        menu.Items.Add(new Separator());
        menu.Items.Add(find);
        menu.Items.Add(clear);
        menu.Items.Add(bottom);

        menu.Opened += (_, _) =>
        {
            copy.IsEnabled = _terminal.Selection.HasSelection
                && !string.IsNullOrEmpty(_terminal.Selection.GetSelectionText());
            paste.IsEnabled = HasClipboardTextSafe();
            bottom.IsEnabled = ViewportY < MaxViewportY;
        };
        return menu;
    }
}
