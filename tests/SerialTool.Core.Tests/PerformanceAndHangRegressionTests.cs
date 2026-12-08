using System.Diagnostics;
using System.IO;
using System.Text;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Effects;
using SerialTool.App.Controls;
using SerialTool.App.Services;
using SerialTool.App.ViewModels;
using SerialTool.Backends;
using SerialTool.Backends.Serial;
using SerialTool.Core;

namespace SerialTool.Core.Tests;

/// <summary>
/// v1.7.5 性能优化与筛选+查找防卡死回归测试：
/// 1) PerformanceProfile 硬件分级评估、标准/省电档参数表、持久化往返与动态阴影清/还（含 MergedDictionaries）；
/// 2) SessionLogger 后台 Channel 异步批量写入（2,000 行无阻塞、关闭零丢行、周期自动落盘、空闲关闭安全）；
/// 3) MainViewModel 全量查找不可变快照计数（10,000 上限截断、CancellationToken 取消、灾难性回溯 ReDoS 共享时间预算防挂死）；
/// 4) TerminalView 滚出视口行缓存自动淘汰、隐藏全量清缓存与 Scrollback 随性能档案联动。
/// </summary>
[Collection("ProcessExclusive")]
public class PerformanceAndHangRegressionTests
{
    private static void RunOnSta(Action<Window> body, double width = 640, double height = 320)
        => WpfStaTestHost.RunOnSta(body, width, height);

    private static void PumpDispatcher(int ms = 35)
        => WpfStaTestHost.PumpDispatcher(ms);

    // ==================== 1. PerformanceProfile 硬件评估、参数表与动态阴影 ====================

    [Fact]
    public void PerformanceProfile_EvaluateHardware_CoversAllLowEndAndStandardThresholds()
    {
        const long fourGb = PerformanceProfile.LowMemoryThresholdBytes;

        var standard = PerformanceProfile.EvaluateHardware(renderTierMajor: 2, processorCount: 8, totalAvailableMemoryBytes: 16L << 30);
        Assert.False(standard.IsLowPower);
        Assert.Equal("标准硬件", standard.Reason);

        var exactBoundary = PerformanceProfile.EvaluateHardware(renderTierMajor: 2, processorCount: 3, totalAvailableMemoryBytes: fourGb);
        Assert.False(exactBoundary.IsLowPower);
        Assert.Equal("标准硬件", exactBoundary.Reason);

        var lowGpuTier1 = PerformanceProfile.EvaluateHardware(renderTierMajor: 1, processorCount: 8, totalAvailableMemoryBytes: 16L << 30);
        Assert.True(lowGpuTier1.IsLowPower);
        Assert.Equal("软件渲染 / 弱显存", lowGpuTier1.Reason);

        var lowGpuTier0 = PerformanceProfile.EvaluateHardware(renderTierMajor: 0, processorCount: 8, totalAvailableMemoryBytes: 16L << 30);
        Assert.True(lowGpuTier0.IsLowPower);
        Assert.Equal("软件渲染 / 弱显存", lowGpuTier0.Reason);

        var lowCpu2 = PerformanceProfile.EvaluateHardware(renderTierMajor: 2, processorCount: 2, totalAvailableMemoryBytes: 16L << 30);
        Assert.True(lowCpu2.IsLowPower);
        Assert.Equal("CPU ≤ 2 核", lowCpu2.Reason);

        var lowCpu1 = PerformanceProfile.EvaluateHardware(renderTierMajor: 2, processorCount: 1, totalAvailableMemoryBytes: 16L << 30);
        Assert.True(lowCpu1.IsLowPower);
        Assert.Equal("CPU ≤ 2 核", lowCpu1.Reason);

        var lowMem = PerformanceProfile.EvaluateHardware(renderTierMajor: 2, processorCount: 4, totalAvailableMemoryBytes: fourGb - 1);
        Assert.True(lowMem.IsLowPower);
        Assert.Equal("内存 < 4 GB", lowMem.Reason);

        var allLow = PerformanceProfile.EvaluateHardware(renderTierMajor: 0, processorCount: 2, totalAvailableMemoryBytes: 2L << 30);
        Assert.True(allLow.IsLowPower);
        Assert.Contains("软件渲染 / 弱显存", allLow.Reason);
        Assert.Contains("CPU ≤ 2 核", allLow.Reason);
        Assert.Contains("内存 < 4 GB", allLow.Reason);
    }

