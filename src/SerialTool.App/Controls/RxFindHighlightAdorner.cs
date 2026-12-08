using System.ComponentModel;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Documents;
using System.Windows.Media;
using System.Windows.Threading;
using SerialTool.App.Services;

namespace SerialTool.App.Controls;

/// <summary>单个高亮片段在所属 <see cref="Paragraph"/> 内的纯文本字符偏移范围。</summary>
public readonly record struct RxAdornerCharSpan(int CharStart, int CharLength);

/// <summary>接收区单条逻辑查找命中项（支持智能 HEX 跨 <c>│</c> 分段映射为多个连续视觉片段）。</summary>
public sealed class RxFindMatchVisual
{
    public long LineId { get; }
    public Paragraph Paragraph { get; }
    public IReadOnlyList<RxAdornerCharSpan> Spans { get; }

    public RxFindMatchVisual(long lineId, Paragraph paragraph, IReadOnlyList<RxAdornerCharSpan> spans)
    {
        LineId = lineId;
        Paragraph = paragraph ?? throw new ArgumentNullException(nameof(paragraph));
        Spans = spans ?? throw new ArgumentNullException(nameof(spans));
    }
}

/// <summary>
/// 接收区 <c>Ctrl+F</c> 快速查找高亮覆盖层（纯 WPF <see cref="Adorner"/>，不修改 <see cref="FlowDocument"/> 内联树，
/// 物理隔离字下筛选 <c>Run.Background</c> 与字上暖色查找叠层）。
/// 具备 <c>PART_ScrollContentPresenter</c> 严苛裁剪、视口首尾 <see cref="TextPointer"/> 双向裁剪、
/// 单帧 400 矩形预算（始终为当前焦点命中预留额度并最后顶层绘制）及实时换肤重绘能力。
/// </summary>
public sealed class RxFindHighlightAdorner : Adorner
{
    private const int DefaultMaxRectsPerFrame = 400;
    private const int MaxMatchesExaminedPerFrame = 1200;
    private const int FallbackWindowHalfSize = 128;
    private const int MaxCurrentMatchRects = 64;
    private const int MaxVisualLinesPerSpan = 128;
    private const int MaxViewportQueryLinesPerSpan = 16;
    private const double OtherCornerRadius = 2.5;
    private const double CurrentCornerRadius = 3.0;
    private const double CurrentBorderThickness = 1.6;

    private static readonly SolidColorBrush FallbackFindMatchBgBrush = CreateFrozenBrush(Color.FromArgb(0x42, 0xF4, 0xB3, 0x17));
    private static readonly SolidColorBrush FallbackFindCurrentBgBrush = CreateFrozenBrush(Color.FromArgb(0x5A, 0xEE, 0x89, 0x00));
    private static readonly SolidColorBrush FallbackFindCurrentBorderBrush = CreateFrozenBrush(Color.FromRgb(0xC9, 0x69, 0x00));

    private readonly RichTextBox _rtb;
    private readonly ScrollChangedEventHandler _scrollChangedHandler;
    private readonly List<RunRange> _runTable = new(32);
    private readonly List<Rect> _currentRects = new(8);
    private readonly List<Rect> _spanRects = new(8);

    private IReadOnlyList<RxFindMatchVisual> _matches = Array.Empty<RxFindMatchVisual>();
    private int _currentIndex = -1;
    private bool _matchesAreOrdered;
    private bool _renderScheduled;
    private bool _detached;

    private ScrollViewer? _cachedScrollViewer;
    private ScrollContentPresenter? _cachedScrollContentPresenter;
    private Brush? _cachedBorderBrush;
    private Pen? _cachedBorderPen;

    private readonly record struct RunRange(int Start, int End, Run Run);

    public RxFindHighlightAdorner(RichTextBox adornedElement) : base(adornedElement)
    {
        _rtb = adornedElement ?? throw new ArgumentNullException(nameof(adornedElement));
        IsHitTestVisible = false;
        SnapsToDevicePixels = true;

        _scrollChangedHandler = OnScrollChanged;
        _rtb.AddHandler(ScrollViewer.ScrollChangedEvent, _scrollChangedHandler, handledEventsToo: true);
        _rtb.SizeChanged += OnSizeChanged;
        _rtb.IsVisibleChanged += OnIsVisibleChanged;
        _rtb.Loaded += OnLoaded;

        Appearance.Instance.BatchCommitted += OnAppearanceBatchCommitted;
        Appearance.Instance.PropertyChanged += OnAppearancePropertyChanged;
        PerformanceProfile.Instance.Changed += OnPerformanceProfileChanged;
    }

