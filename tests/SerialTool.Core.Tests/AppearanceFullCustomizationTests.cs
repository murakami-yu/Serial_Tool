using System.Reflection;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using SerialTool.App.Controls;
using SerialTool.App.Services;
using SerialTool.App.ViewModels;
using Xunit;

namespace SerialTool.Core.Tests;

/// <summary>
/// 全量 52 项外观令牌、6 分类精细调色、Alpha 不透明度保留、向后兼容持久化与实时画刷刷新回归测试。
/// </summary>
[Collection("ProcessExclusive")]
public class AppearanceFullCustomizationTests
{
    private static readonly (string PropName, string BrushKey, string CustomHex)[] TwelveNewTokens =
    {
        (nameof(Appearance.FilterMatchBgHex), "FilterMatchBgBrush", "#5512AA34"),
        (nameof(Appearance.FilterMatchRowBgHex), "FilterMatchRowBgBrush", "#2212AA34"),
        (nameof(Appearance.FindMatchBgHex), "FindMatchBgBrush", "#44FF00AA"),
        (nameof(Appearance.FindCurrentBgHex), "FindCurrentBgBrush", "#66FF2288"),
        (nameof(Appearance.FindCurrentBorderHex), "FindCurrentBorderBrush", "#FF0088"),
        (nameof(Appearance.OkBgHex), "OkBgBrush", "#3300CC44"),
        (nameof(Appearance.DangerBgHex), "DangerBgBrush", "#33EE1133"),
        (nameof(Appearance.WarnBgHex), "WarnBgBrush", "#33FFAA00"),
        (nameof(Appearance.TermCursorHex), "TermCursorBrush", "#00FFCC"),
        (nameof(Appearance.TermTabStripBgHex), "TermTabStripBgBrush", "#1E2A38"),
        (nameof(Appearance.WaveRxHex), "WaveRxBrush", "#2288FF"),
        (nameof(Appearance.WaveTxHex), "WaveTxBrush", "#FF6600"),
    };

    private static void RunOnSta(Action<Window> body, double width = 520, double height = 620)
        => WpfStaTestHost.RunOnSta(body, width, height);

    private static void PumpDispatcher(int ms = 35)
        => WpfStaTestHost.PumpDispatcher(ms);

    [Fact]
    public void PaletteCategories_HasSixTabsAnd52UniqueTokens_WithFullRoundTripAcrossAllSixPresets()
    {
        RunOnSta(host =>
        {
            _ = host;
            var ap = Appearance.Instance;
            var prevPreset = ap.BasePreset;
            try
            {
                var cats = Appearance.PaletteCategories;
                Assert.Equal(new[] { "视图", "控件", "文字", "高亮", "数据", "终端" }, cats.Select(c => c.Label).ToArray());
                Assert.Equal(new[] { 7, 14, 8, 8, 10, 5 }, cats.Select(c => c.Items.Length).ToArray());

                var allTokens = cats.SelectMany(c => c.Items).ToArray();
                Assert.Equal(52, allTokens.Length);
                Assert.Equal(52, allTokens.Select(t => t.PropertyName).Distinct(StringComparer.Ordinal).Count());
                Assert.Contains(allTokens, t => t.PropertyName == nameof(Appearance.ToolsBgHex));
                Assert.All(allTokens, t => Assert.False(string.IsNullOrWhiteSpace(t.Label)));

                foreach (var preset in Appearance.Presets)
                {
                    ap.ApplyPreset(preset);
                    Assert.Equal(preset.Name, ap.MatchPreset()?.Name);

                    foreach (var tk in allTokens)
                    {
                        var defHex = Appearance.GetPresetTokenHex(preset, tk.PropertyName);
                        Assert.False(string.IsNullOrWhiteSpace(defHex), $"{preset.Name}.{tk.PropertyName} default missing");
                        Assert.True(Appearance.TryParseColor(defHex, out _), $"{preset.Name}.{tk.PropertyName} invalid hex {defHex}");
                        Assert.Equal(defHex, ap.GetTokenHex(tk.PropertyName), ignoreCase: true);

                        // 修改单项后 MatchPreset 应切为自定义（null），ResetToken 应完整还原
                        var testHex = tk.PropertyName == nameof(Appearance.AccentHex) ? "#123456" : "#80123456";
                        if (string.Equals(testHex, defHex, StringComparison.OrdinalIgnoreCase))
                            testHex = "#70654321";

                        ap.SetTokenHex(tk.PropertyName, testHex);
                        Assert.Equal(testHex, ap.GetTokenHex(tk.PropertyName), ignoreCase: true);
                        Assert.Null(ap.MatchPreset());

                        if (tk.PropertyName == nameof(Appearance.AccentHex))
                        {
                            // ApplyAccent 会联动多组强调色，验证后整套恢复本预设
                            ap.ApplyPreset(preset);
                        }
                        else
                        {
                            ap.ResetToken(tk.PropertyName);
                            Assert.Equal(defHex, ap.GetTokenHex(tk.PropertyName), ignoreCase: true);
                        }
                    }

                    Assert.Equal(preset.Name, ap.MatchPreset()?.Name);
                }
            }
            finally
            {
                ap.ApplyPreset(prevPreset);
            }
        });
    }

