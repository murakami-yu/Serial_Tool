using System.ComponentModel;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using SerialTool.App.Services;
using SerialTool.Core;

namespace SerialTool.App.Controls;

/// <summary>
/// HEX 输入框实时自动格式化与字符级红波浪下划线诊断行为：
/// 1) 启用时自动按每 2 个非分隔字符以单空格分组（如 aaaaaa -> aa aa aa，保留原大小写与换行），精准映射光标与 Backspace/Delete；
/// 2) 末尾奇数未补齐位（如 aa aa aa a）仅在末字符下绘制红波浪下划线，不触发整框红警闪烁；
/// 3) 出现非十六进制字符（如 G-Z、符号，aaggffee -> aa gg ff ee）在对应字符下绘制红波浪下划线并置位 HasInvalidChar / ShowInvalidBorder 触发红警；
/// 4) 启用时自动关闭输入法，切回文本模式时恢复原输入法状态。
/// </summary>
public static class HexEditBehavior
{
    public static readonly DependencyProperty IsEnabledProperty =
        DependencyProperty.RegisterAttached(
            "IsEnabled",
            typeof(bool),
            typeof(HexEditBehavior),
            new PropertyMetadata(false, OnIsEnabledChanged));

    public static bool GetIsEnabled(DependencyObject obj) => (bool)obj.GetValue(IsEnabledProperty);
    public static void SetIsEnabled(DependencyObject obj, bool value) => obj.SetValue(IsEnabledProperty, value);

    public static readonly DependencyProperty HighlightOnInvalidProperty =
        DependencyProperty.RegisterAttached(
            "HighlightOnInvalid",
            typeof(bool),
            typeof(HexEditBehavior),
            new PropertyMetadata(true, OnHighlightOptionChanged));

    public static bool GetHighlightOnInvalid(DependencyObject obj) => (bool)obj.GetValue(HighlightOnInvalidProperty);
    public static void SetHighlightOnInvalid(DependencyObject obj, bool value) => obj.SetValue(HighlightOnInvalidProperty, value);

    public static readonly DependencyProperty AutoToolTipProperty =
        DependencyProperty.RegisterAttached(
            "AutoToolTip",
            typeof(bool),
            typeof(HexEditBehavior),
            new PropertyMetadata(true));

    public static bool GetAutoToolTip(DependencyObject obj) => (bool)obj.GetValue(AutoToolTipProperty);
    public static void SetAutoToolTip(DependencyObject obj, bool value) => obj.SetValue(AutoToolTipProperty, value);

