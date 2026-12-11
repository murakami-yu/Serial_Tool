using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;

namespace SerialTool.App.Services;

/// <summary>Windows 11 DWM 原生圆角边框与主题联动辅助类：
/// 启用系统级圆角裁剪（DWMWCP_ROUND）、原生投影、深/浅色沉浸模式与实时同步的主题边框色。</summary>
public static class WindowChromeHelper
{
    private const int DWMWA_USE_IMMERSIVE_DARK_MODE = 20;
    private const int DWMWA_WINDOW_CORNER_PREFERENCE = 33;
    private const int DWMWA_BORDER_COLOR = 34;

    private const int DWMWCP_ROUND = 2;

    [DllImport("dwmapi.dll", PreserveSig = true)]
    private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attribute, ref int value, int size);

    /// <summary>为指定窗口启用 Windows 11 原生圆角边框，并自动跟随 Appearance 与当前活动视图实时更新深浅模式与边框色。</summary>
    public static void EnableRoundedCorners(Window window)
    {
        if (window is null) return;

        bool cornerApplied = false;
        bool updateScheduled = false;
        bool closed = false;
        int lastDarkMode = -1;
        int lastBorderColorRef = -1;

        void ApplyNow()
        {
            updateScheduled = false;
            if (closed) return;
            var hwnd = new WindowInteropHelper(window).Handle;
            if (hwnd == IntPtr.Zero) return;

            if (!cornerApplied)
            {
                cornerApplied = true;
                ApplyCornerPreference(hwnd);
            }

            bool trackActiveView = ReferenceEquals(window, Application.Current?.MainWindow);
            ApplyThemeAttributes(hwnd, trackActiveView, ref lastDarkMode, ref lastBorderColorRef);
        }

        void ScheduleUpdate()
        {
            if (closed || updateScheduled) return;
            updateScheduled = true;
            window.Dispatcher.InvokeAsync(ApplyNow, DispatcherPriority.Render);
        }

        void OnAppearanceChanged(object? sender, PropertyChangedEventArgs e)
        {
            if (e.PropertyName is nameof(Appearance.BorderHex)
                or nameof(Appearance.MainBgHex)
                or nameof(Appearance.TerminalBgHex)
                or nameof(Appearance.ChartBgHex)
                or nameof(Appearance.TemplateBgHex)
                or nameof(Appearance.ToolsBgHex)
                or nameof(Appearance.PanelHex))
            {
                ScheduleUpdate();
            }
        }

        void OnActiveViewChanged(AppWindowKind _)
        {
            if (ReferenceEquals(window, Application.Current?.MainWindow))
                ScheduleUpdate();
        }

        if (new WindowInteropHelper(window).Handle != IntPtr.Zero)
        {
            ApplyNow();
        }
        else
        {
            void OnSourceInitialized(object? s, EventArgs a)
            {
                window.SourceInitialized -= OnSourceInitialized;
                ApplyNow();
            }
            window.SourceInitialized += OnSourceInitialized;
        }

        Appearance.Instance.PropertyChanged += OnAppearanceChanged;
        WindowCoordinator.Instance.ActiveViewChanged += OnActiveViewChanged;
        window.Closed += (_, _) =>
        {
            closed = true;
            Appearance.Instance.PropertyChanged -= OnAppearanceChanged;
            WindowCoordinator.Instance.ActiveViewChanged -= OnActiveViewChanged;
        };
    }

    private static void ApplyCornerPreference(IntPtr hwnd)
    {
        try
        {
            int pref = DWMWCP_ROUND;
            _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, ref pref, sizeof(int));
        }
        catch
        {
            // 非 Windows 11 环境安全忽略
        }
    }

    private static void ApplyThemeAttributes(IntPtr hwnd, bool trackActiveView, ref int lastDarkMode, ref int lastBorderColorRef)
    {
        try
        {
            var ap = Appearance.Instance;
            var bgHex = trackActiveView
                ? WindowCoordinator.Instance.ActiveView switch
                {
                    AppWindowKind.Terminal => ap.TerminalBgHex,
                    AppWindowKind.Chart => ap.ChartBgHex,
                    AppWindowKind.Template => ap.TemplateBgHex,
                    AppWindowKind.Tools => ap.ToolsBgHex,
                    _ => ap.MainBgHex,
                }
                : ap.MainBgHex;

            var bg = Appearance.ParseColorOrDefault(bgHex, Colors.White);
            double luma = (0.299 * bg.R + 0.587 * bg.G + 0.114 * bg.B) / 255.0;
            int darkMode = luma < 0.4 ? 1 : 0;
            if (darkMode != lastDarkMode)
            {
                lastDarkMode = darkMode;
                _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, ref darkMode, sizeof(int));
            }

            // 将含透明通道的边框色与当前窗体底色合成为不透明实色再转 Win32 COLORREF (0x00BBGGRR)
            var rawBorder = Appearance.ParseColorOrDefault(ap.BorderHex, Color.FromRgb(0xD0, 0xD0, 0xD6));
            var solidBorder = BlendOver(rawBorder, bg);
            int colorRef = solidBorder.R | (solidBorder.G << 8) | (solidBorder.B << 16);
            if (colorRef != lastBorderColorRef)
            {
                lastBorderColorRef = colorRef;
                _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, ref colorRef, sizeof(int));
            }
        }
        catch
        {
            // 旧版系统不支持 DWMWA_BORDER_COLOR / DARK_MODE 时安全忽略
        }
    }

    private static Color BlendOver(Color fg, Color bg)
    {
        if (fg.A == 255) return fg;
        double a = fg.A / 255.0;
        return Color.FromRgb(
            (byte)Math.Clamp(Math.Round(fg.R * a + bg.R * (1 - a)), 0, 255),
            (byte)Math.Clamp(Math.Round(fg.G * a + bg.G * (1 - a)), 0, 255),
            (byte)Math.Clamp(Math.Round(fg.B * a + bg.B * (1 - a)), 0, 255));
    }
}