    [Fact]
    public void AllTwelveNewTokens_UpdateApplicationBrushesExactArgb_SurviveDerivedRefresh_AndResetCleanly()
    {
        RunOnSta(host =>
        {
            _ = host;
            var ap = Appearance.Instance;
            var prevPreset = ap.BasePreset;
            System.ComponentModel.PropertyChangedEventHandler syncHandler = (_, a) =>
                ap.ApplyPropertyToApplication(Application.Current, a.PropertyName);
            ap.PropertyChanged += syncHandler;
            try
            {
                ap.ApplyPreset(Appearance.Presets[0]); // iOS 浅色
                var res = Application.Current.Resources;

                // 1) 写入全部 12 项自定义色值（含 8 位 #AARRGGBB 与 6 位 #RRGGBB），验证精确冻结画刷与自定义态
                foreach (var (propName, brushKey, customHex) in TwelveNewTokens)
                {
                    Assert.True(Appearance.TryParseColor(customHex, out var expectedColor));
                    ap.SetTokenHex(propName, customHex);

                    Assert.Equal(customHex, ap.GetTokenHex(propName), ignoreCase: true);
                    var brush = Assert.IsType<SolidColorBrush>(res[brushKey]);
                    Assert.True(brush.IsFrozen, $"{brushKey} must be frozen");
                    Assert.Equal(expectedColor, brush.Color);
                    Assert.Null(ap.MatchPreset());
                }

                // 2) 触发无关属性变化与全量 ApplyAllToApplication（含 ApplyDerivedBrushes），绝不覆盖用户显式自定义色
                ap.MainBgHex = "#EFEFF6";
                ap.ApplyAllToApplication(Application.Current);

                foreach (var (propName, brushKey, customHex) in TwelveNewTokens)
                {
                    Assert.True(Appearance.TryParseColor(customHex, out var expectedColor));
                    Assert.Equal(customHex, ap.GetTokenHex(propName), ignoreCase: true);
                    var brush = Assert.IsType<SolidColorBrush>(res[brushKey]);
                    Assert.Equal(expectedColor, brush.Color);
                }

                // 3) 逐项 ResetToken 精确恢复预设默认色与资源画刷
                ap.ResetToken(nameof(Appearance.MainBgHex));
                foreach (var (propName, brushKey, _) in TwelveNewTokens)
                {
                    var expectedHex = Appearance.GetPresetTokenHex(ap.BasePreset, propName);
                    Assert.NotNull(expectedHex);
                    Assert.True(Appearance.TryParseColor(expectedHex, out var expectedColor));

                    ap.ResetToken(propName);
                    Assert.Equal(expectedHex, ap.GetTokenHex(propName), ignoreCase: true);
                    var brush = Assert.IsType<SolidColorBrush>(res[brushKey]);
                    Assert.Equal(expectedColor, brush.Color);
                }

                Assert.Equal(ap.BasePreset.Name, ap.MatchPreset()?.Name);
            }
            finally
            {
                ap.PropertyChanged -= syncHandler;
                ap.ApplyPreset(prevPreset);
            }
        });
    }

