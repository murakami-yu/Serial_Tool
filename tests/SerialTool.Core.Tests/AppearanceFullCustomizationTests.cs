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

    [Fact]
    public void TerminalView_ForegroundColor_PreservesAlpha_HandlesPureBlack_HarmonizesAnsiWhite_AndKeepsSemanticAnsiColors()
    {
        RunOnSta(host =>
        {
            var ap = Appearance.Instance;
            var prevPreset = ap.BasePreset;
            try
            {
                ap.ApplyPreset(Appearance.Presets[0]); // iOS 浅色 (#16161A / #D6D9E0)

                var view = new TerminalView(scrollback: 200) { Width = 480, Height = 200 };
                host.Content = view;
                host.Show();
                PumpDispatcher(40);

                // 写入混合内容：默认正文、ANSI 白(37)、ANSI 亮白(97)、ANSI 红(31)、ANSI 弱化(90)、真彩纯黑(0,0,0)、反显
                view.Terminal.Write(
                    "A" +
                    "\x1b[37mW" +
                    "\x1b[97mB" +
                    "\x1b[31mR" +
                    "\x1b[90mM" +
                    "\x1b[38;2;0;0;0mK" +
                    "\x1b[0;7mI\x1b[0m");
                PumpDispatcher(30);

                var resolveMethod = typeof(TerminalView).GetMethod("ResolveCellColors", BindingFlags.Instance | BindingFlags.NonPublic)!;
                var line = view.Terminal.Buffer.Lines[0]!;

                (uint fg, uint bg) ResolveAt(int col)
                    => ((uint fg, uint bg))resolveMethod.Invoke(view, new object[] { line[col].Attributes })!;

                // 1) 设置半透明鲜绿正文色：默认正文 / ANSI 白(37) / ANSI 亮白(97) 联动且保留 Alpha=0x80；
                //    ANSI 红(31) 保持语义红不变；真彩纯黑保持 #FF000000 不被误回退
                var translucentGreen = Color.FromArgb(0x80, 0x00, 0xE6, 0x55);
                view.SetContentForeground(translucentGreen);
                PumpDispatcher(20);

                var expectedBright = TerminalView.DeriveAnsiBrightWhite(translucentGreen, Color.FromRgb(0x16, 0x16, 0x1A));
                uint ToArgb(Color c) => ((uint)c.A << 24) | ((uint)c.R << 16) | ((uint)c.G << 8) | c.B;

                Assert.Equal(ToArgb(translucentGreen), ResolveAt(0).fg); // 默认正文 'A'
                Assert.Equal(ToArgb(translucentGreen), ResolveAt(1).fg); // ANSI 37 'W'
                Assert.Equal(ToArgb(expectedBright), ResolveAt(2).fg);   // ANSI 97 'B'
                Assert.Equal(0xFFC50F1Fu, ResolveAt(3).fg);              // ANSI 31 'R' 语义色不被覆写
                Assert.Equal(0xFF000000u, ResolveAt(5).fg);              // 真彩纯黑 'K' 不误回退

                // 验证实际渲染到 TextVisual 的 GlyphRunDrawing 画刷包含精确半透明绿与纯黑
                var vh = typeof(TerminalView).GetField("_visualHost", BindingFlags.Instance | BindingFlags.NonPublic)!.GetValue(view)!;
                var textVisual = (DrawingVisual)vh.GetType().GetField("TextVisual")!.GetValue(vh)!;
                var renderedFgColors = CollectGlyphColors(textVisual.Drawing);
                Assert.Contains(translucentGreen, renderedFgColors);
                Assert.Contains(expectedBright, renderedFgColors);
                Assert.Contains(Colors.Black, renderedFgColors);

                // 2) 设置半透明弱化字：ANSI 90 精确同步 ARGB
                var translucentMuted = Color.FromArgb(0x90, 0xAA, 0xBB, 0xCC);
                view.SetContentMuted(translucentMuted);
                Assert.Equal(ToArgb(translucentMuted), ResolveAt(4).fg);

                // 3) 浅色底 + 纯黑正文：默认正文 / ANSI 37 / ANSI 97 全部清晰可读（绝不出现浅底白字）
                view.SetContentBackground(Colors.White);
                view.SetContentForeground(Colors.Black);
                Assert.Equal(0xFF000000u, ResolveAt(0).fg);
                Assert.Equal(0xFF000000u, ResolveAt(1).fg);
                Assert.Equal(0xFF000000u, ResolveAt(2).fg);

                // 4) 纯黑底 + 白色正文下的反显单元格：反显后前景应为纯黑 #FF000000（修复旧版 rgb==0 误回退成白字糊底）
                view.SetContentBackground(Colors.Black);
                view.SetContentForeground(Colors.White);
                var invColors = ResolveAt(6);
                Assert.Equal(0xFF000000u, invColors.fg);
                Assert.Equal(0xFFFFFFFFu, invColors.bg);

                // 5) 改独立光标色（含 Alpha）：仅刷新光标层，_themeVersion 绝不递增（正文零重绘）
                var themeVerField = typeof(TerminalView).GetField("_themeVersion", BindingFlags.Instance | BindingFlags.NonPublic)!;
                var verBeforeCursor = (int)themeVerField.GetValue(view)!;
                var translucentCursor = Color.FromArgb(0x88, 0xFF, 0x33, 0x66);
                view.SetCursorColor(translucentCursor);
                Assert.Equal(verBeforeCursor, (int)themeVerField.GetValue(view)!);

                var cursorVisual = (DrawingVisual)vh.GetType().GetField("CursorVisual")!.GetValue(vh)!;
                var cursorColors = CollectGeometryColors(cursorVisual.Drawing);
                Assert.Contains(translucentCursor, cursorColors);

                // 6) 远端 OSC 10 仍可运行时覆写默认前景色
                view.Terminal.Write("\x1b]10;#112233\x07");
                Assert.Equal(0xFF112233u, ResolveAt(0).fg);

                view.Dispose();
            }
            finally
            {
                ap.ApplyPreset(prevPreset);
            }
        });
    }

    [Fact]
    public void PaletteFlyout_HueDragOnLowSaturationTerminalText_BecomesVividChromatic_AndPreservesChromaticColors()
    {
        RunOnSta(host =>
        {
            var ap = Appearance.Instance;
            var prevPreset = ap.BasePreset;
            try
            {
                ap.ApplyPreset(Appearance.Presets[0]); // iOS 浅色，TermTextHex = #D6D9E0 (S≈4.5%)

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

                var mainTabSeg = Assert.IsType<SegmentedControl>(flyout.FindName("MainTabSeg"));
                var catSeg = Assert.IsType<SegmentedControl>(flyout.FindName("CatSeg"));
                mainTabSeg.SelectedIndex = 1; // 精细调色
                PumpDispatcher(30);
                catSeg.SelectedIndex = 5; // 终端
                PumpDispatcher(30);

                // 点击「终端正文」（index=1），校验悬停提示明确包含「主连接」
                var chipsGrid = Assert.IsType<System.Windows.Controls.Primitives.UniformGrid>(flyout.FindName("TokenChipsGrid"));
                var termTextChip = Assert.IsType<Border>(chipsGrid.Children[1]);
                Assert.Contains("主连接", termTextChip.ToolTip as string ?? string.Empty);

                termTextChip.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, Environment.TickCount, MouseButton.Left)
                {
                    RoutedEvent = UIElement.MouseLeftButtonDownEvent,
                    Source = termTextChip
                });
                PumpDispatcher(30);

                // 直接拖动彩虹色相条到绿色区（1/3 处）：原本 #D6D9E0 饱和度仅 4.5%，应自动抬升为鲜明绿色而非灰白 #D6E0D6
                var hueArea = Assert.IsType<Grid>(flyout.FindName("HueArea"));
                var updateHue = typeof(PaletteFlyout).GetMethod("UpdateHueFromPoint", BindingFlags.Instance | BindingFlags.NonPublic)!;
                updateHue.Invoke(flyout, new object[] { new Point(hueArea.ActualWidth / 3.0, 4) });
                PumpDispatcher(30);

                Assert.True(Appearance.TryParseColor(ap.TermTextHex, out var afterHue));
                var (_, sAfter, vAfter) = QuickColorPopover.RgbToHsv(afterHue);
                Assert.True(sAfter >= 0.60, $"Expected vivid saturation after hue drag on #D6D9E0, got S={sAfter:F2} ({ap.TermTextHex})");
                Assert.True(vAfter >= 0.80, $"Expected preserved brightness on #D6D9E0, got V={vAfter:F2} ({ap.TermTextHex})");
                Assert.True(afterHue.G > afterHue.R + 100 && afterHue.G > afterHue.B + 100,
                    $"Expected clear green hue, got {ap.TermTextHex}");

                // 纯黑（S=0, V=0）拖动色相条应同时抬升 S 与 V；已有彩度的颜色拖动色相条应保持原 S/V 不变
                double blackS = 0.0, blackV = 0.0;
                QuickColorPopover.EnsureChromaticForHuePick(ref blackS, ref blackV);
                Assert.True(blackS >= 0.60 && blackV >= 0.50);

                double vividS = 0.45, vividV = 0.78;
                QuickColorPopover.EnsureChromaticForHuePick(ref vividS, ref vividV);
                Assert.Equal(0.45, vividS, 6);
                Assert.Equal(0.78, vividV, 6);

                flyout.Close();
            }
            finally
            {
                ap.ApplyPreset(prevPreset);
            }
        });
    }

    private static HashSet<Color> CollectGlyphColors(Drawing? drawing)
    {
        var set = new HashSet<Color>();
        void Walk(Drawing? cur)
        {
            if (cur is DrawingGroup g)
            {
                foreach (var child in g.Children) Walk(child);
            }
            else if (cur is GlyphRunDrawing gr && gr.ForegroundBrush is SolidColorBrush sb)
            {
                set.Add(sb.Color);
            }
        }
        Walk(drawing);
        return set;
    }

    private static HashSet<Color> CollectGeometryColors(Drawing? drawing)
    {
        var set = new HashSet<Color>();
        void Walk(Drawing? cur)
        {
            if (cur is DrawingGroup g)
            {
                foreach (var child in g.Children) Walk(child);
            }
            else if (cur is GeometryDrawing gd)
            {
                if (gd.Brush is SolidColorBrush fb) set.Add(fb.Color);
                if (gd.Pen?.Brush is SolidColorBrush pb) set.Add(pb.Color);
            }
        }
        Walk(drawing);
        return set;
    }
}
