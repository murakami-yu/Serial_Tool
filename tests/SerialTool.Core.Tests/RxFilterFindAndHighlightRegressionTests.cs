using System.Diagnostics;
using System.Reflection;
using System.Text;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Documents;
using System.Windows.Media;
using SerialTool.App;
using SerialTool.App.Controls;
using SerialTool.App.Services;
using SerialTool.App.ViewModels;
using SerialTool.App.Views;
using SerialTool.Backends;
using SerialTool.Backends.Serial;
using SerialTool.Core;
using SerialTool.Core.Framing;
using Xunit;

namespace SerialTool.Core.Tests;

/// <summary>
/// v1.8.0 Stage 1+2 综合回归测试：
/// 1) 6 套内置主题与自定义配色的 WCAG 双层高亮对比度校验（Panel / Fill / Dual Overlap）；
/// 2) MainViewModel 筛选展示模式（仅看匹配 / 高亮全部）、空词复位、HEX 切编码重刷、协议解析帧元数据筛选、全量/隐藏查找计数 100% 对齐；
/// 3) RxFindHighlightAdorner 在多 Run 拆分段落、16 KB 折行 2,000+ 命中（400 矩形预算）、脱离文档防御与幂等 Detach 下的稳定性。
/// </summary>
[Collection("ProcessExclusive")]
public class RxFilterFindAndHighlightRegressionTests
{
    static RxFilterFindAndHighlightRegressionTests()
    {
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
    }

    private static void RunOnSta(Action<Window> body, double width = 460, double height = 240)
        => WpfStaTestHost.RunOnSta(body, width, height);

    private static void PumpDispatcher(int ms = 35)
        => WpfStaTestHost.PumpDispatcher(ms);

    // ==================== 1. 6 套主题 WCAG 双层高亮对比度校验 ====================

    [Fact]
    public void ComputeHighlightPalette_AllSixBuiltInPresets_MeetWcagAcrossPanelFillAndDualOverlap()
    {
        Assert.Equal(6, Appearance.Presets.Length);

        foreach (var preset in Appearance.Presets)
        {
            var mainBg = Appearance.ParseColorOrDefault(preset.MainBg, Colors.White);
            var isDark = (0.299 * mainBg.R + 0.587 * mainBg.G + 0.114 * mainBg.B) < 128;
            var isHighContrast = string.Equals(preset.Name, "高对比", StringComparison.OrdinalIgnoreCase);

            var panel = Appearance.ParseColorOrDefault(preset.Panel, Colors.White);
            var fill = Appearance.ParseColorOrDefault(preset.Fill, Colors.Gray);
            var text = Appearance.ParseColorOrDefault(preset.Text, isDark ? Colors.White : Colors.Black);
            var accent = Appearance.ParseColorOrDefault(preset.Accent, Colors.DodgerBlue);
            var warn = Appearance.ParseColorOrDefault(preset.Warn, Colors.Orange);

            var pal = Appearance.ComputeHighlightPalette(panel, fill, text, accent, warn, isDark, isHighContrast);

            var opaquePanel = Color.FromRgb(panel.R, panel.G, panel.B);
            var opaqueFill = Appearance.BlendOver(fill, opaquePanel);
            var opaqueText = Appearance.BlendOver(text, opaquePanel);

            double minRatio = isHighContrast ? 7.0 : 4.5;

            // 1) 字下冷色筛选层（Run.Background 与 高亮全部行底）
            var filterOverPanel = Appearance.BlendOver(pal.FilterMatchBg, opaquePanel);
            var rowOverPanel = Appearance.BlendOver(pal.FilterMatchRowBg, opaquePanel);
            var filterOverRow = Appearance.BlendOver(pal.FilterMatchBg, rowOverPanel);

            var crFilter = Appearance.ContrastRatio(opaqueText, filterOverPanel);
            var crRow = Appearance.ContrastRatio(opaqueText, rowOverPanel);
            Assert.True(crFilter >= minRatio, $"[{preset.Name}] FilterMatchBg contrast {crFilter:F2} < {minRatio}");
            Assert.True(crRow >= minRatio, $"[{preset.Name}] FilterMatchRowBg contrast {crRow:F2} < {minRatio}");

            // 2) 字上暖色查找层（Panel / Fill 系统行 / Dual Overlap = Filter + Row + Find）
            foreach (var (name, overlay) in new[] { ("FindMatchBg", pal.FindMatchBg), ("FindCurrentBg", pal.FindCurrentBg) })
            {
                var fgOver = Appearance.BlendOver(overlay, opaqueText);

                var crPanel = Appearance.ContrastRatio(fgOver, Appearance.BlendOver(overlay, opaquePanel));
                var crFill = Appearance.ContrastRatio(fgOver, Appearance.BlendOver(overlay, opaqueFill));
                var crDualPanel = Appearance.ContrastRatio(fgOver, Appearance.BlendOver(overlay, filterOverPanel));
                var crDualRow = Appearance.ContrastRatio(fgOver, Appearance.BlendOver(overlay, filterOverRow));

                Assert.True(crPanel >= minRatio, $"[{preset.Name}] {name} on Panel contrast {crPanel:F2} < {minRatio}");
                Assert.True(crFill >= minRatio, $"[{preset.Name}] {name} on Fill contrast {crFill:F2} < {minRatio}");
                Assert.True(crDualPanel >= minRatio, $"[{preset.Name}] {name} Dual(Filter+Find) contrast {crDualPanel:F2} < {minRatio}");
                Assert.True(crDualRow >= minRatio, $"[{preset.Name}] {name} Dual(Filter+Row+Find) contrast {crDualRow:F2} < {minRatio}");
            }

            // 3) 当前命中高对比不透明描边与视觉层次感（Current > Other, Keyword > Row）
            Assert.Equal(255, pal.FindCurrentBorder.A);
            var minBorderRatio = isHighContrast ? 9.0 : (isDark ? 6.5 : 3.8);
            var crBorder = Appearance.ContrastRatio(pal.FindCurrentBorder, opaquePanel);
            Assert.True(crBorder >= minBorderRatio, $"[{preset.Name}] FindCurrentBorder contrast {crBorder:F2} < {minBorderRatio}");

            Assert.True(pal.FindCurrentBg.A > pal.FindMatchBg.A, $"[{preset.Name}] Current find alpha should exceed other find alpha");
            Assert.True(pal.FilterMatchBg.A > pal.FilterMatchRowBg.A, $"[{preset.Name}] Keyword filter alpha should exceed row tint alpha");
        }
    }

