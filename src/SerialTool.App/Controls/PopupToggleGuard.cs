using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls.Primitives;
using System.Windows.Input;

namespace SerialTool.App.Controls;

/// <summary>
/// 针对 WPF <c>StaysOpen="False"</c> + <c>PopupAnimation="Fade"</c> 弹层的确定性开关守卫。
/// 彻底消除传统在 <c>Popup.Closed</c> 中使用固定毫秒阈值（如 180ms）防抖的两类根因缺陷：
/// <list type="number">
/// <item><c>PopupAnimation="Fade"</c> 时 WPF 通过 150ms <c>_asyncDestroy</c> 延迟触发 <c>Closed</c>，导致正常点击（&lt;155ms）抬起时防抖时间戳尚未更新而立即重弹；</item>
/// <item>固定毫秒阈值对慢按释放（&gt;180ms）仍会误重弹，对关闭后快速重开（&lt;180ms）又会误吞点击。</item>
/// </list>
/// 本守卫同步订阅 <see cref="Popup.IsOpenProperty"/> 值变更：当弹层在当前鼠标左键按压期间且指针位于同一触发锚点内被动关闭时，
/// 精准抑制本次按压抬起对应的 <c>Click</c> 重开，并在抬起结束 / 移出取消 / 窗口失焦 / 下一次按下时立即清零，无任何魔法时间窗口。
/// </summary>
internal sealed class PopupToggleGuard : IDisposable
{
    private static readonly DependencyPropertyDescriptor? IsOpenDescriptor =
        DependencyPropertyDescriptor.FromProperty(Popup.IsOpenProperty, typeof(Popup));

    private readonly Popup _popup;
    private readonly FrameworkElement _lifetimeOwner;
    private readonly Func<FrameworkElement?>? _defaultAnchorProvider;
    private readonly Func<bool> _isLeftButtonPressed;
    private readonly Func<FrameworkElement, MouseEventArgs?, bool> _isPointerOver;

    private const int VK_LBUTTON = 0x01;
    private const int VK_RBUTTON = 0x02;
    private const int SM_SWAPBUTTON = 23;

    [StructLayout(LayoutKind.Sequential)]
    private struct POINT { public int X, Y; }

    [DllImport("user32.dll")]
    private static extern short GetAsyncKeyState(int vKey);

    [DllImport("user32.dll")]
    private static extern int GetSystemMetrics(int nIndex);

    [DllImport("user32.dll")]
    private static extern bool GetCursorPos(out POINT lpPoint);

    private bool _attached;
    private bool _disposed;
    private bool _wasOpen;
    private bool _closingProgrammatically;
    private bool _inputHooked;
    private bool _leftButtonLogicallyDown;
    private bool _awaitingMatchingDown;
    private bool _matchedDownCompleted;
    private int? _closingDownTimestamp;
    private MouseButtonEventArgs? _activeLeftDownArgs;
    private FrameworkElement? _pointerDownAnchor;
    private FrameworkElement? _activeAnchor;
    private FrameworkElement? _suppressedAnchor;
    private Window? _hookedWindow;

    public PopupToggleGuard(
        Popup popup,
        FrameworkElement lifetimeOwner,
        Func<FrameworkElement?>? defaultAnchorProvider = null)
        : this(popup, lifetimeOwner, defaultAnchorProvider, DefaultIsLeftButtonPressed, DefaultIsPointerOver)
    {
    }

    internal PopupToggleGuard(
        Popup popup,
        FrameworkElement lifetimeOwner,
        Func<FrameworkElement?>? defaultAnchorProvider,
        Func<bool> isLeftButtonPressed,
        Func<FrameworkElement, MouseEventArgs?, bool> isPointerOver)
    {
        _popup = popup;
        _lifetimeOwner = lifetimeOwner;
        _defaultAnchorProvider = defaultAnchorProvider;
        _isLeftButtonPressed = isLeftButtonPressed;
        _isPointerOver = isPointerOver;

        _lifetimeOwner.Loaded += OnOwnerLoaded;
        _lifetimeOwner.Unloaded += OnOwnerUnloaded;
        Attach();
    }

