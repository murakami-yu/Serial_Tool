using SerialTool.Core.Toolkit;

namespace SerialTool.Core.Tests.Toolkit;

public sealed class CoreToolkitProtocolHwTests
{
    // ===================== 1. TimestampRtcConverter =====================

    [Fact]
    public void Timestamp_UnixSeconds_RoundTrip_Hex32And64_AndIso()
    {
        // 2024-04-15T06:30:00Z = 1713162600 = 0x661CC968
        const long unixSec = 1713162600L;
        Assert.True(TimestampRtcConverter.TryFromUnixSeconds(unixSec, out var snap, out var err, useUtcForBcd: true));
        Assert.Null(err);
        Assert.NotNull(snap);

        Assert.Equal(unixSec, snap.UnixSeconds);
        Assert.Equal(unixSec * 1000L, snap.UnixMilliseconds);
        Assert.Equal("2024-04-15T06:30:00Z", snap.Iso8601Utc);
        Assert.Equal("2024-04-15 06:30:00", snap.UtcTimeText);
        Assert.True(snap.IsUInt32SecondsInRange);
        Assert.Equal("66 1C C9 68", snap.Hex32SecondsBigEndian);
        Assert.Equal("68 C9 1C 66", snap.Hex32SecondsLittleEndian);
        Assert.Equal("00 00 00 00 66 1C C9 68", snap.Hex64SecondsBigEndian);
        Assert.Equal("68 C9 1C 66 00 00 00 00", snap.Hex64SecondsLittleEndian);

        // 32-bit BE & LE HEX 双向还原
        Assert.True(TimestampRtcConverter.TryFromHexBytes("66 1C C9 68", TimestampHexKind.UInt32SecondsBigEndian, out var fromBe, out _));
        Assert.Equal(unixSec, fromBe!.UnixSeconds);

        Assert.True(TimestampRtcConverter.TryFromHexBytes("0x68, 0xC9, 0x1C, 0x66", TimestampHexKind.UInt32SecondsLittleEndian, out var fromLe, out _));
        Assert.Equal(unixSec, fromLe!.UnixSeconds);

        // 64-bit 毫秒 BE & LE 双向还原
        Assert.True(TimestampRtcConverter.TryFromHexBytes(snap.Hex64MillisecondsBigEndian, TimestampHexKind.Int64MillisecondsBigEndian, out var fromMsBe, out _));
        Assert.Equal(snap.UnixMilliseconds, fromMsBe!.UnixMilliseconds);

        Assert.True(TimestampRtcConverter.TryFromHexBytes(snap.Hex64MillisecondsLittleEndian, TimestampHexKind.Int64MillisecondsLittleEndian, out var fromMsLe, out _));
        Assert.Equal(snap.UnixMilliseconds, fromMsLe!.UnixMilliseconds);
    }

    [Fact]
    public void Timestamp_TolerantParsers_AndOutOfUInt32Range()
    {
        Assert.True(TimestampRtcConverter.TryFromUnixSeconds("1_713_162_600", out var s1, out _));
        Assert.Equal(1713162600L, s1!.UnixSeconds);

        Assert.True(TimestampRtcConverter.TryFromUnixSeconds("0x661CC968", out var s2, out _));
        Assert.Equal(1713162600L, s2!.UnixSeconds);

        Assert.True(TimestampRtcConverter.TryFromUnixMilliseconds("1713162600789", out var s3, out _));
        Assert.Equal("2024-04-15T06:30:00.789Z", s3!.Iso8601Utc);

        Assert.True(TimestampRtcConverter.TryFromDateTimeText("2024-04-15T14:30:00+08:00", out var s4, out _));
        Assert.Equal(1713162600L, s4!.UnixSeconds);

        Assert.True(TimestampRtcConverter.TryFromDateTimeText("2024-04-15 06:30:00", out var s5, out _, assumeUtcWhenNoOffset: true));
        Assert.Equal(1713162600L, s5!.UnixSeconds);

        // 负时间戳超出 uint32 范围
        Assert.True(TimestampRtcConverter.TryFromUnixSeconds(-1L, out var neg, out _));
        Assert.False(neg!.IsUInt32SecondsInRange);
        Assert.Null(neg.Hex32SecondsBigEndian);
        Assert.Equal("FF FF FF FF FF FF FF FF", neg.Hex64SecondsBigEndian);

        // FromNow 正常返回
        var now = TimestampRtcConverter.FromNow();
        Assert.True(now.UnixSeconds > 1_700_000_000L);
    }