    [Fact]
    public void ComputeHighlightPalette_ExtremeCustomColors_StillClampSafelyAboveWcag()
    {
        // 极端浅底 + 亮黄强调色 / 极端纯黑 OLED 底 + 纯白文字
        var cases = new[]
        {
            (Panel: Colors.White, Fill: Color.FromRgb(0xEB, 0xEB, 0xEE), Text: Color.FromRgb(0x18, 0x18, 0x1A), Accent: Color.FromRgb(0xFF, 0xE6, 0x00), Warn: Color.FromRgb(0xFF, 0xD0, 0x00), Dark: false, Hc: false),
            (Panel: Colors.Black, Fill: Color.FromRgb(0x1C, 0x1C, 0x20), Text: Colors.White, Accent: Color.FromRgb(0x00, 0xFF, 0xCC), Warn: Color.FromRgb(0xFF, 0xB8, 0x00), Dark: true, Hc: true),
        };

        foreach (var c in cases)
        {
            var pal = Appearance.ComputeHighlightPalette(c.Panel, c.Fill, c.Text, c.Accent, c.Warn, c.Dark, c.Hc);
            double minRatio = c.Hc ? 7.0 : 4.5;

            var filterOverRow = Appearance.BlendOver(pal.FilterMatchBg, Appearance.BlendOver(pal.FilterMatchRowBg, c.Panel));
            var curFg = Appearance.BlendOver(pal.FindCurrentBg, c.Text);
            var curDualBg = Appearance.BlendOver(pal.FindCurrentBg, filterOverRow);
            Assert.True(Appearance.ContrastRatio(curFg, curDualBg) >= minRatio);
        }
    }

    [Fact]
    public void Appearance_ApplyAllToApplication_PopulatesAllFiveFrozenHighlightBrushes()
    {
        RunOnSta(_ =>
        {
            var prevPreset = Appearance.Instance.ActivePresetName;
            try
            {
                foreach (var preset in Appearance.Presets)
                {
                    Appearance.Instance.ApplyPreset(preset);
                    var res = Application.Current.Resources;
                    foreach (var key in new[]
                    {
                        "FilterMatchBgBrush",
                        "FilterMatchRowBgBrush",
                        "FindMatchBgBrush",
                        "FindCurrentBgBrush",
                        "FindCurrentBorderBrush",
                    })
                    {
                        var brush = Assert.IsType<SolidColorBrush>(res[key]);
                        Assert.True(brush.IsFrozen, $"{preset.Name} {key} must be frozen");
                    }
                }
            }
            finally
            {
                var orig = Appearance.Presets.FirstOrDefault(p => p.Name == prevPreset) ?? Appearance.Presets[0];
                Appearance.Instance.ApplyPreset(orig);
            }
        });
    }

    // ==================== 2. MainViewModel 筛选模式、Bug 回归与全量查找计数一致性 ====================

