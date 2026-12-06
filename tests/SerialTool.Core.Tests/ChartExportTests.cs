using SerialTool.Core.Framing;

namespace SerialTool.Core.Tests;

public class ChartExportTests
{
    [Fact]
    public void BuildWaveCsv_MergesRxAndTxChronologically_WithHexAsciiAndFe()
    {
        var bit = 1.0 / 115200.0;
        var dummyBits = new byte[8];
        var rx = new List<DecodedByte>
        {
            new(0.002, bit, 0x41, false, dummyBits), // 'A'
            new(0.005, bit, 0xFF, true, dummyBits),  // FE
        };
        var tx = new List<DecodedByte>
        {
            new(0.001, bit, 0x0D, false, dummyBits), // CR
        };

        var csv = ChartExport.BuildWaveCsv(rx, tx, 115200);
        var lines = csv.Split(new[] { "\r\n", "\n" }, StringSplitOptions.RemoveEmptyEntries);

        Assert.Equal(4, lines.Length);
        Assert.Equal("时间(s),时间(ms),方向,HEX,字符,帧错误(FE),解码波特率", lines[0]);
        Assert.StartsWith("0.001000,1.000,TX,0x0D,", lines[1]);
        Assert.EndsWith(",115200", lines[1]);
        Assert.StartsWith("0.002000,2.000,RX,0x41,A,,115200", lines[2]);
        Assert.Contains(",RX,0xFF,", lines[3]);
        Assert.Contains(",FE,115200", lines[3]);
    }

    [Fact]
    public void BuildFieldCsv_AlignsChannelsAndCoalescesNearTimestamps()
    {
        var series = new List<ChartExport.FieldSeriesSnapshot>
        {
            new("temp", "°C", new[] { 1.0, 2.0, 3.0 }, new[] { 24.5, 25.0, 25.5 }),
            new("humi", "%", new[] { 1.0000004, 3.0 }, new[] { 55.2, 56.1 }),
        };

        var csv = ChartExport.BuildFieldCsv(series);
        var lines = csv.Split(new[] { "\r\n", "\n" }, StringSplitOptions.RemoveEmptyEntries);

        Assert.Equal(4, lines.Length);
        Assert.Equal("时间(s),temp (°C),humi (%)", lines[0]);
        Assert.Equal("1.000000,24.5,55.2", lines[1]);
        Assert.Equal("2.000000,25,", lines[2]);
        Assert.Equal("3.000000,25.5,56.1", lines[3]);
    }

    [Fact]
    public void BuildFieldCsv_EmptySeries_ReturnsHeaderOnly()
    {
        var csv = ChartExport.BuildFieldCsv(Array.Empty<ChartExport.FieldSeriesSnapshot>());
        Assert.Equal("时间(s)", csv.Trim());
    }

    [Theory]
    [InlineData("plain", "plain")]
    [InlineData("a,b", "\"a,b\"")]
    [InlineData("say \"hi\"", "\"say \"\"hi\"\"\"")]
    [InlineData("line1\nline2", "\"line1\nline2\"")]
    [InlineData("", "")]
    public void EscapeCsv_FollowsRfc4180(string input, string expected)
    {
        Assert.Equal(expected, ChartExport.EscapeCsv(input));
    }
}