    /// <summary>替换当前查找命中集与焦点序号并调度合帧重绘。</summary>
    public void UpdateMatches(IReadOnlyList<RxFindMatchVisual> matches, int currentIndex)
        => UpdateMatches(matches, currentIndex, assumeOrdered: false);

    /// <summary>
    /// 替换当前查找命中集与焦点序号并调度合帧重绘。
    /// 调用方保证按文档段落递增序排列时传入 <paramref name="assumeOrdered"/> = <see langword="true"/>，
    /// 避免在流式追加场景下逐帧 O(N) 校验段落顺序。
    /// </summary>
    public void UpdateMatches(IReadOnlyList<RxFindMatchVisual> matches, int currentIndex, bool assumeOrdered)
    {
        if (_detached) return;
        _matches = matches ?? Array.Empty<RxFindMatchVisual>();
        _currentIndex = currentIndex >= 0 && currentIndex < _matches.Count ? currentIndex : -1;
        _matchesAreOrdered = _matches.Count <= 1
            || assumeOrdered
            || CheckParagraphOrdering(_matches, _rtb.Document);
        ScheduleRender();
    }

    /// <summary>仅切换当前焦点命中序号（避免重建命中列表）。</summary>
    public void SetCurrentIndex(int currentIndex)
    {
        if (_detached) return;
        var next = currentIndex >= 0 && currentIndex < _matches.Count ? currentIndex : -1;
        if (next == _currentIndex) return;
        _currentIndex = next;
        ScheduleRender();
    }

    /// <summary>清空全部查找高亮。</summary>
    public void Clear()
    {
        if (_detached) return;
        if (_matches.Count == 0 && _currentIndex == -1) return;
        _matches = Array.Empty<RxFindMatchVisual>();
        _currentIndex = -1;
        _matchesAreOrdered = false;
        ScheduleRender();
    }

    /// <summary>通过 <see cref="DispatcherPriority.Render"/> 合并同帧多次重绘请求，防高频滚动/调色闪烁。</summary>
    public void ScheduleRender()
    {
        if (_detached || _renderScheduled) return;
        var dispatcher = _rtb.Dispatcher;
        if (dispatcher.HasShutdownStarted) return;
        _renderScheduled = true;
        dispatcher.BeginInvoke(DispatcherPriority.Render, () =>
        {
            _renderScheduled = false;
            if (!_detached)
                InvalidateVisual();
        });
    }

    /// <summary>
    /// 查询指定命中在视口（<c>PART_ScrollContentPresenter</c> / <see cref="RichTextBox"/>）坐标系内的包围矩形，
    /// 供调用方平滑滚动至视口 ~40% 处。布局无效或目标已脱离文档时严格返回 <see langword="null"/>，绝不抛异常。
    /// </summary>
    public Rect? TryGetMatchViewportRect(RxFindMatchVisual match)
    {
        if (_detached || match is null || match.Spans.Count == 0)
            return null;

        var doc = _rtb.Document;
        if (doc is null || !ReferenceEquals(match.Paragraph.Parent, doc))
            return null;

        try
        {
            var clipRect = ResolveViewportClipRect();
            _runTable.Clear();
            var totalLen = BuildRunTable(match.Paragraph, _runTable);
            if (totalLen <= 0)
                return null;

            Rect union = Rect.Empty;
            for (var s = 0; s < match.Spans.Count; s++)
            {
                var span = match.Spans[s];
                if (!TryResolveSpanPointers(_runTable, totalLen, span, out var startPtr, out var endPtr))
                    continue;
                if (!startPtr.HasValidLayout || !endPtr.HasValidLayout)
                    return null;

                _spanRects.Clear();
                CollectSpanVisualRects(
                    startPtr,
                    endPtr,
                    visStartPtr: null,
                    visEndPtr: null,
                    clipRect: Rect.Empty,
                    clipToViewport: false,
                    maxRects: MaxViewportQueryLinesPerSpan,
                    maxLineWalk: MaxViewportQueryLinesPerSpan,
                    output: _spanRects);

                for (var r = 0; r < _spanRects.Count; r++)
                {
                    var rect = _spanRects[r];
                    if (rect.IsEmpty) continue;
                    union = union.IsEmpty ? rect : Rect.Union(union, rect);
                }
            }

            if (union.IsEmpty || !IsFiniteRect(union))
                return null;

            if (!clipRect.IsEmpty)
                union.Offset(-clipRect.Left, -clipRect.Top);

            return union.IsEmpty || !IsFiniteRect(union) ? null : union;
        }
        catch
        {
            return null;
        }
    }

