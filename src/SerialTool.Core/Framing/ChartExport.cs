using System.Buffers;
using System.Globalization;
using System.Text;

namespace SerialTool.Core.Framing;

/// <summary>图表数据 CSV 导出格式化工具（RFC 4180 转义，供时序图解码字节与字段曲线时间序列导出）。</summary>
public static class ChartExport
{
    private static readonly SearchValues<char> CsvSpecialChars = SearchValues.Create(",\"\r\n");

    public sealed record FieldSeriesSnapshot(string Name, string Unit, double[] Xs, double[] Ys);

    /// <summary>将时序图解码后的 RX / TX 字节流按时间升序合并为 CSV 文本（已排序序列走双指针 O(N+M) 零列表合并）。</summary>
    public static string BuildWaveCsv(
        IReadOnlyList<DecodedByte> rxDecoded,
        IReadOnlyList<DecodedByte> txDecoded,
        int decodeBaud)
    {
        var total = rxDecoded.Count + txDecoded.Count;
        var sb = new StringBuilder(Math.Max(128, total * 48));
        sb.AppendLine("时间(s),时间(ms),方向,HEX,字符,帧错误(FE),解码波特率");
        if (total == 0)
            return sb.ToString();

        var baudStr = decodeBaud.ToString(CultureInfo.InvariantCulture);
        Span<char> numBuf = stackalloc char[32];

        if (IsAscendingByStartSec(rxDecoded) && IsAscendingByStartSec(txDecoded))
        {
            var ri = 0;
            var ti = 0;
            while (ri < rxDecoded.Count && ti < txDecoded.Count)
            {
                if (rxDecoded[ri].StartSec <= txDecoded[ti].StartSec)
                    AppendWaveRow(sb, "RX", rxDecoded[ri++], baudStr, numBuf);
                else
                    AppendWaveRow(sb, "TX", txDecoded[ti++], baudStr, numBuf);
            }
            while (ri < rxDecoded.Count)
                AppendWaveRow(sb, "RX", rxDecoded[ri++], baudStr, numBuf);
            while (ti < txDecoded.Count)
                AppendWaveRow(sb, "TX", txDecoded[ti++], baudStr, numBuf);
            return sb.ToString();
        }

        var merged = new List<(string Dir, DecodedByte Byte)>(total);
        for (var i = 0; i < rxDecoded.Count; i++) merged.Add(("RX", rxDecoded[i]));
        for (var i = 0; i < txDecoded.Count; i++) merged.Add(("TX", txDecoded[i]));
        merged.Sort((a, b) => a.Byte.StartSec.CompareTo(b.Byte.StartSec));
        foreach (var (dir, b) in merged)
            AppendWaveRow(sb, dir, b, baudStr, numBuf);

        return sb.ToString();
    }

    private static bool IsAscendingByStartSec(IReadOnlyList<DecodedByte> list)
    {
        for (var i = 1; i < list.Count; i++)
        {
            if (list[i].StartSec < list[i - 1].StartSec)
                return false;
        }
        return true;
    }

    private static void AppendWaveRow(
        StringBuilder sb,
        string dir,
        in DecodedByte b,
        string baudStr,
        Span<char> numBuf)
    {
        if (b.StartSec.TryFormat(numBuf, out var secLen, "F6", CultureInfo.InvariantCulture))
            sb.Append(numBuf[..secLen]);
        else
            sb.Append(b.StartSec.ToString("F6", CultureInfo.InvariantCulture));
        sb.Append(',');

        var msVal = b.StartSec * 1000.0;
        if (msVal.TryFormat(numBuf, out var msLen, "F3", CultureInfo.InvariantCulture))
            sb.Append(numBuf[..msLen]);
        else
            sb.Append(msVal.ToString("F3", CultureInfo.InvariantCulture));
        sb.Append(',');

        var hex = UartWaveDecoder.FormatByte(b.Value, hexMode: true, framingError: false, forCrosshair: true);
        var ascii = UartWaveDecoder.FormatByte(b.Value, hexMode: false, framingError: false);
        var fe = b.FramingError ? "FE" : "";

        sb.Append(dir).Append(',')
          .Append(hex).Append(',')
          .Append(EscapeCsv(ascii)).Append(',')
          .Append(fe).Append(',')
          .Append(baudStr)
          .AppendLine();
    }

    /// <summary>将多通道字段曲线按时间轴对齐合并为宽表 CSV（相近 1µs 内样本归并到同一时间行）。</summary>
    public static string BuildFieldCsv(IReadOnlyList<FieldSeriesSnapshot> series)
    {
        var active = new List<FieldSeriesSnapshot>(series.Count);
        foreach (var s in series)
        {
            if (s.Xs.Length > 0 && s.Ys.Length > 0)
                active.Add(s);
        }

        var sb = new StringBuilder(256);
        sb.Append("时间(s)");
        foreach (var s in active)
        {
            var header = string.IsNullOrWhiteSpace(s.Unit) ? s.Name : $"{s.Name} ({s.Unit})";
            sb.Append(',').Append(EscapeCsv(header));
        }
        sb.AppendLine();

        if (active.Count == 0)
            return sb.ToString();

        var cursors = new int[active.Count];
        const double mergeEps = 1e-6;
        Span<char> numBuf = stackalloc char[32];

        while (true)
        {
            var minT = double.PositiveInfinity;
            for (var i = 0; i < active.Count; i++)
            {
                var idx = cursors[i];
                if (idx < active[i].Xs.Length && idx < active[i].Ys.Length)
                {
                    var t = active[i].Xs[idx];
                    if (t < minT) minT = t;
                }
            }
            if (double.IsPositiveInfinity(minT))
                break;

            if (minT.TryFormat(numBuf, out var tLen, "F6", CultureInfo.InvariantCulture))
                sb.Append(numBuf[..tLen]);
            else
                sb.Append(minT.ToString("F6", CultureInfo.InvariantCulture));

            for (var i = 0; i < active.Count; i++)
            {
                sb.Append(',');
                var idx = cursors[i];
                if (idx < active[i].Xs.Length && idx < active[i].Ys.Length
                    && Math.Abs(active[i].Xs[idx] - minT) <= mergeEps)
                {
                    var y = active[i].Ys[idx];
                    if (y.TryFormat(numBuf, out var yLen, "G10", CultureInfo.InvariantCulture))
                        sb.Append(numBuf[..yLen]);
                    else
                        sb.Append(y.ToString("G10", CultureInfo.InvariantCulture));
                    cursors[i]++;
                }
            }
            sb.AppendLine();
        }

        return sb.ToString();
    }

    /// <summary>RFC 4180 CSV 字段转义（SearchValues 向量化检测零分配）。</summary>
    public static string EscapeCsv(string? value)
    {
        if (string.IsNullOrEmpty(value)) return "";
        if (value.AsSpan().IndexOfAny(CsvSpecialChars) < 0)
            return value;
        return "\"" + value.Replace("\"", "\"\"") + "\"";
    }
}
