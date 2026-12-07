using System.Reflection;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Shell;
using SerialTool.App.Controls;

namespace SerialTool.Core.Tests;

/// <summary>
/// <see cref="PopupToggleGuard"/> 确定性开关状态机与全应用浮层（<see cref="InlineBaudComboBox"/>、
/// <see cref="PaletteFlyout"/> / 嵌套字号选单、<see cref="QuickColorPopover"/>、<see cref="UpdateFlyout"/>）
/// 回归测试：覆盖快点（&lt;Fade 155ms）、慢按（&gt;400ms）、拖离取消、丢失抬起、即时重开与多锚点切换。
/// 所有 WPF 用例均在隔离后台 STA 线程的不可激活离屏测试窗中运行，零焦点抢占、零 Config 污染。
/// </summary>
[Collection("ProcessExclusive")]
public class PopupToggleGuardTests
{
    private static void RunOnSta(Action<Window> body) => WpfStaTestHost.RunOnSta(body, width: 480, height: 360);

    private static void PumpDispatcher(int ms = 35) => WpfStaTestHost.PumpDispatcher(ms);

    private static (Button Trigger, Popup Popup, PopupToggleGuard Guard) MountFadePopupHarness(
        Window host,
        Func<bool> isLeftPressed,
        Func<bool> isPointerOverTrigger)
    {
        var trigger = new Button { Content = "Trigger", Width = 120, Height = 32 };
        var popup = new Popup
        {
            PlacementTarget = trigger,
            Placement = PlacementMode.Bottom,
            StaysOpen = false,
            AllowsTransparency = true,
            PopupAnimation = PopupAnimation.Fade,
            Child = new Border { Width = 140, Height = 80, Background = Brushes.White }
        };
        var panel = new StackPanel();
        panel.Children.Add(trigger);
        panel.Children.Add(popup);

        host.Content = panel;
        host.Show();
        PumpDispatcher(30);

        var guard = new PopupToggleGuard(
            popup,
            panel,
            () => trigger,
            isLeftPressed,
            (el, _) => isPointerOverTrigger() && ReferenceEquals(el, trigger));
        return (trigger, popup, guard);
    }

    [Fact]
    public void FastClickBeforeFadeClosed_StaysClosed_AndImmediateReopenWorks()
    {
        RunOnSta(host =>
        {
            var leftPressed = false;
            var overTrigger = false;
            var (trigger, popup, guard) = MountFadePopupHarness(host, () => leftPressed, () => overTrigger);
            using var _ = guard;

            var closedEventCount = 0;
            popup.Closed += (_, _) => closedEventCount++;

            // 1. 首次点击打开
            Assert.True(guard.TryBeginOpen(trigger));
            popup.IsOpen = true;
            PumpDispatcher(40);
            Assert.True(popup.IsOpen);

            // 2. 再次快速点击（30ms，远早于 PopupAnimation=Fade 的 150ms _asyncDestroy / Closed 触发时机）
            leftPressed = true;
            overTrigger = true;
            guard.NotifyPointerDownForTest();
            popup.IsOpen = false; // 模拟 WPF StaysOpen=False 在 MouseLeftButtonDown 瞬间被动关闭
            guard.NotifyPointerDownCompletedForTest();

            PumpDispatcher(30);
            Assert.Equal(0, closedEventCount); // 证实 Fade 模式下此时 Popup.Closed 尚未触发
            Assert.True(guard.HasPendingSuppression);

            // 抬起触发 Click：必须保持关闭，绝不重弹
            leftPressed = false;
            Assert.False(guard.TryBeginOpen(trigger));
            guard.NotifyPointerUpCompletedForTest();
            Assert.False(popup.IsOpen);
            Assert.False(guard.HasPendingSuppression);

            // 3. 关闭后立即再次点击（无需等待任何 180ms 死区）：立刻重新打开
            Assert.True(guard.TryBeginOpen(trigger));
            popup.IsOpen = true;
            PumpDispatcher(30);
            Assert.True(popup.IsOpen);
        });
    }