    /// <summary>当前最近一次打开该弹层所使用的锚点（若未显式记录则回退默认锚点或 <c>PlacementTarget</c>）。</summary>
    public FrameworkElement? ActiveAnchor => _activeAnchor ?? ResolveDefaultAnchor();

    /// <summary>当前是否处于「本次按压抬起需抑制重开」状态（供单元测试验证）。</summary>
    internal bool HasPendingSuppression => _suppressedAnchor is not null;

    /// <summary>
    /// 在触发器点击回调中调用以决定是否应打开弹层：
    /// <list type="bullet">
    /// <item>若弹层当前仍处于打开态且为同一锚点：立即关闭并返回 <c>false</c>；</item>
    /// <item>若弹层刚在本次左键按压中因点击同一锚点被动关闭：消费抑制标记并返回 <c>false</c>（保持关闭）；</item>
    /// <item>若弹层当前已打开但切换至不同锚点：先收起旧锚点并记录新锚点，返回 <c>true</c>；</item>
    /// <item>若弹层当前未打开且无抑制：记录新锚点并返回 <c>true</c>（由调用方置 <c>IsOpen = true</c>）。</item>
    /// </list>
    /// </summary>
    public bool TryBeginOpen(FrameworkElement anchor)
    {
        if (!_attached && !_disposed)
            Attach();

        var currentAnchor = ActiveAnchor;
        if (_popup.IsOpen)
        {
            if (ReferenceEquals(currentAnchor, anchor))
            {
                Close();
                return false;
            }

            // 多锚点弹层（如 TX/RX 取色按钮）在已打开状态下直接切换到另一锚点：先程序化收起，再在新锚点打开
            Close();
            _activeAnchor = anchor;
            return true;
        }

        if (ReferenceEquals(_suppressedAnchor, anchor))
        {
            ClearSuppression();
            return false;
        }

        ClearSuppression();
        _activeAnchor = anchor;
        return true;
    }

    /// <summary>程序化关闭弹层并清理抑制状态，不会误抑制后续点击。</summary>
    public void Close()
    {
        ClearSuppression();
        if (!_popup.IsOpen)
            return;

        _closingProgrammatically = true;
        try
        {
            _popup.IsOpen = false;
        }
        finally
        {
            _closingProgrammatically = false;
        }
    }

    /// <summary>显式通知「当前左键按压开始 / 结束」（供无 Win32 消息泵的隔离单测复用同一状态机）。</summary>
    internal void NotifyPointerDownForTest(MouseButtonEventArgs? downArgs = null)
    {
        if (!_popup.IsOpen && _suppressedAnchor is not null)
        {
            if (_awaitingMatchingDown)
            {
                _awaitingMatchingDown = false;
                _closingDownTimestamp = downArgs?.Timestamp;
            }
            else if (_matchedDownCompleted && (downArgs is null || _closingDownTimestamp is null || downArgs.Timestamp != _closingDownTimestamp.Value))
            {
                ClearSuppression();
            }
        }

        _leftButtonLogicallyDown = true;
        _activeLeftDownArgs = downArgs;
    }

    internal void NotifyPointerDownCompletedForTest()
    {
        if (_suppressedAnchor is not null && !_awaitingMatchingDown)
            _matchedDownCompleted = true;
    }

    internal void NotifyPointerUpCompletedForTest()
    {
        _leftButtonLogicallyDown = false;
        _activeLeftDownArgs = null;
        _pointerDownAnchor = null;
        ClearSuppression();
    }

    public void Dispose()
    {
        if (_disposed)
            return;
        _disposed = true;
        _lifetimeOwner.Loaded -= OnOwnerLoaded;
        _lifetimeOwner.Unloaded -= OnOwnerUnloaded;
        Detach();
    }

    private void OnOwnerLoaded(object sender, RoutedEventArgs e)
    {
        if (!_disposed)
            Attach();
    }

    private void OnOwnerUnloaded(object sender, RoutedEventArgs e)
        => Detach();

    private void Attach()
    {
        if (_attached || _disposed)
            return;

        _attached = true;
        _wasOpen = _popup.IsOpen;
        IsOpenDescriptor?.AddValueChanged(_popup, OnPopupIsOpenChanged);
        UpdateInputHookState();
    }