    [Fact]
    public void RestoreBatch_BackwardCompatibleWithLegacyNullNewTokens_AndPreservesExplicitOverrides()
    {
        RunOnSta(host =>
        {
            _ = host;
            var ap = Appearance.Instance;
            var prevPreset = ap.BasePreset;
            try
            {
                // 场景 A：旧版 ui_settings.json（12 项新参数全部省略/null），但含自定义 AccentHex
                ap.RestoreBatch("深色夜间", a =>
                {
                    a.AccentHex = "#FF2D55";
                });

                foreach (var (propName, brushKey, _) in TwelveNewTokens)
                {
                    var hex = ap.GetTokenHex(propName);
                    Assert.True(Appearance.TryParseColor(hex, out var color), $"Derived {propName} invalid: {hex}");
                    Assert.True(color.A > 0, $"Derived {propName} should not be fully transparent");
                    var brush = Assert.IsType<SolidColorBrush>(Application.Current.Resources[brushKey]);
                    Assert.Equal(color, brush.Color);
                }

                Assert.True(Appearance.TryParseColor(ap.FindCurrentBorderHex, out var borderColor));
                Assert.Equal(255, borderColor.A);
                Assert.Equal(ap.TermTextHex, ap.TermCursorHex, ignoreCase: true);
                Assert.Equal(ap.TxHex, ap.WaveRxHex, ignoreCase: true);
                Assert.Equal(ap.WarnHex, ap.WaveTxHex, ignoreCase: true);
                Assert.Equal(ap.TemplateBgHex, ap.ToolsBgHex, ignoreCase: true);

                // 场景 A2：旧版 ui_settings.json 自定义了 TemplateBg 但缺省 ToolsBg，ToolsBgHex 应安全回落到 TemplateBgHex
                ap.RestoreBatch("深色夜间", a =>
                {
                    a.TemplateBgHex = "#2A2B30";
                });
                Assert.Equal("#2A2B30", ap.ToolsBgHex, ignoreCase: true);

                // 场景 B：新版 ui_settings.json 显式传入全部 12 项新令牌 + ToolsBg 自定义色，必须完整保留
                ap.RestoreBatch(
                    "深色夜间",
                    a => { a.TemplateBgHex = "#2A2B30"; },
                    filterMatchBgHex: "#5512AA34",
                    filterMatchRowBgHex: "#2212AA34",
                    findMatchBgHex: "#44FF00AA",
                    findCurrentBgHex: "#66FF2288",
                    findCurrentBorderHex: "#FF0088",
                    okBgHex: "#3300CC44",
                    dangerBgHex: "#33EE1133",
                    warnBgHex: "#33FFAA00",
                    termCursorHex: "#00FFCC",
                    termTabStripBgHex: "#1E2A38",
                    waveRxHex: "#2288FF",
                    waveTxHex: "#FF6600",
                    toolsBgHex: "#1E2228");

                Assert.Equal("#1E2228", ap.ToolsBgHex, ignoreCase: true);

                foreach (var (propName, brushKey, customHex) in TwelveNewTokens)
                {
                    Assert.Equal(customHex, ap.GetTokenHex(propName), ignoreCase: true);
                    Assert.True(Appearance.TryParseColor(customHex, out var expectedColor));
                    var brush = Assert.IsType<SolidColorBrush>(Application.Current.Resources[brushKey]);
                    Assert.Equal(expectedColor, brush.Color);
                }

                // 场景 C：验证 MainViewModel.UiSettings DTO 含全部 12 项新字段且可完整 JSON 序列化/反序列化（兼容缺省旧 JSON）
                var uiSettingsType = typeof(MainViewModel).GetNestedType("UiSettings", BindingFlags.NonPublic);
                Assert.NotNull(uiSettingsType);
                var dto = Activator.CreateInstance(uiSettingsType!);
                Assert.NotNull(dto);
                foreach (var (propName, _, customHex) in TwelveNewTokens)
                {
                    var pi = uiSettingsType!.GetProperty(propName, BindingFlags.Public | BindingFlags.Instance);
                    Assert.NotNull(pi);
                    pi!.SetValue(dto, customHex);
                }
                var toolsBgProp = uiSettingsType!.GetProperty("ToolsBg", BindingFlags.Public | BindingFlags.Instance);
                Assert.NotNull(toolsBgProp);
                toolsBgProp!.SetValue(dto, "#1E2228");
                var json = JsonSerializer.Serialize(dto, uiSettingsType!);
                var roundTripped = JsonSerializer.Deserialize(json, uiSettingsType!);
                Assert.NotNull(roundTripped);
                Assert.Equal("#1E2228", (string?)toolsBgProp.GetValue(roundTripped));
                foreach (var (propName, _, customHex) in TwelveNewTokens)
                {
                    var pi = uiSettingsType!.GetProperty(propName, BindingFlags.Public | BindingFlags.Instance)!;
                    Assert.Equal(customHex, (string?)pi.GetValue(roundTripped));
                }

                // 缺省旧 JSON 反序列化后 12 项新字段与 ToolsBg 均为 null
                var legacyDto = JsonSerializer.Deserialize("{\"ActivePresetName\":\"iOS 浅色\",\"Accent\":\"#007AFF\"}", uiSettingsType!);
                Assert.NotNull(legacyDto);
                Assert.Null(toolsBgProp.GetValue(legacyDto));
                foreach (var (propName, _, _) in TwelveNewTokens)
                {
                    var pi = uiSettingsType!.GetProperty(propName, BindingFlags.Public | BindingFlags.Instance)!;
                    Assert.Null(pi.GetValue(legacyDto));
                }
            }
            finally
            {
                ap.ApplyPreset(prevPreset);
            }
        });
    }