    /// <summary>解除全部外观、滚动与尺寸事件订阅并清空状态（幂等）。</summary>
    public void Detach()
    {
        if (_detached) return;
        _detached = true;

        _rtb.RemoveHandler(ScrollViewer.ScrollChangedEvent, _scrollChangedHandler);
        _rtb.SizeChanged -= OnSizeChanged;
        _rtb.IsVisibleChanged -= OnIsVisibleChanged;
        _rtb.Loaded -= OnLoaded;

        Appearance.Instance.BatchCommitted -= OnAppearanceBatchCommitted;
        Appearance.Instance.PropertyChanged -= OnAppearancePropertyChanged;
        PerformanceProfile.Instance.Changed -= OnPerformanceProfileChanged;

        _matches = Array.Empty<RxFindMatchVisual>();
        _currentIndex = -1;
        _matchesAreOrdered = false;
        _runTable.Clear();
        _currentRects.Clear();
        _spanRects.Clear();
        _cachedScrollViewer = null;
        _cachedScrollContentPresenter = null;
        _cachedBorderBrush = null;
        _cachedBorderPen = null;

        InvalidateVisual();
    }

    private void OnScrollChanged(object sender, ScrollChangedEventArgs e)
    {
        if (_matches.Count > 0)
            ScheduleRender();
    }