    [Fact]
    public void Timestamp_BcdRtc_SixAndSevenByte_AndDs1307_RoundTrip()
    {
        // 2024-02-29 23:59:58 UTC（闰年周四: ISO DOW=4, DS1307 DOW=5）
        var dto = new DateTimeOffset(2024, 2, 29, 23, 59, 58, TimeSpan.Zero);
        var snap = TimestampRtcConverter.FromDateTimeOffset(dto, useUtcForBcd: true);

        Assert.True(snap.IsBcdRtcInRange);
        Assert.Equal("24 02 29 23 59 58", snap.Bcd6Hex);
        Assert.Equal("24 02 29 04 23 59 58", snap.Bcd7Hex);
        Assert.Equal("58 59 23 05 29 02 24", snap.Bcd7Ds1307Hex);
        Assert.NotNull(snap.BcdBreakdown);
        Assert.Equal(4, snap.BcdBreakdown!.IsoDayOfWeek);
        Assert.Equal(5, snap.BcdBreakdown.Ds1307DayOfWeek);
        Assert.Equal("周四", snap.BcdBreakdown.DayOfWeekZh);

        // 6 字节反向解析
        Assert.True(TimestampRtcConverter.TryFromBcdBytes("24 02 29 23 59 58", RtcBcdLayout.SixByteYmdHms, out var r6, out var e6, assumeUtc: true));
        Assert.Null(e6);
        Assert.Equal(dto.ToUnixTimeSeconds(), r6!.UnixSeconds);

        // 7 字节 ISO/STM32 反向解析
        Assert.True(TimestampRtcConverter.TryFromBcdBytes("24 02 29 04 23 59 58", RtcBcdLayout.SevenByteYmdDowHms, out var r7, out var e7, assumeUtc: true));
        Assert.Null(e7);
        Assert.Null(r7!.WarningMessage);
        Assert.Equal(dto.ToUnixTimeSeconds(), r7.UnixSeconds);

        // 7 字节 DS1307 反向解析
        Assert.True(TimestampRtcConverter.TryFromBcdBytes("58 59 23 05 29 02 24", RtcBcdLayout.SevenByteDs1307, out var rDs, out var eDs, assumeUtc: true));
        Assert.Null(eDs);
        Assert.Null(rDs!.WarningMessage);
        Assert.Equal(dto.ToUnixTimeSeconds(), rDs.UnixSeconds);

        // 星期与日期不匹配时允许解析但给出提示 Warning
        Assert.True(TimestampRtcConverter.TryFromBcdBytes("24 02 29 01 23 59 58", RtcBcdLayout.SevenByteYmdDowHms, out var rWarn, out _, assumeUtc: true));
        Assert.NotNull(rWarn!.WarningMessage);
        Assert.Contains("不一致", rWarn.WarningMessage);
    }

    [Theory]
    [InlineData("2A 04 15 12 30 00", RtcBcdLayout.SixByteYmdHms, "BCD")]
    [InlineData("26 A1 15 12 30 00", RtcBcdLayout.SixByteYmdHms, "BCD")]
    [InlineData("26 13 15 12 30 00", RtcBcdLayout.SixByteYmdHms, "月份")]
    [InlineData("26 02 29 12 30 00", RtcBcdLayout.SixByteYmdHms, "日期")]
    [InlineData("26 04 15 24 00 00", RtcBcdLayout.SixByteYmdHms, "小时")]
    [InlineData("26 04 15 12 60 00", RtcBcdLayout.SixByteYmdHms, "分钟")]
    [InlineData("26 04 15 12 30 60", RtcBcdLayout.SixByteYmdHms, "秒数")]
    [InlineData("26 04 15 00 12 30 00", RtcBcdLayout.SevenByteYmdDowHms, "星期")]
    [InlineData("26 04 15 08 12 30 00", RtcBcdLayout.SevenByteYmdDowHms, "星期")]
    [InlineData("26 04 15 12 30", RtcBcdLayout.SixByteYmdHms, "6 字节")]
    public void Timestamp_BcdRtc_InvalidInputs_ReturnClearChineseError(string hex, RtcBcdLayout layout, string expectedKeyword)
    {
        Assert.False(TimestampRtcConverter.TryFromBcdBytes(hex, layout, out var res, out var err));
        Assert.Null(res);
        Assert.NotNull(err);
        Assert.Contains(expectedKeyword, err);
    }

    // ===================== 2. AsciiTableData =====================