    [Fact]
    public void PaletteFlyout_AlphaPreservation_ArgbHexInput_QuickSwatch_AndSingleTokenReset()
    {
        RunOnSta(host =>
        {
            var ap = Appearance.Instance;
            var prevPreset = ap.BasePreset;
            try
            {
                ap.ApplyPreset(Appearance.Presets[0]); // iOS 浅色

                var anchor = new Button { Content = "Palette", Width = 36, Height = 28, HorizontalAlignment = HorizontalAlignment.Right };
                var flyout = new PaletteFlyout();
                var grid = new Grid();
                grid.Children.Add(anchor);
                grid.Children.Add(flyout);
                host.Content = grid;
                host.Show();
                PumpDispatcher(40);

                flyout.Toggle(anchor);
                PumpDispatcher(50);
                Assert.True(flyout.IsOpen);

                // 切换到 Tab 2「精细调色」并选中第 4 个分类「高亮」
                var mainTabSeg = Assert.IsType<SegmentedControl>(flyout.FindName("MainTabSeg"));
                var catSeg = Assert.IsType<SegmentedControl>(flyout.FindName("CatSeg"));
                mainTabSeg.SelectedIndex = 1;
                PumpDispatcher(30);
                catSeg.SelectedIndex = 3; // 高亮
                PumpDispatcher(30);

                // 点击「查找当前底」（FindCurrentBgHex，位于高亮分类第 4 项 index=3）
                var chipsGrid = Assert.IsType<System.Windows.Controls.Primitives.UniformGrid>(flyout.FindName("TokenChipsGrid"));
                var findCurrentChip = Assert.IsType<Border>(chipsGrid.Children[3]);
                findCurrentChip.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, Environment.TickCount, MouseButton.Left)
                {
                    RoutedEvent = UIElement.MouseLeftButtonDownEvent,
                    Source = findCurrentChip
                });
                PumpDispatcher(30);

                var hexBox = Assert.IsType<TextBox>(flyout.FindName("HexBox"));
                var rBox = Assert.IsType<TextBox>(flyout.FindName("RBox"));
                var gBox = Assert.IsType<TextBox>(flyout.FindName("GBox"));
                var bBox = Assert.IsType<TextBox>(flyout.FindName("BBox"));
                var alphaReadout = Assert.IsType<TextBlock>(flyout.FindName("AlphaReadout"));

                // 1) 加载半透明 FindCurrentBgHex 必须保留真实 Alpha（A < 255），绝不压平为不透明 7 位 #RRGGBB
                var defaultHex = Appearance.GetPresetTokenHex(ap.BasePreset, nameof(Appearance.FindCurrentBgHex))!;
                Assert.True(Appearance.TryParseColor(defaultHex, out var defaultColor));
                Assert.True(defaultColor.A < 255);
                Assert.Equal(9, hexBox.Text.Length);
                Assert.Equal(defaultHex, hexBox.Text, ignoreCase: true);
                Assert.NotEqual("100%", alphaReadout.Text);

                // 2) 点击快捷色环（玫红 #FF2D55，index=3）：必须替换 RGB 并严格保留原 Alpha
                var swatchesGrid = Assert.IsType<System.Windows.Controls.Primitives.UniformGrid>(flyout.FindName("CustomSwatchesGrid"));
                var roseSwatch = Assert.IsType<Border>(swatchesGrid.Children[3]);
                roseSwatch.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, Environment.TickCount, MouseButton.Left)
                {
                    RoutedEvent = UIElement.MouseLeftButtonDownEvent,
                    Source = roseSwatch
                });
                PumpDispatcher(30);