    [Fact]
    public void PerformanceProfile_ModeAndTunableTables_MatchStandardAndLowPowerSpecs()
    {
        var stdHw = PerformanceProfile.CreateForTesting(renderTierMajor: 2, processorCount: 8, totalAvailableMemoryBytes: 16L << 30);
        var changedCount = 0;
        stdHw.Changed += (_, _) => changedCount++;

        Assert.Equal(PerformanceMode.Auto, stdHw.Mode);
        Assert.False(stdHw.IsAutoDetectedLowPower);
        Assert.False(stdHw.IsLowPower);
        Assert.Equal(2000, stdHw.RxMaxLines);
        Assert.Equal(240_000, stdHw.RxTrimThreshold);
        Assert.Equal(180_000, stdHw.RxTrimKeep);
        Assert.Equal(5000, stdHw.TerminalScrollback);
        Assert.Equal(100, stdHw.ChartWaveIntervalMs);
        Assert.Equal(66, stdHw.ChartFieldIntervalMs);
        Assert.Equal(60_000, stdHw.ChartMaxWavePoints);
        Assert.Equal(250, stdHw.StatsIntervalMs);
        Assert.Equal(400, stdHw.AdornerMaxRects);
        Assert.True(stdHw.AnimationsEnabled);
        Assert.True(stdHw.ShadowsEnabled);

        stdHw.Mode = PerformanceMode.LowPower;
        Assert.Equal(1, changedCount);
        Assert.True(stdHw.IsLowPower);
        Assert.Equal(1000, stdHw.RxMaxLines);
        Assert.Equal(120_000, stdHw.RxTrimThreshold);
        Assert.Equal(90_000, stdHw.RxTrimKeep);
        Assert.Equal(2000, stdHw.TerminalScrollback);
        Assert.Equal(250, stdHw.ChartWaveIntervalMs);
        Assert.Equal(200, stdHw.ChartFieldIntervalMs);
        Assert.Equal(20_000, stdHw.ChartMaxWavePoints);
        Assert.Equal(500, stdHw.StatsIntervalMs);
        Assert.Equal(200, stdHw.AdornerMaxRects);
        Assert.False(stdHw.AnimationsEnabled);
        Assert.False(stdHw.ShadowsEnabled);

        // 幂等设同值不重复广播 Changed
        stdHw.Mode = PerformanceMode.LowPower;
        Assert.Equal(1, changedCount);

        // 低配硬件自动识别为省电档，手动切标准档可显式覆盖
        var lowHw = PerformanceProfile.CreateForTesting(renderTierMajor: 0, processorCount: 2, totalAvailableMemoryBytes: 2L << 30);
        Assert.Equal(PerformanceMode.Auto, lowHw.Mode);
        Assert.True(lowHw.IsAutoDetectedLowPower);
        Assert.True(lowHw.IsLowPower);
        Assert.False(lowHw.ShadowsEnabled);

        lowHw.Mode = PerformanceMode.Standard;
        Assert.False(lowHw.IsLowPower);
        Assert.True(lowHw.AnimationsEnabled);
        Assert.True(lowHw.ShadowsEnabled);
        Assert.Equal(2000, lowHw.RxMaxLines);
    }

    [Fact]
    public void PerformanceProfile_ParseAndFormatMode_RoundTripsAndHandlesAliases()
    {
        foreach (var mode in new[] { PerformanceMode.Auto, PerformanceMode.Standard, PerformanceMode.LowPower })
        {
            var formatted = PerformanceProfile.FormatMode(mode);
            Assert.Equal(mode, PerformanceProfile.ParseMode(formatted));
        }

        Assert.Equal(PerformanceMode.Auto, PerformanceProfile.ParseMode(null));
        Assert.Equal(PerformanceMode.Auto, PerformanceProfile.ParseMode(""));
        Assert.Equal(PerformanceMode.Auto, PerformanceProfile.ParseMode("   "));
        Assert.Equal(PerformanceMode.Auto, PerformanceProfile.ParseMode("AUTO"));
        Assert.Equal(PerformanceMode.Auto, PerformanceProfile.ParseMode("unknown_value"));

        Assert.Equal(PerformanceMode.Standard, PerformanceProfile.ParseMode("Standard"));
        Assert.Equal(PerformanceMode.Standard, PerformanceProfile.ParseMode("标准"));
        Assert.Equal(PerformanceMode.Standard, PerformanceProfile.ParseMode("1"));

        Assert.Equal(PerformanceMode.LowPower, PerformanceProfile.ParseMode("low"));
        Assert.Equal(PerformanceMode.LowPower, PerformanceProfile.ParseMode("low_power"));
        Assert.Equal(PerformanceMode.LowPower, PerformanceProfile.ParseMode("low-power"));
        Assert.Equal(PerformanceMode.LowPower, PerformanceProfile.ParseMode("LowPower"));
        Assert.Equal(PerformanceMode.LowPower, PerformanceProfile.ParseMode("省电"));
        Assert.Equal(PerformanceMode.LowPower, PerformanceProfile.ParseMode("2"));
    }