    [Fact]
    public void MainViewModel_FilterModesEmptyResetPauseAndZeroMatchEmptyState()
    {
        RunOnSta(_ =>
        {
            var fake = new ScriptedSerialBackend();
            using var vm = CreateConnectedVm(fake);
            vm.ShowHex = false;
            vm.RxTimeoutMs = 0;

            var renders = new List<RxRender>();
            vm.RxRendered += (_, r) => renders.Add(r);

            fake.Emit(Encoding.UTF8.GetBytes("OK sensor=1"));
            fake.Emit(Encoding.UTF8.GetBytes("ERR timeout"));
            fake.Emit(Encoding.UTF8.GetBytes("OK sensor=2"));
            PumpUntil(() => vm.RxTotalLines >= 3);

            var totalLines = vm.RxTotalLines;
            Assert.Equal(3, totalLines);

            // Bug 回归 1：空过滤词点击漏斗开关时必须自动复位为 false，且不触发 Full 刷新
            renders.Clear();
            vm.FilterEnabled = true;
            Assert.False(vm.FilterEnabled);
            Assert.False(vm.IsFilteringActive);
            Assert.DoesNotContain(renders, r => r.Kind == RxRenderKind.Full);

            // 输入过滤词自动启用（默认 MatchesOnly）
            vm.RxFilterText = "OK";
            Assert.True(vm.FilterEnabled);
            Assert.True(vm.IsFilteringActive);
            Assert.True(vm.HasFilterText);
            Assert.False(vm.IsFilterPaused);
            Assert.Equal("文本", vm.FilterModeBadgeText);
            Assert.True(vm.IsMatchesOnlyFilterMode);

            renders.Clear();
            vm.ApplyFilterImmediate();
            var fullOnly = Assert.Single(renders, r => r.Kind == RxRenderKind.Full);
            Assert.Equal(2, vm.RxMatchedLines);
            Assert.Equal(2, vm.RxVisibleLines);
            Assert.Equal(2, fullOnly.Segments.Count);
            Assert.All(fullOnly.Segments, s => Assert.True(s.IsFilterMatch));
            Assert.Equal($"2 / {totalLines} 行", vm.RxLineCountText);
            Assert.Equal(2, vm.FilterMatchSpanCount);
            Assert.Equal($"命中 2 / {totalLines} 行 · 2 处", vm.FilterSummaryText);

            // 切换到「高亮全部」：返回全部上下文行，但 RxLineCountText 仍显示命中/总行，仅匹配行标 IsFilterMatch=true
            renders.Clear();
            vm.SetFilterHighlightAllCommand.Execute(null);
            Assert.True(vm.IsHighlightAllFilterMode);
            var fullAll = Assert.Single(renders, r => r.Kind == RxRenderKind.Full);
            Assert.Equal(totalLines, vm.RxVisibleLines);
            Assert.Equal(totalLines, fullAll.Segments.Count);
            Assert.Equal(2, fullAll.Segments.Count(s => s.IsFilterMatch));
            Assert.Equal($"2 / {totalLines} 行", vm.RxLineCountText);

            // 暂停 / 恢复
            vm.ToggleFilterPausedCommand.Execute(null);
            Assert.False(vm.FilterEnabled);
            Assert.False(vm.IsFilteringActive);
            Assert.True(vm.IsFilterPaused);
            Assert.True(vm.HasFilterText);
            Assert.Contains("已暂停", vm.FilterSummaryText);

            vm.ToggleFilterPausedCommand.Execute(null);
            Assert.True(vm.FilterEnabled);
            Assert.True(vm.IsFilteringActive);
            Assert.False(vm.IsFilterPaused);

            // 零命中空态（MatchesOnly 显示空态；切 HighlightAll 隐藏空态）
            vm.SetFilterMatchesOnlyCommand.Execute(null);
            vm.RxFilterText = "NON_EXISTENT_KEY";
            vm.ApplyFilterImmediate();
            Assert.Equal(0, vm.RxMatchedLines);
            Assert.True(vm.IsFilterNoMatch);
            Assert.Contains("NON_EXISTENT_KEY", vm.FilterEmptyDetailText);

            vm.SetFilterHighlightAllCommand.Execute(null);
            Assert.False(vm.IsFilterNoMatch);

            // Bug 回归 2：手动退格删空过滤词必须自动复位 FilterEnabled = false（不卡死蓝态）
            vm.RxFilterText = "   ";
            Assert.False(vm.FilterEnabled);
            Assert.False(vm.IsFilteringActive);
            Assert.False(vm.HasFilterText);
            Assert.False(vm.IsFilterPaused);
        });
    }

    [Fact]
    public void MainViewModel_HexModeWithActiveFilter_SwitchingEncodingTriggersRefreshAndUpdatesMatches()
    {
        RunOnSta(_ =>
        {
            var fake = new ScriptedSerialBackend();
            using var vm = CreateConnectedVm(fake);
            vm.ShowHex = true;
            vm.RxTimeoutMs = 0;
            vm.RxEncodingModeIndex = 1; // 固定 UTF-8

            var gbk = Encoding.GetEncoding("GBK");
            var utf8Bytes = Encoding.UTF8.GetBytes("育种数据");
            var gbkBytes = gbk.GetBytes("育种数据");

            fake.Emit(utf8Bytes);
            fake.Emit(gbkBytes);
            PumpUntil(() => vm.RxTotalLines >= 2);

            vm.RxFilterText = "育种";
            vm.ApplyFilterImmediate();
            Assert.Equal(1, vm.RxMatchedLines);

            // 在 HEX 视图且筛选激活时切换 UTF-8 → GBK：必须触发 Full 重绘并改为命中 GBK 行
            RxRender? fullAfterSwitch = null;
            vm.RxRendered += (_, r) =>
            {
                if (r.Kind == RxRenderKind.Full)
                    fullAfterSwitch = r;
            };

            vm.RxEncodingModeIndex = 2; // 切换至 GBK
            Assert.NotNull(fullAfterSwitch);
            Assert.Equal(1, vm.RxMatchedLines);
            var matchedSeg = Assert.Single(fullAfterSwitch!.Segments);
            Assert.True(matchedSeg.IsHexBody);
            Assert.Equal(gbkBytes, matchedSeg.RawBytes);
        });
    }