    [Fact]
    public void AsciiTable_Completeness_AndKeyEntries()
    {
        Assert.Equal(128, AsciiTableData.All.Count);
        Assert.Equal(33, AsciiTableData.Controls.Count);
        Assert.Equal(95, AsciiTableData.Printables.Count);

        for (var i = 0; i < 128; i++)
        {
            var e = AsciiTableData.All[i];
            Assert.Equal((byte)i, e.Code);
            Assert.Equal(i.ToString(), e.Dec);
            Assert.Equal($"0x{i:X2}", e.Hex);
            Assert.Equal(8, e.Bin.Length);
            Assert.False(string.IsNullOrWhiteSpace(e.Symbol));
            Assert.False(string.IsNullOrWhiteSpace(e.DescriptionZh));
        }

        Assert.Equal("NUL", AsciiTableData.All[0x00].Symbol);
        Assert.Equal(@"\0", AsciiTableData.All[0x00].CEscape);
        Assert.True(AsciiTableData.All[0x00].IsControl);

        Assert.Equal("STX", AsciiTableData.All[0x02].Symbol);
        Assert.Contains("正文开始", AsciiTableData.All[0x02].DescriptionZh);

        Assert.Equal("LF", AsciiTableData.All[0x0A].Symbol);
        Assert.Equal(@"\n", AsciiTableData.All[0x0A].CEscape);

        Assert.Equal("CR", AsciiTableData.All[0x0D].Symbol);
        Assert.Equal(@"\r", AsciiTableData.All[0x0D].CEscape);
        Assert.Contains("回车", AsciiTableData.All[0x0D].DescriptionZh);

        Assert.Equal("ESC", AsciiTableData.All[0x1B].Symbol);
        Assert.Equal(@"\x1B", AsciiTableData.All[0x1B].CEscape);

        Assert.Equal("SP", AsciiTableData.All[0x20].Symbol);
        Assert.False(AsciiTableData.All[0x20].IsControl);

        Assert.Equal("A", AsciiTableData.All[0x41].Symbol);
        Assert.Equal("DEL", AsciiTableData.All[0x7F].Symbol);
        Assert.True(AsciiTableData.All[0x7F].IsControl);
    }

    [Fact]
    public void AsciiTable_Filter_SupportsAllDimensions()
    {
        Assert.Equal(128, AsciiTableData.Filter(null, AsciiFilterMode.All).Count);
        Assert.Equal(33, AsciiTableData.Filter("", AsciiFilterMode.ControlOnly).Count);
        Assert.Equal(95, AsciiTableData.Filter(null, AsciiFilterMode.PrintableOnly).Count);

        Assert.Contains(AsciiTableData.Filter("0x0D"), e => e.Code == 0x0D);
        Assert.Contains(AsciiTableData.Filter("0xD"), e => e.Code == 0x0D);
        Assert.Contains(AsciiTableData.Filter("0D"), e => e.Code == 0x0D);
        Assert.Contains(AsciiTableData.Filter(@"\r"), e => e.Code == 0x0D);
        Assert.Contains(AsciiTableData.Filter("回车"), e => e.Code == 0x0D);
        Assert.Contains(AsciiTableData.Filter("13", AsciiFilterMode.ControlOnly), e => e.Code == 0x0D);
        Assert.Contains(AsciiTableData.Filter("ESC"), e => e.Code == 0x1B);

        // 单个空格精确查找 0x20 SP
        var spMatches = AsciiTableData.Filter(" ", AsciiFilterMode.PrintableOnly);
        Assert.Single(spMatches);
        Assert.Equal(0x20, spMatches[0].Code);
        Assert.Empty(AsciiTableData.Filter(" ", AsciiFilterMode.ControlOnly));
    }

    // ===================== 3. ModbusHelper =====================

    [Fact]
    public void Modbus_Rtu_KnownVector_BuildAndDecode()
    {
        // 标准已知帧: 01 03 00 00 00 0A C5 CD
        var build = ModbusHelper.BuildRead(ModbusTransport.Rtu, 1, ModbusFunctionCode.ReadHoldingRegisters, 0x0000, 10);
        Assert.True(build.IsSuccess);
        Assert.Equal("01 03 00 00 00 0A C5 CD", build.FrameHex);
        Assert.Equal("C5 CD", build.CrcHex);
        Assert.Null(build.MbapHeaderHex);

        var decoded = ModbusHelper.DecodeFrame(build.Frame, ModbusTransport.Rtu);
        Assert.True(decoded.IsValid);
        Assert.True(decoded.CrcValid);
        Assert.Equal("C5 CD", decoded.ExpectedCrcHex);
        Assert.Equal("C5 CD", decoded.ActualCrcHex);
        Assert.Equal((byte)1, decoded.SlaveId);
        Assert.Equal((byte)0x03, decoded.FunctionCode);
        Assert.False(decoded.IsException);
        Assert.Contains("请求", decoded.DirectionHint);
    }