    private void OnSizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (_matches.Count > 0)
            ScheduleRender();
    }

    private void OnIsVisibleChanged(object sender, DependencyPropertyChangedEventArgs e)
    {
        if (_rtb.IsVisible && _matches.Count > 0)
            ScheduleRender();
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        _cachedScrollViewer = null;
        _cachedScrollContentPresenter = null;
        if (_matches.Count > 0)
            ScheduleRender();
    }

    private void OnAppearanceBatchCommitted()
    {
        if (_matches.Count > 0)
            ScheduleRender();
    }

    private void OnPerformanceProfileChanged(object? sender, EventArgs e)
    {
        if (_matches.Count > 0)
            ScheduleRender();
    }

    private void OnAppearancePropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (Appearance.Instance.IsBatchUpdating)
            return;

        if (_matches.Count == 0)
            return;

        if (string.IsNullOrEmpty(e.PropertyName)
            || e.PropertyName is nameof(Appearance.MainBgHex)
            or nameof(Appearance.PanelHex)
            or nameof(Appearance.FillHex)
            or nameof(Appearance.TextHex)
            or nameof(Appearance.AccentHex)
            or nameof(Appearance.WarnHex)
            or nameof(Appearance.FilterMatchBgHex)
            or nameof(Appearance.FilterMatchRowBgHex)
            or nameof(Appearance.FindMatchBgHex)
            or nameof(Appearance.FindCurrentBgHex)
            or nameof(Appearance.FindCurrentBorderHex)
            or nameof(Appearance.ActivePresetName)
            or nameof(Appearance.UiFontSize)
            or nameof(Appearance.UiFontFamily))
        {
            ScheduleRender();
        }
    }

    protected override void OnRender(DrawingContext dc)
    {
        if (_detached || _matches.Count == 0 || !_rtb.IsVisible || _rtb.ActualWidth <= 0 || _rtb.ActualHeight <= 0)
            return;

        var doc = _rtb.Document;
        if (doc is null || doc.Blocks.Count == 0)
            return;

        var clipRect = ResolveViewportClipRect();
        if (clipRect.IsEmpty || clipRect.Width <= 0 || clipRect.Height <= 0)
            return;

        var otherBrush = _rtb.TryFindResource("FindMatchBgBrush") as Brush ?? FallbackFindMatchBgBrush;
        var currentBrush = _rtb.TryFindResource("FindCurrentBgBrush") as Brush ?? FallbackFindCurrentBgBrush;
        var borderBrush = _rtb.TryFindResource("FindCurrentBorderBrush") as Brush ?? FallbackFindCurrentBorderBrush;
        var borderPen = GetOrCreateBorderPen(borderBrush);

        TryResolveVisiblePointerRange(doc, clipRect, out var visStartPtr, out var visEndPtr);

        var maxRectsPerFrame = Math.Clamp(PerformanceProfile.Instance.AdornerMaxRects, 64, DefaultMaxRectsPerFrame);

        // 1. 优先收集当前焦点命中的可见矩形，确保在单帧矩形预算内永远预留当前焦点额度且最后置顶绘制
        _currentRects.Clear();
        Paragraph? cachedPara = null;
        var cachedParaLen = 0;

        var currentIdx = _currentIndex >= 0 && _currentIndex < _matches.Count ? _currentIndex : -1;
        if (currentIdx >= 0)
        {
            try
            {
                var curMatch = _matches[currentIdx];
                if (IsParagraphInVisibleRange(curMatch.Paragraph, doc, visStartPtr, visEndPtr))
                {
                    EnsureRunTableForParagraph(curMatch.Paragraph, ref cachedPara, ref cachedParaLen);
                    if (cachedParaLen > 0)
                    {
                        CollectMatchVisibleRects(
                            curMatch, _runTable, cachedParaLen, visStartPtr, visEndPtr, clipRect,
                            MaxCurrentMatchRects, _currentRects);
                    }
                }
            }
            catch
            {
                _currentRects.Clear();
            }
        }

        var otherBudget = Math.Max(0, maxRectsPerFrame - _currentRects.Count);
        var otherDrawn = 0;

        var clipGeo = new RectangleGeometry(clipRect);
        clipGeo.Freeze();
        dc.PushClip(clipGeo);
        try
        {
            // 2. 绘制非当前命中（视口首尾指针双向裁剪 + 有序二分快进 + 单帧剩余预算与考察数双封顶）
            if (otherBudget > 0)
            {
                var useOrderedFastPath = _matchesAreOrdered && visStartPtr is not null && visEndPtr is not null;
                var startIdx = 0;
                var endIdxExclusive = _matches.Count;
                if (useOrderedFastPath && _matches.Count > 32)
                {
                    var found = TryBinarySearchFirstVisible(_matches, doc, visStartPtr!, out var lo);
                    if (found)
                        startIdx = lo;
                    else
                        useOrderedFastPath = false;
                }
                else if (visStartPtr is null || visEndPtr is null)
                {
                    // 视口首尾指针暂不可用时严禁从 0 扫全量离屏命中：仅扫描焦点附近或尾部小窗口
                    if (currentIdx >= 0)
                    {
                        startIdx = Math.Max(0, currentIdx - FallbackWindowHalfSize);
                        endIdxExclusive = Math.Min(_matches.Count, currentIdx + FallbackWindowHalfSize);
                    }
                    else
                    {
                        startIdx = Math.Max(0, _matches.Count - FallbackWindowHalfSize * 2);
                    }
                }

                var examined = 0;
                for (var i = startIdx; i < endIdxExclusive && otherDrawn < otherBudget && examined < MaxMatchesExaminedPerFrame; i++)
                {
                    examined++;
                    if (i == currentIdx)
                        continue;

                    var match = _matches[i];
                    var para = match.Paragraph;
                    if (!ReferenceEquals(para.Parent, doc))
                        continue;

                    if (visStartPtr is not null && visEndPtr is not null)
                    {
                        if (para.ContentEnd.CompareTo(visStartPtr) < 0)
                            continue;
                        if (para.ContentStart.CompareTo(visEndPtr) > 0)
                        {
                            if (useOrderedFastPath)
                                break;
                            continue;
                        }
                    }

                    EnsureRunTableForParagraph(para, ref cachedPara, ref cachedParaLen);
                    if (cachedParaLen <= 0)
                        continue;

                    _spanRects.Clear();
                    var remaining = otherBudget - otherDrawn;
                    CollectMatchVisibleRects(
                        match, _runTable, cachedParaLen, visStartPtr, visEndPtr, clipRect,
                        remaining, _spanRects);

                    for (var r = 0; r < _spanRects.Count && otherDrawn < otherBudget; r++)
                    {
                        var rect = PadOtherRect(_spanRects[r]);
                        dc.DrawRoundedRectangle(otherBrush, null, rect, OtherCornerRadius, OtherCornerRadius);
                        otherDrawn++;
                    }
                }
            }

            // 3. 最后绘制当前焦点命中（确保永远位于所有普通命中之上，附带 1.6px 高对比圆角描边）
            for (var r = 0; r < _currentRects.Count; r++)
            {
                var rect = PadCurrentRect(_currentRects[r]);
                dc.DrawRoundedRectangle(currentBrush, borderPen, rect, CurrentCornerRadius, CurrentCornerRadius);
            }
        }
        catch
        {
            // 布局切换/文档并发修改瞬态防御：静默退出，待下一次布局/渲染帧补绘
        }
        finally
        {
            dc.Pop();
        }
    }

    private Pen GetOrCreateBorderPen(Brush borderBrush)
    {
        if (ReferenceEquals(borderBrush, _cachedBorderBrush) && _cachedBorderPen is not null)
            return _cachedBorderPen;

        _cachedBorderBrush = borderBrush;
        var pen = new Pen(borderBrush, CurrentBorderThickness)
        {
            LineJoin = PenLineJoin.Round,
        };
        if (borderBrush.IsFrozen && pen.CanFreeze)
            pen.Freeze();
        _cachedBorderPen = pen;
        return pen;
    }

    private void EnsureRunTableForParagraph(Paragraph para, ref Paragraph? cachedPara, ref int cachedParaLen)
    {
        if (ReferenceEquals(para, cachedPara))
            return;

        _runTable.Clear();
        cachedPara = para;
        cachedParaLen = BuildRunTable(para, _runTable);
    }

    private static int BuildRunTable(Paragraph para, List<RunRange> table)
    {
        var offset = 0;
        CollectInlines(para.Inlines, table, ref offset);
        return offset;
    }

    private static void CollectInlines(InlineCollection inlines, List<RunRange> table, ref int offset)
    {
        for (var inline = inlines.FirstInline; inline is not null; inline = inline.NextInline)
        {
            if (inline is Run run)
            {
                var text = run.Text;
                var len = text?.Length ?? 0;
                if (len > 0)
                {
                    table.Add(new RunRange(offset, offset + len, run));
                    offset += len;
                }
            }
            else if (inline is Span span)
            {
                CollectInlines(span.Inlines, table, ref offset);
            }
            else if (inline is LineBreak)
            {
                offset += 1;
            }
        }
    }

    private static bool TryResolveSpanPointers(
        List<RunRange> table,
        int totalLen,
        RxAdornerCharSpan span,
        out TextPointer startPtr,
        out TextPointer endPtr)
    {
        startPtr = null!;
        endPtr = null!;

        if (span.CharLength <= 0 || table.Count == 0)
            return false;

        var charStart = Math.Max(0, span.CharStart);
        var charEnd = Math.Min(totalLen, span.CharStart + span.CharLength);
        if (charStart >= charEnd)
            return false;

        var startRunIdx = FindRunIndexForStart(table, charStart);
        var endRunIdx = FindRunIndexForEnd(table, charEnd);
        if (startRunIdx < 0 || endRunIdx < 0)
            return false;

        var sr = table[startRunIdx];
        var er = table[endRunIdx];

        var localStart = charStart - sr.Start;
        var localEnd = charEnd - er.Start;

        var sPtr = localStart <= 0
            ? sr.Run.ContentStart.GetPositionAtOffset(0, LogicalDirection.Forward)
            : sr.Run.ContentStart.GetPositionAtOffset(localStart, LogicalDirection.Forward);

        var ePtr = localEnd >= (er.End - er.Start)
            ? er.Run.ContentEnd.GetPositionAtOffset(0, LogicalDirection.Backward)
            : er.Run.ContentStart.GetPositionAtOffset(localEnd, LogicalDirection.Backward);

        if (sPtr is null || ePtr is null)
            return false;

        startPtr = sPtr;
        endPtr = ePtr;
        return true;
    }

    /// <summary>二分查找包含起始偏移 <paramref name="charStart"/> 的 <see cref="Run"/>（区间 [Start, End)）。</summary>
    private static int FindRunIndexForStart(List<RunRange> table, int charStart)
    {
        int lo = 0, hi = table.Count - 1;
        while (lo <= hi)
        {
            var mid = lo + ((hi - lo) >> 1);
            var r = table[mid];
            if (charStart < r.Start)
                hi = mid - 1;
            else if (charStart >= r.End)
                lo = mid + 1;
            else
                return mid;
        }
        return -1;
    }

    /// <summary>二分查找包含结束偏移 <paramref name="charEnd"/> 的 <see cref="Run"/>（区间 (Start, End]）。</summary>
    private static int FindRunIndexForEnd(List<RunRange> table, int charEnd)
    {
        int lo = 0, hi = table.Count - 1;
        while (lo <= hi)
        {
            var mid = lo + ((hi - lo) >> 1);
            var r = table[mid];
            if (charEnd <= r.Start)
                hi = mid - 1;
            else if (charEnd > r.End)
                lo = mid + 1;
            else
                return mid;
        }
        return -1;
    }

    private static void CollectMatchVisibleRects(
        RxFindMatchVisual match,
        List<RunRange> runTable,
        int totalParaLen,
        TextPointer? visStartPtr,
        TextPointer? visEndPtr,
        Rect clipRect,
        int maxRects,
        List<Rect> output)
    {
        var spans = match.Spans;
        for (var s = 0; s < spans.Count && output.Count < maxRects; s++)
        {
            if (!TryResolveSpanPointers(runTable, totalParaLen, spans[s], out var startPtr, out var endPtr))
                continue;

            // 巨型折行段落（如 16 KB HEX 单包）内部按视口首尾指针二次精确裁剪
            if (visStartPtr is not null && endPtr.CompareTo(visStartPtr) < 0)
                continue;
            if (visEndPtr is not null && startPtr.CompareTo(visEndPtr) > 0)
                continue;

            CollectSpanVisualRects(
                startPtr,
                endPtr,
                visStartPtr,
                visEndPtr,
                clipRect,
                clipToViewport: true,
                maxRects: maxRects,
                maxLineWalk: MaxVisualLinesPerSpan,
                output: output);
        }
    }

    /// <summary>
    /// 将一个逻辑起止 <see cref="TextPointer"/> 区间按视觉折行拆分为逐行矩形（避免跨折行绘出整块大矩形），
    /// 并全程守卫 <see cref="TextPointer.HasValidLayout"/> 与非空有限坐标。
    /// </summary>
    private static void CollectSpanVisualRects(
        TextPointer startPtr,
        TextPointer endPtr,
        TextPointer? visStartPtr,
        TextPointer? visEndPtr,
        Rect clipRect,
        bool clipToViewport,
        int maxRects,
        int maxLineWalk,
        List<Rect> output)
    {
        if (output.Count >= maxRects)
            return;

        if (!startPtr.HasValidLayout || !endPtr.HasValidLayout)
            return;

        var drawStart = startPtr;
        var drawEnd = endPtr;

        // 若单条跨行匹配（例如正则 .* 匹配数百折行）超出视口，先将起点/终点收敛到视口边界再逐行步进
        if (clipToViewport && visStartPtr is not null && visStartPtr.HasValidLayout && drawStart.CompareTo(visStartPtr) < 0)
        {
            var clampedStart = visStartPtr.GetLineStartPosition(0) ?? visStartPtr;
            if (clampedStart.HasValidLayout && clampedStart.CompareTo(drawStart) > 0)
                drawStart = clampedStart;
        }
        if (clipToViewport && visEndPtr is not null && visEndPtr.HasValidLayout && drawEnd.CompareTo(visEndPtr) > 0)
        {
            var clampedEnd = visEndPtr.GetLineStartPosition(1) ?? visEndPtr;
            if (clampedEnd.HasValidLayout && clampedEnd.CompareTo(drawEnd) < 0)
                drawEnd = clampedEnd;
        }

        if (drawStart.CompareTo(drawEnd) > 0)
            return;

        var segStart = drawStart;
        var steps = 0;

        while (steps++ < maxLineWalk && output.Count < maxRects)
        {
            if (!segStart.HasValidLayout)
                break;

            var rStart = segStart.GetCharacterRect(LogicalDirection.Forward);
            if (rStart.IsEmpty || !IsFiniteRect(rStart))
                break;

            if (clipToViewport && rStart.Top > clipRect.Bottom + 4.0)
                break;

            var nextLineStart = segStart.GetLineStartPosition(1, out var linesMoved);
            var reachesEnd = nextLineStart is null
                || linesMoved <= 0
                || nextLineStart.CompareTo(drawEnd) >= 0;

            if (reachesEnd)
            {
                if (!drawEnd.HasValidLayout)
                    break;
                var rEnd = drawEnd.GetCharacterRect(LogicalDirection.Backward);
                if (!rEnd.IsEmpty && IsFiniteRect(rEnd))
                {
                    var lineTol = Math.Max(2.5, rStart.Height * 0.45);
                    if (Math.Abs(rStart.Top - rEnd.Top) <= lineTol)
                    {
                        TryAddSegmentRect(rStart, rEnd, clipRect, clipToViewport, output);
                        break;
                    }

                    // 罕见边界折行：drawEnd 落在下一视觉行但 CompareTo == nextLineStart，拆分为两行矩形
                    if (nextLineStart is not null && nextLineStart.HasValidLayout)
                    {
                        var rMidEnd = nextLineStart.GetCharacterRect(LogicalDirection.Backward);
                        if (!rMidEnd.IsEmpty && IsFiniteRect(rMidEnd) && Math.Abs(rStart.Top - rMidEnd.Top) <= lineTol)
                            TryAddSegmentRect(rStart, rMidEnd, clipRect, clipToViewport, output);

                        var rNextStart = nextLineStart.GetCharacterRect(LogicalDirection.Forward);
                        if (!rNextStart.IsEmpty && IsFiniteRect(rNextStart) && Math.Abs(rNextStart.Top - rEnd.Top) <= lineTol && output.Count < maxRects)
                            TryAddSegmentRect(rNextStart, rEnd, clipRect, clipToViewport, output);
                    }
                }
                break;
            }

            if (!nextLineStart!.HasValidLayout)
                break;

            var rLineEnd = nextLineStart.GetCharacterRect(LogicalDirection.Backward);
            if (!rLineEnd.IsEmpty && IsFiniteRect(rLineEnd))
                TryAddSegmentRect(rStart, rLineEnd, clipRect, clipToViewport, output);

            if (nextLineStart.CompareTo(segStart) <= 0)
                break;

            segStart = nextLineStart;
        }
    }

    private static void TryAddSegmentRect(
        Rect rStart,
        Rect rEnd,
        Rect clipRect,
        bool clipToViewport,
        List<Rect> output)
    {
        var left = Math.Min(rStart.Left, rEnd.Left);
        var right = Math.Max(rStart.Right, rEnd.Right);
        var top = Math.Min(rStart.Top, rEnd.Top);
        var bottom = Math.Max(rStart.Bottom, rEnd.Bottom);

        var width = right - left;
        var height = bottom - top;
        if (width < 1.0)
        {
            width = 2.0;
        }
        if (height < 2.0)
            return;

        var rect = new Rect(left, top, width, height);
        if (!IsFiniteRect(rect))
            return;

        if (clipToViewport && !rect.IntersectsWith(clipRect))
            return;

        output.Add(rect);
    }

    private static Rect PadOtherRect(Rect rect)
        => new(rect.X, rect.Y - 0.5, Math.Max(2.0, rect.Width), rect.Height + 1.0);

    private static Rect PadCurrentRect(Rect rect)
        => new(rect.X - 0.5, rect.Y - 0.8, Math.Max(3.0, rect.Width + 1.0), rect.Height + 1.6);

    private static bool IsFiniteRect(Rect r)
        => double.IsFinite(r.X) && double.IsFinite(r.Y) && double.IsFinite(r.Width) && double.IsFinite(r.Height);

    private static bool IsParagraphInVisibleRange(
        Paragraph para,
        FlowDocument doc,
        TextPointer? visStartPtr,
        TextPointer? visEndPtr)
    {
        if (!ReferenceEquals(para.Parent, doc))
            return false;
        if (visStartPtr is not null && para.ContentEnd.CompareTo(visStartPtr) < 0)
            return false;
        if (visEndPtr is not null && para.ContentStart.CompareTo(visEndPtr) > 0)
            return false;
        return true;
    }

    private static bool CheckParagraphOrdering(IReadOnlyList<RxFindMatchVisual> matches, FlowDocument? doc)
    {
        if (doc is null || matches.Count <= 1)
            return true;

        try
        {
            Paragraph? prevPara = null;
            for (var i = 0; i < matches.Count; i++)
            {
                var para = matches[i].Paragraph;
                if (!ReferenceEquals(para.Parent, doc))
                    return false;
                if (prevPara is not null && !ReferenceEquals(prevPara, para))
                {
                    if (prevPara.ContentStart.CompareTo(para.ContentStart) > 0)
                        return false;
                }
                prevPara = para;
            }
            return true;
        }
        catch
        {
            return false;
        }
    }

    private static bool TryBinarySearchFirstVisible(
        IReadOnlyList<RxFindMatchVisual> matches,
        FlowDocument doc,
        TextPointer visStartPtr,
        out int firstIndex)
    {
        firstIndex = 0;
        int lo = 0, hi = matches.Count;
        while (lo < hi)
        {
            var mid = lo + ((hi - lo) >> 1);
            var para = matches[mid].Paragraph;
            if (!ReferenceEquals(para.Parent, doc))
                return false;

            if (para.ContentEnd.CompareTo(visStartPtr) < 0)
                lo = mid + 1;
            else
                hi = mid;
        }
        firstIndex = lo;
        return true;
    }

    private void TryResolveVisiblePointerRange(
        FlowDocument doc,
        Rect clipRect,
        out TextPointer? visStartPtr,
        out TextPointer? visEndPtr)
    {
        visStartPtr = null;
        visEndPtr = null;
        try
        {
            var topLeft = new Point(clipRect.Left + 2.0, clipRect.Top + 2.0);
            var bottomRight = new Point(
                Math.Max(clipRect.Left + 2.0, clipRect.Right - 2.0),
                Math.Max(clipRect.Top + 2.0, clipRect.Bottom - 2.0));

            var pFirst = _rtb.GetPositionFromPoint(topLeft, snapToText: true);
            var pLast = _rtb.GetPositionFromPoint(bottomRight, snapToText: true);
            if (pFirst is null || pLast is null)
                return;

            // 上下各扩 1 视觉行余量，避免视口边缘半露字符被过早裁剪
            var start = pFirst.HasValidLayout ? (pFirst.GetLineStartPosition(-1) ?? pFirst.Paragraph?.ContentStart ?? pFirst) : pFirst;
            var end = pLast.HasValidLayout ? (pLast.GetLineStartPosition(2) ?? pLast.Paragraph?.ContentEnd ?? doc.ContentEnd) : pLast;

            if (start.CompareTo(end) > 0)
                (start, end) = (end, start);

            visStartPtr = start;
            visEndPtr = end;
        }
        catch
        {
            visStartPtr = null;
            visEndPtr = null;
        }
    }

    private Rect ResolveViewportClipRect()
    {
        var full = new Rect(0, 0, _rtb.ActualWidth, _rtb.ActualHeight);
        if (full.Width <= 0 || full.Height <= 0)
            return Rect.Empty;

        var scp = ResolveScrollContentPresenter();
        if (scp is not null && scp.IsVisible && scp.ActualWidth > 0 && scp.ActualHeight > 0 && scp.IsDescendantOf(_rtb))
        {
            try
            {
                var rect = scp.TransformToAncestor(_rtb).TransformBounds(new Rect(0, 0, scp.ActualWidth, scp.ActualHeight));
                rect.Intersect(full);
                if (!rect.IsEmpty && rect.Width > 0 && rect.Height > 0)
                    return rect;
            }
            catch
            {
                // 视觉树瞬态回退
            }
        }

        var sv = ResolveScrollViewer();
        if (sv is not null && sv.IsVisible && sv.ActualWidth > 0 && sv.ActualHeight > 0 && sv.IsDescendantOf(_rtb))
        {
            try
            {
                var w = sv.ViewportWidth > 0 ? Math.Min(sv.ActualWidth, sv.ViewportWidth) : sv.ActualWidth;
                var h = sv.ViewportHeight > 0 ? Math.Min(sv.ActualHeight, sv.ViewportHeight) : sv.ActualHeight;
                var rect = sv.TransformToAncestor(_rtb).TransformBounds(new Rect(0, 0, w, h));
                rect.Intersect(full);
                if (!rect.IsEmpty && rect.Width > 0 && rect.Height > 0)
                    return rect;
            }
            catch
            {
                // 视觉树瞬态回退
            }
        }

        return full;
    }

    private ScrollViewer? ResolveScrollViewer()
    {
        if (_cachedScrollViewer is not null && _cachedScrollViewer.IsDescendantOf(_rtb))
            return _cachedScrollViewer;

        _cachedScrollViewer = _rtb.Template?.FindName("PART_ContentHost", _rtb) as ScrollViewer
            ?? FindVisualDescendant<ScrollViewer>(_rtb);
        return _cachedScrollViewer;
    }

    private ScrollContentPresenter? ResolveScrollContentPresenter()
    {
        if (_cachedScrollContentPresenter is not null && _cachedScrollContentPresenter.IsDescendantOf(_rtb))
            return _cachedScrollContentPresenter;

        var sv = ResolveScrollViewer();
        if (sv is null)
            return null;

        _cachedScrollContentPresenter = sv.Template?.FindName("PART_ScrollContentPresenter", sv) as ScrollContentPresenter
            ?? FindVisualDescendant<ScrollContentPresenter>(sv);
        return _cachedScrollContentPresenter;
    }

    private static T? FindVisualDescendant<T>(DependencyObject root) where T : DependencyObject
    {
        var count = VisualTreeHelper.GetChildrenCount(root);
        for (var i = 0; i < count; i++)
        {
            var child = VisualTreeHelper.GetChild(root, i);
            if (child is T matched)
                return matched;
            var nested = FindVisualDescendant<T>(child);
            if (nested is not null)
                return nested;
        }
        return null;
    }

    private static SolidColorBrush CreateFrozenBrush(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }
}