    [Fact]
    public void SlowHoldClickPastFadeAndOld180msWindow_StillStaysClosed()
    {
        RunOnSta(host =>
        {
            var leftPressed = false;
            var overTrigger = false;
            var (trigger, popup, guard) = MountFadePopupHarness(host, () => leftPressed, () => overTrigger);
            using var _ = guard;

            var closedEventCount = 0;
            popup.Closed += (_, _) => closedEventCount++;

            // 打开
            Assert.True(guard.TryBeginOpen(trigger));
            popup.IsOpen = true;
            PumpDispatcher(40);
            Assert.True(popup.IsOpen);

            // 按住触发按钮长达 420ms（远超 Fade 150ms 与旧版 180ms 阈值）后才松开
            leftPressed = true;
            overTrigger = true;
            guard.NotifyPointerDownForTest();
            popup.IsOpen = false;
            guard.NotifyPointerDownCompletedForTest();

            PumpDispatcher(420);
            Assert.True(closedEventCount >= 1); // Popup.Closed 早已触发完毕
            Assert.True(guard.HasPendingSuppression);

            // 松开后 Click 仍必须被精准抑制，保持关闭
            leftPressed = false;
            Assert.False(guard.TryBeginOpen(trigger));
            guard.NotifyPointerUpCompletedForTest();
            Assert.False(popup.IsOpen);

            // 紧接着下一次点击立即重开
            Assert.True(guard.TryBeginOpen(trigger));
            popup.IsOpen = true;
            PumpDispatcher(30);
            Assert.True(popup.IsOpen);
        });
    }

    [Fact]
    public void PressOnTriggerThenDragOffAndRelease_DoesNotEatNextClick()
    {
        RunOnSta(host =>
        {
            var leftPressed = false;
            var overTrigger = false;
            var (trigger, popup, guard) = MountFadePopupHarness(host, () => leftPressed, () => overTrigger);
            using var _ = guard;

            Assert.True(guard.TryBeginOpen(trigger));
            popup.IsOpen = true;
            PumpDispatcher(30);

            // 在触发器上按下（被动收起），但用户拖离按钮后在空白处抬起（不触发 Button.Click）
            leftPressed = true;
            overTrigger = true;
            guard.NotifyPointerDownForTest();
            popup.IsOpen = false;
            guard.NotifyPointerDownCompletedForTest();
            Assert.True(guard.HasPendingSuppression);

            overTrigger = false;
            leftPressed = false;
            guard.NotifyPointerUpCompletedForTest();
            Assert.False(guard.HasPendingSuppression);

            // 下一次点击触发器必须首次即打开，不被遗留状态误吞
            Assert.True(guard.TryBeginOpen(trigger));
            popup.IsOpen = true;
            PumpDispatcher(30);
            Assert.True(popup.IsOpen);
        });
    }

    [Fact]
    public void LostMouseUpOutsideWindow_NextPointerDownClearsStaleSuppression()
    {
        RunOnSta(host =>
        {
            var leftPressed = false;
            var overTrigger = false;
            var (trigger, popup, guard) = MountFadePopupHarness(host, () => leftPressed, () => overTrigger);
            using var _ = guard;

            Assert.True(guard.TryBeginOpen(trigger));
            popup.IsOpen = true;
            PumpDispatcher(30);

            // 按下关闭，随后模拟抬起发生在窗口外部未收到 MouseUp
            leftPressed = true;
            overTrigger = true;
            guard.NotifyPointerDownForTest();
            popup.IsOpen = false;
            guard.NotifyPointerDownCompletedForTest();
            Assert.True(guard.HasPendingSuppression);

            // 新一轮按下到达时立即清理残留抑制，抬起 Click 正常打开
            guard.NotifyPointerDownForTest();
            Assert.False(guard.HasPendingSuppression);
            leftPressed = false;
            Assert.True(guard.TryBeginOpen(trigger));
            popup.IsOpen = true;
            PumpDispatcher(30);
            Assert.True(popup.IsOpen);
        });
    }

    [Fact]
    public void ClickOutsidePopupThenImmediateTriggerClick_OpensWithoutDelay()
    {
        RunOnSta(host =>
        {
            var leftPressed = false;
            var overTrigger = false;
            var (trigger, popup, guard) = MountFadePopupHarness(host, () => leftPressed, () => overTrigger);
            using var _ = guard;

            Assert.True(guard.TryBeginOpen(trigger));
            popup.IsOpen = true;
            PumpDispatcher(30);

            // 点击弹层外部空白区域（指针不在 trigger 内）关闭弹层
            leftPressed = true;
            overTrigger = false;
            guard.NotifyPointerDownForTest();
            popup.IsOpen = false;
            guard.NotifyPointerDownCompletedForTest();
            leftPressed = false;
            guard.NotifyPointerUpCompletedForTest();
            Assert.False(guard.HasPendingSuppression);

            // 立刻点击触发器（仍在 150ms Fade 期间）：必须立即打开
            Assert.True(guard.TryBeginOpen(trigger));
            popup.IsOpen = true;
            PumpDispatcher(30);
            Assert.True(popup.IsOpen);
        });
    }