    private void Detach()
    {
        if (_attached)
        {
            _attached = false;
            IsOpenDescriptor?.RemoveValueChanged(_popup, OnPopupIsOpenChanged);
        }

        _wasOpen = false;
        _suppressedAnchor = null;
        _awaitingMatchingDown = false;
        _matchedDownCompleted = false;
        _closingDownTimestamp = null;
        UnhookInput();
    }

    private FrameworkElement? ResolveDefaultAnchor()
        => _defaultAnchorProvider?.Invoke() ?? _popup.PlacementTarget as FrameworkElement;

    private void OnPopupIsOpenChanged(object? sender, EventArgs e)
    {
        var isOpen = _popup.IsOpen;
        if (isOpen == _wasOpen)
            return;
        _wasOpen = isOpen;

        if (isOpen)
        {
            ClearSuppression();
            _activeAnchor ??= ResolveDefaultAnchor();
            EnsureInputHooked();
            return;
        }

        // 同步观测到 IsOpen: true -> false（早于 PopupAnimation=Fade 的 150ms _asyncDestroy/Closed）
        if (!_closingProgrammatically)
        {
            var anchor = ActiveAnchor;
            var pointerDown = _leftButtonLogicallyDown || _isLeftButtonPressed();
            var pointerOverAnchor = anchor is not null &&
                (ReferenceEquals(_pointerDownAnchor, anchor) || _isPointerOver(anchor, _activeLeftDownArgs));
            if (pointerDown && pointerOverAnchor)
            {
                _suppressedAnchor = anchor;
                _closingDownTimestamp = _activeLeftDownArgs?.Timestamp;
                // 若弹层在 WM_CAPTURECHANGED / OnLostMouseCapture 阶段先于 PreviewMouseDownEvent 被动关闭，
                // 标记等待配对的 PreviewMouseDownEvent，防止紧随其后的按下事件把抑制误清零。
                _awaitingMatchingDown = !_leftButtonLogicallyDown;
                _matchedDownCompleted = false;
                EnsureInputHooked();
                return;
            }
        }

        ClearSuppression();
    }

    private void ClearSuppression()
    {
        _suppressedAnchor = null;
        _awaitingMatchingDown = false;
        _matchedDownCompleted = false;
        _closingDownTimestamp = null;
        UpdateInputHookState();
    }

    private void UpdateInputHookState()
    {
        if (_attached && (_popup.IsOpen || _suppressedAnchor is not null))
            EnsureInputHooked();
        else
            UnhookInput();
    }

    private void EnsureInputHooked()
    {
        if (!_inputHooked)
        {
            InputManager.Current.PreNotifyInput += OnPreNotifyInput;
            InputManager.Current.PostProcessInput += OnPostProcessInput;
            _inputHooked = true;
        }

        var win = Window.GetWindow(_lifetimeOwner);
        if (!ReferenceEquals(win, _hookedWindow))
        {
            if (_hookedWindow is not null)
                _hookedWindow.Deactivated -= OnHostWindowDeactivated;
            _hookedWindow = win;
            if (_hookedWindow is not null)
                _hookedWindow.Deactivated += OnHostWindowDeactivated;
        }
    }

    private void UnhookInput()
    {
        if (_inputHooked)
        {
            InputManager.Current.PreNotifyInput -= OnPreNotifyInput;
            InputManager.Current.PostProcessInput -= OnPostProcessInput;
            _inputHooked = false;
        }

        if (_hookedWindow is not null)
        {
            _hookedWindow.Deactivated -= OnHostWindowDeactivated;
            _hookedWindow = null;
        }

        _leftButtonLogicallyDown = false;
        _activeLeftDownArgs = null;
        _pointerDownAnchor = null;
    }

    private void OnHostWindowDeactivated(object? sender, EventArgs e)
    {
        _leftButtonLogicallyDown = false;
        _activeLeftDownArgs = null;
        _pointerDownAnchor = null;
        ClearSuppression();
    }