    [Fact]
    public void Modbus_Rtu_BadCrc_AndExceptionFrame()
    {
        // CRC 篡改: 末字节 CD -> CE
        var bad = ModbusHelper.DecodeFrameHex("01 03 00 00 00 0A C5 CE", ModbusTransport.Rtu);
        Assert.False(bad.IsValid);
        Assert.False(bad.CrcValid);
        Assert.Equal("C5 CD", bad.ExpectedCrcHex);
        Assert.Equal("C5 CE", bad.ActualCrcHex);
        Assert.NotNull(bad.ErrorMessage);
        Assert.Contains("CRC-16", bad.ErrorMessage);

        // 合法异常响应帧: Slave=1, FC=0x83 (0x03|0x80), Ex=0x02 (非法数据地址), CRC=C0 F1
        var ex = ModbusHelper.DecodeFrameHex("01 83 02 C0 F1", ModbusTransport.Rtu);
        Assert.True(ex.IsValid);
        Assert.True(ex.CrcValid);
        Assert.True(ex.IsException);
        Assert.Equal((byte)0x03, ex.FunctionCode);
        Assert.Equal((byte)0x02, ex.ExceptionCode);
        Assert.NotNull(ex.ExceptionNameZh);
        Assert.Contains("非法数据地址", ex.ExceptionNameZh);

        // 校验全部标准异常码 0x01..0x0B 均有中文说明
        for (byte code = 0x01; code <= 0x0B; code++)
        {
            var desc = ModbusHelper.GetExceptionNameZh(code);
            Assert.False(desc.StartsWith("未知异常码"));
        }
    }

    [Fact]
    public void Modbus_AllFunctionCodes_RtuAndTcp_RoundTrip()
    {
        // 0x01 / 0x02 / 0x04
        foreach (var fc in new[] { ModbusFunctionCode.ReadCoils, ModbusFunctionCode.ReadDiscreteInputs, ModbusFunctionCode.ReadInputRegisters })
        {
            var rtu = ModbusHelper.BuildRead(ModbusTransport.Rtu, 2, fc, 0x0010, 8);
            Assert.True(rtu.IsSuccess);
            var decRtu = ModbusHelper.DecodeFrame(rtu.Frame, ModbusTransport.Rtu);
            Assert.True(decRtu.IsValid);
            Assert.Equal((byte)fc, decRtu.FunctionCode);

            var tcp = ModbusHelper.BuildRead(ModbusTransport.Tcp, 2, fc, 0x0010, 8, transactionId: 0x1234);
            Assert.True(tcp.IsSuccess);
            Assert.Equal("12 34 00 00 00 06 02", tcp.MbapHeaderHex);
            var decTcp = ModbusHelper.DecodeFrame(tcp.Frame, ModbusTransport.Tcp);
            Assert.True(decTcp.IsValid);
            Assert.Null(decTcp.CrcValid);
        }

        // 0x05 Write Single Coil ON / OFF
        var w5On = ModbusHelper.BuildWriteSingleCoil(ModbusTransport.Rtu, 1, 0x0005, true);
        Assert.True(w5On.IsSuccess);
        Assert.StartsWith("01 05 00 05 FF 00", w5On.FrameHex);
        Assert.True(ModbusHelper.DecodeFrame(w5On.Frame, ModbusTransport.Rtu).IsValid);

        var w5Off = ModbusHelper.BuildWriteSingleCoil(ModbusTransport.Tcp, 1, 0x0005, false, transactionId: 7);
        Assert.True(w5Off.IsSuccess);
        Assert.Equal("00 07 00 00 00 06 01 05 00 05 00 00", w5Off.FrameHex);
        Assert.True(ModbusHelper.DecodeFrame(w5Off.Frame, ModbusTransport.Tcp).IsValid);

        // 0x06 Write Single Register
        var w6 = ModbusHelper.BuildWriteSingleRegister(ModbusTransport.Rtu, 1, 0x0100, 0x1234);
        Assert.True(w6.IsSuccess);
        Assert.True(ModbusHelper.DecodeFrame(w6.Frame, ModbusTransport.Rtu).IsValid);

        // 0x0F Write Multiple Coils (10 个线圈，跨 2 字节，LSB 在前: [1,0,1,1,0,1,0,0 | 1,1] => 0x2D, 0x03)
        bool[] coils = [true, false, true, true, false, true, false, false, true, true];
        var w15 = ModbusHelper.BuildWriteMultipleCoils(ModbusTransport.Rtu, 1, 0x0013, coils);
        Assert.True(w15.IsSuccess);
        Assert.StartsWith("01 0F 00 13 00 0A 02 2D 03", w15.FrameHex);
        var dec15 = ModbusHelper.DecodeFrame(w15.Frame, ModbusTransport.Rtu);
        Assert.True(dec15.IsValid);
        Assert.Contains("请求", dec15.DirectionHint);

        // 0x10 Write Multiple Registers
        ushort[] regs = [0x000A, 0x0102];
        var w16 = ModbusHelper.BuildWriteMultipleRegisters(ModbusTransport.Tcp, 1, 0x0001, regs, transactionId: 0x0002);
        Assert.True(w16.IsSuccess);
        Assert.Equal("00 02 00 00 00 0B 01 10 00 01 00 02 04 00 0A 01 02", w16.FrameHex);
        var dec16 = ModbusHelper.DecodeFrame(w16.Frame, ModbusTransport.Tcp);
        Assert.True(dec16.IsValid);
        Assert.Contains("请求", dec16.DirectionHint);

        // FC 0x03 响应帧解码（2 个寄存器: 0x000A=10, 0xFFFE=-2）
        var respTcp = ModbusHelper.DecodeFrameHex("00 01 00 00 00 07 01 03 04 00 0A FF FE", ModbusTransport.Tcp);
        Assert.True(respTcp.IsValid);
        Assert.Contains("响应", respTcp.DirectionHint);
        Assert.Contains(respTcp.Fields, f => f.ValueDescription.Contains("-2"));
    }