    [Fact]
    public void PerformanceProfile_ApplyShadowResources_ClearsAndRestoresFrozenEffectsAcrossMergedDictionaries()
    {
        RunOnSta(host =>
        {
            var merged = new ResourceDictionary();
            var pop12 = new DropShadowEffect { Color = Colors.Black, Opacity = 0.14, BlurRadius = 12, ShadowDepth = 2 };
            var pop16 = new DropShadowEffect { Color = Colors.Black, Opacity = 0.16, BlurRadius = 16, ShadowDepth = 4 };
            var pop24 = new DropShadowEffect { Color = Colors.Black, Opacity = 0.20, BlurRadius = 24, ShadowDepth = 6 };
            pop12.Freeze();
            pop24.Freeze();
            merged["PopupShadow12"] = pop12;
            merged["PopupShadow16"] = pop16; // 故意留一个未冻结，验证缓存时自动 Freeze
            merged["PopupShadow24"] = pop24;

            var root = new ResourceDictionary();
            root.MergedDictionaries.Add(merged);
            var comboFx = new DropShadowEffect { Color = Colors.Black, Opacity = 0.16, BlurRadius = 14, ShadowDepth = 4 };
            var helpFx = new DropShadowEffect { Color = Colors.Black, Opacity = 0.20, BlurRadius = 24, ShadowDepth = 6 };
            helpFx.Freeze();
            root["ComboPopupShadowEffect"] = comboFx;
            root["HelpPopupShadowEffect"] = helpFx;
            root["PanelBrush"] = Brushes.White;

            var border = new Border { Width = 120, Height = 60, Resources = root };
            border.SetResourceReference(UIElement.EffectProperty, "PopupShadow16");
            host.Content = border;
            host.Show();
            PumpDispatcher(30);

            Assert.IsType<DropShadowEffect>(border.Effect);

            var profile = PerformanceProfile.CreateForTesting(renderTierMajor: 2, processorCount: 8, totalAvailableMemoryBytes: 16L << 30);

            // 切至省电档：必须同时清空直接字典与 MergedDictionaries 内的所有阴影键，并驱动 DynamicResource 实时归 null
            profile.Mode = PerformanceMode.LowPower;
            profile.ApplyShadowResources(root);
            Assert.Null(root["PopupShadow12"]);
            Assert.Null(root["PopupShadow16"]);
            Assert.Null(root["PopupShadow24"]);
            Assert.Null(root["ComboPopupShadowEffect"]);
            Assert.Null(root["HelpPopupShadowEffect"]);
            Assert.Null(border.Effect);
            Assert.Same(Brushes.White, root["PanelBrush"]);

            // 重复在省电档调用保持幂等
            profile.ApplyShadowResources(root);
            Assert.Null(root["PopupShadow16"]);
            Assert.Null(border.Effect);

            // 切回标准档：原样恢复已冻结的 DropShadowEffect 实例
            profile.Mode = PerformanceMode.Standard;
            profile.ApplyShadowResources(root);

            var restored16 = Assert.IsType<DropShadowEffect>(root["PopupShadow16"]);
            Assert.True(restored16.IsFrozen);
            Assert.Equal(16, restored16.BlurRadius);

            var restoredCombo = Assert.IsType<DropShadowEffect>(root["ComboPopupShadowEffect"]);
            Assert.True(restoredCombo.IsFrozen);
            Assert.Equal(14, restoredCombo.BlurRadius);

            Assert.Same(pop12, root["PopupShadow12"]);
            Assert.Same(pop24, root["PopupShadow24"]);
            Assert.Same(helpFx, root["HelpPopupShadowEffect"]);
            Assert.Same(restored16, border.Effect);

            // null 字典防御不抛异常
            profile.ApplyShadowResources(null);
        });
    }