    [Fact]
    public void MainViewModel_ParsedFrameMetaFiltering_AndCommandOffsetMinusOneSearchParity()
    {
        RunOnSta(_ =>
        {
            var fake = new ScriptedSerialBackend();
            using var vm = CreateConnectedVm(fake);
            vm.RxTimeoutMs = 0;

            // 构造无命令域模板（CommandOffset == -1）：AA 55 [len1] [payload: u16 温度] [xor1]
            var tpl = new FrameTemplate
            {
                Name = "EnvSensor",
                Enabled = true,
                FramingMode = "length",
                Header = "AA 55",
                Checksum = "xor",
                ChecksumScope = "all",
                Fields =
                {
                    new FrameField { Kind = "length", Size = 1, LengthScope = "payload" },
                    new FrameField
                    {
                        Kind = "data",
                        SubFields =
                        {
                            new PayloadSubField { Name = "温度", DataType = "u16", Offset = 0, BigEndian = true, Scale = 0.1, Unit = "°C" }
                        }
                    }
                }
            };

            vm.Templates.Clear();
            vm.Templates.Add(tpl);
            vm.ParseEnabled = true;
            vm.RebuildParser();

            // 有效帧：AA 55 02 00 FA (25.0°C)，XOR = 0xAA^0x55^0x02^0x00^0xFA = 0x07
            byte okXor = (byte)(0xAA ^ 0x55 ^ 0x02 ^ 0x00 ^ 0xFA);
            var okFrame = new byte[] { 0xAA, 0x55, 0x02, 0x00, 0xFA, okXor };
            // 坏校验帧：同结构但校验字节取反
            var errFrame = new byte[] { 0xAA, 0x55, 0x02, 0x00, 0xFA, (byte)(okXor ^ 0xFF) };

            fake.Emit(okFrame);
            fake.Emit(errFrame);
            PumpUntil(() => vm.FrameOkCount >= 1 && vm.FrameErrCount >= 1);

            // 按 "[EnvSensor]" 模板名筛选：同时命中有效帧与错帧
            vm.RxFilterText = "[EnvSensor]";
            vm.ApplyFilterImmediate();
            Assert.Equal(2, vm.RxMatchedLines);

            // 按子字段摘要 "温度=25" 筛选：仅命中有效帧
            vm.RxFilterText = "温度=25";
            vm.ApplyFilterImmediate();
            Assert.Equal(1, vm.RxMatchedLines);

            // 按错误说明 "校验错误" 筛选：仅命中错误帧
            vm.RxFilterText = "校验错误";
            vm.ApplyFilterImmediate();
            Assert.Equal(1, vm.RxMatchedLines);

            // 跨 Header->Payload 分隔符智能 HEX 查找（CommandOffset == -1：Header="AA 55 02" │ Payload="00 FA"）
            // 跨分隔符字节 02 00 应在两条解析帧中各命中 1 次 = 2 次（含 1 次被当前筛选隐藏）
            var crossSearch = RxTextSearch.Compile("0200", new RxSearchOptions(SmartHexBytes: true));
            Assert.Equal(2, vm.CountSearchMatchesInAllLines(crossSearch));
            Assert.Equal(1, vm.CountHiddenSearchMatches(crossSearch));
        });
    }

    [Fact]
    public void MainViewModel_CountSearchMatchesAndHiddenCounts_MatchVisibleRenderedSegmentsExactly()
    {
        RunOnSta(_ =>
        {
            var fake = new ScriptedSerialBackend();
            using var vm = CreateConnectedVm(fake);
            vm.RxTimeoutMs = 0;

            // --- 场景 A：HEX 模式 + 智能 HEX（"3132"） ---
            vm.ShowHex = true;
            fake.Emit(new byte[] { 0xAA, 0x31, 0x32, 0x01 }); // 命中过滤 AA + 命中查找 3132
            fake.Emit(new byte[] { 0xBB, 0x31, 0x32, 0x31, 0x32 }); // 未命中过滤 AA + 命中查找 3132 ×2
            fake.Emit(new byte[] { 0xAA, 0x31, 0x32, 0x31, 0x32 }); // 命中过滤 AA + 命中查找 3132 ×2
            fake.Emit(new byte[] { 0xCC, 0x00, 0x01 }); // 都未命中
            PumpUntil(() => vm.RxTotalLines >= 4);

            RxRender? lastFull = null;
            vm.RxRendered += (_, r) => { if (r.Kind == RxRenderKind.Full) lastFull = r; };

            vm.RxFilterText = "AA";
            vm.SetFilterMatchesOnlyCommand.Execute(null);
            vm.ApplyFilterImmediate();
            Assert.NotNull(lastFull);

            var hexSearch = RxTextSearch.Compile("3132", new RxSearchOptions(SmartHexBytes: true));
            var visibleHexMatches = CountOnSegments(lastFull!.Segments, hexSearch);
            var hiddenHexMatches = vm.CountHiddenSearchMatches(hexSearch);
            var totalHexMatches = vm.CountSearchMatchesInAllLines(hexSearch);

            Assert.Equal(3, visibleHexMatches);
            Assert.Equal(2, hiddenHexMatches);
            Assert.Equal(5, totalHexMatches);
            Assert.Equal(totalHexMatches, visibleHexMatches + hiddenHexMatches);

            // 切到 HighlightAll 后：可见统计 == 全量统计，隐藏计数归零
            vm.SetFilterHighlightAllCommand.Execute(null);
            Assert.Equal(totalHexMatches, CountOnSegments(lastFull!.Segments, hexSearch));
            Assert.Equal(0, vm.CountHiddenSearchMatches(hexSearch));

            // --- 场景 B：文本模式（含多行 \n 拆分包） ---
            vm.ClearFilterCommand.Execute(null);
            vm.ClearRxCommand.Execute(null);
            vm.ShowHex = false;

            fake.Emit(Encoding.UTF8.GetBytes("alpha hit\nalpha hit two"));
            fake.Emit(Encoding.UTF8.GetBytes("beta hit\nbeta hit two"));
            PumpUntil(() => vm.RxTotalLines >= 2);

            vm.RxFilterText = "alpha";
            vm.SetFilterMatchesOnlyCommand.Execute(null);
            vm.ApplyFilterImmediate();

            var textSearch = RxTextSearch.Compile("hit", new RxSearchOptions(MatchCase: false));
            var visibleTextMatches = CountOnSegments(lastFull!.Segments, textSearch);
            var hiddenTextMatches = vm.CountHiddenSearchMatches(textSearch);
            var totalTextMatches = vm.CountSearchMatchesInAllLines(textSearch);

            Assert.Equal(2, visibleTextMatches);
            Assert.Equal(2, hiddenTextMatches);
            Assert.Equal(4, totalTextMatches);
            Assert.Equal(totalTextMatches, visibleTextMatches + hiddenTextMatches);

            vm.SetFilterHighlightAllCommand.Execute(null);
            Assert.Equal(totalTextMatches, CountOnSegments(lastFull!.Segments, textSearch));
            Assert.Equal(0, vm.CountHiddenSearchMatches(textSearch));
        });
    }