    [Fact]
    public void Modbus_Validation_AndValueParsers()
    {
        // 非法范围拦截
        Assert.False(ModbusHelper.BuildRead(ModbusTransport.Rtu, 248, ModbusFunctionCode.ReadHoldingRegisters, 0, 1).IsSuccess);
        Assert.False(ModbusHelper.BuildRead(ModbusTransport.Rtu, 1, ModbusFunctionCode.ReadHoldingRegisters, 0, 126).IsSuccess);
        Assert.False(ModbusHelper.BuildRead(ModbusTransport.Rtu, 1, ModbusFunctionCode.ReadCoils, 0, 2001).IsSuccess);
        Assert.False(ModbusHelper.BuildWriteMultipleRegisters(ModbusTransport.Rtu, 1, 0, Array.Empty<ushort>()).IsSuccess);

        // TCP MBAP 长度错误检测
        var badTcp = ModbusHelper.DecodeFrameHex("00 01 00 00 00 09 01 03 00 00 00 0A", ModbusTransport.Tcp);
        Assert.False(badTcp.IsValid);
        Assert.NotNull(badTcp.ErrorMessage);
        Assert.Contains("MBAP 长度", badTcp.ErrorMessage);

        // 宽容数值解析
        Assert.True(ModbusHelper.TryParseRegisterValues("100, 0x00FF 65535", out var parsedRegs, out _));
        Assert.Equal(new ushort[] { 100, 255, 65535 }, parsedRegs);

        Assert.True(ModbusHelper.TryParseCoilValues("10110", out var bitsCompact, out _));
        Assert.Equal(new[] { true, false, true, true, false }, bitsCompact);

        Assert.True(ModbusHelper.TryParseCoilValues("on, 0, true, OFF", out var bitsTokens, out _));
        Assert.Equal(new[] { true, false, true, false }, bitsTokens);
    }

    // ===================== 4. UartTimingCalculator =====================

    [Fact]
    public void UartTiming_115200_8N1_AppliesHighBaudModbusFixedRule()
    {
        var spec = new UartFrameSpec(115200, 8, UartParityMode.None, 1, 16);
        var r = UartTimingCalculator.CalculateTiming(spec);

        Assert.Equal(10.0, r.BitsPerByte, precision: 6);
        Assert.Equal(1_000_000.0 / 115200.0, r.BitDurationUs, precision: 6);
        Assert.Equal(10_000_000.0 / 115200.0, r.ByteDurationUs, precision: 6);
        Assert.Equal(16 * r.ByteDurationUs / 1000.0, r.FrameDurationMs, precision: 6);
        Assert.Equal(11520.0, r.MaxBytesPerSecond, precision: 6);
        Assert.Equal(92160.0, r.MaxEffectivePayloadBps, precision: 6);

        // >19200 bps 按 Modbus 规范固定 T1.5=750 µs, T3.5=1750 µs，同时保留理论值
        Assert.True(r.UsesFixedHighBaudModbusTiming);
        Assert.Equal(750.0, r.RecommendedModbusT15Us, precision: 6);
        Assert.Equal(1750.0, r.RecommendedModbusT35Us, precision: 6);
        Assert.Equal(1.5 * r.ByteDurationUs, r.TheoreticalT15Us, precision: 6);
        Assert.Equal(3.5 * r.ByteDurationUs, r.TheoreticalT35Us, precision: 6);
        Assert.True(r.SuggestedRxTimeoutMs >= 5);
    }