    // ==================== 2. SessionLogger 后台异步批量写入与零丢行 ====================

    [Fact]
    public void SessionLogger_RapidEnqueue2000Lines_NonBlockingAndZeroLossOnClose()
    {
        var tempDir = Path.Combine(Path.GetTempPath(), $"SerialTool_SessionLoggerTest_{Guid.NewGuid():N}");
        Directory.CreateDirectory(tempDir);
        var logPath = Path.Combine(tempDir, "session_2000.txt");

        try
        {
            const int totalLines = 2000;
            using (var logger = new SessionLogger())
            {
                Assert.False(logger.IsActive);
                logger.Open(logPath, append: false);
                Assert.True(logger.IsActive);
                Assert.Equal(logPath, logger.FilePath);

                var sw = Stopwatch.StartNew();
                for (var i = 0; i < totalLines; i++)
                {
                    logger.WriteLine($"LINE-{i:D4} | payload=0123456789ABCDEF");
                    if ((i & 31) == 31)
                        logger.Flush(); // 模拟 FlushRx 每批调用，必须保持非阻塞
                }
                sw.Stop();
                Assert.True(sw.ElapsedMilliseconds < 1000, $"Rapid enqueue took {sw.ElapsedMilliseconds}ms, expected non-blocking.");

                logger.Stop();
                Assert.False(logger.IsActive);
                logger.Close(); // 幂等关闭
            }

            var lines = File.ReadAllLines(logPath, Encoding.UTF8);
            Assert.Equal(totalLines, lines.Length);
            Assert.Equal("LINE-0000 | payload=0123456789ABCDEF", lines[0]);
            Assert.Equal("LINE-1999 | payload=0123456789ABCDEF", lines[totalLines - 1]);
            for (var i = 0; i < totalLines; i++)
                Assert.Equal($"LINE-{i:D4} | payload=0123456789ABCDEF", lines[i]);
        }
        finally
        {
            try { Directory.Delete(tempDir, recursive: true); } catch { }
        }
    }