    // ==================== 3. RxFindHighlightAdorner STA 布局 / 多 Run / 16KB 预算 / Detach 回归 ====================

    [Fact]
    public void RxFindHighlightAdorner_MultiRunSplit_16KbWrappedBudget_DetachedPara_AndIdempotentDetach()
    {
        RunOnSta(host =>
        {
            var doc = new FlowDocument { PageWidth = 320 };
            var rtb = new RichTextBox(doc)
            {
                Width = 360,
                Height = 160,
                IsReadOnly = true,
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
                FontFamily = new FontFamily("Consolas"),
                FontSize = 12,
            };
            var decorator = new AdornerDecorator
            {
                ClipToBounds = true,
                Child = rtb,
            };
            host.Content = decorator;
            host.Show();
            PumpDispatcher(40);

            var layer = AdornerLayer.GetAdornerLayer(rtb);
            Assert.NotNull(layer);

            var adorner = new RxFindHighlightAdorner(rtb);
            layer!.Add(adorner);

            // 1) 多 Run 拆分段落（模拟过滤高亮拆出的多个 Run + 跨 " │ " 多片段查找命中）
            var splitPara = new Paragraph();
            splitPara.Inlines.Add(new Run("[12:00:00.000] "));
            splitPara.Inlines.Add(new Run("AA "));
            splitPara.Inlines.Add(new Run("55") { Background = Brushes.LightBlue });
            splitPara.Inlines.Add(new Run(" │ "));
            splitPara.Inlines.Add(new Run("81") { Background = Brushes.LightBlue });
            splitPara.Inlines.Add(new Run(" 02"));
            doc.Blocks.Clear();
            doc.Blocks.Add(splitPara);

            // 2) 16 KB 单段折行大包（5,460 字节 = 16,379 字符）+ 2,100 处命中（验证视口裁剪 + 400 矩形预算不卡顿）
            var bigHex = string.Join(' ', Enumerable.Repeat("00", 5460));
            Assert.True(bigHex.Length >= 16_000);
            var bigPara = new Paragraph(new Run(bigHex));
            doc.Blocks.Add(bigPara);

            rtb.UpdateLayout();
            PumpDispatcher(40);

            var crossMatch = new RxFindMatchVisual(
                lineId: 1,
                paragraph: splitPara,
                spans: new[]
                {
                    new RxAdornerCharSpan(18, 2), // "55"
                    new RxAdornerCharSpan(23, 2), // "81"
                });

            var matches = new List<RxFindMatchVisual>(2101) { crossMatch };
            for (var i = 0; i < 2100; i++)
            {
                matches.Add(new RxFindMatchVisual(
                    lineId: 2,
                    paragraph: bigPara,
                    spans: new[] { new RxAdornerCharSpan(i * 6, 2) }));
            }

            var sw = Stopwatch.StartNew();
            adorner.UpdateMatches(matches, currentIndex: 0);
            PumpDispatcher(60);
            sw.Stop();

            Assert.True(sw.Elapsed < TimeSpan.FromSeconds(3), $"16KB 折行 2100+ 命中渲染耗时异常: {sw.Elapsed}");

            // 多 Run 跨 " │ " 命中的视口包围矩形有效且有限
            var rect = adorner.TryGetMatchViewportRect(crossMatch);
            Assert.NotNull(rect);
            Assert.True(rect!.Value.Width > 0 && rect.Value.Height > 0);
            Assert.False(double.IsNaN(rect.Value.X) || double.IsInfinity(rect.Value.X));

            // 切换焦点至大包深处命中 + 触发渲染
            adorner.SetCurrentIndex(1500);
            PumpDispatcher(40);

            // 3) 模拟 TrimIfNeeded 移除段落：已脱离文档的 Paragraph 必须安全返回 null 且重绘不抛异常
            doc.Blocks.Remove(splitPara);
            rtb.UpdateLayout();
            Assert.Null(adorner.TryGetMatchViewportRect(crossMatch));
            adorner.SetCurrentIndex(0);
            PumpDispatcher(30);

            // 4) 幂等 Detach() 与卸载后任意调用及外观通知安全防护
            adorner.Detach();
            adorner.Detach();
            layer.Remove(adorner);

            adorner.UpdateMatches(matches, 0);
            adorner.SetCurrentIndex(1);
            adorner.Clear();
            adorner.ScheduleRender();
            Assert.Null(adorner.TryGetMatchViewportRect(matches[1]));

            var prevPreset = Appearance.Instance.ActivePresetName;
            try
            {
                Appearance.Instance.ApplyPreset(Appearance.Presets[1]);
                PumpDispatcher(20);
            }
            finally
            {
                var orig = Appearance.Presets.FirstOrDefault(p => p.Name == prevPreset) ?? Appearance.Presets[0];
                Appearance.Instance.ApplyPreset(orig);
            }
        });
    }