    [Fact]
    public void UartTiming_9600_8E1_UsesTheoreticalT15AndT35()
    {
        var spec = new UartFrameSpec(9600, 8, UartParityMode.Even, 1, 8);
        var r = UartTimingCalculator.CalculateTiming(spec);

        Assert.Equal(11.0, r.BitsPerByte, precision: 6);
        Assert.False(r.UsesFixedHighBaudModbusTiming);
        Assert.Equal(r.TheoreticalT15Us, r.RecommendedModbusT15Us, precision: 6);
        Assert.Equal(r.TheoreticalT35Us, r.RecommendedModbusT35Us, precision: 6);
        Assert.InRange(r.RecommendedModbusT35Us, 4010.0, 4011.0);
    }

    [Fact]
    public void UartTiming_McuBaud_72MHz_And_16MHz_115200()
    {
        // STM32F1 经典 72 MHz APB2 / 115200 bps / 16x 过采样
        var stm32 = UartTimingCalculator.EvaluateMcuBaud(72_000_000, 115200, 16);
        Assert.Equal(39.0625, stm32.IdealDivider, precision: 6);
        Assert.Equal(39, stm32.IntegerDivider);
        Assert.Equal(72_000_000.0 / (16.0 * 39.0), stm32.ActualBaudRate, precision: 4);
        Assert.InRange(stm32.ErrorPercent, 0.15, 0.17);
        Assert.True(stm32.IsSafe);
        Assert.Equal(39, stm32.BrR_Mantissa);
        Assert.Equal(1, stm32.BrR_Fraction);
        Assert.Equal("0x0271", stm32.BrrRegisterHex);

        // 16 MHz / 115200 bps / 16x（经典超标 -3.55%）
        var avr16 = UartTimingCalculator.EvaluateMcuBaud(16_000_000, 115200, 16);
        Assert.Equal(9, avr16.IntegerDivider);
        Assert.InRange(avr16.ErrorPercent, -3.60, -3.50);
        Assert.False(avr16.IsSafe);

        // 非法过采样拒绝
        Assert.False(UartTimingCalculator.TryEvaluateMcuBaud(72_000_000, 115200, 12, out _, out var err));
        Assert.NotNull(err);
    }

    // ===================== 5. HardwareNetworkConverter =====================

    [Theory]
    [InlineData(255, 0, 0, 0xF800, "F8 00", "00 F8", "#FF0000")]
    [InlineData(0, 255, 0, 0x07E0, "07 E0", "E0 07", "#00FF00")]
    [InlineData(0, 0, 255, 0x001F, "00 1F", "1F 00", "#0000FF")]
    [InlineData(255, 255, 255, 0xFFFF, "FF FF", "FF FF", "#FFFFFF")]
    [InlineData(0, 0, 0, 0x0000, "00 00", "00 00", "#000000")]
    public void Rgb565_PrimaryColors_ExactValues(byte r, byte g, byte b, ushort expected565, string beHex, string leHex, string expectedHex888)
    {
        Assert.Equal(expected565, HardwareNetworkConverter.Rgb888ToRgb565(r, g, b));
        Assert.Equal((r, g, b), HardwareNetworkConverter.Rgb565ToRgb888(expected565));

        var res = HardwareNetworkConverter.FromRgb888(r, g, b);
        Assert.Equal(expected565, res.Value565);
        Assert.Equal($"0x{expected565:X4}", res.Hex565);
        Assert.Equal(beHex, res.BigEndianBytesHex);
        Assert.Equal(leHex, res.LittleEndianBytesHex);
        Assert.Equal($"RGB565({r}, {g}, {b})", res.CMacro);
        Assert.Equal(expectedHex888, res.ExpandedRgb888Hex);
        Assert.False(res.HasQuantizationLoss);
    }

