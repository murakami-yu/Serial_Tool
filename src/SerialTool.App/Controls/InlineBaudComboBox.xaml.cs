using System.Windows;
using System.Windows.Automation;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace SerialTool.App.Controls;

/// <summary>6 档常用波特率预设 + 底部内联自定义输入下拉控件（零弹窗）。
/// 预设：4800 / 9600 / 19200 / 38400 / 57600 / 115200；自定义范围 50 ~ 12,000,000。</summary>
public partial class InlineBaudComboBox : UserControl
{
    public const int MinBaud = 50;
    public const int MaxBaud = 12_000_000;

    public static readonly int[] Presets = { 4800, 9600, 19200, 38400, 57600, 115200 };

    private static readonly DoubleAnimation ChevronOpenAnim = CreateFrozenChevronAnim(180);
    private static readonly DoubleAnimation ChevronCloseAnim = CreateFrozenChevronAnim(0);

    private static DoubleAnimation CreateFrozenChevronAnim(double toAngle)
    {
        var anim = new DoubleAnimation(toAngle, TimeSpan.FromMilliseconds(150))
        {
            EasingFunction = ToggleSwitchBehavior.SharedCubicOut
        };
        anim.Freeze();
        return anim;
    }

    public static readonly DependencyProperty BaudValueProperty =
        DependencyProperty.Register(nameof(BaudValue), typeof(int), typeof(InlineBaudComboBox),
            new FrameworkPropertyMetadata(115200, FrameworkPropertyMetadataOptions.BindsTwoWayByDefault, OnBaudValueChanged));

    public static readonly DependencyProperty BaudTextProperty =
        DependencyProperty.Register(nameof(BaudText), typeof(string), typeof(InlineBaudComboBox),
            new FrameworkPropertyMetadata("115200", FrameworkPropertyMetadataOptions.BindsTwoWayByDefault, OnBaudTextChanged));

    public int BaudValue
    {
        get => (int)GetValue(BaudValueProperty);
        set => SetValue(BaudValueProperty, value);
    }

    public string BaudText
    {
        get => (string)GetValue(BaudTextProperty);
        set => SetValue(BaudTextProperty, value);
    }

    /// <summary>下拉弹层是否处于展开态。</summary>
    public bool IsDropDownOpen
    {
        get => MenuPopup.IsOpen;
        set
        {
            if (value) OpenDropDownInternal();
            else MenuPopup.IsOpen = false;
        }
    }

    /// <summary>立即收起下拉弹层（供侧栏滚动、视图切换或关窗调用）。</summary>
    public void CloseDropDown() => MenuPopup.IsOpen = false;

    /// <summary>用户选择预设或内联应用合法自定义波特率时触发。</summary>
    public event EventHandler<int>? BaudCommitted;

    private bool _syncing;
    private bool _hovered;
    private bool _wasPopupOpen;
    private int _kbdHighlightIdx = -1;
    private long _popupClosedByPointerDownTick;
    private string _lastDisplayText = "115200";

    public InlineBaudComboBox()
    {
        InitializeComponent();
        BuildPresetRows();
        SyncDisplay();
        GotKeyboardFocus += (_, _) => UpdateTriggerBorder();
        LostKeyboardFocus += (_, _) => UpdateTriggerBorder();
        IsVisibleChanged += (_, _) =>
        {
            if (!IsVisible && MenuPopup.IsOpen)
                MenuPopup.IsOpen = false;
        };
        Unloaded += (_, _) =>
        {
            if (MenuPopup.IsOpen)
                MenuPopup.IsOpen = false;
        };
    }

    protected override AutomationPeer OnCreateAutomationPeer()
        => new InlineBaudComboBoxAutomationPeer(this);