    [Fact]
    public void MultiAnchor_SameAnchorCloses_DifferentAnchorSwitchesInOneClick()
    {
        RunOnSta(host =>
        {
            var anchorA = new Button { Content = "TX", Width = 60, Height = 28 };
            var anchorB = new Button { Content = "RX", Width = 60, Height = 28 };
            var popup = new Popup
            {
                Placement = PlacementMode.Bottom,
                StaysOpen = false,
                AllowsTransparency = true,
                PopupAnimation = PopupAnimation.Fade,
                Child = new Border { Width = 140, Height = 80, Background = Brushes.White }
            };
            var panel = new StackPanel();
            panel.Children.Add(anchorA);
            panel.Children.Add(anchorB);
            panel.Children.Add(popup);
            host.Content = panel;
            host.Show();
            PumpDispatcher(30);

            FrameworkElement? hovered = null;
            var leftPressed = false;
            using var guard = new PopupToggleGuard(popup, panel, null, () => leftPressed, (el, _) => ReferenceEquals(hovered, el));

            // 1. 点击 A 打开
            Assert.True(guard.TryBeginOpen(anchorA));
            popup.PlacementTarget = anchorA;
            popup.IsOpen = true;
            PumpDispatcher(30);
            Assert.Same(anchorA, guard.ActiveAnchor);

            // 2. 在 A 打开状态下直接点击 B：MouseDown 落于 B（不在 A 上）-> 不抑制 -> Click B 单击无缝切换至 B
            hovered = anchorB;
            leftPressed = true;
            guard.NotifyPointerDownForTest();
            popup.IsOpen = false;
            guard.NotifyPointerDownCompletedForTest();
            Assert.False(guard.HasPendingSuppression);

            leftPressed = false;
            Assert.True(guard.TryBeginOpen(anchorB));
            popup.PlacementTarget = anchorB;
            popup.IsOpen = true;
            guard.NotifyPointerUpCompletedForTest();
            PumpDispatcher(30);
            Assert.True(popup.IsOpen);
            Assert.Same(anchorB, guard.ActiveAnchor);

            // 3. 再次点击 B（同一锚点）：被动关闭 -> Click B 被抑制 -> 保持关闭
            hovered = anchorB;
            leftPressed = true;
            guard.NotifyPointerDownForTest();
            popup.IsOpen = false;
            guard.NotifyPointerDownCompletedForTest();
            PumpDispatcher(30);
            Assert.True(guard.HasPendingSuppression);

            leftPressed = false;
            Assert.False(guard.TryBeginOpen(anchorB));
            guard.NotifyPointerUpCompletedForTest();
            Assert.False(popup.IsOpen);

            // 4. 程序化 UIA 切换：A 已打开时直接 TryBeginOpen(B) 应先收起旧锚点并允许打开 B
            Assert.True(guard.TryBeginOpen(anchorA));
            popup.PlacementTarget = anchorA;
            popup.IsOpen = true;
            PumpDispatcher(20);
            Assert.True(guard.TryBeginOpen(anchorB));
            Assert.Same(anchorB, guard.ActiveAnchor);
            Assert.False(popup.IsOpen);
        });
    }

