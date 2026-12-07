using System.IO;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Data;
using System.Windows.Input;
using System.Windows.Threading;
using SerialTool.App.Controls;
using SerialTool.App.Services;
using SerialTool.App.ViewModels;
using SerialTool.Backends;
using SerialTool.Backends.Serial;

namespace SerialTool.Core.Tests;

/// <summary>串行化进程级句柄计数测试与 WPF 渲染子系统初始化，避免并行启动 WPF 时干扰进程 HandleCount 采样。</summary>
[CollectionDefinition("ProcessExclusive", DisableParallelization = true)]
public sealed class ProcessExclusiveCollection { }

/// <summary>所有 WPF STA 单元测试共享的单例后台调度线程（避免跨 STA 线程访问 Application.Current 触发线程归属异常）。</summary>
internal static class WpfStaTestHost
{
    private static readonly object WpfTestLock = new();
    private static Dispatcher? _staDispatcher;

    private static Dispatcher EnsureStaDispatcher()
    {
        if (_staDispatcher is { HasShutdownStarted: false, HasShutdownFinished: false })
            return _staDispatcher;

        using var ready = new ManualResetEventSlim();
        Dispatcher? created = null;
        var thread = new Thread(() =>
        {
            created = Dispatcher.CurrentDispatcher;
            EnsureWpfAppResources();
            ready.Set();
            Dispatcher.Run();
        })
        {
            IsBackground = true,
            Name = "WpfUnitTestSTA"
        };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        if (!ready.Wait(TimeSpan.FromSeconds(10)) || created is null)
            throw new TimeoutException("WPF STA 测试调度线程初始化超时");

        _staDispatcher = created;
        return created;
    }

    private static Application EnsureWpfAppResources()
    {
        if (Application.Current is { } existing)
            return existing;

        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        app.Resources.MergedDictionaries.Add(new ResourceDictionary
        {
            Source = new Uri("pack://application:,,,/SerialTool.App;component/Themes/Icons.xaml")
        });
        app.Resources.MergedDictionaries.Add(new ResourceDictionary
        {
            Source = new Uri("pack://application:,,,/SerialTool.App;component/Themes/DesignSystem.xaml")
        });
        Appearance.Instance.ApplyAllToApplication(app);
        return app;
    }

    public static void RunOnSta(Action<Window> body, double width = 340, double height = 220)
    {
        lock (WpfTestLock)
        {
            var dispatcher = EnsureStaDispatcher();
            Exception? failure = null;
            dispatcher.Invoke(() =>
            {
                Window? host = null;
                try
                {
                    host = new Window
                    {
                        Width = width,
                        Height = height,
                        Left = -10000,
                        Top = -10000,
                        ShowActivated = false,
                        ShowInTaskbar = false,
                        WindowStyle = WindowStyle.None,
                    };
                    body(host);
                }
                catch (Exception ex)
                {
                    failure = ex;
                }
                finally
                {
                    if (host is not null)
                    {
                        try { host.Close(); } catch { /* ignore */ }
                    }
                }
            });

            if (failure is not null)
                System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(failure).Throw();
        }
    }

    public static void PumpDispatcher(int ms = 40)
    {
        var frame = new DispatcherFrame();
        var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(ms) };
        timer.Tick += (_, _) =>
        {
            timer.Stop();
            frame.Continue = false;
        };
        timer.Start();
        Dispatcher.PushFrame(frame);
    }
}

/// <summary>
/// InlineBaudComboBox 下拉弹层交互、UIA 无障碍模式与串口已连接状态下波特率实时热更新/回滚回归测试。
/// 所有 WPF 用例均在隔离后台 STA 线程、不可激活离屏测试窗中运行，零焦点抢占、零 Config 落盘污染。
/// </summary>
[Collection("ProcessExclusive")]
public class BaudComboBoxAndLiveReconfigTests
{
    private static void RunOnSta(Action<Window> body) => WpfStaTestHost.RunOnSta(body);

    private static void PumpDispatcher(int ms = 40) => WpfStaTestHost.PumpDispatcher(ms);

    private static InlineBaudComboBox MountBox(Window host, InlineBaudComboBox? box = null)
    {
        box ??= new InlineBaudComboBox { Width = 240 };
        host.Content = new StackPanel { Children = { box } };
        host.Show();
        PumpDispatcher(30);
        return box;
    }