    private static void OnBaudValueChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is not InlineBaudComboBox box || box._syncing) return;
        box._syncing = true;
        try
        {
            var v = (int)e.NewValue;
            box.BaudText = v.ToString();
            box.SyncDisplay();
        }
        finally
        {
            box._syncing = false;
        }
    }

    private static void OnBaudTextChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is not InlineBaudComboBox box || box._syncing) return;
        box._syncing = true;
        try
        {
            if (int.TryParse((e.NewValue as string)?.Trim(), out var v) && v is >= MinBaud and <= MaxBaud)
                box.BaudValue = v;
            box.SyncDisplay();
        }
        finally
        {
            box._syncing = false;
        }
    }

    private void SyncDisplay()
    {
        var nextText = string.IsNullOrWhiteSpace(BaudText) ? BaudValue.ToString() : BaudText.Trim();
        var oldText = _lastDisplayText;
        DisplayText.Text = nextText;
        _lastDisplayText = nextText;
        RefreshPresetHighlights();

        if (!string.Equals(oldText, nextText, StringComparison.Ordinal) &&
            UIElementAutomationPeer.FromElement(this) is InlineBaudComboBoxAutomationPeer peer)
        {
            peer.RaiseValueChanged(oldText, nextText);
        }
    }

    private void UpdateTriggerBorder()
    {
        bool isOpen = MenuPopup.IsOpen;
        if (isOpen != _wasPopupOpen)
        {
            _wasPopupOpen = isOpen;
            if (IsLoaded)
            {
                ChevRot.BeginAnimation(RotateTransform.AngleProperty, isOpen ? ChevronOpenAnim : ChevronCloseAnim);
            }
            else
            {
                ChevRot.BeginAnimation(RotateTransform.AngleProperty, null);
                ChevRot.Angle = isOpen ? 180 : 0;
            }
        }

        if (isOpen)
        {
            TriggerBd.SetResourceReference(Border.BorderBrushProperty, "AccentBrush");
            TriggerBd.BorderThickness = new Thickness(1.4);
            Chevron.SetResourceReference(ForegroundProperty, "AccentBrush");
            return;
        }

        TriggerBd.BorderThickness = new Thickness(1);
        if (_hovered || IsKeyboardFocused)
        {
            TriggerBd.SetResourceReference(Border.BorderBrushProperty, "AccentBrush");
            Chevron.SetResourceReference(ForegroundProperty, "TextBrush");
        }
        else
        {
            TriggerBd.SetResourceReference(Border.BorderBrushProperty, "ControlBorderBrush");
            Chevron.SetResourceReference(ForegroundProperty, "MutedBrush");
        }
    }

    private void BuildPresetRows()
    {
        PresetList.Children.Clear();
        var btnStyle = TryFindResource("BaudPresetButtonStyle") as Style;

        for (var i = 0; i < Presets.Length; i++)
        {
            var idx = i;
            var b = Presets[i];
            var grid = new Grid();
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var lbl = new TextBlock
            {
                Text = b.ToString(),
                VerticalAlignment = VerticalAlignment.Center
            };
            lbl.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");
            Grid.SetColumn(lbl, 0);

            var chk = new LineIcon
            {
                Data = TryFindResource("IcoCheck") as Geometry,
                Size = 13,
                StrokeThickness = 2,
                Visibility = Visibility.Collapsed
            };
            chk.SetResourceReference(ForegroundProperty, "TintTextBrush");
            Grid.SetColumn(chk, 1);

            grid.Children.Add(lbl);
            grid.Children.Add(chk);

            var row = new Button
            {
                Style = btnStyle,
                Tag = (b, lbl, chk),
                Background = Brushes.Transparent,
                Content = grid
            };
            AutomationProperties.SetName(row, b.ToString());
            AutomationProperties.SetAutomationId(row, $"BaudPreset_{b}");

            row.MouseEnter += (_, _) =>
            {
                if (BaudValue != b)
                    row.SetResourceReference(BackgroundProperty, "FillBrush");
            };
            row.MouseLeave += (_, _) =>
            {
                if (BaudValue != b)
                {
                    if (_kbdHighlightIdx == idx)
                        row.SetResourceReference(BackgroundProperty, "FillBrush");
                    else
                        row.Background = Brushes.Transparent;
                }
            };
            row.Click += (_, args) =>
            {
                args.Handled = true;
                CommitBaud(b);
            };
            PresetList.Children.Add(row);
        }
        RefreshPresetHighlights();
    }

    private void RefreshPresetHighlights()
    {
        for (var i = 0; i < PresetList.Children.Count; i++)
        {
            if (PresetList.Children[i] is not Button row || row.Tag is not ValueTuple<int, TextBlock, LineIcon> tag) continue;
            var active = tag.Item1 == BaudValue;
            var kbdHot = _kbdHighlightIdx == i;
            if (active)
            {
                row.SetResourceReference(BackgroundProperty, "TintBgBrush");
                tag.Item2.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
                tag.Item2.FontWeight = FontWeights.SemiBold;
                tag.Item3.Visibility = Visibility.Visible;
            }
            else if (kbdHot)
            {
                row.SetResourceReference(BackgroundProperty, "FillBrush");
                tag.Item2.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
                tag.Item2.FontWeight = FontWeights.Medium;
                tag.Item3.Visibility = Visibility.Collapsed;
            }
            else
            {
                row.Background = Brushes.Transparent;
                tag.Item2.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
                tag.Item2.FontWeight = FontWeights.Normal;
                tag.Item3.Visibility = Visibility.Collapsed;
            }
        }
    }

    internal void CommitBaud(int baud)
    {
        ErrorHint.Visibility = Visibility.Collapsed;
        MenuPopup.IsOpen = false;

        _syncing = true;
        try
        {
            BaudValue = baud;
            // 若外部 TwoWay 绑定源（例如已连接串口参数热更新被驱动拒绝）同步回退了 BaudValue，
            // 严格以回退后的有效 BaudValue 为准同步 BaudText 与显示文本，避免用被拒值二次覆盖引发重复下发。
            var effective = BaudValue;
            var effectiveText = effective.ToString();
            if (!string.Equals(BaudText, effectiveText, StringComparison.Ordinal))
                BaudText = effectiveText;
            SyncDisplay();
        }
        finally
        {
            _syncing = false;
        }

        if (BaudValue == baud)
            BaudCommitted?.Invoke(this, baud);
    }

    private bool TryCommitCustom()
    {
        var raw = CustomInput.Text.Trim();
        if (!int.TryParse(raw, out var baud) || baud < MinBaud || baud > MaxBaud)
        {
            ErrorHint.Text = $"请输入 {MinBaud} ~ {MaxBaud:N0} 的整数";
            ErrorHint.Visibility = Visibility.Visible;
            CustomInput.Focus();
            CustomInput.SelectAll();
            return false;
        }
        CommitBaud(baud);
        return true;
    }

    private void OpenDropDownInternal()
    {
        if (!IsEnabled || MenuPopup.IsOpen)
            return;
        MenuPopup.IsOpen = true;
    }

    private void Trigger_MouseEnter(object sender, MouseEventArgs e)
    {
        _hovered = true;
        UpdateTriggerBorder();
    }

    private void Trigger_MouseLeave(object sender, MouseEventArgs e)
    {
        _hovered = false;
        UpdateTriggerBorder();
    }

    private void TriggerBtn_Click(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (MenuPopup.IsOpen)
        {
            MenuPopup.IsOpen = false;
            return;
        }
        // StaysOpen=False 在按下触发器瞬间刚因指针按下外部而收起弹层时，防止同一次点击释放立即重弹
        if (Environment.TickCount64 - _popupClosedByPointerDownTick < 180)
            return;
        OpenDropDownInternal();
    }

    private void MenuPopup_Opened(object? sender, EventArgs e)
    {
        ErrorHint.Visibility = Visibility.Collapsed;
        CustomInput.Text = Presets.Contains(BaudValue) ? "" : BaudValue.ToString();
        _kbdHighlightIdx = Array.IndexOf(Presets, BaudValue);
        if (TriggerBd.ActualWidth > 1)
            PopupContentGrid.MinWidth = Math.Max(168, TriggerBd.ActualWidth);
        RefreshPresetHighlights();
        UpdateTriggerBorder();

        if (!IsKeyboardFocusWithin)
            Focus();

        if (UIElementAutomationPeer.FromElement(this) is InlineBaudComboBoxAutomationPeer peer)
            peer.RaiseExpandStateChanged(oldExpanded: false, newExpanded: true);
    }

    private void MenuPopup_Closed(object? sender, EventArgs e)
    {
        if (Mouse.LeftButton == MouseButtonState.Pressed || Mouse.RightButton == MouseButtonState.Pressed)
            _popupClosedByPointerDownTick = Environment.TickCount64;
        _kbdHighlightIdx = -1;
        UpdateTriggerBorder();

        if (UIElementAutomationPeer.FromElement(this) is InlineBaudComboBoxAutomationPeer peer)
            peer.RaiseExpandStateChanged(oldExpanded: true, newExpanded: false);
    }

    private void PopupContent_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (CustomInput.IsKeyboardFocusWithin)
            return;
        HandleDropDownKeyDown(e);
    }

    private void UserControl_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        // 当焦点在自定义输入框内时交由 CustomInput_PreviewKeyDown 处理
        if (CustomInput.IsKeyboardFocusWithin) return;

        if (!MenuPopup.IsOpen)
        {
            if (e.Key is Key.Enter or Key.Space or Key.Down or Key.Up or Key.F4)
            {
                e.Handled = true;
                OpenDropDownInternal();
                return;
            }
            if ((e.Key >= Key.D0 && e.Key <= Key.D9) || (e.Key >= Key.NumPad0 && e.Key <= Key.NumPad9))
            {
                OpenDropDownInternal();
                Dispatcher.BeginInvoke(() =>
                {
                    CustomInput.Focus();
                    CustomInput.SelectAll();
                }, System.Windows.Threading.DispatcherPriority.Input);
            }
            return;
        }

        HandleDropDownKeyDown(e);
    }

    private void HandleDropDownKeyDown(KeyEventArgs e)
    {
        if (!MenuPopup.IsOpen) return;

        switch (e.Key)
        {
            case Key.Escape:
                e.Handled = true;
                MenuPopup.IsOpen = false;
                Focus();
                break;
            case Key.Down:
                e.Handled = true;
                _kbdHighlightIdx = _kbdHighlightIdx < 0 ? 0 : Math.Min(Presets.Length - 1, _kbdHighlightIdx + 1);
                RefreshPresetHighlights();
                break;
            case Key.Up:
                e.Handled = true;
                _kbdHighlightIdx = _kbdHighlightIdx < 0 ? Presets.Length - 1 : Math.Max(0, _kbdHighlightIdx - 1);
                RefreshPresetHighlights();
                break;
            case Key.Enter:
            case Key.Space:
                e.Handled = true;
                if (_kbdHighlightIdx >= 0 && _kbdHighlightIdx < Presets.Length)
                    CommitBaud(Presets[_kbdHighlightIdx]);
                else
                    MenuPopup.IsOpen = false;
                Focus();
                break;
        }
    }

    private void ApplyCustom_Click(object sender, RoutedEventArgs e) => TryCommitCustom();

    private void CustomInput_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter)
        {
            e.Handled = true;
            if (TryCommitCustom())
                Focus();
        }
        else if (e.Key == Key.Escape)
        {
            e.Handled = true;
            MenuPopup.IsOpen = false;
            Focus();
        }
    }

    private void CustomInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (ErrorHint.Visibility == Visibility.Visible)
            ErrorHint.Visibility = Visibility.Collapsed;
    }

    private sealed class InlineBaudComboBoxAutomationPeer : UserControlAutomationPeer, IExpandCollapseProvider, IValueProvider
    {
        private InlineBaudComboBox BaudOwner => (InlineBaudComboBox)Owner;

        public InlineBaudComboBoxAutomationPeer(InlineBaudComboBox owner) : base(owner) { }

        protected override AutomationControlType GetAutomationControlTypeCore()
            => AutomationControlType.ComboBox;

        protected override string GetClassNameCore()
            => nameof(InlineBaudComboBox);

        protected override string GetNameCore()
        {
            var name = base.GetNameCore();
            return string.IsNullOrWhiteSpace(name) ? "波特率" : name;
        }

        public override object? GetPattern(PatternInterface patternInterface)
        {
            if (patternInterface is PatternInterface.ExpandCollapse or PatternInterface.Value)
                return this;
            return base.GetPattern(patternInterface);
        }

        protected override List<AutomationPeer> GetChildrenCore()
        {
            var children = base.GetChildrenCore() ?? new List<AutomationPeer>();
            if (BaudOwner.MenuPopup.IsOpen)
            {
                foreach (var child in BaudOwner.PresetList.Children)
                {
                    if (child is UIElement ui && CreatePeerForElement(ui) is { } rowPeer && !children.Contains(rowPeer))
                        children.Add(rowPeer);
                }
                if (CreatePeerForElement(BaudOwner.CustomInput) is { } inputPeer && !children.Contains(inputPeer))
                    children.Add(inputPeer);
                if (CreatePeerForElement(BaudOwner.ApplyCustomBtn) is { } applyPeer && !children.Contains(applyPeer))
                    children.Add(applyPeer);
                if (BaudOwner.ErrorHint.Visibility == Visibility.Visible &&
                    CreatePeerForElement(BaudOwner.ErrorHint) is { } errPeer && !children.Contains(errPeer))
                    children.Add(errPeer);
            }
            return children;
        }

        public ExpandCollapseState ExpandCollapseState
            => BaudOwner.IsDropDownOpen ? ExpandCollapseState.Expanded : ExpandCollapseState.Collapsed;

        public void Expand()
        {
            if (!IsEnabled())
                throw new ElementNotEnabledException();
            BaudOwner.IsDropDownOpen = true;
        }

        public void Collapse()
        {
            if (!IsEnabled())
                throw new ElementNotEnabledException();
            BaudOwner.IsDropDownOpen = false;
        }

        public bool IsReadOnly => !IsEnabled();

        public string Value => BaudOwner.DisplayText.Text;

        public void SetValue(string value)
        {
            if (!IsEnabled())
                throw new ElementNotEnabledException();
            if (!int.TryParse(value?.Trim(), out var baud) || baud < MinBaud || baud > MaxBaud)
                throw new ArgumentOutOfRangeException(nameof(value), $"波特率须在 {MinBaud} ~ {MaxBaud} 之间");
            BaudOwner.CommitBaud(baud);
        }

        internal void RaiseExpandStateChanged(bool oldExpanded, bool newExpanded)
        {
            ResetChildrenCache();
            if (ListenerExists(AutomationEvents.PropertyChanged))
            {
                RaisePropertyChangedEvent(
                    ExpandCollapsePatternIdentifiers.ExpandCollapseStateProperty,
                    oldExpanded ? ExpandCollapseState.Expanded : ExpandCollapseState.Collapsed,
                    newExpanded ? ExpandCollapseState.Expanded : ExpandCollapseState.Collapsed);
            }
        }

        internal void RaiseValueChanged(string oldValue, string newValue)
        {
            if (ListenerExists(AutomationEvents.PropertyChanged))
                RaisePropertyChangedEvent(ValuePatternIdentifiers.ValueProperty, oldValue, newValue);
        }
    }
}
