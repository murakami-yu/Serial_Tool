using System.Runtime.InteropServices;

namespace SerialTool.Core.Framing;

/// <summary>UART 物理电平边沿（时间单位：秒；Level：0=低电平，1=高电平/空闲）。</summary>
public readonly record struct WaveEdge(double TimeSec, int Level);

/// <summary>按指定解码波特率从物理电平边沿还原出的单个字节（8N1）。</summary>
/// <param name="StartSec">起始位下降沿时间（秒）。</param>
/// <param name="BitSec">单个 bit 宽度（1.0 / decodeBaud，秒）。</param>
/// <param name="Value">按 LSB-first 采样的 8 位数据值。</param>
/// <param name="FramingError">停止位采样不为 1（高电平）时为 true。</param>
/// <param name="Bits">长度 10 的采样电平数组：[Start, D0..D7, Stop]。</param>
public readonly record struct DecodedByte(
    double StartSec,
    double BitSec,
    byte Value,
    bool FramingError,
    byte[] Bits);

/// <summary>
/// 纯物理 UART 8N1 波形边沿编码与重解码器（供时序图复用）。
/// 波形按真实物理时间轴（秒）记录电平跳变，允许事后以任意解码波特率重新采样并检出帧错误（FE）。
/// </summary>
public static class UartWaveDecoder
{
    private const double EdgeEpsilonSec = 1e-12;

    // 预构建全部 2^10 = 1024 种 10-bit 采样电平数组（总计 ~40KB 常驻），使 Decode 达到零 byte[10] 堆分配
    private static readonly byte[][] BitPatternPool = BuildBitPatternPool();

    // 预缓存 FormatByte 全部 256 × 8 种格式化字符串，消除波形芯片与悬停读数的字符串拼接分配
    private static readonly string[] FormattedByteTable = BuildFormattedByteTable();

    private static byte[][] BuildBitPatternPool()
    {
        var pool = new byte[1024][];
        for (var mask = 0; mask < 1024; mask++)
        {
            var bits = new byte[10];
            for (var k = 0; k < 10; k++)
                bits[k] = (byte)((mask >> k) & 1);
            pool[mask] = bits;
        }
        return pool;
    }

    private static string[] BuildFormattedByteTable()
    {
        var table = new string[256 * 8];
        for (var b = 0; b < 256; b++)
        {
            var hex = ((byte)b).ToString("X2");
            var ch = b switch
            {
                >= 32 and < 127 => ((char)b).ToString(),
                13 => @"\r",
                10 => @"\n",
                9 => @"\t",
                0 => "␀",
                _ => "·",
            };

            for (var flags = 0; flags < 8; flags++)
            {
                var hexMode = (flags & 1) != 0;
                var fe = (flags & 2) != 0;
                var cross = (flags & 4) != 0;
                table[(flags << 8) | b] = hexMode
                    ? (cross ? "0x" : string.Empty) + hex + (fe ? "!" : string.Empty)
                    : (cross ? $"'{ch}'" : ch) + (fe ? "!" : string.Empty);
            }
        }
        return table;
    }

    /// <summary>
    /// 将字节序列按 8N1（1 起始低 + 8 数据 LSB-first + 1 停止高）编码为物理电平边沿并追加到 <paramref name="edges"/>。
    /// </summary>
    /// <param name="data">待编码字节。</param>
    /// <param name="startSec">首字节起始位下降沿时间（秒）。</param>
    /// <param name="actualBaud">真实传输波特率（bps，必须 &gt; 0）。</param>
    /// <param name="prevLevel">进入前的线路电平（空闲为 1），执行后更新为末尾电平（1）。</param>
    /// <param name="edges">目标边沿列表（按 TimeSec 递增追加）。</param>
    /// <param name="gapBits">字节间空闲间隔（bit 宽度倍数，默认 0.25）。</param>
    /// <returns>编码结束后的下一可用时间（秒）。</returns>
    public static double EncodeBytes(
        ReadOnlySpan<byte> data,
        double startSec,
        int actualBaud,
        ref int prevLevel,
        List<WaveEdge> edges,
        double gapBits = 0.25)
    {
        if (actualBaud <= 0)
            throw new ArgumentOutOfRangeException(nameof(actualBaud), "波特率必须大于 0");
        ArgumentNullException.ThrowIfNull(edges);
        if (gapBits < 0)
            throw new ArgumentOutOfRangeException(nameof(gapBits), "字节间隔不能为负");

        double bitSec = 1.0 / actualBaud;
        double byteSec = 10.0 * bitSec;
        double t = startSec;

        for (int i = 0; i < data.Length; i++)
        {
            byte b = data[i];
            for (int k = 0; k < 10; k++)
            {
                int level = k == 0 ? 0 : k == 9 ? 1 : (b >> (k - 1)) & 1;
                if (level != prevLevel)
                {
                    double et = t + k * bitSec;
                    if (edges.Count > 0 && et <= edges[^1].TimeSec + EdgeEpsilonSec)
                        edges.RemoveAt(edges.Count - 1);
                    else
                        edges.Add(new WaveEdge(et, level));
                    prevLevel = level;
                }
            }

            if (prevLevel != 1)
            {
                edges.Add(new WaveEdge(t + byteSec, 1));
                prevLevel = 1;
            }

            t += byteSec + gapBits * bitSec;
        }

        return t;
    }