    [Fact]
    public void Rgb565_ArbitraryColor_Parsers_AndQuantizationLoss()
    {
        Assert.True(HardwareNetworkConverter.TryParseRgb888("#123456", out var c1, out _));
        Assert.Equal((ushort)0x11AA, c1!.Value565);
        Assert.True(c1.HasQuantizationLoss);

        Assert.True(HardwareNetworkConverter.TryParseRgb888("18, 52, 86", out var c2, out _));
        Assert.Equal(c1.Value565, c2!.Value565);

        Assert.True(HardwareNetworkConverter.TryParseRgb565("0x11AA", out var c3, out _));
        Assert.Equal((ushort)0x11AA, c3!.Value565);
        Assert.False(c3.HasQuantizationLoss);

        // 小端字节解析 AA 11 -> 0x11AA
        Assert.True(HardwareNetworkConverter.TryParseRgb565("AA 11", out var c4, out _, littleEndianBytes: true));
        Assert.Equal((ushort)0x11AA, c4!.Value565);

        // 自动识别
        Assert.True(HardwareNetworkConverter.TryParseColorAuto("F8 00", out var c5, out _));
        Assert.Equal((ushort)0xF800, c5!.Value565);
    }

    [Fact]
    public void Adc_12Bit_3V3_AndVoltageDivider()
    {
        // 无分压：12-bit 3.3V 满量程 4095
        var full = HardwareNetworkConverter.AdcFromRaw(12, 3.3, 4095);
        Assert.Equal(4095UL, full.MaxCode);
        Assert.Equal("0xFFF", full.RawHex);
        Assert.Equal(3.3, full.PinVoltageV, precision: 6);
        Assert.Equal(3300.0 / 4095.0, full.LsbMv, precision: 6);
        Assert.False(full.HasDivider);
        Assert.Null(full.InputVoltageV);

        // 启用分压：R1=10kΩ, R2=10kΩ (分压比 0.5)，输入 5.0V -> Vpin=2.5V
        var div = HardwareNetworkConverter.AdcFromInputVoltage(12, 3.3, 5.0, 10_000, 10_000);
        Assert.True(div.HasDivider);
        Assert.Equal(0.5, div.DividerRatio!.Value, precision: 6);
        Assert.Equal(2.5, div.PinVoltageV, precision: 6);
        Assert.Equal(5.0, div.InputVoltageV!.Value, precision: 6);
        Assert.Equal(6.6, div.MaxInputVoltageV!.Value, precision: 6);
        Assert.Equal(0.25, div.DividerCurrentMa!.Value, precision: 6);
        Assert.Equal(250.0, div.DividerCurrentUa!.Value, precision: 4);
        Assert.Equal(3102UL, div.RawCode); // round(2.5/3.3*4095) = round(3102.27) = 3102

        // 从 Pin 电压反推
        var fromPin = HardwareNetworkConverter.AdcFromPinVoltage(12, 3.3, 1.65, 10_000, 10_000);
        Assert.Equal(3.3, fromPin.InputVoltageV!.Value, precision: 6);
        Assert.Equal(2048UL, fromPin.RawCode);

        // 越界与除零校验
        Assert.False(HardwareNetworkConverter.TryAdcFromRaw(12, 3.3, 4096, null, null, out _, out _));
        Assert.False(HardwareNetworkConverter.TryAdcFromRaw(12, 3.3, 100, 0, 10_000, out _, out _));
        Assert.False(HardwareNetworkConverter.TryAdcFromPinVoltage(12, 3.3, 3.5, null, null, out _, out _));
        Assert.False(HardwareNetworkConverter.TryAdcFromInputVoltage(12, 3.3, 7.0, 10_000, 10_000, out _, out _));
    }