    [Fact]
    public void TriggerButton_UsesReleaseClickMode_AndMouseDownDoesNotPrematurelyOpenPopup()
    {
        RunOnSta(host =>
        {
            var box = MountBox(host);
            var triggerBtn = Assert.IsType<Button>(box.FindName("TriggerBtn"));
            var menuPopup = Assert.IsType<Popup>(box.FindName("MenuPopup"));

            // 根因守卫：触发器必须采用 ClickMode.Release（鼠标释放后打开 StaysOpen=False 弹层），
            // 防止 MouseLeftButtonDown 瞬间打开后被紧随其后的 MouseLeftButtonUp 经 Popup.OnPreviewMouseButton 立即关闭。
            Assert.Equal(ClickMode.Release, triggerBtn.ClickMode);
            Assert.False(menuPopup.IsOpen);

            triggerBtn.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, Environment.TickCount, MouseButton.Left)
            {
                RoutedEvent = UIElement.MouseLeftButtonDownEvent,
                Source = triggerBtn
            });
            Assert.False(menuPopup.IsOpen);

            // 点击触发（Click = Release 完成后触发）：弹层可靠打开且保持展开
            triggerBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, triggerBtn));
            PumpDispatcher(40);
            Assert.True(menuPopup.IsOpen);
            Assert.True(box.IsDropDownOpen);
        });
    }

    [Fact]
    public void AutomationPeer_SupportsExpandCollapse_Value_AndPresetInvoke()
    {
        RunOnSta(host =>
        {
            var box = MountBox(host);
            var committed = new List<int>();
            box.BaudCommitted += (_, b) => committed.Add(b);

            var peer = UIElementAutomationPeer.CreatePeerForElement(box);
            Assert.NotNull(peer);
            Assert.Equal(AutomationControlType.ComboBox, peer!.GetAutomationControlType());

            var expandCollapse = Assert.IsAssignableFrom<IExpandCollapseProvider>(peer.GetPattern(PatternInterface.ExpandCollapse));
            var valueProvider = Assert.IsAssignableFrom<IValueProvider>(peer.GetPattern(PatternInterface.Value));

            Assert.Equal(ExpandCollapseState.Collapsed, expandCollapse.ExpandCollapseState);
            Assert.Equal("115200", valueProvider.Value);

            expandCollapse.Expand();
            PumpDispatcher(40);
            Assert.Equal(ExpandCollapseState.Expanded, expandCollapse.ExpandCollapseState);
            Assert.True(box.IsDropDownOpen);

            // 验证展开后 UIA 子树能递归枚举出预设按钮与自定义输入框（保障后台无障碍自动化可读可操作）
            var allPeerIds = CollectAutomationIds(peer);
            Assert.Contains("BaudPreset_9600", allPeerIds);
            Assert.Contains("BaudPreset_115200", allPeerIds);
            Assert.Contains("BaudCustomInput", allPeerIds);
            Assert.Contains("BaudApplyBtn", allPeerIds);

            // 展开后子无障碍树可定位预设按钮并通过 InvokePattern 直接选定 9600
            var preset9600 = FindPresetButton(box, 9600);
            var presetPeer = UIElementAutomationPeer.CreatePeerForElement(preset9600);
            var invoke = Assert.IsAssignableFrom<IInvokeProvider>(presetPeer!.GetPattern(PatternInterface.Invoke));
            invoke.Invoke();
            PumpDispatcher(40);

            Assert.Equal(ExpandCollapseState.Collapsed, expandCollapse.ExpandCollapseState);
            Assert.Equal(9600, box.BaudValue);
            Assert.Equal("9600", box.BaudText);
            Assert.Equal("9600", valueProvider.Value);
            Assert.Equal(new[] { 9600 }, committed);

            // ValuePattern 合法写入与越界校验
            valueProvider.SetValue("57600");
            Assert.Equal(57600, box.BaudValue);
            Assert.Equal("57600", valueProvider.Value);
            Assert.Throws<ArgumentOutOfRangeException>(() => valueProvider.SetValue("10"));
            Assert.Equal(57600, box.BaudValue);
        });
    }

    [Fact]
    public void CustomBaudInput_ValidCommits_InvalidShowsErrorAndKeepsPopupOpen()
    {
        RunOnSta(host =>
        {
            var box = MountBox(host);
            var customInput = Assert.IsType<TextBox>(box.FindName("CustomInput"));
            var applyBtn = Assert.IsType<Button>(box.FindName("ApplyCustomBtn"));
            var errorHint = Assert.IsType<TextBlock>(box.FindName("ErrorHint"));
            var displayText = Assert.IsType<TextBlock>(box.FindName("DisplayText"));

            var committed = new List<int>();
            box.BaudCommitted += (_, b) => committed.Add(b);

            box.IsDropDownOpen = true;
            PumpDispatcher(30);
            Assert.True(box.IsDropDownOpen);

            // 非法值（点击应用）：显示错误提示并保持弹层打开
            customInput.Text = "12";
            applyBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, applyBtn));
            Assert.True(box.IsDropDownOpen);
            Assert.Equal(Visibility.Visible, errorHint.Visibility);
            Assert.Equal(115200, box.BaudValue);
            Assert.Empty(committed);

            // 非法值（在输入框按 Enter）：保持弹层打开、错误提示可见、全文选中，且不将焦点拉回 UserControl
            customInput.Text = "99999999";
            customInput.Focus();
            var inputSource = PresentationSource.FromVisual(customInput) ?? PresentationSource.FromVisual(box);
            Assert.NotNull(inputSource);
            customInput.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, inputSource!, Environment.TickCount, Key.Enter)
            {
                RoutedEvent = UIElement.PreviewKeyDownEvent,
                Source = customInput
            });
            Assert.True(box.IsDropDownOpen);
            Assert.Equal(Visibility.Visible, errorHint.Visibility);
            Assert.Equal("99999999", customInput.SelectedText);
            Assert.Same(customInput, FocusManager.GetFocusedElement(FocusManager.GetFocusScope(customInput)));
            Assert.NotSame(box, FocusManager.GetFocusedElement(host));
            Assert.False(box.IsFocused);
            Assert.Equal(115200, box.BaudValue);
            Assert.Empty(committed);

            // 合法自定义波特率（按 Enter）：关闭弹层、隐藏错误、更新显示、触发事件并将焦点交回控件
            customInput.Text = "921600";
            customInput.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, inputSource!, Environment.TickCount, Key.Enter)
            {
                RoutedEvent = UIElement.PreviewKeyDownEvent,
                Source = customInput
            });
            PumpDispatcher(30);
            Assert.False(box.IsDropDownOpen);
            Assert.Equal(Visibility.Collapsed, errorHint.Visibility);
            Assert.Same(box, FocusManager.GetFocusedElement(host));
            Assert.Equal(921600, box.BaudValue);
            Assert.Equal("921600", box.BaudText);
            Assert.Equal("921600", displayText.Text);
            Assert.Equal(new[] { 921600 }, committed);
        });
    }

    [Fact]
    public void ConnectedSerialPort_OpenBaudDropdown_AndChangePresetAndCustomBaudLiveWithoutReopen()
    {
        RunOnSta(host =>
        {
            var fake = new FakeSerialBackend();
            using var vm = new MainViewModel(fake, disablePersistence: true);
            var dev = new DeviceInfo("COM7", "COM7 · USB-SERIAL CH340");
            vm.PortItems.Add(dev);
            vm.SelectedDevice = dev;

            var box = new InlineBaudComboBox { Width = 240, DataContext = vm };
            box.SetBinding(InlineBaudComboBox.BaudValueProperty, new Binding(nameof(MainViewModel.BaudRate)) { Mode = BindingMode.TwoWay });
            box.SetBinding(InlineBaudComboBox.BaudTextProperty, new Binding(nameof(MainViewModel.BaudText)) { Mode = BindingMode.TwoWay });
            MountBox(host, box);

            // 1. 模拟用户点击「打开连接」成功连上串口
            var connectTask = vm.TogglePortCommand.ExecuteAsync(null);
            while (!connectTask.IsCompleted)
                PumpDispatcher(15);
            connectTask.GetAwaiter().GetResult();

            Assert.True(vm.IsPortOpen);
            Assert.Equal(1, fake.OpenCount);
            Assert.Equal(115200, fake.CurrentConfig?.BaudRate);

            // 2. 已连接状态下点击波特率下拉框：等待多个 _flushTimer 周期（含 UpdateStats / Signals 轮询）仍保持稳定展开
            var triggerBtn = Assert.IsType<Button>(box.FindName("TriggerBtn"));
            triggerBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, triggerBtn));
            PumpDispatcher(120);
            Assert.True(box.IsDropDownOpen);

            // 3. 选择预设 9600：在线实时热更新（不关闭重开端口）
            var preset9600 = FindPresetButton(box, 9600);
            preset9600.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, preset9600));
            PumpDispatcher(30);

            Assert.False(box.IsDropDownOpen);
            Assert.True(vm.IsPortOpen);
            Assert.Equal(1, fake.OpenCount);
            Assert.Equal(1, fake.UpdateParametersCount);
            Assert.Equal(9600, fake.CurrentConfig?.BaudRate);
            Assert.Equal(9600, vm.BaudRate);
            Assert.Equal("9600", vm.BaudText);
            Assert.Equal(9600, box.BaudValue);
            Assert.Equal("COM7 · 9600", vm.MainLinkBadgeText);

            // 4. 提交后可立即再次点开下拉框（无 180ms 误防抖阻塞）并应用自定义波特率 460800
            triggerBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, triggerBtn));
            PumpDispatcher(30);
            Assert.True(box.IsDropDownOpen);

            var customInput = Assert.IsType<TextBox>(box.FindName("CustomInput"));
            var applyBtn = Assert.IsType<Button>(box.FindName("ApplyCustomBtn"));
            customInput.Text = "460800";
            applyBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, applyBtn));
            PumpDispatcher(30);

            Assert.False(box.IsDropDownOpen);
            Assert.Equal(1, fake.OpenCount);
            Assert.Equal(2, fake.UpdateParametersCount);
            Assert.Equal(460800, fake.CurrentConfig?.BaudRate);
            Assert.Equal(460800, vm.BaudRate);
            Assert.Equal("460800", box.BaudText);
            Assert.Equal("COM7 · 460800", vm.MainLinkBadgeText);
        });
    }

    [Fact]
    public void ConnectedSerialPort_RejectedBaud_RevertsCleanlyWithoutDuplicateDriverCall()
    {
        RunOnSta(host =>
        {
            var fake = new FakeSerialBackend
            {
                RejectBaudRate = 777777
            };
            using var vm = new MainViewModel(fake, disablePersistence: true);
            var dev = new DeviceInfo("COM7", "COM7 · USB-SERIAL CH340");
            vm.PortItems.Add(dev);
            vm.SelectedDevice = dev;

            var box = new InlineBaudComboBox { Width = 240, DataContext = vm };
            box.SetBinding(InlineBaudComboBox.BaudValueProperty, new Binding(nameof(MainViewModel.BaudRate)) { Mode = BindingMode.TwoWay });
            box.SetBinding(InlineBaudComboBox.BaudTextProperty, new Binding(nameof(MainViewModel.BaudText)) { Mode = BindingMode.TwoWay });
            var committed = new List<int>();
            box.BaudCommitted += (_, b) => committed.Add(b);
            MountBox(host, box);

            var connectTask = vm.TogglePortCommand.ExecuteAsync(null);
            while (!connectTask.IsCompleted)
                PumpDispatcher(15);
            connectTask.GetAwaiter().GetResult();
            Assert.True(vm.IsPortOpen);

            // 提交驱动不支持的自定义波特率 777777
            box.IsDropDownOpen = true;
            var customInput = Assert.IsType<TextBox>(box.FindName("CustomInput"));
            var applyBtn = Assert.IsType<Button>(box.FindName("ApplyCustomBtn"));
            var displayText = Assert.IsType<TextBlock>(box.FindName("DisplayText"));
            customInput.Text = "777777";
            applyBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, applyBtn));
            PumpDispatcher(30);

            // 必须仅下发 1 次（绝不因 BaudText 覆盖引发二次下发与重复报错），并干净回退到 115200
            Assert.Equal(1, fake.UpdateParametersCount);
            Assert.True(vm.IsPortOpen);
            Assert.Equal(115200, fake.CurrentConfig?.BaudRate);
            Assert.Equal(115200, vm.BaudRate);
            Assert.Equal("115200", vm.BaudText);
            Assert.Equal(115200, box.BaudValue);
            Assert.Equal("115200", box.BaudText);
            Assert.Equal("115200", displayText.Text);
            Assert.True(vm.HotHintIsError);
            Assert.Empty(committed);
        });
    }

    [Fact]
    public void InlineBaudComboBox_VisibilityCollapse_AutoClosesOpenDropDown()
    {
        RunOnSta(host =>
        {
            var box = MountBox(host);
            box.IsDropDownOpen = true;
            PumpDispatcher(30);
            Assert.True(box.IsDropDownOpen);

            box.Visibility = Visibility.Collapsed;
            PumpDispatcher(30);
            Assert.False(box.IsDropDownOpen);
        });
    }

    [Fact]
    public void InlineBaudComboBox_KeyboardOpenNavigateCommitAndEscape()
    {
        RunOnSta(host =>
        {
            var box = MountBox(host);
            var source = PresentationSource.FromVisual(box);
            Assert.NotNull(source);

            // F4 打开下拉
            box.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, source!, Environment.TickCount, Key.F4)
            {
                RoutedEvent = UIElement.PreviewKeyDownEvent,
                Source = box
            });
            PumpDispatcher(30);
            Assert.True(box.IsDropDownOpen);

            // 当前在 115200 (index 5)，按 Up 两次移动到 38400 (index 3)，按 Enter 提交
            box.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, source!, Environment.TickCount, Key.Up)
            {
                RoutedEvent = UIElement.PreviewKeyDownEvent,
                Source = box
            });
            box.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, source!, Environment.TickCount, Key.Up)
            {
                RoutedEvent = UIElement.PreviewKeyDownEvent,
                Source = box
            });
            box.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, source!, Environment.TickCount, Key.Enter)
            {
                RoutedEvent = UIElement.PreviewKeyDownEvent,
                Source = box
            });
            PumpDispatcher(30);

            Assert.False(box.IsDropDownOpen);
            Assert.Equal(38400, box.BaudValue);

            // 再次按 F4 打开，按 Up 后按 Escape 取消，波特率保持 38400
            box.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, source!, Environment.TickCount, Key.F4)
            {
                RoutedEvent = UIElement.PreviewKeyDownEvent,
                Source = box
            });
            PumpDispatcher(20);
            Assert.True(box.IsDropDownOpen);

            box.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, source!, Environment.TickCount, Key.Up)
            {
                RoutedEvent = UIElement.PreviewKeyDownEvent,
                Source = box
            });
            box.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, source!, Environment.TickCount, Key.Escape)
            {
                RoutedEvent = UIElement.PreviewKeyDownEvent,
                Source = box
            });
            PumpDispatcher(20);

            Assert.False(box.IsDropDownOpen);
            Assert.Equal(38400, box.BaudValue);
        });
    }

    private static HashSet<string> CollectAutomationIds(AutomationPeer root)
    {
        var ids = new HashSet<string>(StringComparer.Ordinal);
        var stack = new Stack<AutomationPeer>();
        stack.Push(root);
        while (stack.Count > 0)
        {
            var cur = stack.Pop();
            var id = cur.GetAutomationId();
            if (!string.IsNullOrEmpty(id))
                ids.Add(id);
            var children = cur.GetChildren();
            if (children is null) continue;
            foreach (var child in children)
                stack.Push(child);
        }
        return ids;
    }

    private static Button FindPresetButton(InlineBaudComboBox box, int baud)
    {
        var presetList = Assert.IsType<StackPanel>(box.FindName("PresetList"));
        foreach (var child in presetList.Children)
        {
            if (child is Button btn && AutomationProperties.GetAutomationId(btn) == $"BaudPreset_{baud}")
                return btn;
        }
        throw new InvalidOperationException($"Preset button BaudPreset_{baud} not found");
    }

    private sealed class FakeSerialBackend : ISerialBackend
    {
        public string Name => "FakeSerial";
        public bool IsOpen { get; private set; }
        public SerialPortConfig? CurrentConfig { get; private set; }
        public bool RtsEnabled { get; set; }
        public bool DtrEnabled { get; set; }
        public (bool Cts, bool Dsr) Signals => (true, false);

        public int OpenCount { get; private set; }
        public int UpdateParametersCount { get; private set; }
        public int? RejectBaudRate { get; set; }

        public event EventHandler<TimedData>? DataReceived { add { } remove { } }
        public event EventHandler<string>? ErrorOccurred { add { } remove { } }

        public IReadOnlyList<DeviceInfo> Scan() => new[] { new DeviceInfo("COM7", "COM7 · Fake CH340") };

        public void Open(SerialPortConfig cfg)
        {
            OpenCount++;
            CurrentConfig = cfg;
            IsOpen = true;
        }

        public void UpdateParameters(int baudRate, int dataBits, SerialParity parity, SerialStopBits stopBits)
        {
            UpdateParametersCount++;
            if (RejectBaudRate == baudRate)
                throw new IOException("The parameter is incorrect.", unchecked((int)0x80070057));
            if (CurrentConfig is not null)
                CurrentConfig = new SerialPortConfig(CurrentConfig.PortName, baudRate, dataBits, parity, stopBits);
        }

        public void SwitchPort(SerialPortConfig cfg)
        {
            CurrentConfig = cfg;
            IsOpen = true;
        }

        public void Write(ReadOnlySpan<byte> data) { }

        public void Close()
        {
            IsOpen = false;
            CurrentConfig = null;
        }

        public void Dispose() => Close();
    }
}