    /// <summary>查询物理电平边沿序列在指定时刻的电平值（首边沿前视为空闲高电平 1）。</summary>
    public static int LevelAt(IReadOnlyList<WaveEdge> edges, double timeSec)
    {
        ArgumentNullException.ThrowIfNull(edges);
        if (edges.Count == 0 || timeSec < edges[0].TimeSec)
            return 1;

        int lo = 0;
        int hi = edges.Count;
        while (lo < hi)
        {
            int mid = lo + ((hi - lo) >> 1);
            if (edges[mid].TimeSec <= timeSec)
                lo = mid + 1;
            else
                hi = mid;
        }
        return lo == 0 ? 1 : edges[lo - 1].Level;
    }

    /// <summary>
    /// 按指定解码波特率对物理电平边沿执行 UART 8N1 采样解码：
    /// 遇下降沿（Level==0）视为起始位，分别在 0.5·bit 采样起始位、(k+0.5)·bit 采样 D0..D7（LSB-first）、
    /// 9.5·bit 采样停止位（非 1 标记 FramingError）。
    /// 内部采用单调递增边沿游标 O(N) 线性推进与静态 10-bit 电平池复用，结果与二分查找逐 bit 严格一致且零 byte[] 分配。
    /// </summary>
    public static List<DecodedByte> Decode(IReadOnlyList<WaveEdge> edges, int decodeBaud)
    {
        ArgumentNullException.ThrowIfNull(edges);
        if (decodeBaud <= 0)
            throw new ArgumentOutOfRangeException(nameof(decodeBaud), "解码波特率必须大于 0");

        var count = edges.Count;
        if (count == 0)
            return new List<DecodedByte>();

        if (edges is List<WaveEdge> list)
            return DecodeSpan(CollectionsMarshal.AsSpan(list), decodeBaud);
        if (edges is WaveEdge[] arr)
            return DecodeSpan(arr.AsSpan(), decodeBaud);

        return DecodeFallback(edges, decodeBaud);
    }

    /// <summary>对只读边沿切片执行 O(N) 单调游标 UART 8N1 解码。</summary>
    public static List<DecodedByte> Decode(ReadOnlySpan<WaveEdge> edges, int decodeBaud)
    {
        if (decodeBaud <= 0)
            throw new ArgumentOutOfRangeException(nameof(decodeBaud), "解码波特率必须大于 0");
        if (edges.IsEmpty)
            return new List<DecodedByte>();
        return DecodeSpan(edges, decodeBaud);
    }