    // ==================== 4. v1.7.3 回归：多行帧单时间戳缩进对齐（#18）与终端主连接实时时间戳（#19） ====================

    [Fact]
    public void MainViewModel_MultiLineFrame_SingleTimestampContinuationIndent_LogFormatAndSearchParity()
    {
        RunOnSta(_ =>
        {
            var fake = new ScriptedSerialBackend();
            using var vm = CreateConnectedVm(fake);
            vm.ShowHex = false;
            vm.ShowTimestamp = true;
            vm.RxTimeoutMs = 0;

            RxRender? lastRender = null;
            vm.RxRendered += (_, r) => lastRender = r;

            // 单帧含前导空行 + 3 行有效内容
            fake.Emit(Encoding.UTF8.GetBytes("\r\nLine1\r\nLine2\r\nLine3\r\n"));
            PumpUntil(() => vm.RxTotalLines >= 1 && lastRender is { Segments.Count: 3 });

            var segsWithTs = lastRender!.Segments;
            Assert.Equal(3, segsWithTs.Count);

            // 首行含 [HH:mm:ss.fff] ← Line1，续行无时间戳与箭头且带精确缩进模板
            Assert.Matches(@"^\[\d{2}:\d{2}:\d{2}\.\d{3}\] ← Line1$", segsWithTs[0].Text);
            Assert.Equal(15, segsWithTs[0].TimestampLength);
            Assert.Equal(17, segsWithTs[0].PrefixLength);
            Assert.Null(segsWithTs[0].ContinuationIndentPrefix);

            Assert.Equal("Line2", segsWithTs[1].Text);
            Assert.Equal(0, segsWithTs[1].TimestampLength);
            Assert.Equal(0, segsWithTs[1].PrefixLength);
            Assert.Equal("[00:00:00.000] ← ", segsWithTs[1].ContinuationIndentPrefix);

            Assert.Equal("Line3", segsWithTs[2].Text);
            Assert.Equal(0, segsWithTs[2].TimestampLength);
            Assert.Equal(0, segsWithTs[2].PrefixLength);
            Assert.Equal("[00:00:00.000] ← ", segsWithTs[2].ContinuationIndentPrefix);

            // 搜索时间戳仅计 1 次（绝非 3 次），搜索 "Line" 计 3 次，与可见分段严格 1:1 一致
            var hhmmss = segsWithTs[0].Text.Substring(1, 8);
            var tsSearch = RxTextSearch.Compile(hhmmss, new RxSearchOptions());
            Assert.Equal(1, vm.CountSearchMatchesInAllLines(tsSearch));
            Assert.Equal(1, CountOnSegments(segsWithTs, tsSearch));

            var lineSearch = RxTextSearch.Compile("Line", new RxSearchOptions());
            Assert.Equal(3, vm.CountSearchMatchesInAllLines(lineSearch));
            Assert.Equal(3, CountOnSegments(segsWithTs, lineSearch));

            // 筛选 "Line2"（仅看匹配）：整帧保留，首行仍保时间戳，且全部子行 HasFrameInlineMatch == true 避免误加回退左边框
            vm.RxFilterText = "Line2";
            vm.SetFilterMatchesOnlyCommand.Execute(null);
            vm.ApplyFilterImmediate();
            Assert.NotNull(lastRender);
            Assert.Equal(3, lastRender!.Segments.Count);
            Assert.Equal(15, lastRender.Segments[0].TimestampLength);
            Assert.All(lastRender.Segments, s =>
            {
                Assert.True(s.IsFilterMatch);
                Assert.True(s.HasFrameInlineMatch);
            });
            vm.ClearFilterCommand.Execute(null);

            // 关闭时间戳：首行 "← Line1"，续行缩进模板切为 "← "
            vm.ShowTimestamp = false;
            Assert.NotNull(lastRender);
            var segsNoTs = lastRender!.Segments;
            Assert.Equal(3, segsNoTs.Count);
            Assert.Equal("← Line1", segsNoTs[0].Text);
            Assert.Equal(0, segsNoTs[0].TimestampLength);
            Assert.Equal(2, segsNoTs[0].PrefixLength);
            Assert.Null(segsNoTs[0].ContinuationIndentPrefix);
            Assert.Equal("Line2", segsNoTs[1].Text);
            Assert.Equal("← ", segsNoTs[1].ContinuationIndentPrefix);
            Assert.Equal("Line3", segsNoTs[2].Text);
            Assert.Equal("← ", segsNoTs[2].ContinuationIndentPrefix);

            // 日志纯文本格式化 FormatLine：首行带前缀，续行按 prefix.Length 空格缩进且不重复时间戳
            var formatLineMethod = typeof(MainViewModel).GetMethod("FormatLine", BindingFlags.Instance | BindingFlags.NonPublic);
            Assert.NotNull(formatLineMethod);
            var sampleItem = new RxItem(
                new DateTime(2026, 12, 8, 23, 27, 59, 123),
                Encoding.UTF8.GetBytes("\nLine1\nLine2\nLine3\n"),
                IsTx: false,
                DecodedText: "\nLine1\nLine2\nLine3\n");

            vm.ShowTimestamp = true;
            var formattedWithTs = Assert.IsType<string>(formatLineMethod!.Invoke(vm, new object[] { sampleItem }));
            var logLinesWithTs = formattedWithTs.Split('\n');
            Assert.Equal(3, logLinesWithTs.Length);
            Assert.Equal("[23:27:59.123] ← Line1", logLinesWithTs[0]);
            Assert.Equal(new string(' ', 17) + "Line2", logLinesWithTs[1]);
            Assert.Equal(new string(' ', 17) + "Line3", logLinesWithTs[2]);

            vm.ShowTimestamp = false;
            var formattedNoTs = Assert.IsType<string>(formatLineMethod.Invoke(vm, new object[] { sampleItem }));
            var logLinesNoTs = formattedNoTs.Split('\n');
            Assert.Equal(3, logLinesNoTs.Length);
            Assert.Equal("← Line1", logLinesNoTs[0]);
            Assert.Equal("  Line2", logLinesNoTs[1]);
            Assert.Equal("  Line3", logLinesNoTs[2]);
        });
    }

