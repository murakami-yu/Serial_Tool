using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using SerialTool.App.Services;
using SerialTool.Core.Toolkit;

namespace SerialTool.App.Views.Tools;

/// <summary>
/// 工具 1：编码互转（ASCII / UTF-8 / GBK 文本 ↔ 宽容 HEX ↔ 多格式代码输出 ↔ Base64 实时双向同步）。
/// </summary>
public partial class EncodingToolPanel : UserControl
{
    private enum EditOrigin
    {
        Text,
        Hex,
        Base64,
    }

    private bool _syncing = true;
    private bool _isCompactLayout;
    private byte[] _currentBytes = Array.Empty<byte>();
    private EditOrigin _lastOrigin = EditOrigin.Text;

    /// <summary>用户成功复制任意内容时触发，供宿主工具箱展示统一浮层提示。</summary>
    public event Action<string>? Copied;

    public EncodingToolPanel()
    {
        InitializeComponent();

        try
        {
            CharsetSeg.ItemsSource = new[] { "ASCII", "UTF-8", "GBK" };
            int savedCharset = Math.Clamp(ToolsSettings.Instance.EncodeCharsetIndex, 0, 2);
            CharsetSeg.SetSelectedIndexImmediate(savedCharset);
        }
        finally
        {
            _syncing = false;
        }

        RefreshFormattedOutputs();
    }

    private TextEncodingKind CurrentEncoding => CharsetSeg.SelectedIndex switch
    {
        0 => TextEncodingKind.Ascii,
        2 => TextEncodingKind.Gbk,
        _ => TextEncodingKind.Utf8,
    };

    private void Panel_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (!e.WidthChanged || ActualWidth <= 1.0)
            return;