    private static List<DecodedByte> DecodeSpan(ReadOnlySpan<WaveEdge> edges, int decodeBaud)
    {
        // 防御性守卫：正常波形严格按 TimeSec 非递减排列；若外部传入乱序测试边沿则自动回退二分路径保真
        for (var check = 1; check < edges.Length; check++)
        {
            if (edges[check].TimeSec < edges[check - 1].TimeSec)
                return DecodeUnsortedSpan(edges, decodeBaud);
        }

        var result = new List<DecodedByte>(Math.Max(16, edges.Length / 5));
        var pool = BitPatternPool;
        double bitSec = 1.0 / decodeBaud;
        double cursor = double.NegativeInfinity;
        int sampleIdx = 0;
        Span<byte> customBits = stackalloc byte[10];

        for (int i = 0; i < edges.Length; i++)
        {
            var e = edges[i];
            if (e.Level != 0 || e.TimeSec < cursor)
                continue;

            double t0 = e.TimeSec;

            // 所有采样点时间在整趟解码中严格单调递增：游标 sampleIdx 恒停在首个 TimeSec > sampleTime 的位置，
            // 与 LevelAt 二分查找的上界下标 lo 100% 等价。
            double ts0 = t0 + 0.5 * bitSec;
            while (sampleIdx < edges.Length && edges[sampleIdx].TimeSec <= ts0)
                sampleIdx++;
            int b0 = sampleIdx == 0 ? 1 : edges[sampleIdx - 1].Level;

            int val = 0;
            bool nonBinary = (uint)b0 > 1u;
            customBits[0] = (byte)b0;

            for (int k = 1; k <= 8; k++)
            {
                double tsk = t0 + (k + 0.5) * bitSec;
                while (sampleIdx < edges.Length && edges[sampleIdx].TimeSec <= tsk)
                    sampleIdx++;
                int bit = sampleIdx == 0 ? 1 : edges[sampleIdx - 1].Level;
                customBits[k] = (byte)bit;
                if ((uint)bit > 1u) nonBinary = true;
                val |= bit << (k - 1);
            }

            double tsStop = t0 + 9.5 * bitSec;
            while (sampleIdx < edges.Length && edges[sampleIdx].TimeSec <= tsStop)
                sampleIdx++;
            int stop = sampleIdx == 0 ? 1 : edges[sampleIdx - 1].Level;
            customBits[9] = (byte)stop;
            if ((uint)stop > 1u) nonBinary = true;

            byte[] bits = nonBinary
                ? customBits.ToArray()
                : pool[b0 | (val << 1) | (stop << 9)];

            result.Add(new DecodedByte(t0, bitSec, (byte)val, stop != 1, bits));
            cursor = tsStop;
        }

        return result;
    }

    private static List<DecodedByte> DecodeUnsortedSpan(ReadOnlySpan<WaveEdge> edges, int decodeBaud)
    {
        var copy = new List<WaveEdge>(edges.Length);
        for (var i = 0; i < edges.Length; i++) copy.Add(edges[i]);
        return DecodeFallback(copy, decodeBaud);
    }

    private static List<DecodedByte> DecodeFallback(IReadOnlyList<WaveEdge> edges, int decodeBaud)
    {
        var count = edges.Count;
        var sorted = true;
        for (var i = 1; i < count; i++)
        {
            if (edges[i].TimeSec < edges[i - 1].TimeSec)
            {
                sorted = false;
                break;
            }
        }

        var result = new List<DecodedByte>(Math.Max(16, count / 5));
        var pool = BitPatternPool;
        double bitSec = 1.0 / decodeBaud;
        double cursor = double.NegativeInfinity;
        int sampleIdx = 0;

        int SampleAt(double timeSec)
        {
            if (!sorted)
                return LevelAt(edges, timeSec);
            while (sampleIdx < count && edges[sampleIdx].TimeSec <= timeSec)
                sampleIdx++;
            return sampleIdx == 0 ? 1 : edges[sampleIdx - 1].Level;
        }

        Span<byte> customBits = stackalloc byte[10];

        for (int i = 0; i < count; i++)
        {
            var e = edges[i];
            if (e.Level != 0 || e.TimeSec < cursor)
                continue;

            double t0 = e.TimeSec;
            int b0 = SampleAt(t0 + 0.5 * bitSec);
            bool nonBinary = (uint)b0 > 1u;
            customBits[0] = (byte)b0;

            int val = 0;
            for (int k = 1; k <= 8; k++)
            {
                int bit = SampleAt(t0 + (k + 0.5) * bitSec);
                customBits[k] = (byte)bit;
                if ((uint)bit > 1u) nonBinary = true;
                val |= bit << (k - 1);
            }

            int stop = SampleAt(t0 + 9.5 * bitSec);
            customBits[9] = (byte)stop;
            if ((uint)stop > 1u) nonBinary = true;

            byte[] bits = nonBinary
                ? customBits.ToArray()
                : pool[b0 | (val << 1) | (stop << 9)];

            result.Add(new DecodedByte(t0, bitSec, (byte)val, stop != 1, bits));
            cursor = t0 + 9.5 * bitSec;
        }

        return result;
    }

    /// <summary>
    /// 统一波形线标签、悬停十字线读数与下方解析字节流的显示格式（静态表零分配查表）：
    /// HEX 模式输出 "AA" / "0xAA" / "AA!" / "0xAA!"；
    /// 文本模式输出可打印 ASCII 或 \r / \n / \t / ␀ / ·（悬停加单引号，帧错误末尾加 !）。
    /// </summary>
    public static string FormatByte(byte b, bool hexMode, bool framingError, bool forCrosshair = false)
    {
        var flags = (hexMode ? 1 : 0) | (framingError ? 2 : 0) | (forCrosshair ? 4 : 0);
        return FormattedByteTable[(flags << 8) | b];
    }
}