    [Fact]
    public void InlineBaudComboBox_RealToggleCycle_OpenCloseAndImmediateReopen()
    {
        RunOnSta(host =>
        {
            var box = new InlineBaudComboBox { Width = 240 };
            host.Content = new StackPanel { Children = { box } };
            host.Show();
            PumpDispatcher(30);

            var triggerBtn = Assert.IsType<Button>(box.FindName("TriggerBtn"));
            var menuPopup = Assert.IsType<Popup>(box.FindName("MenuPopup"));

            // 第 1 次点击：打开
            triggerBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, triggerBtn));
            PumpDispatcher(30);
            Assert.True(box.IsDropDownOpen);

            // 第 2 次点击（弹层仍处于打开态，如 UIA/后台点击）：关闭并保持关闭
            triggerBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, triggerBtn));
            PumpDispatcher(30);
            Assert.False(box.IsDropDownOpen);

            // 第 3 次点击（关闭后立即重开，无 180ms 死区）：立刻打开
            triggerBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, triggerBtn));
            PumpDispatcher(30);
            Assert.True(box.IsDropDownOpen);

            // 模拟程序化 CloseDropDown() 后紧接着点击：立即打开，无误抑制
            box.CloseDropDown();
            Assert.False(menuPopup.IsOpen);
            triggerBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, triggerBtn));
            PumpDispatcher(30);
            Assert.True(box.IsDropDownOpen);
        });
    }

    [Fact]
    public void PaletteFlyout_ToggleAndNestedChevronFontMenu_OpenOnReleaseAndToggleCleanly()
    {
        RunOnSta(host =>
        {
            var paletteBtn = new Button { Content = "Palette", Width = 30, Height = 30 };
            var flyout = new PaletteFlyout();
            var panel = new StackPanel();
            panel.Children.Add(paletteBtn);
            panel.Children.Add(flyout);
            host.Content = panel;
            host.Show();
            PumpDispatcher(40);

            // 1. 调色盘主浮层：点击打开 -> 再次点击关闭 -> 立即点击重新打开
            flyout.Toggle(paletteBtn);
            PumpDispatcher(40);
            Assert.True(flyout.IsOpen);

            flyout.Toggle(paletteBtn);
            PumpDispatcher(40);
            Assert.False(flyout.IsOpen);

            flyout.Toggle(paletteBtn);
            PumpDispatcher(180); // 等待 PopupAnimation=Fade 的 HostPopup_Opened 与 FontSeg 重建布局完成
            Assert.True(flyout.IsOpen);

            // 2. 嵌套「其他 ⌄」字号选单：按下阶段绝不提前打开（防止 Popup.OnPreviewMouseLeftButtonUp 瞬间收起）
            var fontSeg = Assert.IsType<SegmentedControl>(flyout.FindName("FontSeg"));
            var fontMenuPopup = Assert.IsType<Popup>(flyout.FindName("FontMenuPopup"));
            var otherSlot = FindDescendantBorders(fontSeg).Last(b => b.Cursor == Cursors.Hand);
            Assert.False(fontMenuPopup.IsOpen);

            otherSlot.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, Environment.TickCount, MouseButton.Left)
            {
                RoutedEvent = UIElement.MouseLeftButtonDownEvent,
                Source = otherSlot
            });
            Assert.False(fontMenuPopup.IsOpen); // 按下瞬间绝不提前弹开

            // 通过无障碍 InvokePattern 激活「其他 ⌄」（与鼠标在槽内抬起走同一 ActivateSlot -> OnFontSegmentClicked 路径）
            var otherPeer = UIElementAutomationPeer.CreatePeerForElement(otherSlot);
            var invoke = Assert.IsAssignableFrom<IInvokeProvider>(otherPeer!.GetPattern(PatternInterface.Invoke));
            invoke.Invoke();
            PumpDispatcher(40);
            Assert.True(fontMenuPopup.IsOpen);
            Assert.True(flyout.IsOpen); // 父调色盘保持打开

            // 再次激活「其他 ⌄」：收起字号选单且主调色盘仍保持打开
            invoke.Invoke();
            PumpDispatcher(40);
            Assert.False(fontMenuPopup.IsOpen);
            Assert.True(flyout.IsOpen);

            // 立即再次激活（无 180ms 死区）：立刻重新打开
            invoke.Invoke();
            PumpDispatcher(40);
            Assert.True(fontMenuPopup.IsOpen);
            Assert.True(flyout.IsOpen);
        });
    }

    [Fact]
    public void QuickColorPopover_And_UpdateFlyout_ChromeHitTest_WorkCleanly()
    {
        RunOnSta(host =>
        {
            var txBtn = new Button { Content = "TX", Width = 60, Height = 28 };
            var rxBtn = new Button { Content = "RX", Width = 60, Height = 28 };
            var pop = new QuickColorPopover();
            var updateFlyout = new UpdateFlyout();

            var root = new Grid();
            var stack = new StackPanel { Children = { txBtn, rxBtn, pop } };
            root.Children.Add(stack);
            root.Children.Add(updateFlyout);
            host.Content = root;
            host.Show();
            PumpDispatcher(40);

            // QuickColorPopover: 同锚点开关 & 不同锚点直接切换
            Assert.True(pop.Open(txBtn, "TX", "#007AFF", "#007AFF", _ => { }));
            PumpDispatcher(30);
            Assert.True(pop.IsOpen);

            Assert.False(pop.Open(txBtn, "TX", "#007AFF", "#007AFF", _ => { }));
            PumpDispatcher(30);
            Assert.False(pop.IsOpen);

            Assert.True(pop.Open(txBtn, "TX", "#007AFF", "#007AFF", _ => { }));
            PumpDispatcher(20);
            Assert.True(pop.Open(rxBtn, "RX", "#34C759", "#34C759", _ => { }));
            PumpDispatcher(30);
            Assert.True(pop.IsOpen);
            Assert.Same(rxBtn, pop.ToggleGuard.ActiveAnchor);
            pop.Close();

            // UpdateFlyout: DismissBackdrop 与 CardWrap 必须声明 IsHitTestVisibleInChrome=True，确保覆盖顶栏 44px 时点击更新按钮可正常关闭而非触发窗口拖动
            var backdrop = Assert.IsType<Border>(updateFlyout.FindName("DismissBackdrop"));
            var cardWrap = Assert.IsType<Grid>(updateFlyout.FindName("CardWrap"));
            Assert.True(WindowChrome.GetIsHitTestVisibleInChrome(backdrop));
            Assert.True(WindowChrome.GetIsHitTestVisibleInChrome(cardWrap));

            updateFlyout.Toggle(txBtn);
            Assert.True(updateFlyout.IsOpen);
            Assert.Equal(Visibility.Visible, updateFlyout.Visibility);

            backdrop.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, Environment.TickCount, MouseButton.Left)
            {
                RoutedEvent = UIElement.MouseLeftButtonDownEvent,
                Source = backdrop
            });
            Assert.False(updateFlyout.IsOpen);
            Assert.Equal(Visibility.Collapsed, updateFlyout.Visibility);

            updateFlyout.Toggle(txBtn);
            Assert.True(updateFlyout.IsOpen);
            updateFlyout.Toggle(txBtn);
            Assert.False(updateFlyout.IsOpen);
        });
    }

    [Fact]
    public void CloseBeforePreviewMouseDown_Path2_PreservesSuppression_AndRecoversIfAbandoned()
    {
        RunOnSta(host =>
        {
            var leftPressed = false;
            var overTrigger = false;
            var (trigger, popup, guard) = MountFadePopupHarness(host, () => leftPressed, () => overTrigger);
            using var _ = guard;

            // Path 2a: 模拟 WM_CAPTURECHANGED / OnLostMouseCapture 在 PreviewMouseDownEvent 之前先关闭弹层
            Assert.True(guard.TryBeginOpen(trigger));
            popup.IsOpen = true;
            PumpDispatcher(30);

            leftPressed = true;
            overTrigger = true;
            popup.IsOpen = false; // 未先调用 NotifyPointerDownForTest（代表先于 PreviewMouseDownEvent 关闭）
            Assert.True(guard.HasPendingSuppression);

            // 紧接着配对的 PreviewMouseDownEvent 到达：绝不能误清除抑制！
            var ts = Environment.TickCount;
            var downArgs = new MouseButtonEventArgs(Mouse.PrimaryDevice, ts, MouseButton.Left)
            {
                RoutedEvent = Mouse.PreviewMouseDownEvent,
                Source = trigger
            };
            guard.NotifyPointerDownForTest(downArgs);
            guard.NotifyPointerDownCompletedForTest();
            Assert.True(guard.HasPendingSuppression);

            // 同一按压的同时间戳重入 PreviewMouseDownEvent 也绝不能误清除抑制
            var dupDown = new MouseButtonEventArgs(Mouse.PrimaryDevice, ts, MouseButton.Left)
            {
                RoutedEvent = Mouse.PreviewMouseDownEvent,
                Source = trigger
            };
            guard.NotifyPointerDownForTest(dupDown);
            Assert.True(guard.HasPendingSuppression);

            // 抬起触发 Click：保持关闭
            leftPressed = false;
            Assert.False(guard.TryBeginOpen(trigger));
            guard.NotifyPointerUpCompletedForTest();
            Assert.False(popup.IsOpen);

            // 紧接着立即点击：立刻重开
            Assert.True(guard.TryBeginOpen(trigger));
            popup.IsOpen = true;
            PumpDispatcher(30);
            Assert.True(popup.IsOpen);

            // Path 2b: 弹层先于 PreviewMouseDownEvent 关闭，但按压随后在外部被放弃（未收到匹配按下，物理按键已释放）
            leftPressed = true;
            overTrigger = true;
            popup.IsOpen = false;
            Assert.True(guard.HasPendingSuppression);

            leftPressed = false;
            var mainSrc = (HwndSource)PresentationSource.FromVisual(host)!;
            SendRawMouse(mainSrc, 10, 10, "Activate, AbsoluteMove", ts + 200);
            Assert.False(guard.HasPendingSuppression);
            Assert.True(guard.TryBeginOpen(trigger));
        });
    }

    [Fact]
    public void RealWpfInput_InlineBaudComboBox_CapturedPopupDown_FastSlowAndSameTimestampReplay()
    {
        RunOnSta(host =>
        {
            var baudBox = new InlineBaudComboBox
            {
                Width = 200,
                VerticalAlignment = VerticalAlignment.Top,
                HorizontalAlignment = HorizontalAlignment.Left,
                Margin = new Thickness(20, 40, 0, 0)
            };
            host.Content = new Grid { Background = Brushes.White, Children = { baudBox } };
            host.Show();
            PumpDispatcher(50);

            var mainSrc = (HwndSource)PresentationSource.FromVisual(host)!;
            var triggerBtn = Assert.IsType<Button>(baudBox.FindName("TriggerBtn"));
            var menuPopup = Assert.IsType<Popup>(baudBox.FindName("MenuPopup"));

            // 1. 打开下拉弹层（不 mock PopupToggleGuard、不 mock DefaultIsPointerOver、不 mock InputManager）
            triggerBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, triggerBtn));
            PumpDispatcher(190);
            Assert.True(menuPopup.IsOpen);

            // 2. 通过真实 InputManager + 真实 DefaultIsPointerOver + 真实 Popup.OnPreviewMouseLeftButtonDown 执行跨 HWND 点击关闭
            var (popSrc, popRoot) = GetPopupSourceAndRoot(menuPopup);
            var ts1 = Environment.TickCount;
            ProcessCapturedPopupMouseDown(menuPopup, popRoot, popSrc, triggerBtn, ts1);
            Assert.False(menuPopup.IsOpen);
            Assert.True(baudBox.ToggleGuard.HasPendingSuppression);

            // 即使同一按压在主窗又收到同时间戳的 PreviewMouseDownEvent，也不得误清抑制
            var (tx, ty, _) = GetCenterInClient(triggerBtn, mainSrc.Handle);
            SendRawMouse(mainSrc, tx, ty, "Activate, AbsoluteMove", ts1);
            SendRawMouse(mainSrc, tx, ty, "Button1Press", ts1);
            Assert.True(baudBox.ToggleGuard.HasPendingSuppression);

            // 40ms 快速点击释放（早于 Fade 150ms Closed）：必须保持关闭
            PumpDispatcher(40);
            triggerBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, triggerBtn));
            SendRawMouse(mainSrc, tx, ty, "Button1Release", ts1 + 40);
            Assert.False(menuPopup.IsOpen);
            Assert.False(baudBox.ToggleGuard.HasPendingSuppression);

            // 3. 关闭后立即再次点击：立刻重新打开
            triggerBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, triggerBtn));
            PumpDispatcher(190);
            Assert.True(menuPopup.IsOpen);

            // 4. 420ms 慢按释放（远超 Fade 150ms + 旧 180ms 阈值）：仍保持关闭
            (popSrc, popRoot) = GetPopupSourceAndRoot(menuPopup);
            var ts2 = ts1 + 600;
            ProcessCapturedPopupMouseDown(menuPopup, popRoot, popSrc, triggerBtn, ts2);
            PumpDispatcher(420);
            Assert.False(menuPopup.IsOpen);
            Assert.True(baudBox.ToggleGuard.HasPendingSuppression);

            triggerBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, triggerBtn));
            SendRawMouse(mainSrc, tx, ty, "Button1Release", ts2 + 420);
            Assert.False(menuPopup.IsOpen);
        });
    }

    [Fact]
    public void RealWpfInput_PaletteFlyout_WindowChrome_NestedFontMenu_AndUpdateFlyoutNcHitTest()
    {
        RunOnSta(host =>
        {
            host.WindowStyle = WindowStyle.SingleBorderWindow;
            WindowChrome.SetWindowChrome(host, new WindowChrome
            {
                CaptionHeight = 44,
                ResizeBorderThickness = new Thickness(6),
                GlassFrameThickness = new Thickness(0, 0, 0, 1),
                CornerRadius = new CornerRadius(0),
                UseAeroCaptionButtons = false
            });

            var paletteBtn = new Button
            {
                Content = "P",
                Width = 30,
                Height = 30,
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(0, 0, 40, 0)
            };
            WindowChrome.SetIsHitTestVisibleInChrome(paletteBtn, true);

            var updateBtn = new Button
            {
                Content = "U",
                Width = 30,
                Height = 30,
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(0, 0, 80, 0)
            };
            WindowChrome.SetIsHitTestVisibleInChrome(updateBtn, true);

            var paletteFlyout = new PaletteFlyout();
            var updateFlyout = new UpdateFlyout();
            paletteBtn.Click += (_, _) => paletteFlyout.Toggle(paletteBtn);
            updateBtn.Click += (_, _) => updateFlyout.Toggle(updateBtn);

            var root = new Grid();
            root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(44) });
            root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });

            var titleGrid = new Grid { Background = Brushes.LightGray };
            titleGrid.Children.Add(updateBtn);
            titleGrid.Children.Add(paletteBtn);
            titleGrid.Children.Add(paletteFlyout);
            Grid.SetRow(titleGrid, 0);
            root.Children.Add(titleGrid);

            Grid.SetRow(updateFlyout, 0);
            Grid.SetRowSpan(updateFlyout, 2);
            Panel.SetZIndex(updateFlyout, 120);
            root.Children.Add(updateFlyout);

            host.Content = root;
            host.Show();
            PumpDispatcher(60);

            var mainSrc = (HwndSource)PresentationSource.FromVisual(host)!;
            var palettePopup = Assert.IsType<Popup>(paletteFlyout.FindName("HostPopup"));
            var fontMenuPopup = Assert.IsType<Popup>(paletteFlyout.FindName("FontMenuPopup"));
            var fontSeg = Assert.IsType<SegmentedControl>(paletteFlyout.FindName("FontSeg"));

            // 1. 打开 PaletteFlyout，用真实 RawMouseInputReport 点击嵌套「其他 ⌄」槽位
            paletteBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, paletteBtn));
            PumpDispatcher(200);
            Assert.True(palettePopup.IsOpen);

            var (palSrc, palRoot) = GetPopupSourceAndRoot(palettePopup);
            var otherSlot = FindDescendantBorders(fontSeg).Last(b => b.Cursor == Cursors.Hand);
            var (ox, oy, _) = GetCenterInClient(otherSlot, palSrc.Handle);

            var ts = Environment.TickCount;
            SendRawMouse(palSrc, ox, oy, "Activate, AbsoluteMove", ts);
            SendRawMouse(palSrc, ox, oy, "Button1Press", ts);
            Assert.False(fontMenuPopup.IsOpen); // 按下瞬间绝不提前弹开
            PumpDispatcher(40);
            SendRawMouse(palSrc, ox, oy, "Button1Release", ts + 40);
            PumpDispatcher(190);
            Assert.True(fontMenuPopup.IsOpen);  // 抬起后稳定保持打开
            Assert.True(palettePopup.IsOpen);   // 父调色盘保持打开

            // 2. 再次真实点击「其他 ⌄」（40ms 快点）：收起字号选单且不重弹，父调色盘保持打开
            var (fontSrc, fontRoot) = GetPopupSourceAndRoot(fontMenuPopup);
            var ts2 = ts + 300;
            ProcessCapturedPopupMouseDown(fontMenuPopup, fontRoot, fontSrc, otherSlot, ts2);
            Assert.False(fontMenuPopup.IsOpen);
            Assert.True(paletteFlyout.FontMenuToggleGuard.HasPendingSuppression);
            SendRawMouse(palSrc, ox, oy, "Activate, AbsoluteMove", ts2);
            SendRawMouse(palSrc, ox, oy, "Button1Press", ts2);
            PumpDispatcher(40);
            SendRawMouse(palSrc, ox, oy, "Button1Release", ts2 + 40);
            PumpDispatcher(40);
            Assert.False(fontMenuPopup.IsOpen);
            Assert.True(palettePopup.IsOpen);

            // 3. 立即第 3 次点击「其他 ⌄」：立即重新打开
            var ts3 = ts2 + 100;
            SendRawMouse(palSrc, ox, oy, "Button1Press", ts3);
            PumpDispatcher(30);
            SendRawMouse(palSrc, ox, oy, "Button1Release", ts3 + 30);
            PumpDispatcher(190);
            Assert.True(fontMenuPopup.IsOpen);

            // 4. 在 WindowChrome 标题栏再次点击 PaletteBtn（40ms 快点）：收起 PaletteFlyout 且不重弹
            (palSrc, palRoot) = GetPopupSourceAndRoot(palettePopup);
            var ts4 = ts3 + 300;
            ProcessCapturedPopupMouseDown(palettePopup, palRoot, palSrc, paletteBtn, ts4);
            Assert.False(palettePopup.IsOpen);
            Assert.True(paletteFlyout.HostToggleGuard.HasPendingSuppression);
            PumpDispatcher(40);
            paletteBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, paletteBtn));
            var (px, py, pScreen) = GetCenterInClient(paletteBtn, mainSrc.Handle);
            SendRawMouse(mainSrc, px, py, "Activate, AbsoluteMove", ts4 + 40);
            SendRawMouse(mainSrc, px, py, "Button1Release", ts4 + 40);
            Assert.False(palettePopup.IsOpen);

            // 5. WindowChrome WM_NCHITTEST 验证：UpdateFlyout 打开时点击顶栏 UpdateBtn 返回 HTCLIENT(1) 并精准关闭
            var (ux, uy, uScreen) = GetCenterInClient(updateBtn, mainSrc.Handle);
            Assert.Equal((nint)1, SendMessage(mainSrc.Handle, WM_NCHITTEST, 0, MakeLParam(pScreen.X, pScreen.Y)));
            updateBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, updateBtn));
            PumpDispatcher(40);
            Assert.True(updateFlyout.IsOpen);
            Assert.Equal((nint)1, SendMessage(mainSrc.Handle, WM_NCHITTEST, 0, MakeLParam(uScreen.X, uScreen.Y)));

            SendRawMouse(mainSrc, ux, uy, "Activate, AbsoluteMove", ts4 + 120);
            SendRawMouse(mainSrc, ux, uy, "Button1Press", ts4 + 120);
            SendRawMouse(mainSrc, ux, uy, "Button1Release", ts4 + 150);
            Assert.False(updateFlyout.IsOpen);
        });
    }

    private const uint WM_NCHITTEST = 0x0084;

    [StructLayout(LayoutKind.Sequential)]
    private struct POINT { public int X, Y; }

    [DllImport("user32.dll")]
    private static extern nint SendMessage(nint hWnd, uint msg, nint wParam, nint lParam);

    [DllImport("user32.dll")]
    private static extern bool ScreenToClient(nint hWnd, ref POINT lpPoint);

    private static nint MakeLParam(int x, int y) => (nint)((y << 16) | (x & 0xFFFF));

    private static (int X, int Y, POINT Screen) GetCenterInClient(FrameworkElement el, nint targetHwnd)
    {
        var screen = el.PointToScreen(new Point(el.ActualWidth / 2, el.ActualHeight / 2));
        var sp = new POINT { X = (int)Math.Round(screen.X), Y = (int)Math.Round(screen.Y) };
        var cp = sp;
        ScreenToClient(targetHwnd, ref cp);
        return (cp.X, cp.Y, sp);
    }

    private static (HwndSource Source, UIElement Root) GetPopupSourceAndRoot(Popup popup)
    {
        var prField = typeof(Popup).GetField("_popupRoot", BindingFlags.Instance | BindingFlags.NonPublic)!;
        var scd = prField.GetValue(popup)!;
        var rootEl = scd as UIElement
                     ?? scd.GetType().GetProperty("Value", BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.Public)?.GetValue(scd) as UIElement
                     ?? scd.GetType().GetField("_value", BindingFlags.Instance | BindingFlags.NonPublic)?.GetValue(scd) as UIElement;
        Assert.NotNull(rootEl);
        var src = Assert.IsType<HwndSource>(PresentationSource.FromVisual(rootEl!));
        return (src, rootEl!);
    }

    private static void ForcePopupCaptureEngaged(Popup popup)
    {
        var cacheField = typeof(Popup).GetField("_cacheValid", BindingFlags.Instance | BindingFlags.NonPublic)!;
        var bv = (System.Collections.Specialized.BitVector32)cacheField.GetValue(popup)!;
        bv[0x1] = true;    // CaptureEngaged
        bv[0x200] = false; // IsIgnoringMouseEvents
        cacheField.SetValue(popup, bv);
    }

    private static void SendRawMouse(PresentationSource src, int x, int y, string actionNames, int timestamp)
    {
        var rawActionsType = typeof(MouseDevice).Assembly.GetType("System.Windows.Input.RawMouseActions")!;
        var actions = Enum.Parse(rawActionsType, actionNames);
        var reportType = typeof(MouseDevice).Assembly.GetType("System.Windows.Input.RawMouseInputReport")!;
        var ctor = reportType.GetConstructors(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic)[0];
        var report = ctor.Invoke(new object?[] { InputMode.Foreground, timestamp, src, actions, x, y, 0, IntPtr.Zero });
        var argsType = typeof(MouseDevice).Assembly.GetType("System.Windows.Input.InputReportEventArgs")!;
        var argsCtor = argsType.GetConstructors(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic)[0];
        var args = (InputEventArgs)argsCtor.Invoke(new object?[] { Mouse.PrimaryDevice, report });
        args.RoutedEvent = (RoutedEvent)typeof(InputManager).GetField("PreviewInputReportEvent", BindingFlags.Static | BindingFlags.NonPublic)!.GetValue(null)!;
        InputManager.Current.ProcessInput(args);
    }

    private static void ProcessCapturedPopupMouseDown(Popup popup, UIElement popupRoot, HwndSource popupSrc, FrameworkElement targetAnchor, int timestamp)
    {
        var (px, py, _) = GetCenterInClient(targetAnchor, popupSrc.Handle);
        SendRawMouse(popupSrc, px, py, "Activate, AbsoluteMove", timestamp);
        ForcePopupCaptureEngaged(popup);

        var down = new MouseButtonEventArgs(Mouse.PrimaryDevice, timestamp, MouseButton.Left)
        {
            RoutedEvent = Mouse.PreviewMouseDownEvent,
            Source = popupRoot
        };
        InputManager.Current.ProcessInput(down);
    }

    private static List<Border> FindDescendantBorders(DependencyObject root)
    {
        var result = new List<Border>();
        var queue = new Queue<DependencyObject>();
        queue.Enqueue(root);
        while (queue.Count > 0)
        {
            var cur = queue.Dequeue();
            var count = VisualTreeHelper.GetChildrenCount(cur);
            for (var i = 0; i < count; i++)
            {
                var child = VisualTreeHelper.GetChild(cur, i);
                if (child is Border b)
                    result.Add(b);
                queue.Enqueue(child);
            }
        }
        return result;
    }
}