    private void OnPreNotifyInput(object sender, NotifyInputEventArgs e)
    {
        var input = e.StagingItem.Input;
        if (input is MouseButtonEventArgs { ChangedButton: MouseButton.Left } mb
            && mb.RoutedEvent == Mouse.PreviewMouseDownEvent)
        {
            if (!_popup.IsOpen && _suppressedAnchor is not null)
            {
                if (_awaitingMatchingDown)
                {
                    // 配对先于 WM_LBUTTONDOWN 发生的 WM_CAPTURECHANGED/OnLostMouseCapture 关闭
                    _awaitingMatchingDown = false;
                    _closingDownTimestamp = mb.Timestamp;
                }
                else if (_matchedDownCompleted
                    && (_closingDownTimestamp is null || mb.Timestamp != _closingDownTimestamp.Value))
                {
                    // 上一次按压拖出窗口外抬起未收到 MouseUp 后，新一轮独立左键按下立刻解除旧抑制
                    ClearSuppression();
                }
            }

            _leftButtonLogicallyDown = true;
            _activeLeftDownArgs = mb;
            // 在 Popup.OnPreviewMouseLeftButtonDown 执行 HideWindow/ReleasePopupCapture 之前预先采样命中锚点，
            // 避免释放捕获或隐藏浮层窗导致 MouseDevice.ActiveSource 变动
            var anchor = _popup.IsOpen ? ActiveAnchor : null;
            _pointerDownAnchor = anchor is not null && _isPointerOver(anchor, mb) ? anchor : null;
            return;
        }

        if (_awaitingMatchingDown && input is MouseEventArgs && !_isLeftButtonPressed())
        {
            ClearSuppression();
            return;
        }

        if (input is KeyEventArgs && !_popup.IsOpen && _suppressedAnchor is not null)
            ClearSuppression();
    }

    private void OnPostProcessInput(object sender, ProcessInputEventArgs e)
    {
        if (e.StagingItem.Input is not MouseButtonEventArgs { ChangedButton: MouseButton.Left } mb)
            return;

        if (mb.RoutedEvent == Mouse.MouseDownEvent
            || (mb.RoutedEvent == Mouse.PreviewMouseDownEvent && mb.Handled))
        {
            if (_suppressedAnchor is not null && !_awaitingMatchingDown)
                _matchedDownCompleted = true;
            return;
        }

        if (mb.RoutedEvent == Mouse.MouseUpEvent
            || (mb.RoutedEvent == Mouse.PreviewMouseUpEvent && mb.Handled))
        {
            // Mouse.MouseUpEvent 的 PostProcessInput 晚于 ButtonBase.OnMouseLeftButtonUp -> Click 执行：
            // 若用户在按钮内抬起，TryBeginOpen 已消费抑制；若拖离按钮抬起未触发 Click，则在此立刻清零，绝不吞掉下次点击。
            _leftButtonLogicallyDown = false;
            _activeLeftDownArgs = null;
            _pointerDownAnchor = null;
            ClearSuppression();
        }
    }

    private static bool IsPhysicalPrimaryButtonPressed()
    {
        var primaryVk = GetSystemMetrics(SM_SWAPBUTTON) != 0 ? VK_RBUTTON : VK_LBUTTON;
        return (GetAsyncKeyState(primaryVk) & 0x8000) != 0;
    }

    private static bool DefaultIsLeftButtonPressed()
        => Mouse.LeftButton == MouseButtonState.Pressed || IsPhysicalPrimaryButtonPressed();

    private static bool DefaultIsPointerOver(FrameworkElement anchor, MouseEventArgs? activeMouseArgs)
    {
        if (!anchor.IsVisible || !anchor.IsLoaded)
            return false;

        var size = anchor.RenderSize;
        if (size.Width <= 0 || size.Height <= 0)
            return false;

        if (PresentationSource.FromVisual(anchor) is null)
            return false;

        Point pt;
        if (activeMouseArgs is not null && activeMouseArgs.MouseDevice.ActiveSource is not null)
        {
            pt = activeMouseArgs.GetPosition(anchor);
        }
        else if (Mouse.PrimaryDevice.ActiveSource is not null)
        {
            pt = Mouse.GetPosition(anchor);
        }
        else if (IsPhysicalPrimaryButtonPressed() && GetCursorPos(out var screenPt))
        {
            try
            {
                pt = anchor.PointFromScreen(new Point(screenPt.X, screenPt.Y));
            }
            catch
            {
                return false;
            }
        }
        else
        {
            return false;
        }

        return pt.X >= 0 && pt.Y >= 0 && pt.X <= size.Width && pt.Y <= size.Height;
    }
}
