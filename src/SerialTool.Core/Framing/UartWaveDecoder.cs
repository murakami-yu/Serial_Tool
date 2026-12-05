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
    /// </summary>
    public static List<DecodedByte> Decode(IReadOnlyList<WaveEdge> edges, int decodeBaud)
    {
        ArgumentNullException.ThrowIfNull(edges);
        if (decodeBaud <= 0)
            throw new ArgumentOutOfRangeException(nameof(decodeBaud), "解码波特率必须大于 0");

        var result = new List<DecodedByte>();
        double bitSec = 1.0 / decodeBaud;
        double cursor = double.NegativeInfinity;

        for (int i = 0; i < edges.Count; i++)
        {
            var e = edges[i];
            if (e.Level != 0 || e.TimeSec < cursor)
                continue;

            double t0 = e.TimeSec;
            var bits = new byte[10];
            bits[0] = (byte)LevelAt(edges, t0 + 0.5 * bitSec);

            int val = 0;
            for (int k = 1; k <= 8; k++)
            {
                int bit = LevelAt(edges, t0 + (k + 0.5) * bitSec);
                bits[k] = (byte)bit;
                val |= bit << (k - 1);
            }

            int stop = LevelAt(edges, t0 + 9.5 * bitSec);
            bits[9] = (byte)stop;

            result.Add(new DecodedByte(t0, bitSec, (byte)val, stop != 1, bits));
            cursor = t0 + 9.5 * bitSec;
        }

        return result;
    }

    /// <summary>
    /// 统一波形线标签、悬停十字线读数与下方解析字节流的显示格式：
    /// HEX 模式输出 "AA" / "0xAA" / "AA!" / "0xAA!"；
    /// 文本模式输出可打印 ASCII 或 \r / \n / \t / ␀ / ·（悬停加单引号，帧错误末尾加 !）。
    /// </summary>
    public static string FormatByte(byte b, bool hexMode, bool framingError, bool forCrosshair = false)
    {
        if (hexMode)
        {
            string hex = b.ToString("X2");
            return (forCrosshair ? "0x" : string.Empty) + hex + (framingError ? "!" : string.Empty);
        }

        string ch = b switch
        {
            >= 32 and < 127 => ((char)b).ToString(),
            13 => @"\r",
            10 => @"\n",
            9 => @"\t",
            0 => "␀",
            _ => "·",
        };
        return (forCrosshair ? $"'{ch}'" : ch) + (framingError ? "!" : string.Empty);
    }
}
