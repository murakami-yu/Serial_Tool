using System.Globalization;
using System.Text;

namespace SerialTool.Core.Framing;

/// <summary>图表数据 CSV 导出格式化工具（RFC 4180 转义，供时序图解码字节与字段曲线时间序列导出）。</summary>
public static class ChartExport
{
    public sealed record FieldSeriesSnapshot(string Name, string Unit, double[] Xs, double[] Ys);

    /// <summary>将时序图解码后的 RX / TX 字节流按时间升序合并为 CSV 文本。</summary>
    public static string BuildWaveCsv(
        IReadOnlyList<DecodedByte> rxDecoded,
        IReadOnlyList<DecodedByte> txDecoded,
        int decodeBaud)
    {
        var merged = new List<(string Dir, DecodedByte Byte)>(rxDecoded.Count + txDecoded.Count);
        for (var i = 0; i < rxDecoded.Count; i++) merged.Add(("RX", rxDecoded[i]));
        for (var i = 0; i < txDecoded.Count; i++) merged.Add(("TX", txDecoded[i]));
        merged.Sort((a, b) => a.Byte.StartSec.CompareTo(b.Byte.StartSec));

        var sb = new StringBuilder(Math.Max(128, merged.Count * 48));
        sb.AppendLine("时间(s),时间(ms),方向,HEX,字符,帧错误(FE),解码波特率");

        foreach (var (dir, b) in merged)
        {
            var sec = b.StartSec.ToString("F6", CultureInfo.InvariantCulture);
            var ms = (b.StartSec * 1000.0).ToString("F3", CultureInfo.InvariantCulture);
            var hex = $"0x{b.Value:X2}";
            var ascii = UartWaveDecoder.FormatByte(b.Value, hexMode: false, framingError: false);
            var fe = b.FramingError ? "FE" : "";
            sb.Append(sec).Append(',')
              .Append(ms).Append(',')
              .Append(dir).Append(',')
              .Append(hex).Append(',')
              .Append(EscapeCsv(ascii)).Append(',')
              .Append(fe).Append(',')
              .Append(decodeBaud.ToString(CultureInfo.InvariantCulture))
              .AppendLine();
        }

        return sb.ToString();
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

            sb.Append(minT.ToString("F6", CultureInfo.InvariantCulture));
            for (var i = 0; i < active.Count; i++)
            {
                sb.Append(',');
                var idx = cursors[i];
                if (idx < active[i].Xs.Length && idx < active[i].Ys.Length
                    && Math.Abs(active[i].Xs[idx] - minT) <= mergeEps)
                {
                    sb.Append(active[i].Ys[idx].ToString("G10", CultureInfo.InvariantCulture));
                    cursors[i]++;
                }
            }
            sb.AppendLine();
        }

        return sb.ToString();
    }

    /// <summary>RFC 4180 CSV 字段转义。</summary>
    public static string EscapeCsv(string? value)
    {
        if (string.IsNullOrEmpty(value)) return "";
        if (value.IndexOfAny(new[] { ',', '"', '\r', '\n' }) < 0)
            return value;
        return "\"" + value.Replace("\"", "\"\"") + "\"";
    }
}