        bool wantCompact = _isCompactLayout ? ActualWidth < 600.0 : ActualWidth < 580.0;
        if (wantCompact != _isCompactLayout)
            ApplyResponsiveLayout(wantCompact);
    }

    private void ApplyResponsiveLayout(bool compact)
    {
        _isCompactLayout = compact;
        DetachElement(TextEditorGroup);
        DetachElement(HexEditorGroup);

        if (compact)
        {
            CompactSlotTop.Child = TextEditorGroup;
            CompactSlotBottom.Child = HexEditorGroup;
            EditorsWideGrid.Visibility = Visibility.Collapsed;
            EditorsCompactHost.Visibility = Visibility.Visible;
        }
        else
        {
            Grid.SetColumn(TextEditorGroup, 0);
            EditorsWideGrid.Children.Add(TextEditorGroup);
            Grid.SetColumn(HexEditorGroup, 2);
            EditorsWideGrid.Children.Add(HexEditorGroup);
            EditorsCompactHost.Visibility = Visibility.Collapsed;
            EditorsWideGrid.Visibility = Visibility.Visible;
        }
    }

    private static void DetachElement(UIElement element)
    {
        var parent = VisualTreeHelper.GetParent(element);
        if (parent is Panel panel)
            panel.Children.Remove(element);
        else if (parent is Decorator decorator && ReferenceEquals(decorator.Child, element))
            decorator.Child = null;
    }

    private void CharsetSeg_SelectionChanged(object? sender, int index)
    {
        if (_syncing) return;

        ToolsSettings.Instance.EncodeCharsetIndex = Math.Clamp(index, 0, 2);
        ToolsSettings.Instance.Save();

        if (_lastOrigin == EditOrigin.Text)
            SyncFromText();
        else
            SyncTextFromCurrentBytes();
    }

    private void EscapeModeSwitch_Changed(object sender, RoutedEventArgs e)
    {
        if (_syncing) return;

        if (_lastOrigin == EditOrigin.Text)
            SyncFromText();
        else
            SyncTextFromCurrentBytes();
    }

    private void SourceTextInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        _lastOrigin = EditOrigin.Text;
        SyncFromText();
    }

    private void HexInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        _lastOrigin = EditOrigin.Hex;
        SyncFromHex();
    }

    private void Base64Input_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncing) return;
        _lastOrigin = EditOrigin.Base64;
        SyncFromBase64();
    }

    private void SyncFromText()
    {
        var text = SourceTextInput.Text ?? string.Empty;
        byte[] bytes;

        if (EscapeModeSwitch.IsChecked == true)
        {
            if (!EncodingConverter.TryUnescapeCString(text, out bytes, out var err, CurrentEncoding))
            {
                ShowPrimaryError(err ?? "转义序列格式无效");
                return;
            }
        }
        else
        {
            bytes = EncodingConverter.TextToBytes(text, CurrentEncoding);
        }

        _currentBytes = bytes;
        HidePrimaryError();
        HideBase64Error();

        _syncing = true;
        try
        {
            HexInput.Text = EncodingConverter.FormatBytes(_currentBytes, HexOutputFormat.SpacedHex);
            Base64Input.Text = EncodingConverter.BytesToBase64(_currentBytes);
        }
        finally
        {
            _syncing = false;
        }

        RefreshFormattedOutputs();
    }

    private void SyncFromHex()
    {
        var raw = HexInput.Text ?? string.Empty;
        if (!EncodingConverter.TryParseHex(raw, out var bytes, out var err))
        {
            ShowPrimaryError(err ?? "HEX 格式无效");
            return;
        }

        _currentBytes = bytes;
        HidePrimaryError();
        HideBase64Error();

        _syncing = true;
        try
        {
            SourceTextInput.Text = FormatBytesForTextBox(_currentBytes);
            Base64Input.Text = EncodingConverter.BytesToBase64(_currentBytes);
        }
        finally
        {
            _syncing = false;
        }

        RefreshFormattedOutputs();
    }

    private void SyncFromBase64()
    {
        var raw = Base64Input.Text ?? string.Empty;
        if (!EncodingConverter.TryBase64ToBytes(raw, out var bytes, out var err))
        {
            ShowBase64Error(err ?? "Base64 格式无效");
            return;
        }

        _currentBytes = bytes;
        HidePrimaryError();
        HideBase64Error();

        _syncing = true;
        try
        {
            SourceTextInput.Text = FormatBytesForTextBox(_currentBytes);
            HexInput.Text = EncodingConverter.FormatBytes(_currentBytes, HexOutputFormat.SpacedHex);
        }
        finally
        {
            _syncing = false;
        }

        RefreshFormattedOutputs();
    }

    private void SyncTextFromCurrentBytes()
    {
        HidePrimaryError();
        _syncing = true;
        try
        {
            SourceTextInput.Text = FormatBytesForTextBox(_currentBytes);
        }
        finally
        {
            _syncing = false;
        }
        RefreshFormattedOutputs();
    }

    private string FormatBytesForTextBox(byte[] bytes)
    {
        if (bytes.Length == 0)
            return string.Empty;

        if (EscapeModeSwitch.IsChecked == true)
            return EncodingConverter.FormatBytes(bytes, HexOutputFormat.CEscape);

        return EncodingConverter.BytesToText(bytes, CurrentEncoding, replaceControlChars: false);
    }

    private void RefreshFormattedOutputs()
    {
        ByteCountText.Text = $"{_currentBytes.Length} 字节";
        OutSpacedHex.Text = EncodingConverter.FormatBytes(_currentBytes, HexOutputFormat.SpacedHex);
        OutCompactHex.Text = EncodingConverter.FormatBytes(_currentBytes, HexOutputFormat.CompactHex);
        OutPrefix0x.Text = EncodingConverter.FormatBytes(_currentBytes, HexOutputFormat.Prefix0x);
        OutCArray.Text = _currentBytes.Length == 0
            ? string.Empty
            : EncodingConverter.FormatBytes(_currentBytes, HexOutputFormat.CArray);
        OutCEscape.Text = EncodingConverter.FormatBytes(_currentBytes, HexOutputFormat.CEscape);
    }

    private void ShowPrimaryError(string message)
    {
        ErrorText.Text = message;
        ErrorBanner.Visibility = Visibility.Visible;
    }

    private void HidePrimaryError()
    {
        ErrorBanner.Visibility = Visibility.Collapsed;
        ErrorText.Text = string.Empty;
    }

    private void ShowBase64Error(string message)
    {
        Base64ErrorText.Text = message;
        Base64ErrorBanner.Visibility = Visibility.Visible;
    }

    private void HideBase64Error()
    {
        Base64ErrorBanner.Visibility = Visibility.Collapsed;
        Base64ErrorText.Text = string.Empty;
    }

    private void OnFillSample(object sender, RoutedEventArgs e)
    {
        _lastOrigin = EditOrigin.Text;
        SourceTextInput.Text = EscapeModeSwitch.IsChecked == true
            ? @"AT+VER=1.0\r\n"
            : "AT+VER=1.0\r\n串口调试";
    }

    private void OnClearAll(object sender, RoutedEventArgs e)
    {
        _currentBytes = Array.Empty<byte>();
        HidePrimaryError();
        HideBase64Error();

        _syncing = true;
        try
        {
            SourceTextInput.Text = string.Empty;
            HexInput.Text = string.Empty;
            Base64Input.Text = string.Empty;
        }
        finally
        {
            _syncing = false;
        }

        RefreshFormattedOutputs();
    }

    private void OnCopyText(object sender, RoutedEventArgs e)
        => ToolsUiHelper.CopyAndNotify(SourceTextInput.Text, "文本内容", Copied);

    private void OnCopyHexInput(object sender, RoutedEventArgs e)
        => ToolsUiHelper.CopyAndNotify(HexInput.Text, "HEX 字节流", Copied);

    private void OnCopyBase64(object sender, RoutedEventArgs e)
        => ToolsUiHelper.CopyAndNotify(Base64Input.Text, "Base64", Copied);

    private void OnCopyFormatted(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { Tag: string tag })
            return;

        (string text, string label) = tag switch
        {
            "spaced" => (OutSpacedHex.Text, "空格 HEX"),
            "compact" => (OutCompactHex.Text, "紧凑 HEX"),
            "prefix0x" => (OutPrefix0x.Text, "0x 列表"),
            "carray" => (OutCArray.Text, "C 数组"),
            "cescape" => (OutCEscape.Text, "C 转义串"),
            _ => (string.Empty, string.Empty),
        };

        ToolsUiHelper.CopyAndNotify(text, label, Copied);
    }
}