    [Fact]
    public void SessionLogger_BatchAutoFlushesWithoutClose_AndSupportsAppendAndIdleClose()
    {
        var tempDir = Path.Combine(Path.GetTempPath(), $"SerialTool_SessionLoggerTest_{Guid.NewGuid():N}");
        Directory.CreateDirectory(tempDir);
        var logPath = Path.Combine(tempDir, "auto_flush.txt");
        var idlePath = Path.Combine(tempDir, "idle_empty.txt");

        try
        {
            // 未打开前写入/刷盘/关闭均为安全空操作
            using (var preOpen = new SessionLogger())
            {
                preOpen.WriteLine("ignored");
                preOpen.Write("ignored");
                preOpen.Flush();
                preOpen.Close();
                Assert.False(preOpen.IsActive);
            }

            // 后台按周期自动批量落盘（无需先 Close 即可读到已刷盘内容）
            using (var logger = new SessionLogger(flushIntervalMs: 50))
            {
                logger.Open(logPath, append: false);
                logger.Write("chunkA-");
                logger.Write("chunkB");
                logger.WriteLine("");

                var observed = string.Empty;
                var sw = Stopwatch.StartNew();
                while (sw.ElapsedMilliseconds < 2000)
                {
                    using var fs = new FileStream(logPath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
                    using var sr = new StreamReader(fs, Encoding.UTF8);
                    observed = sr.ReadToEnd();
                    if (observed.Contains("chunkA-chunkB", StringComparison.Ordinal))
                        break;
                    Thread.Sleep(25);
                }
                Assert.Contains("chunkA-chunkB", observed);
            }

            // 追加模式保留既有内容
            using (var appendLogger = new SessionLogger(flushIntervalMs: 50))
            {
                appendLogger.Open(logPath, append: true);
                appendLogger.WriteLine("appended-line");
                appendLogger.Dispose();
            }

            var finalLines = File.ReadAllLines(logPath, Encoding.UTF8);
            Assert.Equal(2, finalLines.Length);
            Assert.Equal("chunkA-chunkB", finalLines[0]);
            Assert.Equal("appended-line", finalLines[1]);

            // 空闲打开后无写入直接关闭：快速安全退出、不挂死
            using (var idleLogger = new SessionLogger())
            {
                idleLogger.Open(idlePath, append: false);
                var sw = Stopwatch.StartNew();
                idleLogger.Stop();
                sw.Stop();
                Assert.False(idleLogger.IsActive);
                Assert.True(sw.ElapsedMilliseconds < 1000, $"Idle close took {sw.ElapsedMilliseconds}ms.");
            }
            Assert.True(File.Exists(idlePath));
            Assert.Equal(0, new FileInfo(idlePath).Length);
        }
        finally
        {
            try { Directory.Delete(tempDir, recursive: true); } catch { }
        }
    }

    // ==================== 3. MainViewModel 查找快照上限、取消与 ReDoS 时间预算 ====================

    [Fact]
    public void MainViewModel_SearchSnapshot_HonorsMaxTotalMatchesCapAndCancellationToken()
    {
        RunOnSta(_ =>
        {
            var fake = new ScriptedSerialBackend();
            using var vm = CreateConnectedVm(fake);
            vm.ShowHex = false;
            vm.RxTimeoutMs = 0;

            var payload = Encoding.UTF8.GetBytes(new string('z', 100));
            for (var i = 0; i < 200; i++)
                fake.Emit(payload);
            PumpUntil(() => vm.RxTotalLines >= 200);

            var snapshot = vm.CaptureSearchCountSnapshot();
            Assert.True(snapshot.Items.Length >= 200);

            var search = RxTextSearch.Compile("z", new RxSearchOptions(MatchCase: false, UseRegex: false, SmartHexBytes: false));
            Assert.True(search.IsValid);

            // 1) 在后台线程池上验证 10,000 全局上限截断（Capped == true, TimedOut == false）
            var capped = Task.Run(() => MainViewModel.CountSearchMatchesInSnapshot(
                snapshot,
                search,
                maxTotalMatches: 10_000,
                maxMatchesPerLine: 128,
                timeBudgetMs: 2000,
                CancellationToken.None)).GetAwaiter().GetResult();

            Assert.Equal(10_000, capped.Count);
            Assert.True(capped.Capped);
            Assert.False(capped.TimedOut);

            // 2) 放宽上限后应精确统计全部 200 × 100 = 20,000 处命中且不标记 Capped
            var exact = MainViewModel.CountSearchMatchesInSnapshot(
                snapshot,
                search,
                maxTotalMatches: 50_000,
                maxMatchesPerLine: 128,
                timeBudgetMs: 2000,
                CancellationToken.None);

            Assert.Equal(20_000, exact.Count);
            Assert.False(exact.Capped);
            Assert.False(exact.TimedOut);

            // 3) 已取消的 CancellationToken 立即中止并返回 Capped=true, TimedOut=false
            using var cts = new CancellationTokenSource();
            cts.Cancel();
            var cancelled = MainViewModel.CountSearchMatchesInSnapshot(
                snapshot,
                search,
                maxTotalMatches: 50_000,
                maxMatchesPerLine: 128,
                timeBudgetMs: 2000,
                cts.Token);

            Assert.Equal(0, cancelled.Count);
            Assert.True(cancelled.Capped);
            Assert.False(cancelled.TimedOut);
        });
    }

    [Fact]
    public void MainViewModel_SearchSnapshot_ReDoSRegexHonorsSharedTimeBudget()
    {
        RunOnSta(_ =>
        {
            var fake = new ScriptedSerialBackend();
            using var vm = CreateConnectedVm(fake);
            vm.ShowHex = false;
            vm.RxTimeoutMs = 0;

            var bait = Encoding.UTF8.GetBytes("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_0123456789_bbbbbbbbbbbbbbbbbbbbbb");
            for (var i = 0; i < 80; i++)
                fake.Emit(bait);
            PumpUntil(() => vm.RxTotalLines >= 80);

            var snapshot = vm.CaptureSearchCountSnapshot();
            var evil = RxTextSearch.Compile("([0-9a-zA-Z=_. ]+)+!", new RxSearchOptions(MatchCase: false, UseRegex: true, SmartHexBytes: false));
            Assert.True(evil.IsValid);

            var sw = Stopwatch.StartNew();
            var result = MainViewModel.CountSearchMatchesInSnapshot(
                snapshot,
                evil,
                maxTotalMatches: 10_000,
                maxMatchesPerLine: 128,
                timeBudgetMs: 120,
                CancellationToken.None);
            sw.Stop();

            Assert.True(result.TimedOut);
            Assert.True(result.Capped);
            Assert.True(sw.ElapsedMilliseconds < 500, $"ReDoS snapshot scan took {sw.ElapsedMilliseconds}ms, expected well under 500ms.");
        });
    }

    // ==================== 4. TerminalView 视口外行缓存淘汰与 Scrollback 档案联动 ====================

    [Fact]
    public void TerminalView_ScrollOutOfViewportAndHide_EvictsOffScreenBufferLineCachesAndSyncsScrollback()
    {
        var prevMode = PerformanceProfile.Instance.Mode;
        try
        {
            PerformanceProfile.Instance.Mode = PerformanceMode.Standard;

            RunOnSta(host =>
            {
                var view = new TerminalView { ConvertEol = true };
                try
                {
                    Assert.Equal(5000, view.Terminal.Options.Scrollback);

                    host.Content = view;
                    host.Show();
                    PumpDispatcher(80);

                    var sb = new StringBuilder(150 * 40);
                    for (var i = 0; i < 150; i++)
                        sb.Append($"ROW-{i:D3} terminal-row-cache-eviction-check\n");
                    view.EnqueueBytes(Encoding.UTF8.GetBytes(sb.ToString()));

                    PumpUntil(() => view.Terminal.Buffer.Length >= 150 && view.MaxViewportY > 20);
                    PumpDispatcher(60);

                    var buf = view.Terminal.Buffer;
                    var rows = view.ViewportRows;
                    Assert.True(rows > 0);

                    // 初始停留在底部：底部视口行有缓存，顶部视口外行无缓存
                    var bottomVisibleCached = CountCachedLinesInRange(view, buf.ViewportY, Math.Min(buf.Length, buf.ViewportY + rows));
                    Assert.True(bottomVisibleCached > 0, "Expected visible viewport lines to populate row caches.");
                    Assert.Equal(0, CountCachedLinesInRange(view, 0, buf.ViewportY));

                    // 滚动到顶部：顶部行建立缓存，此前缓存的底部视口外行必须立即全部淘汰（Cache == null）
                    view.ScrollViewport(0);
                    PumpDispatcher(60);
                    Assert.Equal(0, buf.ViewportY);
                    var topVisibleCached = CountCachedLinesInRange(view, 0, Math.Min(buf.Length, rows));
                    Assert.True(topVisibleCached > 0, "Expected top viewport lines to populate row caches after scrolling to top.");
                    Assert.Equal(0, CountCachedLinesInRange(view, rows, buf.Length));

                    // 滚回底部：顶部行全部淘汰，总缓存数绝不超过当前视口行数
                    view.ScrollToBottom();
                    PumpDispatcher(60);
                    Assert.Equal(0, CountCachedLinesInRange(view, 0, buf.ViewportY));
                    var totalCached = CountCachedLinesInRange(view, 0, buf.Length);
                    Assert.InRange(totalCached, 1, rows);

                    // 切换全局性能档案至省电档：实时下调 Scrollback 至 2000，新建实例亦默认 2000
                    PerformanceProfile.Instance.Mode = PerformanceMode.LowPower;
                    PumpDispatcher(40);
                    Assert.Equal(2000, view.Terminal.Options.Scrollback);

                    var lowPowerView = new TerminalView();
                    try
                    {
                        Assert.Equal(2000, lowPowerView.Terminal.Options.Scrollback);
                    }
                    finally
                    {
                        lowPowerView.Dispose();
                    }

                    // 隐藏视图触发 IsVisibleChanged -> EvictAllRowCaches：所有行缓存归零
                    view.Visibility = Visibility.Collapsed;
                    PumpDispatcher(40);
                    Assert.Equal(0, CountCachedLinesInRange(view, 0, buf.Length));
                }
                finally
                {
                    view.Dispose();
                }
            }, width: 640, height: 320);
        }
        finally
        {
            PerformanceProfile.Instance.Mode = prevMode;
        }
    }

    // ==================== 辅助工具 ====================

    private static int CountCachedLinesInRange(TerminalView view, int startInclusive, int endExclusive)
    {
        var buf = view.Terminal.Buffer;
        var count = 0;
        var start = Math.Max(0, startInclusive);
        var end = Math.Min(buf.Length, endExclusive);
        for (var i = start; i < end; i++)
        {
            if (buf.Lines[i]?.Cache is not null)
                count++;
        }
        return count;
    }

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
