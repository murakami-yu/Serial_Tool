using System.Collections;
using System.Runtime.CompilerServices;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Effects;

namespace SerialTool.App.Services;

/// <summary>性能模式：自动按硬件分级，或手动固定为标准 / 省电（低配）档位。</summary>
public enum PerformanceMode
{
    Auto = 0,
    Standard = 1,
    LowPower = 2,
}

/// <summary>
/// 全局性能档案单例：按 GPU 渲染层级 / CPU 核数 / 可用内存自动判定是否启用省电档，
/// 集中管理接收区缓冲、终端滚回、波形刷新节拍、阴影与动画等高开销参数，
/// 并支持在标准与省电模式间实时切换（动态清/还浮层 DropShadowEffect）。
/// </summary>
public sealed class PerformanceProfile
{
    /// <summary>低于 4 GB 可用内存时在自动模式下进入省电档。</summary>
    public const long LowMemoryThresholdBytes = 4L * 1024 * 1024 * 1024;

    /// <summary>逻辑 CPU 核心数 ≤ 2 时在自动模式下进入省电档。</summary>
    public const int LowCpuCoreThreshold = 2;

    /// <summary>WPF 完整 GPU 硬件加速渲染层级阈值（Tier 2）。</summary>
    public const int MinFullGpuRenderTier = 2;

    public static PerformanceProfile Instance { get; } = new();

    private readonly object _shadowCacheGate = new();
    private readonly ConditionalWeakTable<ResourceDictionary, Dictionary<string, DropShadowEffect>> _shadowCaches = new();

    private int _mode = (int)PerformanceMode.Auto;
    private volatile bool _isAutoDetectedLowPower;
    private volatile string _autoDetectedReason = "标准硬件";

    private PerformanceProfile()
    {
        var (renderTierMajor, processorCount, totalMemoryBytes) = ProbeCurrentHardware();
        var (isLowPower, reason) = EvaluateHardware(renderTierMajor, processorCount, totalMemoryBytes);
        _isAutoDetectedLowPower = isLowPower;
        _autoDetectedReason = reason;
    }

    private PerformanceProfile(int renderTierMajor, int processorCount, long totalAvailableMemoryBytes)
    {
        var (isLowPower, reason) = EvaluateHardware(renderTierMajor, processorCount, totalAvailableMemoryBytes);
        _isAutoDetectedLowPower = isLowPower;
        _autoDetectedReason = reason;
    }

    /// <summary>供单元测试构造指定硬件画像的独立实例，避免污染全局单例状态。</summary>
    public static PerformanceProfile CreateForTesting(
        int renderTierMajor,
        int processorCount,
        long totalAvailableMemoryBytes)
        => new(renderTierMajor, processorCount, totalAvailableMemoryBytes);

    /// <summary>性能模式或生效档位变化时触发。</summary>
    public event EventHandler? Changed;