    private static readonly DependencyPropertyKey HasInvalidCharPropertyKey =
        DependencyProperty.RegisterAttachedReadOnly(
            "HasInvalidChar",
            typeof(bool),
            typeof(HexEditBehavior),
            new FrameworkPropertyMetadata(false, FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty HasInvalidCharProperty = HasInvalidCharPropertyKey.DependencyProperty;
    public static bool GetHasInvalidChar(DependencyObject obj) => (bool)obj.GetValue(HasInvalidCharProperty);

    private static readonly DependencyPropertyKey HasOddNibblePropertyKey =
        DependencyProperty.RegisterAttachedReadOnly(
            "HasOddNibble",
            typeof(bool),
            typeof(HexEditBehavior),
            new FrameworkPropertyMetadata(false, FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty HasOddNibbleProperty = HasOddNibblePropertyKey.DependencyProperty;
    public static bool GetHasOddNibble(DependencyObject obj) => (bool)obj.GetValue(HasOddNibbleProperty);

    private static readonly DependencyPropertyKey ShowInvalidBorderPropertyKey =
        DependencyProperty.RegisterAttachedReadOnly(
            "ShowInvalidBorder",
            typeof(bool),
            typeof(HexEditBehavior),
            new FrameworkPropertyMetadata(false, FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty ShowInvalidBorderProperty = ShowInvalidBorderPropertyKey.DependencyProperty;
    public static bool GetShowInvalidBorder(DependencyObject obj) => (bool)obj.GetValue(ShowInvalidBorderProperty);

    private static readonly DependencyPropertyKey DiagnosticMessagePropertyKey =
        DependencyProperty.RegisterAttachedReadOnly(
            "DiagnosticMessage",
            typeof(string),
            typeof(HexEditBehavior),
            new PropertyMetadata(string.Empty));

    public static readonly DependencyProperty DiagnosticMessageProperty = DiagnosticMessagePropertyKey.DependencyProperty;
    public static string GetDiagnosticMessage(DependencyObject obj) => (string)obj.GetValue(DiagnosticMessageProperty);

    private static readonly DependencyProperty StateProperty =
        DependencyProperty.RegisterAttached(
            "State",
            typeof(HexEditState),
            typeof(HexEditBehavior),
            new PropertyMetadata(null));

    private static HexEditState GetOrCreateState(TextBox tb)
    {
        var st = (HexEditState?)tb.GetValue(StateProperty);
        if (st is null)
        {
            st = new HexEditState(tb);
            tb.SetValue(StateProperty, st);
        }
        return st;
    }

    private static void OnHighlightOptionChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is TextBox tb)
            UpdateShowInvalidBorder(tb);
    }

    private static void OnIsEnabledChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is not TextBox tb) return;
        var enabled = (bool)e.NewValue;
        var state = GetOrCreateState(tb);

        if (enabled)
            state.Attach();
        else
            state.Detach();
    }

    private static void UpdateShowInvalidBorder(TextBox tb)
    {
        var show = GetIsEnabled(tb) && GetHighlightOnInvalid(tb) && GetHasInvalidChar(tb);
        tb.SetValue(ShowInvalidBorderPropertyKey, show);
    }

    private sealed class HexEditState
    {
        private readonly TextBox _tb;
        private readonly ScrollChangedEventHandler _scrollHandler;
        private HexErrorAdorner? _adorner;
        private AdornerLayer? _layer;
        private bool _attached;
        private bool _isFormatting;
        private bool _renderScheduled;
        private bool _savedIme;
        private bool _hadImeEnabled = true;
        private bool _overrodeToolTip;
        private object? _originalToolTip;
        private PropertyChangedEventHandler? _appearanceHandler;
        private IReadOnlyList<HexErrorSpan> _spans = Array.Empty<HexErrorSpan>();

        public HexEditState(TextBox tb)
        {
            _tb = tb;
            _scrollHandler = OnScrollChanged;
        }

        public void Attach()
        {
            if (!_attached)
            {
                _attached = true;
                _tb.TextChanged += OnTextChanged;
                _tb.PreviewKeyDown += OnPreviewKeyDown;
                _tb.Loaded += OnLoaded;
                _tb.Unloaded += OnUnloaded;
                _tb.SizeChanged += OnSizeChanged;
                _tb.IsVisibleChanged += OnIsVisibleChanged;
                _tb.AddHandler(ScrollViewer.ScrollChangedEvent, _scrollHandler, handledEventsToo: true);
            }

            if (!_savedIme)
            {
                _hadImeEnabled = InputMethod.GetIsInputMethodEnabled(_tb);
                _savedIme = true;
            }
            InputMethod.SetIsInputMethodEnabled(_tb, false);

            // 若从文本切到 HEX 且现有文本全为合法十六进制/分隔符（例如 "aaaaaa"），顺手无损重排；
            // 若含非 HEX 文本（如误触切换时的 "AT+RST"），保留原文本仅标红下划线，避免误改原内容。
            var raw = _tb.Text ?? string.Empty;
            if (!string.IsNullOrEmpty(raw) && !_tb.IsReadOnly)
            {
                var preDiag = Hex.Diagnose(raw);
                if (!preDiag.HasInvalidChar)
                    TryFormatInPlace(raw, keepTrailingSpace: false, preserveSelection: false);
            }

            if (_tb.IsLoaded)
            {
                EnsureAdorner();
                SubscribeAppearance();
            }

            UpdateDiagnostics();
        }

        public void Detach()
        {
            if (_attached)
            {
                _attached = false;
                _tb.TextChanged -= OnTextChanged;
                _tb.PreviewKeyDown -= OnPreviewKeyDown;
                _tb.Loaded -= OnLoaded;
                _tb.Unloaded -= OnUnloaded;
                _tb.SizeChanged -= OnSizeChanged;
                _tb.IsVisibleChanged -= OnIsVisibleChanged;
                _tb.RemoveHandler(ScrollViewer.ScrollChangedEvent, _scrollHandler);
            }

            if (_savedIme)
            {
                InputMethod.SetIsInputMethodEnabled(_tb, _hadImeEnabled);
                _savedIme = false;
            }

            RestoreToolTipIfNeeded();
            RemoveAdorner();
            UnsubscribeAppearance();

            _spans = Array.Empty<HexErrorSpan>();
            _tb.SetValue(HasInvalidCharPropertyKey, false);
            _tb.SetValue(HasOddNibblePropertyKey, false);
            _tb.SetValue(ShowInvalidBorderPropertyKey, false);
            _tb.SetValue(DiagnosticMessagePropertyKey, string.Empty);
        }

        private void OnLoaded(object sender, RoutedEventArgs e)
        {
            if (!_attached) return;
            EnsureAdorner();
            SubscribeAppearance();
            UpdateDiagnostics();
        }

        private void OnUnloaded(object sender, RoutedEventArgs e)
        {
            RemoveAdorner();
            UnsubscribeAppearance();
        }

        private void OnSizeChanged(object sender, SizeChangedEventArgs e) => ScheduleAdornerRender();

        private void OnIsVisibleChanged(object sender, DependencyPropertyChangedEventArgs e)
        {
            if (_tb.IsVisible && _attached)
            {
                EnsureAdorner();
                ScheduleAdornerRender();
            }
        }

        private void OnScrollChanged(object sender, ScrollChangedEventArgs e) => ScheduleAdornerRender();

        private void OnPreviewKeyDown(object sender, KeyEventArgs e)
        {
            if (!_attached || _tb.IsReadOnly || _tb.SelectionLength > 0) return;
            var text = _tb.Text;
            if (string.IsNullOrEmpty(text)) return;

            var caret = _tb.CaretIndex;
            if (e.Key == Key.Back)
            {
                // 在中间自动空格右侧按 Backspace（"aa |bb"）：跳过结构空格，直接删掉前面的字符，避免一次退格无效
                if (caret >= 2
                    && caret < text.Length
                    && text[caret - 1] == ' '
                    && text[caret - 2] is not (' ' or '\r' or '\n')
                    && text[caret] is not ('\r' or '\n'))
                {
                    _tb.CaretIndex = caret - 1;
                }
            }
            else if (e.Key == Key.Delete)
            {
                // 在中间自动空格左侧按 Delete（"aa| bb"）：跳过结构空格，直接删掉后面的字符，避免卡在自动空格上
                if (caret < text.Length - 1
                    && text[caret] == ' '
                    && text[caret + 1] is not (' ' or '\r' or '\n'))
                {
                    _tb.CaretIndex = caret + 1;
                }
            }
        }

        private void OnTextChanged(object sender, TextChangedEventArgs e)
        {
            if (!_attached || _isFormatting) return;

            var raw = _tb.Text ?? string.Empty;
            if (!_tb.IsReadOnly && e.UndoAction != UndoAction.Undo)
            {
                var keepTrailingSpace = IsSingleSpaceTyped(e, raw);
                TryFormatInPlace(raw, keepTrailingSpace, preserveSelection: true);
            }

            UpdateDiagnostics();
        }

        private static bool IsSingleSpaceTyped(TextChangedEventArgs e, string raw)
        {
            if (e.Changes.Count != 1) return false;
            foreach (var ch in e.Changes)
            {
                if (ch.AddedLength == 1
                    && ch.RemovedLength == 0
                    && ch.Offset >= 0
                    && ch.Offset < raw.Length
                    && raw[ch.Offset] == ' ')
                {
                    return true;
                }
            }
            return false;
        }

        private void TryFormatInPlace(string raw, bool keepTrailingSpace, bool preserveSelection)
        {
            var oldCaret = _tb.CaretIndex;
            var result = Hex.FormatInput(raw, oldCaret, keepTrailingSpace);
            if (string.Equals(result.Text, raw, StringComparison.Ordinal))
                return;

            var formatted = result.Text;
            var minLen = Math.Min(raw.Length, formatted.Length);
            var prefix = 0;
            while (prefix < minLen && raw[prefix] == formatted[prefix])
                prefix++;

            var suffix = 0;
            while (suffix < minLen - prefix && raw[raw.Length - 1 - suffix] == formatted[formatted.Length - 1 - suffix])
                suffix++;

            var oldMidLen = raw.Length - prefix - suffix;
            var newMid = formatted.Substring(prefix, formatted.Length - prefix - suffix);

            _isFormatting = true;
            try
            {
                using (_tb.DeclareChangeBlock())
                {
                    _tb.Select(prefix, oldMidLen);
                    _tb.SelectedText = newMid;
                    _tb.CaretIndex = preserveSelection ? result.CaretIndex : formatted.Length;
                    _tb.SelectionLength = 0;
                }
            }
            finally
            {
                _isFormatting = false;
            }
        }

        private void UpdateDiagnostics()
        {
            var diag = Hex.Diagnose(_tb.Text);
            _spans = diag.ErrorSpans;

            _tb.SetValue(HasInvalidCharPropertyKey, diag.HasInvalidChar);
            _tb.SetValue(HasOddNibblePropertyKey, diag.HasOddNibble);
            UpdateShowInvalidBorder(_tb);

            var msg = diag.HasInvalidChar
                ? (diag.ErrorMessage ?? "包含非十六进制字符（仅支持 0-9 / A-F）")
                : (diag.HasOddNibble ? "末尾奇数位，请再输入 1 位 HEX 补齐字节" : string.Empty);
            _tb.SetValue(DiagnosticMessagePropertyKey, msg);

            if (GetAutoToolTip(_tb))
            {
                if (!string.IsNullOrEmpty(msg))
                {
                    if (!_overrodeToolTip)
                    {
                        _originalToolTip = _tb.ReadLocalValue(FrameworkElement.ToolTipProperty);
                        _overrodeToolTip = true;
                    }
                    _tb.ToolTip = msg;
                }
                else
                {
                    RestoreToolTipIfNeeded();
                }
            }

            if (_tb.IsLoaded)
                EnsureAdorner();

            _adorner?.UpdateSpans(_spans);
            ScheduleAdornerRender();
        }

        private void RestoreToolTipIfNeeded()
        {
            if (!_overrodeToolTip) return;
            _overrodeToolTip = false;
            if (ReferenceEquals(_originalToolTip, DependencyProperty.UnsetValue))
                _tb.ClearValue(FrameworkElement.ToolTipProperty);
            else
                _tb.ToolTip = _originalToolTip;
            _originalToolTip = null;
        }

        private void EnsureAdorner()
        {
            var layer = AdornerLayer.GetAdornerLayer(_tb);
            if (layer is null) return;

            if (_adorner is not null && ReferenceEquals(_layer, layer))
                return;

            RemoveAdorner();
            _layer = layer;
            _adorner = new HexErrorAdorner(_tb);
            _adorner.UpdateSpans(_spans);
            _layer.Add(_adorner);
        }

        private void RemoveAdorner()
        {
            if (_adorner is not null && _layer is not null)
            {
                try { _layer.Remove(_adorner); }
                catch { /* 视觉树拆除时忽略 */ }
            }
            _adorner = null;
            _layer = null;
        }

        private void SubscribeAppearance()
        {
            if (_appearanceHandler is not null) return;
            _appearanceHandler = (_, args) =>
            {
                if (args.PropertyName is nameof(Appearance.ErrHex)
                    or nameof(Appearance.UiFontSize)
                    or nameof(Appearance.UiFontFamily)
                    or nameof(Appearance.ActivePresetName))
                {
                    ScheduleAdornerRender();
                }
            };
            Appearance.Instance.PropertyChanged += _appearanceHandler;
        }

        private void UnsubscribeAppearance()
        {
            if (_appearanceHandler is null) return;
            Appearance.Instance.PropertyChanged -= _appearanceHandler;
            _appearanceHandler = null;
        }

        private void ScheduleAdornerRender()
        {
            if (_adorner is null) return;
            if (_renderScheduled) return;
            _renderScheduled = true;
            _tb.Dispatcher.BeginInvoke(DispatcherPriority.Render, () =>
            {
                _renderScheduled = false;
                if (_attached && _adorner is not null)
                    _adorner.InvalidateVisual();
            });
        }
    }

    /// <summary>在 TextBox 精确字符位置下方绘制红色波浪错误下划线的轻量 Adorner。</summary>
    private sealed class HexErrorAdorner : Adorner
    {
        private readonly TextBox _tb;
        private IReadOnlyList<HexErrorSpan> _spans = Array.Empty<HexErrorSpan>();
        private Brush? _cachedDangerBrush;
        private Pen? _cachedErrorPen;

        public HexErrorAdorner(TextBox adornedElement) : base(adornedElement)
        {
            _tb = adornedElement;
            IsHitTestVisible = false;
        }

        public void UpdateSpans(IReadOnlyList<HexErrorSpan> spans)
        {
            _spans = spans;
            InvalidateVisual();
        }

        protected override void OnRender(DrawingContext dc)
        {
            if (_spans.Count == 0 || !_tb.IsVisible || _tb.ActualWidth <= 0 || _tb.ActualHeight <= 0)
                return;

            var text = _tb.Text;
            if (string.IsNullOrEmpty(text)) return;

            var clipRect = ResolveViewportClipRect();
            if (clipRect.Width <= 0 || clipRect.Height <= 0) return;

            var brush = _tb.TryFindResource("DangerBrush") as Brush ?? Brushes.Red;
            if (!ReferenceEquals(brush, _cachedDangerBrush) || _cachedErrorPen is null)
            {
                _cachedDangerBrush = brush;
                var p = new Pen(brush, 1.35)
                {
                    StartLineCap = PenLineCap.Round,
                    EndLineCap = PenLineCap.Round,
                    LineJoin = PenLineJoin.Round,
                };
                if (brush.IsFrozen && p.CanFreeze)
                    p.Freeze();
                _cachedErrorPen = p;
            }
            var pen = _cachedErrorPen;

            var clipGeo = new RectangleGeometry(clipRect);
            clipGeo.Freeze();
            dc.PushClip(clipGeo);
            try
            {
                ResolveVisibleCharRange(text.Length, clipRect, out var visStart, out var visEnd);

                for (var s = 0; s < _spans.Count; s++)
                {
                    var span = _spans[s];
                    if (span.Start >= text.Length || span.Length <= 0) continue;
                    var scanStart = Math.Max(span.Start, visStart);
                    var scanEnd = Math.Min(Math.Min(span.Start + span.Length, text.Length), visEnd);
                    if (scanEnd <= scanStart) continue;
                    if (scanEnd - scanStart > 256)
                        scanEnd = scanStart + 256;

                    var hasSeg = false;
                    double segLeft = 0, segRight = 0, segBottom = 0;

                    for (var i = scanStart; i < scanEnd; i++)
                    {
                        var r0 = _tb.GetRectFromCharacterIndex(i, trailingEdge: false);
                        var r1 = _tb.GetRectFromCharacterIndex(i, trailingEdge: true);
                        if (r0.IsEmpty || r1.IsEmpty)
                        {
                            if (hasSeg)
                            {
                                DrawSquiggle(dc, pen, segLeft, segRight, segBottom, clipRect);
                                hasSeg = false;
                            }
                            continue;
                        }

                        var left = Math.Min(r0.Left, r1.Left);
                        var right = Math.Max(r0.Right, r1.Right);
                        var bottom = Math.Max(r0.Bottom, r1.Bottom);
                        if (right - left < 0.5) continue;

                        if (!hasSeg)
                        {
                            segLeft = left;
                            segRight = right;
                            segBottom = bottom;
                            hasSeg = true;
                        }
                        else if (Math.Abs(bottom - segBottom) < 2.0 && left <= segRight + 2.5)
                        {
                            segRight = Math.Max(segRight, right);
                            segBottom = Math.Max(segBottom, bottom);
                        }
                        else
                        {
                            DrawSquiggle(dc, pen, segLeft, segRight, segBottom, clipRect);
                            segLeft = left;
                            segRight = right;
                            segBottom = bottom;
                        }
                    }

                    if (hasSeg)
                        DrawSquiggle(dc, pen, segLeft, segRight, segBottom, clipRect);
                }
            }
            finally
            {
                dc.Pop();
            }
        }

        private void ResolveVisibleCharRange(int textLength, Rect clipRect, out int visStart, out int visEnd)
        {
            visStart = 0;
            visEnd = textLength;
            if (textLength <= 128)
                return;

            try
            {
                var firstLine = _tb.GetFirstVisibleLineIndex();
                var lastLine = _tb.GetLastVisibleLineIndex();
                if (firstLine >= 0 && lastLine >= firstLine && lastLine < _tb.LineCount)
                {
                    var startIdx = _tb.GetCharacterIndexFromLineIndex(firstLine);
                    var endLineStart = _tb.GetCharacterIndexFromLineIndex(lastLine);
                    var endLineLen = _tb.GetLineLength(lastLine);
                    if (startIdx >= 0) visStart = Math.Max(0, startIdx - 4);
                    if (endLineStart >= 0 && endLineLen >= 0)
                        visEnd = Math.Min(textLength, endLineStart + endLineLen + 4);
                }

                if (visEnd - visStart > 256)
                {
                    var midY = clipRect.Top + clipRect.Height * 0.5;
                    var leftChar = _tb.GetCharacterIndexFromPoint(new Point(clipRect.Left, midY), snapToText: true);
                    var rightChar = _tb.GetCharacterIndexFromPoint(new Point(clipRect.Right, midY), snapToText: true);
                    if (leftChar >= 0 && rightChar >= leftChar)
                    {
                        visStart = Math.Max(visStart, leftChar - 16);
                        visEnd = Math.Min(visEnd, rightChar + 16);
                    }
                }
            }
            catch
            {
                visStart = 0;
                visEnd = textLength;
            }
        }

        private Rect ResolveViewportClipRect()
        {
            var full = new Rect(0, 0, _tb.ActualWidth, _tb.ActualHeight);
            if (_tb.Template?.FindName("PART_ContentHost", _tb) is FrameworkElement host
                && host.IsVisible
                && host.ActualWidth > 0
                && host.ActualHeight > 0)
            {
                try
                {
                    var topLeft = host.TransformToAncestor(_tb).Transform(new Point(0, 0));
                    // 底部额外留 3.5 DIP 余量（裁在 TextBox 边框内），确保紧凑 26px 输入框中 g/p/q/y 降部下方波浪线不被削底
                    var rect = new Rect(
                        topLeft.X,
                        topLeft.Y,
                        host.ActualWidth,
                        host.ActualHeight + 3.5);
                    rect.Intersect(full);
                    return rect;
                }
                catch
                {
                    return full;
                }
            }
            return full;
        }

        private static void DrawSquiggle(DrawingContext dc, Pen pen, double x1, double x2, double charBottom, Rect clipRect)
        {
            if (x2 <= clipRect.Left || x1 >= clipRect.Right) return;

            // 确保单字符也有足够清晰的下划线宽度
            if (x2 - x1 < 5.0)
            {
                var mid = (x1 + x2) * 0.5;
                x1 = mid - 2.5;
                x2 = mid + 2.5;
            }

            // 略微内缩 0.4 DIP 避免紧贴相邻字符边界
            var startX = x1 + 0.3;
            var endX = x2 - 0.3;
            if (endX <= startX) { startX = x1; endX = x2; }

            var yCenter = Math.Min(charBottom + 0.5, clipRect.Bottom - 1.3);
            if (yCenter < clipRect.Top || yCenter > clipRect.Bottom) return;

            const double step = 2.0;
            const double amp = 1.1;

            var geo = new StreamGeometry();
            using (var ctx = geo.Open())
            {
                ctx.BeginFigure(new Point(startX, yCenter + amp * 0.5), isFilled: false, isClosed: false);
                var x = startX;
                var up = true;
                while (x + step < endX)
                {
                    x += step;
                    ctx.LineTo(new Point(x, up ? yCenter - amp : yCenter + amp), isStroked: true, isSmoothJoin: true);
                    up = !up;
                }
                var finalY = up ? yCenter - amp * 0.5 : yCenter + amp * 0.5;
                ctx.LineTo(new Point(endX, finalY), isStroked: true, isSmoothJoin: true);
            }
            geo.Freeze();
            dc.DrawGeometry(null, pen, geo);
        }
    }
}
