using System.Windows;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;
using SerialTool.App.Controls;
using SerialTool.App.Services;
using SerialTool.App.Views.Tools;

namespace SerialTool.App.Views;

/// <summary>
/// 第 5 视图「工具」主容器面板：
/// 左侧 7 项嵌入式离线工具导航卡（宽窗 224px / 窄窗 184px 自适应）+ 右侧懒加载工具工作区 + 统一浮层「已复制」轻提示。
/// 纯独立离线计算，不与调试页 TX/RX/多帧耦合。
/// </summary>
public partial class ToolsViewPanel : UserControl, IDisposable
{
    private static readonly CubicEase SharedCubicOut = CreateFrozenCubicOut();

    private sealed record ToolNavDescriptor(
        int Index,
        string Title,
        string Subtitle,
        string IconKey);

    private static readonly ToolNavDescriptor[] ToolDescriptors =
    {
        new(0, "编码互转", "ASCII / UTF-8 / GBK · HEX · Base64", "IcoToolEncode"),
        new(1, "校验与 CRC", "XOR / Sum / LRC / CRC + 自定义", "IcoToolChecksum"),
        new(2, "进制与位图", "BIN / OCT / DEC / HEX · 位段", "IcoToolBits"),
        new(3, "浮点与字节序", "IEEE-754 · ABCD / CDAB 四序", "IcoToolFloat"),
        new(4, "时间与字符", "时间戳 / BCD RTC · ASCII 表", "IcoToolTime"),
        new(5, "串口与协议", "Modbus 帧助手 · UART 时序", "IcoToolProtocol"),
        new(6, "硬件与网络", "RGB565 · ADC 分压 · IP / MAC", "IcoToolHardware"),
    };

    private sealed class NavCardView
    {
        public required int Index { get; init; }
        public required ToolNavCardBorder Card { get; init; }
        public required Border IconBox { get; init; }
        public required LineIcon Icon { get; init; }
        public required TextBlock TitleTb { get; init; }
        public required TextBlock SubTb { get; init; }
        public bool IsSelected { get; set; }
        public bool IsHovered { get; set; }
    }

    private readonly NavCardView[] _navCards = new NavCardView[ToolDescriptors.Length];
    private readonly UserControl?[] _toolPanels = new UserControl?[ToolDescriptors.Length];
    private readonly DispatcherTimer _toastTimer;

    private int _selectedIndex = -1;
    private bool _isNarrowNav;
    private int _toastGen;
    private bool _disposed;