    [Fact]
    public void Ipv4_Cidr_24_31_32_0_AndReverseParsers()
    {
        // /24 常规子网
        var r24 = HardwareNetworkConverter.AnalyzeIpv4("192.168.1.100", 24);
        Assert.Equal("C0 A8 01 64", r24.BigEndianHex);
        Assert.Equal("64 01 A8 C0", r24.LittleEndianHex);
        Assert.Equal(0xC0A80164u, r24.UInt32BigEndian);
        Assert.Equal("0xC0A80164", r24.UInt32BigEndianHex);
        Assert.Equal(0x6401A8C0u, r24.UInt32LittleEndian);
        Assert.Equal("0x6401A8C0", r24.UInt32LittleEndianHex);
        Assert.Equal("255.255.255.0", r24.SubnetMask);
        Assert.Equal("0.0.0.255", r24.WildcardMask);
        Assert.Equal("192.168.1.0", r24.NetworkAddress);
        Assert.Equal("192.168.1.255", r24.BroadcastAddress);
        Assert.Equal("192.168.1.1", r24.FirstHost);
        Assert.Equal("192.168.1.254", r24.LastHost);
        Assert.Equal(254UL, r24.UsableHostCount);

        // /31 RFC 3021 点对点链路
        var r31 = HardwareNetworkConverter.AnalyzeIpv4("10.0.0.1", 31);
        Assert.Equal("255.255.255.254", r31.SubnetMask);
        Assert.Equal("10.0.0.0", r31.NetworkAddress);
        Assert.Equal("10.0.0.1", r31.BroadcastAddress);
        Assert.Equal("10.0.0.0", r31.FirstHost);
        Assert.Equal("10.0.0.1", r31.LastHost);
        Assert.Equal(2UL, r31.UsableHostCount);

        // /32 单主机路由
        var r32 = HardwareNetworkConverter.AnalyzeIpv4("10.0.0.5", 32);
        Assert.Equal("255.255.255.255", r32.SubnetMask);
        Assert.Equal("10.0.0.5", r32.FirstHost);
        Assert.Equal("10.0.0.5", r32.LastHost);
        Assert.Equal(1UL, r32.UsableHostCount);

        // /0 全地址空间（验证无 uint<<32 移位陷阱）
        var r0 = HardwareNetworkConverter.AnalyzeIpv4("192.168.1.1", 0);
        Assert.Equal("0.0.0.0", r0.SubnetMask);
        Assert.Equal("255.255.255.255", r0.WildcardMask);
        Assert.Equal("0.0.0.0", r0.NetworkAddress);
        Assert.Equal("255.255.255.255", r0.BroadcastAddress);
        Assert.Equal("0.0.0.1", r0.FirstHost);
        Assert.Equal("255.255.255.254", r0.LastHost);
        Assert.Equal(4_294_967_294UL, r0.UsableHostCount);

        // 反向解析（BE HEX、LE HEX、0x HEX、BE/LE UInt32）
        Assert.Equal("192.168.1.100", HardwareNetworkConverter.Ipv4FromHexOrUInt32("C0 A8 01 64", isLittleEndian: false).IpAddress);
        Assert.Equal("192.168.1.100", HardwareNetworkConverter.Ipv4FromHexOrUInt32("64 01 A8 C0", isLittleEndian: true).IpAddress);
        Assert.Equal("192.168.1.100", HardwareNetworkConverter.Ipv4FromHexOrUInt32("0xC0A80164", isLittleEndian: false).IpAddress);
        Assert.Equal("192.168.1.100", HardwareNetworkConverter.Ipv4FromHexOrUInt32("3232235876", isLittleEndian: false).IpAddress);
        Assert.Equal("192.168.1.100", HardwareNetworkConverter.Ipv4FromHexOrUInt32("1677830336", isLittleEndian: true).IpAddress);
    }

    [Fact]
    public void MacAddress_Formats_AndFlags()
    {
        // 单播 + 本地管理 (0x02: bit0=0 Unicast, bit1=1 Local)
        var laa = HardwareNetworkConverter.ConvertMac("const uint8_t mac[6] = { 0x02, 0x11, 0x22, 0x33, 0x44, 0x55 };");
        Assert.Equal("02:11:22:33:44:55", laa.ColonFormat);
        Assert.Equal("02-11-22-33-44-55", laa.DashFormat);
        Assert.Equal("0211.2233.4455", laa.DotFormat);
        Assert.Equal("02 11 22 33 44 55", laa.SpacedHex);
        Assert.Equal("021122334455", laa.CompactHex);
        Assert.Equal("{ 0x02, 0x11, 0x22, 0x33, 0x44, 0x55 }", laa.CArray);
        Assert.False(laa.IsMulticast);
        Assert.False(laa.IsBroadcast);
        Assert.True(laa.IsLocallyAdministered);
        Assert.Contains("单播", laa.TransmissionTypeZh);
        Assert.Contains("本地", laa.AdministrationTypeZh);

        // 组播 + 全局唯一 (0x01: bit0=1 Multicast, bit1=0 Universal)
        var mcast = HardwareNetworkConverter.ConvertMac("0100.5e00.00fb");
        Assert.Equal("01:00:5E:00:00:FB", mcast.ColonFormat);
        Assert.True(mcast.IsMulticast);
        Assert.False(mcast.IsBroadcast);
        Assert.False(mcast.IsLocallyAdministered);

        // 广播
        var bcast = HardwareNetworkConverter.ConvertMac("ff-ff-ff-ff-ff-ff");
        Assert.True(bcast.IsBroadcast);
        Assert.True(bcast.IsMulticast);
        Assert.Contains("广播", bcast.TransmissionTypeZh);

        // 长度不对报错
        Assert.False(HardwareNetworkConverter.TryConvertMac("AA:BB:CC:DD:EE", out _, out var err));
        Assert.NotNull(err);
        Assert.Contains("6 个字节", err);
    }
}