    /// <summary>当前用户配置的性能模式（自动 / 标准 / 省电）。</summary>
    public PerformanceMode Mode
    {
        get => (PerformanceMode)Volatile.Read(ref _mode);
        set
        {
            var normalized = value is PerformanceMode.Standard or PerformanceMode.LowPower
                ? value
                : PerformanceMode.Auto;
            var prev = (PerformanceMode)Interlocked.Exchange(ref _mode, (int)normalized);
            if (prev != normalized)
                Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    /// <summary>当前实际生效是否为省电（低配）档位。</summary>
    public bool IsLowPower
    {
        get
        {
            var mode = Mode;
            return mode == PerformanceMode.LowPower
                   || (mode == PerformanceMode.Auto && _isAutoDetectedLowPower);
        }
    }

    /// <summary>硬件自动探测结果是否建议启用省电档。</summary>
    public bool IsAutoDetectedLowPower => _isAutoDetectedLowPower;

    /// <summary>硬件自动探测结论的简洁中文说明（用于设置面板提示）。</summary>
    public string AutoDetectedReason => _autoDetectedReason;

    // ---------- 集中可调性能参数（标准档 / 省电档） ----------

    /// <summary>接收区保留的最大记录行数。</summary>
    public int RxMaxLines => IsLowPower ? 1000 : 2000;

    /// <summary>接收区 FlowDocument 触发头部裁剪的字符数阈值。</summary>
    public int RxTrimThreshold => IsLowPower ? 120_000 : 240_000;

    /// <summary>接收区 FlowDocument 头部裁剪后保留的字符数目标。</summary>
    public int RxTrimKeep => IsLowPower ? 90_000 : 180_000;

    /// <summary>终端模拟视图滚回缓冲行数。</summary>
    public int TerminalScrollback => IsLowPower ? 2000 : 5000;

    /// <summary>波形示波器刷新节流间隔（ms）。</summary>
    public int ChartWaveIntervalMs => IsLowPower ? 250 : 100;

    /// <summary>字段曲线刷新节流间隔（ms）。</summary>
    public int ChartFieldIntervalMs => IsLowPower ? 200 : 66;

    /// <summary>波形单通道保留的最大采样点数。</summary>
    public int ChartMaxWavePoints => IsLowPower ? 20_000 : 60_000;

    /// <summary>状态栏收发统计与串口信号灯刷新间隔（ms）。</summary>
    public int StatsIntervalMs => IsLowPower ? 500 : 250;

    /// <summary>接收区查找高亮 Adorner 单次绘制的最大矩形数上限。</summary>
    public int AdornerMaxRects => IsLowPower ? 200 : 400;

    /// <summary>是否启用视图切换过渡动画与 BitmapCache 截图动画。</summary>
    public bool AnimationsEnabled => !IsLowPower;

    /// <summary>是否启用浮层 Popup DropShadowEffect 投影特效。</summary>
    public bool ShadowsEnabled => !IsLowPower;

    /// <summary>
    /// 重新探测当前硬件渲染层级与内存状态（如 RDP 重连或显示驱动复位后）；
    /// 若探测结论发生变化则触发 <see cref="Changed"/>。
    /// </summary>
    public void RefreshHardwareDetection()
    {
        var (renderTierMajor, processorCount, totalMemoryBytes) = ProbeCurrentHardware();
        var (isLowPower, reason) = EvaluateHardware(renderTierMajor, processorCount, totalMemoryBytes);

        var prevLow = _isAutoDetectedLowPower;
        var prevReason = _autoDetectedReason;
        _isAutoDetectedLowPower = isLowPower;
        _autoDetectedReason = reason;

        if (prevLow != isLowPower || !string.Equals(prevReason, reason, StringComparison.Ordinal))
            Changed?.Invoke(this, EventArgs.Empty);
    }

    /// <summary>
    /// 按当前 <see cref="ShadowsEnabled"/> 状态动态启用或关闭指定资源字典（含其 <see cref="ResourceDictionary.MergedDictionaries"/>）
    /// 中所有浮层阴影资源（<c>PopupShadow*</c> 及 <c>*ShadowEffect</c>）：
    /// 首次扫描时缓存并冻结原始 <see cref="DropShadowEffect"/>；关闭阴影时在定义字典上置 <c>null</c>（避免合并字典回落穿透），
    /// 恢复阴影时原样写回冻结实例，供 <c>{DynamicResource}</c> 实时级联生效。
    /// </summary>
    public void ApplyShadowResources(ResourceDictionary? resources)
    {
        if (resources is null)
            return;

        var enableShadows = ShadowsEnabled;
        var visited = new HashSet<ResourceDictionary>(ResourceDictionaryReferenceComparer.Instance);
        var stack = new Stack<ResourceDictionary>();
        stack.Push(resources);

        while (stack.Count > 0)
        {
            var dict = stack.Pop();
            if (!visited.Add(dict))
                continue;

            var merged = dict.MergedDictionaries;
            for (var i = 0; i < merged.Count; i++)
            {
                var child = merged[i];
                if (child is not null)
                    stack.Push(child);
            }

            if (dict.IsReadOnly)
                continue;

            ApplyShadowResourcesToDictionary(dict, enableShadows);
        }
    }

    /// <summary>解析持久化字符串为 <see cref="PerformanceMode"/>（大小写不敏感，未知值回落 <see cref="PerformanceMode.Auto"/>）。</summary>
    public static PerformanceMode ParseMode(string? s)
    {
        if (string.IsNullOrWhiteSpace(s))
            return PerformanceMode.Auto;

        return s.Trim().ToLowerInvariant() switch
        {
            "standard" or "normal" or "1" or "标准" => PerformanceMode.Standard,
            "lowpower" or "low_power" or "low-power" or "low" or "eco" or "2" or "省电" or "低配" => PerformanceMode.LowPower,
            _ => PerformanceMode.Auto,
        };
    }

    /// <summary>将 <see cref="PerformanceMode"/> 格式化为稳定持久化键值。</summary>
    public static string FormatMode(PerformanceMode m) => m switch
    {
        PerformanceMode.Standard => "standard",
        PerformanceMode.LowPower => "lowpower",
        _ => "auto",
    };

    /// <summary>纯函数硬件分级评估：便于确定性单元测试与自动档位说明生成。</summary>
    public static (bool IsLowPower, string Reason) EvaluateHardware(
        int renderTierMajor,
        int processorCount,
        long totalAvailableMemoryBytes)
    {
        var lowGpu = renderTierMajor < MinFullGpuRenderTier;
        var lowCpu = processorCount > 0 && processorCount <= LowCpuCoreThreshold;
        var lowMem = totalAvailableMemoryBytes > 0 && totalAvailableMemoryBytes < LowMemoryThresholdBytes;

        if (!lowGpu && !lowCpu && !lowMem)
            return (false, "标准硬件");

        if (lowGpu && !lowCpu && !lowMem)
            return (true, "软件渲染 / 弱显存");
        if (!lowGpu && lowCpu && !lowMem)
            return (true, "CPU ≤ 2 核");
        if (!lowGpu && !lowCpu && lowMem)
            return (true, "内存 < 4 GB");

        var reasons = new List<string>(3);
        if (lowGpu) reasons.Add("软件渲染 / 弱显存");
        if (lowCpu) reasons.Add("CPU ≤ 2 核");
        if (lowMem) reasons.Add("内存 < 4 GB");
        return (true, string.Join(" · ", reasons));
    }

    private void ApplyShadowResourcesToDictionary(ResourceDictionary dict, bool enableShadows)
    {
        // 先收集直接归属于当前字典的阴影键，避免枚举 Keys 时触发 BAML 延迟实例化修改集合
        List<string>? matchingKeys = null;
        foreach (var rawKey in dict.Keys)
        {
            if (rawKey is string keyName && IsShadowResourceKey(keyName))
            {
                matchingKeys ??= new List<string>(8);
                matchingKeys.Add(keyName);
            }
        }

        if (matchingKeys is null || matchingKeys.Count == 0)
            return;

        Dictionary<string, DropShadowEffect> cache;
        lock (_shadowCacheGate)
        {
            cache = _shadowCaches.GetValue(
                dict,
                static _ => new Dictionary<string, DropShadowEffect>(StringComparer.Ordinal));
        }

        IDictionary rawDict = dict;
        foreach (var key in matchingKeys)
        {
            bool alreadyCached;
            lock (_shadowCacheGate)
                alreadyCached = cache.ContainsKey(key);

            if (!alreadyCached && rawDict[key] is DropShadowEffect fx)
            {
                if (fx.CanFreeze && !fx.IsFrozen)
                {
                    try { fx.Freeze(); }
                    catch { /* 无法冻结时保留原实例 */ }
                }
                lock (_shadowCacheGate)
                    cache[key] = fx;
            }
        }

        KeyValuePair<string, DropShadowEffect>[] entries;
        lock (_shadowCacheGate)
        {
            if (cache.Count == 0)
                return;
            entries = new KeyValuePair<string, DropShadowEffect>[cache.Count];
            var idx = 0;
            foreach (var kv in cache)
                entries[idx++] = kv;
        }

        foreach (var (key, fx) in entries)
        {
            if (enableShadows)
            {
                if (!ReferenceEquals(rawDict[key], fx))
                    rawDict[key] = fx;
            }
            else
            {
                if (rawDict[key] is not null)
                    rawDict[key] = null;
            }
        }
    }

    private static bool IsShadowResourceKey(string key)
        => key.StartsWith("PopupShadow", StringComparison.Ordinal)
           || key.EndsWith("ShadowEffect", StringComparison.Ordinal);

    private static (int RenderTierMajor, int ProcessorCount, long TotalAvailableMemoryBytes) ProbeCurrentHardware()
    {
        var renderTierMajor = MinFullGpuRenderTier;
        try
        {
            renderTierMajor = RenderCapability.Tier >> 16;
        }
        catch
        {
            renderTierMajor = MinFullGpuRenderTier;
        }

        var processorCount = Environment.ProcessorCount;
        var totalMemoryBytes = 0L;
        try
        {
            totalMemoryBytes = GC.GetGCMemoryInfo().TotalAvailableMemoryBytes;
        }
        catch
        {
            totalMemoryBytes = 0L;
        }

        return (renderTierMajor, processorCount, totalMemoryBytes);
    }

    private sealed class ResourceDictionaryReferenceComparer : IEqualityComparer<ResourceDictionary>
    {
        public static ResourceDictionaryReferenceComparer Instance { get; } = new();

        public bool Equals(ResourceDictionary? x, ResourceDictionary? y) => ReferenceEquals(x, y);

        public int GetHashCode(ResourceDictionary obj) => RuntimeHelpers.GetHashCode(obj);
    }
}