    [Fact]
    public void TerminalSession_ForMain_LiveTimestamps_FrameBreak_MidLineToggle_AndAltBufferSkip()
    {
        RunOnSta(host =>
        {
            var view = new TerminalView { ConvertEol = true, Width = 420, Height = 180 };
            host.Content = view;
            host.Show();
            PumpDispatcher(40);

            using var session = TerminalSession.ForMain(view, "主连接 · COM9");
            var feedMain = typeof(TerminalSession).GetMethod("FeedMainBytes", BindingFlags.Instance | BindingFlags.NonPublic);
            var notifyBreak = typeof(TerminalSession).GetMethod("NotifyLineBreak", BindingFlags.Instance | BindingFlags.NonPublic);
            Assert.NotNull(feedMain);
            Assert.NotNull(notifyBreak);

            void Feed(string s) => feedMain!.Invoke(session, new object[] { Encoding.UTF8.GetBytes(s) });

            // 1) 未开启时间戳：不注入前缀
            Feed("plain0\n");
            PumpUntil(() => view.ExportAllText().Contains("plain0", StringComparison.Ordinal));
            Assert.DoesNotMatch(@"\[\d{2}:\d{2}:\d{2}\.\d{3}\] plain0", view.ExportAllText());

            // 2) 行首开启时间戳：下一包立即注入 [HH:mm:ss.fff]
            session.TimestampsEnabled = true;
            Feed("frame1");
            PumpUntil(() => view.ExportAllText().Contains("frame1", StringComparison.Ordinal));
            Assert.Matches(@"\[\d{2}:\d{2}:\d{2}\.\d{3}\] frame1", view.ExportAllText());

            // 3) 模拟超时分帧换行（NotifyLineBreak + FrameBreakCrLf）：后续帧重新注入时间戳
            notifyBreak!.Invoke(session, null);
            view.EnqueueBytes(TerminalView.FrameBreakCrLf);
            Feed("frame2\n");
            PumpUntil(() => view.ExportAllText().Contains("frame2", StringComparison.Ordinal));
            Assert.Matches(@"\[\d{2}:\d{2}:\d{2}\.\d{3}\] frame2", view.ExportAllText());

            // 4) 关闭时间戳后发半行，再半行途中开启：不打断当前行，仅在下一新行首注入
            session.TimestampsEnabled = false;
            Feed("partA");
            session.TimestampsEnabled = true;
            Feed("partB\nnextLine\n");
            PumpUntil(() => view.ExportAllText().Contains("nextLine", StringComparison.Ordinal));
            var textAfterMidLine = view.ExportAllText();
            Assert.Contains("partApartB", textAfterMidLine, StringComparison.Ordinal);
            Assert.Matches(@"\[\d{2}:\d{2}:\d{2}\.\d{3}\] nextLine", textAfterMidLine);

            // 5) 全屏 TUI 备用缓冲（\x1b[?1049h）下跳过时间戳注入，退出后自动恢复
            Feed("\x1b[?1049h");
            PumpUntil(() => view.IsAltBuffer);
            Feed("TUI_CONTENT");
            PumpUntil(() => view.ExportAllText().Contains("TUI_CONTENT", StringComparison.Ordinal));
            Assert.DoesNotMatch(@"\[\d{2}:\d{2}:\d{2}\.\d{3}\] TUI_CONTENT", view.ExportAllText());

            Feed("\x1b[?1049l");
            PumpUntil(() => !view.IsAltBuffer);
            Feed("afterAlt\n");
            PumpUntil(() => view.ExportAllText().Contains("afterAlt", StringComparison.Ordinal));
            Assert.Matches(@"\[\d{2}:\d{2}:\d{2}\.\d{3}\] afterAlt", view.ExportAllText());
        });
    }

