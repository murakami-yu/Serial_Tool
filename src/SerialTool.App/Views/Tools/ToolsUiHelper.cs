using System.Globalization;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using SerialTool.App.Controls;

namespace SerialTool.App.Views.Tools;

/// <summary>嵌入式工具箱共享 UI 辅助方法（安全剪贴板写入、提示文案裁剪、轻量化复制按钮构造）。</summary>
public static class ToolsUiHelper
{
    private const int ClipboardRetryCount = 6;
    private const int ClipboardRetryDelayMs = 15;

    /// <summary>
    /// 安全写入系统剪贴板（短暂重试以避开外部程序占锁导致的 CLIPBRD_E_CANT_OPEN 异常）。
    /// 空文本或 null 返回 false。
    /// </summary>
    public static bool TryCopyText(string? text)
    {
        if (string.IsNullOrEmpty(text))
            return false;

        for (int attempt = 0; attempt < ClipboardRetryCount; attempt++)
        {
            try
            {
                Clipboard.SetDataObject(text, copy: true);
                return true;
            }
            catch (ExternalException)
            {
                if (attempt == ClipboardRetryCount - 1)
                    break;
                Thread.Sleep(ClipboardRetryDelayMs);
            }
            catch
            {
                return false;
            }
        }

        try
        {
            Clipboard.SetText(text);
            return true;
        }
        catch
        {
            return false;
        }
    }

    /// <summary>安全复制文本并在成功时触发统一的 Copied 通知事件。</summary>
    public static bool CopyAndNotify(string? text, string label, Action<string>? onCopied)
    {
        if (!TryCopyText(text))
            return false;

        onCopied?.Invoke(BuildToastLabel(label, text));
        return true;
    }

    /// <summary>构造紧凑的复制提示文案（短值附带预览，长值或换行仅显示标签名）。</summary>
    public static string BuildToastLabel(string label, string? value)
    {
        if (string.IsNullOrWhiteSpace(value))
            return label;

        var singleLine = value.Replace("\r", string.Empty, StringComparison.Ordinal)
                              .Replace("\n", " ", StringComparison.Ordinal)
                              .Trim();
        if (singleLine.Length == 0)
            return label;

        if (singleLine.Length <= 24)
            return string.IsNullOrWhiteSpace(label) ? singleLine : $"{label} · {singleLine}";

        return string.IsNullOrWhiteSpace(label) ? singleLine[..22] + "…" : label;
    }

    /// <summary>容错解析十六进制无符号 32 位整数（忽略空格、下划线、0x/0X 前缀）。</summary>
    public static bool TryParseHexUInt32(string? raw, out uint value)
    {
        value = 0;
        if (string.IsNullOrWhiteSpace(raw))
            return false;

        var s = raw.Trim().Replace(" ", string.Empty, StringComparison.Ordinal)
                          .Replace("_", string.Empty, StringComparison.Ordinal);
        if (s.StartsWith("0x", StringComparison.OrdinalIgnoreCase))
            s = s[2..];

        if (s.Length == 0 || s.Length > 8)
            return false;

        return uint.TryParse(s, NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out value);
    }

    /// <summary>构造统一样式的极简无边框复制图标按钮（用于动态渲染的表格/矩阵行）。</summary>
    public static Button CreateCopyIconButton(FrameworkElement resourceHost, string toolTip, RoutedEventHandler onClick, double size = 24, double iconSize = 12.5)
    {
        var btn = new Button
        {
            Width = size,
            Height = size,
            ToolTip = toolTip,
            VerticalAlignment = VerticalAlignment.Center,
            HorizontalAlignment = HorizontalAlignment.Center,
        };
        if (resourceHost.TryFindResource("BorderlessIconButton") is Style btnStyle)
            btn.Style = btnStyle;
        if (resourceHost.TryFindResource("IcoCopy") is System.Windows.Media.Geometry ico)
            UiProps.SetIconData(btn, ico);
        UiProps.SetIconSize(btn, iconSize);
        btn.Click += onClick;
        return btn;
    }
}