    public ToolsViewPanel()
    {
        InitializeComponent();

        _toastTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1600) };
        _toastTimer.Tick += (_, _) =>
        {
            _toastTimer.Stop();
            HideCopiedToast(_toastGen);
        };

        BuildNavCards();

        int initialIdx = Math.Clamp(ToolsSettings.Instance.SelectedToolIndex, 0, ToolDescriptors.Length - 1);
        SelectTool(initialIdx, persist: false);
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _toastTimer.Stop();

        for (int i = 0; i < _toolPanels.Length; i++)
        {
            if (_toolPanels[i] is IDisposable disp)
                disp.Dispose();
        }
    }

    private static CubicEase CreateFrozenCubicOut()
    {
        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        ease.Freeze();
        return ease;
    }

    private void ToolsPanel_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (!e.WidthChanged || ActualWidth <= 1.0)
            return;

        // 20 DIP 迟滞带，防止临界宽度来回切换抖动
        bool wantNarrow = _isNarrowNav ? ActualWidth < 980.0 : ActualWidth < 960.0;
        if (wantNarrow != _isNarrowNav)
        {
            _isNarrowNav = wantNarrow;
            NavColDef.Width = new GridLength(wantNarrow ? 184.0 : 224.0);
        }
    }

    private void BuildNavCards()
    {
        NavListHost.Children.Clear();

        for (int i = 0; i < ToolDescriptors.Length; i++)
        {
            var desc = ToolDescriptors[i];
            int idx = desc.Index;

            var card = new ToolNavCardBorder(desc.Title, () => SelectTool(idx, persist: true))
            {
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(8, 8, 8, 8),
                Margin = new Thickness(0, 0, 0, 5),
                BorderThickness = new Thickness(1),
                Background = Brushes.Transparent,
                BorderBrush = Brushes.Transparent,
                Cursor = Cursors.Hand,
                Focusable = true,
                SnapsToDevicePixels = true,
                ToolTip = $"{desc.Title} — {desc.Subtitle}",
            };
            card.SetResourceReference(FrameworkElement.FocusVisualStyleProperty, "SoftFocusVisual");

            var row = new Grid();
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(9) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            var iconBox = new Border
            {
                Width = 28,
                Height = 28,
                CornerRadius = new CornerRadius(8),
                VerticalAlignment = VerticalAlignment.Center,
                SnapsToDevicePixels = true,
            };

            var icon = new LineIcon
            {
                Size = 14.5,
                StrokeThickness = 1.55,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
            };
            icon.SetResourceReference(LineIcon.DataProperty, desc.IconKey);
            iconBox.Child = icon;
            Grid.SetColumn(iconBox, 0);
            row.Children.Add(iconBox);

            var textStack = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            var titleTb = new TextBlock
            {
                Text = desc.Title,
                FontWeight = FontWeights.SemiBold,
                FontSize = 12.5,
                TextTrimming = TextTrimming.CharacterEllipsis,
            };
            var subTb = new TextBlock
            {
                Text = desc.Subtitle,
                FontSize = 10.5,
                Margin = new Thickness(0, 2, 0, 0),
                TextTrimming = TextTrimming.CharacterEllipsis,
            };
            subTb.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");

            textStack.Children.Add(titleTb);
            textStack.Children.Add(subTb);
            Grid.SetColumn(textStack, 2);
            row.Children.Add(textStack);

            card.Child = row;

            var nv = new NavCardView
            {
                Index = idx,
                Card = card,
                IconBox = iconBox,
                Icon = icon,
                TitleTb = titleTb,
                SubTb = subTb,
            };

            card.MouseEnter += (_, _) =>
            {
                nv.IsHovered = true;
                ApplyNavCardVisuals(nv, nv.IsSelected, force: true);
            };
            card.MouseLeave += (_, _) =>
            {
                nv.IsHovered = false;
                ApplyNavCardVisuals(nv, nv.IsSelected, force: true);
            };
            card.MouseLeftButtonDown += (_, args) =>
            {
                args.Handled = true;
                card.Focus();
                SelectTool(idx, persist: true);
            };
            card.KeyDown += (_, args) =>
            {
                int target = args.Key switch
                {
                    Key.Up => Math.Max(0, idx - 1),
                    Key.Down => Math.Min(_navCards.Length - 1, idx + 1),
                    Key.Home => 0,
                    Key.End => _navCards.Length - 1,
                    _ => -1,
                };
                if (target >= 0)
                {
                    args.Handled = true;
                    _navCards[target].Card.Focus();
                    _navCards[target].Card.BringIntoView();
                    SelectTool(target, persist: true);
                    return;
                }

                if (args.Key is Key.Enter or Key.Space)
                {
                    args.Handled = true;
                    SelectTool(idx, persist: true);
                }
            };

            _navCards[i] = nv;
            ApplyNavCardVisuals(nv, selected: false, force: true);
            NavListHost.Children.Add(card);
        }
    }

    private static void ApplyNavCardVisuals(NavCardView nv, bool selected, bool force)
    {
        if (!force && nv.IsSelected == selected)
            return;

        nv.IsSelected = selected;
        if (selected)
        {
            nv.Card.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");
            nv.Card.SetResourceReference(Border.BorderBrushProperty, "AccentBrush");
            nv.IconBox.SetResourceReference(Border.BackgroundProperty, "PanelBrush");
            nv.Icon.SetResourceReference(LineIcon.ForegroundProperty, "TintTextBrush");
            nv.TitleTb.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
        }
        else
        {
            if (nv.IsHovered)
                nv.Card.SetResourceReference(Border.BackgroundProperty, "FillBrush");
            else
                nv.Card.Background = Brushes.Transparent;

            nv.Card.BorderBrush = Brushes.Transparent;
            nv.IconBox.SetResourceReference(Border.BackgroundProperty, "FillBrush");
            nv.Icon.SetResourceReference(LineIcon.ForegroundProperty, "MutedBrush");
            nv.TitleTb.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
        }
    }

    /// <summary>切换当前激活的嵌入式小工具并懒加载对应子面板。</summary>
    public void SelectTool(int index, bool persist = true)
    {
        int clamped = Math.Clamp(index, 0, ToolDescriptors.Length - 1);
        if (_selectedIndex == clamped && ActiveToolHost.Content is not null)
            return;

        var panel = GetOrCreateToolPanel(clamped);

        _selectedIndex = clamped;
        for (int i = 0; i < _navCards.Length; i++)
            ApplyNavCardVisuals(_navCards[i], selected: i == clamped, force: false);

        ActiveToolHost.Content = panel;

        if (persist)
        {
            ToolsSettings.Instance.SelectedToolIndex = clamped;
            ToolsSettings.Instance.Save();
        }
    }

    private UserControl GetOrCreateToolPanel(int index)
    {
        if (_toolPanels[index] is { } existing)
            return existing;

        UserControl created = index switch
        {
            0 => WireCopied(new EncodingToolPanel(), p => p.Copied += ShowCopiedToast),
            1 => WireCopied(new ChecksumToolPanel(), p => p.Copied += ShowCopiedToast),
            2 => WireCopied(new BitRegisterToolPanel(), p => p.Copied += ShowCopiedToast),
            3 => WireCopied(new FloatEndianToolPanel(), p => p.Copied += ShowCopiedToast),
            4 => WireCopied(new TimeAsciiToolPanel(), p => p.Copied += ShowCopiedToast),
            5 => WireCopied(new ProtocolUartToolPanel(), p => p.Copied += ShowCopiedToast),
            6 => WireCopied(new HardwareNetToolPanel(), p => p.Copied += ShowCopiedToast),
            _ => WireCopied(new EncodingToolPanel(), p => p.Copied += ShowCopiedToast),
        };

        _toolPanels[index] = created;
        return created;
    }

    private static T WireCopied<T>(T panel, Action<T> subscribe) where T : UserControl
    {
        subscribe(panel);
        return panel;
    }

    /// <summary>在右下角展示统一轻提示胶囊，并在约 1.6 秒后自动淡出。</summary>
    public void ShowCopiedToast(string? detail)
    {
        if (_disposed) return;

        if (!Dispatcher.CheckAccess())
        {
            Dispatcher.BeginInvoke(() => ShowCopiedToast(detail));
            return;
        }

        string msg;
        if (string.IsNullOrWhiteSpace(detail))
        {
            msg = "已复制";
        }
        else
        {
            var trimmed = detail.Trim();
            msg = trimmed.StartsWith("已复制", StringComparison.Ordinal)
                ? trimmed
                : $"已复制：{trimmed}";
        }

        if (msg.Length > 48)
            msg = msg[..47] + "…";

        ToastText.Text = msg;
        _toastGen++;
        _toastTimer.Stop();

        ToastHost.BeginAnimation(OpacityProperty, null);
        ToastTranslate.BeginAnimation(TranslateTransform.YProperty, null);
        ToastHost.Visibility = Visibility.Visible;

        var fadeIn = new DoubleAnimation(1.0, TimeSpan.FromMilliseconds(150)) { EasingFunction = SharedCubicOut };
        var slideUp = new DoubleAnimation(0.0, TimeSpan.FromMilliseconds(160)) { EasingFunction = SharedCubicOut };
        ToastHost.BeginAnimation(OpacityProperty, fadeIn);
        ToastTranslate.BeginAnimation(TranslateTransform.YProperty, slideUp);

        _toastTimer.Start();
    }

    private void HideCopiedToast(int gen)
    {
        if (_disposed || gen != _toastGen)
            return;

        var fadeOut = new DoubleAnimation(0.0, TimeSpan.FromMilliseconds(220)) { EasingFunction = SharedCubicOut };
        var slideDown = new DoubleAnimation(6.0, TimeSpan.FromMilliseconds(220)) { EasingFunction = SharedCubicOut };
        fadeOut.Completed += (_, _) =>
        {
            if (!_disposed && gen == _toastGen)
                ToastHost.Visibility = Visibility.Collapsed;
        };
        ToastHost.BeginAnimation(OpacityProperty, fadeOut);
        ToastTranslate.BeginAnimation(TranslateTransform.YProperty, slideDown);
    }

    private sealed class ToolNavCardBorder : Border
    {
        private readonly string _name;
        private readonly Action _onInvoke;

        public ToolNavCardBorder(string name, Action onInvoke)
        {
            _name = name;
            _onInvoke = onInvoke;
        }

        internal string AccessibleName => _name;

        internal void InvokeFromAutomation()
        {
            if (Dispatcher.CheckAccess())
                _onInvoke();
            else
                Dispatcher.Invoke(_onInvoke);
        }

        protected override AutomationPeer OnCreateAutomationPeer()
            => new ToolNavCardAutomationPeer(this);
    }

    private sealed class ToolNavCardAutomationPeer : FrameworkElementAutomationPeer, IInvokeProvider
    {
        public ToolNavCardAutomationPeer(ToolNavCardBorder owner) : base(owner) { }

        protected override AutomationControlType GetAutomationControlTypeCore()
            => AutomationControlType.ListItem;

        protected override string GetClassNameCore() => "ToolNavItem";

        protected override string GetNameCore() => ((ToolNavCardBorder)Owner).AccessibleName;

        protected override bool IsControlElementCore() => true;

        protected override bool IsContentElementCore() => true;

        public override object? GetPattern(PatternInterface patternInterface)
            => patternInterface == PatternInterface.Invoke ? this : base.GetPattern(patternInterface);

        public void Invoke()
        {
            if (!IsEnabled()) return;
            ((ToolNavCardBorder)Owner).InvokeFromAutomation();
        }
    }
}