    [Fact]
    public void TerminalViewPanel_MainSerialMonitorTab_CanToggleLiveTimestampsWhenConnected()
    {
        RunOnSta(host =>
        {
            var fake = new ScriptedSerialBackend();
            using var vm = CreateConnectedVm(fake);
            vm.RxTimeoutMs = 20;

            using var panel = new TerminalViewPanel(vm);
            host.Content = panel;
            host.Show();
            PumpDispatcher(60);

            var tsBtn = Assert.IsType<Button>(panel.FindName("TsToggleBtn"));
            var mainViewField = typeof(TerminalViewPanel).GetField("_mainView", BindingFlags.Instance | BindingFlags.NonPublic);
            Assert.NotNull(mainViewField);
            var mainView = Assert.IsType<TerminalView>(mainViewField!.GetValue(panel));

            // 串口已连接切换到终端视图后，主连接监控栏「时间戳」开关必须可用且可点击开启
            Assert.True(tsBtn.IsEnabled);
            Assert.False(UiProps.GetIsLive(tsBtn));

            tsBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, tsBtn));
            PumpDispatcher(30);
            Assert.True(UiProps.GetIsLive(tsBtn));

            // 间隔 > RxTimeoutMs(20ms) 的两包无换行数据：验证 MainTerminalFrameBreak -> NotifyLineBreak -> FeedMainBytes 完整链路
            var t0 = DateTime.Now;
            fake.Emit(Encoding.UTF8.GetBytes("serial_pkt_1"), t0);
            fake.Emit(Encoding.UTF8.GetBytes("serial_pkt_2\n"), t0.AddMilliseconds(50));
            PumpUntil(() =>
            {
                var exported = mainView.ExportAllText();
                return exported.Contains("serial_pkt_1", StringComparison.Ordinal)
                    && exported.Contains("serial_pkt_2", StringComparison.Ordinal);
            });

            var withTs = mainView.ExportAllText();
            Assert.Matches(@"\[\d{2}:\d{2}:\d{2}\.\d{3}\] serial_pkt_1", withTs);
            Assert.Matches(@"\[\d{2}:\d{2}:\d{2}\.\d{3}\] serial_pkt_2", withTs);

            // 再次点击关闭时间戳：后续包不再注入时间戳
            tsBtn.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent, tsBtn));
            PumpDispatcher(30);
            Assert.False(UiProps.GetIsLive(tsBtn));

            fake.Emit(Encoding.UTF8.GetBytes("serial_pkt_3\n"), t0.AddMilliseconds(100));
            PumpUntil(() => mainView.ExportAllText().Contains("serial_pkt_3", StringComparison.Ordinal));
            Assert.DoesNotMatch(@"\[\d{2}:\d{2}:\d{2}\.\d{3}\] serial_pkt_3", mainView.ExportAllText());
        }, width: 820, height: 480);
    }

    // ==================== 辅助工具 ====================

    private static MainViewModel CreateConnectedVm(ScriptedSerialBackend fake)
    {
        var vm = new MainViewModel(fake, disablePersistence: true);
        var dev = new DeviceInfo("COM9", "COM9 · Virtual Loop");
        vm.PortItems.Add(dev);
        vm.SelectedDevice = dev;

        var task = vm.TogglePortCommand.ExecuteAsync(null);
        while (!task.IsCompleted)
            PumpDispatcher(15);
        task.GetAwaiter().GetResult();
        Assert.True(vm.IsPortOpen);
        return vm;
    }

    private static void PumpUntil(Func<bool> predicate, int timeoutMs = 2000)
    {
        var sw = Stopwatch.StartNew();
        while (!predicate() && sw.ElapsedMilliseconds < timeoutMs)
            PumpDispatcher(20);
        Assert.True(predicate(), $"Condition did not become true within {timeoutMs}ms.");
    }

    private static int CountOnSegments(IReadOnlyList<RxSeg> segs, RxTextSearch search)
    {
        var total = 0;
        foreach (var seg in segs)
        {
            if (seg.Frame is not null)
                continue;
            var raw = seg.RawBytes is { Length: > 0 } b ? b.AsSpan() : ReadOnlySpan<byte>.Empty;
            var bodyStart = seg.Kind is RxSegKind.SystemInfo or RxSegKind.SystemError
                ? seg.SystemBodyOffset
                : seg.PrefixLength;
            var bodyLen = seg.Kind is RxSegKind.SystemInfo or RxSegKind.SystemError
                ? seg.SystemBodyLength
                : Math.Max(0, seg.Text.Length - bodyStart);
            total += Math.Min(512, search.CountMatchesInLine(seg.Text, bodyStart, bodyLen, raw, seg.IsHexBody));
        }
        return total;
    }

    private sealed class ScriptedSerialBackend : ISerialBackend
    {
        public string Name => "ScriptedSerial";
        public bool IsOpen { get; private set; }
        public SerialPortConfig? CurrentConfig { get; private set; }
        public bool RtsEnabled { get; set; }
        public bool DtrEnabled { get; set; }
        public (bool Cts, bool Dsr) Signals => (true, true);

        public event EventHandler<TimedData>? DataReceived;
        public event EventHandler<string>? ErrorOccurred { add { } remove { } }

        public IReadOnlyList<DeviceInfo> Scan() => new[] { new DeviceInfo("COM9", "COM9 · Virtual Loop") };

        public void Open(SerialPortConfig cfg)
        {
            CurrentConfig = cfg;
            IsOpen = true;
        }

        public void UpdateParameters(int baudRate, int dataBits, SerialParity parity, SerialStopBits stopBits)
        {
            if (CurrentConfig is not null)
                CurrentConfig = new SerialPortConfig(CurrentConfig.PortName, baudRate, dataBits, parity, stopBits);
        }

        public void SwitchPort(SerialPortConfig cfg)
        {
            CurrentConfig = cfg;
            IsOpen = true;
        }

        public void Write(ReadOnlySpan<byte> data) { }

        public void Emit(byte[] bytes, DateTime? timestamp = null)
            => DataReceived?.Invoke(this, new TimedData(timestamp ?? DateTime.Now, bytes));

        public void Close()
        {
            IsOpen = false;
            CurrentConfig = null;
        }

        public void Dispose() => Close();
    }
}
