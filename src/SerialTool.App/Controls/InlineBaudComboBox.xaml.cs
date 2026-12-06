using System.Windows;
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

    public static readonly DependencyProperty IsLiveProperty =
        DependencyProperty.Register(nameof(IsLive), typeof(bool), typeof(InlineBaudComboBox),
            new FrameworkPropertyMetadata(false, OnIsLiveChanged));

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

    public bool IsLive
    {
        get => (bool)GetValue(IsLiveProperty);
        set => SetValue(IsLiveProperty, value);
    }

    /// <summary>用户选择预设或内联应用合法自定义波特率时触发。</summary>
    public event EventHandler<int>? BaudCommitted;

    private bool _syncing;
    private bool _hovered;
    private bool _wasPopupOpen;
    private int _kbdHighlightIdx = -1;
    private long _popupClosedTick;

    public InlineBaudComboBox()
    {
        InitializeComponent();
        BuildPresetRows();
        SyncDisplay();
        GotKeyboardFocus += (_, _) => UpdateTriggerBorder();
        LostKeyboardFocus += (_, _) => UpdateTriggerBorder();
    }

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

    private static void OnIsLiveChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is InlineBaudComboBox box) box.UpdateTriggerBorder();
    }

    private void SyncDisplay()
    {
        DisplayText.Text = string.IsNullOrWhiteSpace(BaudText) ? BaudValue.ToString() : BaudText.Trim();
        RefreshPresetHighlights();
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
        else if (IsLive)
        {
            TriggerBd.SetResourceReference(Border.BorderBrushProperty, "LiveBorderBrush");
            Chevron.SetResourceReference(ForegroundProperty, "MutedBrush");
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
        foreach (var baud in Presets)
        {
            var b = baud;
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

            var row = new Border
            {
                Tag = (b, lbl, chk),
                CornerRadius = new CornerRadius(7),
                Padding = new Thickness(10, 6, 10, 6),
                Margin = new Thickness(0, 1, 0, 1),
                Background = Brushes.Transparent,
                Cursor = Cursors.Hand,
                Child = grid
            };
            row.MouseEnter += (_, _) =>
            {
                if (BaudValue != b) row.SetResourceReference(Border.BackgroundProperty, "FillBrush");
            };
            row.MouseLeave += (_, _) =>
            {
                if (BaudValue != b) row.Background = Brushes.Transparent;
            };
            row.MouseLeftButtonDown += (_, args) =>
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
            if (PresetList.Children[i] is not Border row || row.Tag is not ValueTuple<int, TextBlock, LineIcon> tag) continue;
            var active = tag.Item1 == BaudValue;
            var kbdHot = _kbdHighlightIdx == i;
            if (active)
            {
                row.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");
                tag.Item2.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
                tag.Item2.FontWeight = FontWeights.SemiBold;
                tag.Item3.Visibility = Visibility.Visible;
            }
            else if (kbdHot)
            {
                row.SetResourceReference(Border.BackgroundProperty, "FillBrush");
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

    private void CommitBaud(int baud)
    {
        _syncing = true;
        try
        {
            BaudValue = baud;
            BaudText = baud.ToString();
            SyncDisplay();
        }
        finally
        {
            _syncing = false;
        }
        ErrorHint.Visibility = Visibility.Collapsed;
        MenuPopup.IsOpen = false;
        BaudCommitted?.Invoke(this, baud);
    }

    private void TryCommitCustom()
    {
        var raw = CustomInput.Text.Trim();
        if (!int.TryParse(raw, out var baud) || baud < MinBaud || baud > MaxBaud)
        {
            ErrorHint.Text = $"请输入 {MinBaud} ~ {MaxBaud:N0} 的整数";
            ErrorHint.Visibility = Visibility.Visible;
            CustomInput.Focus();
            CustomInput.SelectAll();
            return;
        }
        CommitBaud(baud);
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

    private void Trigger_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        if (MenuPopup.IsOpen)
        {
            MenuPopup.IsOpen = false;
            return;
        }
        // StaysOpen=False 在按下触发器瞬间刚收起弹层时，防止再点立即重弹
        if (Environment.TickCount64 - _popupClosedTick < 180)
            return;
        MenuPopup.IsOpen = true;
    }

    private void MenuPopup_Opened(object? sender, EventArgs e)
    {
        ErrorHint.Visibility = Visibility.Collapsed;
        CustomInput.Text = Presets.Contains(BaudValue) ? "" : BaudValue.ToString();
        _kbdHighlightIdx = Array.IndexOf(Presets, BaudValue);
        RefreshPresetHighlights();
        UpdateTriggerBorder();
    }

    private void MenuPopup_Closed(object? sender, EventArgs e)
    {
        _popupClosedTick = Environment.TickCount64;
        _kbdHighlightIdx = -1;
        UpdateTriggerBorder();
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
                MenuPopup.IsOpen = true;
                return;
            }
            if ((e.Key >= Key.D0 && e.Key <= Key.D9) || (e.Key >= Key.NumPad0 && e.Key <= Key.NumPad9))
            {
                MenuPopup.IsOpen = true;
                Dispatcher.BeginInvoke(() =>
                {
                    CustomInput.Focus();
                    CustomInput.SelectAll();
                }, System.Windows.Threading.DispatcherPriority.Input);
            }
            return;
        }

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
            TryCommitCustom();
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
}