                Assert.True(Appearance.TryParseColor(ap.FindCurrentBgHex, out var afterSwatch));
                Assert.Equal(defaultColor.A, afterSwatch.A);
                Assert.Equal(0xFF, afterSwatch.R);
                Assert.Equal(0x2D, afterSwatch.G);
                Assert.Equal(0x55, afterSwatch.B);

                // 3) 修改 R/G/B 输入框：同样保留当前 Alpha
                rBox.Text = "16";
                gBox.Text = "200";
                bBox.Text = "90";
                PumpDispatcher(20);
                Assert.True(Appearance.TryParseColor(ap.FindCurrentBgHex, out var afterRgb));
                Assert.Equal(defaultColor.A, afterRgb.A);
                Assert.Equal(16, afterRgb.R);
                Assert.Equal(200, afterRgb.G);
                Assert.Equal(90, afterRgb.B);

                // 4) 直接在 HexBox 输入 8 位 #AARRGGBB（#80FF00AA）：精确解析并更新不透明度百分比
                hexBox.Text = "#80FF00AA";
                PumpDispatcher(20);
                Assert.True(Appearance.TryParseColor(ap.FindCurrentBgHex, out var afterHex));
                Assert.Equal(Color.FromArgb(0x80, 0xFF, 0x00, 0xAA), afterHex);
                Assert.Equal("50%", alphaReadout.Text);

                // 5) 点击「单项默认」按钮：精确还原预设默认 ARGB 并同步 UI
                var resetSingleMethod = typeof(PaletteFlyout).GetMethod("ResetSingleToken_Click", BindingFlags.Instance | BindingFlags.NonPublic);
                Assert.NotNull(resetSingleMethod);
                resetSingleMethod!.Invoke(flyout, new object[] { flyout, new RoutedEventArgs() });
                PumpDispatcher(20);

                Assert.Equal(defaultHex, ap.FindCurrentBgHex, ignoreCase: true);
                Assert.Equal(defaultHex, hexBox.Text, ignoreCase: true);

                flyout.Close();
            }
            finally
            {
                ap.ApplyPreset(prevPreset);
            }
        });
    }
}
