namespace SerialTool.Core.Toolkit;

/// <summary>UART 校验位模式。</summary>
public enum UartParityMode
{
    /// <summary>无校验（0 位）。</summary>
    None = 0,

    /// <summary>奇校验（1 位）。</summary>
    Odd = 1,

    /// <summary>偶校验（1 位）。</summary>
    Even = 2,

    /// <summary>标记校验（1 位，恒 1）。</summary>
    Mark = 3,

    /// <summary>空白校验（1 位，恒 0）。</summary>
    Space = 4,
}

/// <summary>UART 串口帧传输参数规格。</summary>
public sealed record UartFrameSpec(
    double BaudRate,
    int DataBits,
    UartParityMode Parity,
    double StopBits,
    int FrameBytes);

/// <summary>UART 传输耗时、吞吐率与 Modbus T1.5 / T3.5 超时建议计算结果。</summary>
public sealed record UartTimingResult(
    double BitsPerByte,
    double BitDurationUs,
    double ByteDurationUs,
    double FrameDurationMs,
    double MaxBytesPerSecond,
    double MaxEffectivePayloadBps,
    double TheoreticalT15Us,
    double TheoreticalT35Us,
    double RecommendedModbusT15Us,
    double RecommendedModbusT35Us,
    bool UsesFixedHighBaudModbusTiming,
    int SuggestedRxTimeoutMs);

/// <summary>MCU 串口波特率分频误差评估结果。</summary>
public sealed record McuBaudResult(
    double IdealDivider,
    int IntegerDivider,
    double ActualBaudRate,
    double ErrorPercent,
    bool IsSafe,
    string RatingZh,
    int BrR_Mantissa,
    int BrR_Fraction)
{
    /// <summary>STM32 风格分数 BRR 寄存器参考值（Mantissa &lt;&lt; 4 | Fraction，供 16x 过采样参考；8x 时低 3 位有效）。</summary>
    public uint BrrRegisterValue => ((uint)BrR_Mantissa << 4) | ((uint)BrR_Fraction & 0x0Fu);

    /// <summary>STM32 风格分数 BRR 十六进制参考表示（如 <c>0x0271</c>）。</summary>
    public string BrrRegisterHex => $"0x{BrrRegisterValue:X4}";
}

/// <summary>
/// UART 帧传输耗时、吞吐上限、Modbus RTU T1.5/T3.5 规范超时与 MCU 波特率误差计算器。
/// </summary>
public static class UartTimingCalculator
{
    /// <summary>Modbus Serial Line 规范：波特率大于 19200 bps 时的固定 T1.5（750 µs）。</summary>
    public const double FixedHighBaudModbusT15Us = 750.0;

    /// <summary>Modbus Serial Line 规范：波特率大于 19200 bps 时的固定 T3.5（1750 µs）。</summary>
    public const double FixedHighBaudModbusT35Us = 1750.0;

    /// <summary>UART 波特率安全误差上限（±2.0%）。</summary>
    public const double SafeBaudErrorPercentLimit = 2.0;

    /// <summary>计算 UART 帧耗时与 Modbus T1.5/T3.5 推荐超时；参数无效时抛出 <see cref="ArgumentException"/>。</summary>
    public static UartTimingResult CalculateTiming(UartFrameSpec spec)
    {
        if (!TryCalculateTiming(spec, out var result, out var error) || result is null)
            throw new ArgumentException(error ?? "UART 参数无效", nameof(spec));

        return result;
    }

    /// <summary>非抛出式计算 UART 帧耗时与 Modbus 超时建议。</summary>
    public static bool TryCalculateTiming(UartFrameSpec spec, out UartTimingResult? result, out string? error)
    {
        result = null;
        error = null;

        if (spec is null)
        {
            error = "UART 参数不能为空";
            return false;
        }

        if (!double.IsFinite(spec.BaudRate) || spec.BaudRate <= 0 || spec.BaudRate > 100_000_000)
        {
            error = "波特率须大于 0 且不超过 100 Mbps";
            return false;
        }

        if (spec.DataBits < 5 || spec.DataBits > 8)
        {
            error = $"数据位 {spec.DataBits} 非法（仅支持 5、6、7 或 8 位）";
            return false;
        }

        if (!IsValidStopBits(spec.StopBits))
        {
            error = $"停止位 {spec.StopBits} 非法（仅支持 1、1.5 或 2 位）";
            return false;
        }

        if (spec.FrameBytes < 1 || spec.FrameBytes > 10_000_000)
        {
            error = $"帧长度 {spec.FrameBytes} 字节超出范围（允许 1 ~ 10,000,000）";
            return false;
        }

        var parityBits = spec.Parity == UartParityMode.None ? 0.0 : 1.0;
        var bitsPerByte = 1.0 + spec.DataBits + parityBits + spec.StopBits;
        var bitUs = 1_000_000.0 / spec.BaudRate;
        var byteUs = bitsPerByte * bitUs;
        var frameMs = byteUs * spec.FrameBytes / 1000.0;
        var maxBytesPerSec = spec.BaudRate / bitsPerByte;
        var maxPayloadBps = maxBytesPerSec * spec.DataBits;

        var theoreticalT15Us = 1.5 * byteUs;
        var theoreticalT35Us = 3.5 * byteUs;
        var usesFixedHighBaud = spec.BaudRate > 19200.0;
        var recommendedT15Us = usesFixedHighBaud ? FixedHighBaudModbusT15Us : theoreticalT15Us;
        var recommendedT35Us = usesFixedHighBaud ? FixedHighBaudModbusT35Us : theoreticalT35Us;

        // Windows 串口 / USB-UART 桥接存在 1~4 ms 调度抖动，建议实用分帧超时不低于 5 ms 且保留 25% 裕量
        var suggestedRxTimeoutMs = Math.Max(5, (int)Math.Ceiling(recommendedT35Us / 1000.0 * 1.25));

        result = new UartTimingResult(
            BitsPerByte: bitsPerByte,
            BitDurationUs: bitUs,
            ByteDurationUs: byteUs,
            FrameDurationMs: frameMs,
            MaxBytesPerSecond: maxBytesPerSec,
            MaxEffectivePayloadBps: maxPayloadBps,
            TheoreticalT15Us: theoreticalT15Us,
            TheoreticalT35Us: theoreticalT35Us,
            RecommendedModbusT15Us: recommendedT15Us,
            RecommendedModbusT35Us: recommendedT35Us,
            UsesFixedHighBaudModbusTiming: usesFixedHighBaud,
            SuggestedRxTimeoutMs: suggestedRxTimeoutMs);
        return true;
    }

    /// <summary>评估 MCU 外设时钟在指定过采样倍率下生成目标波特率的整分频误差与分数 BRR 参考值。</summary>
    public static McuBaudResult EvaluateMcuBaud(double peripheralClockHz, double targetBaudRate, int oversampling = 16)
    {
        if (!TryEvaluateMcuBaud(peripheralClockHz, targetBaudRate, oversampling, out var result, out var error) || result is null)
            throw new ArgumentException(error ?? "MCU 波特率评估参数无效");

        return result;
    }

    /// <summary>非抛出式评估 MCU 波特率分频误差。</summary>
    public static bool TryEvaluateMcuBaud(
        double peripheralClockHz,
        double targetBaudRate,
        int oversampling,
        out McuBaudResult? result,
        out string? error)
    {
        result = null;
        error = null;

        if (!double.IsFinite(peripheralClockHz) || peripheralClockHz <= 0)
        {
            error = "外设时钟频率须大于 0 Hz";
            return false;
        }

        if (!double.IsFinite(targetBaudRate) || targetBaudRate <= 0)
        {
            error = "目标波特率须大于 0 bps";
            return false;
        }

        if (oversampling is not (16 or 8))
        {
            error = $"过采样倍率 {oversampling} 非法（仅支持 16x 或 8x）";
            return false;
        }

        var idealDivider = peripheralClockHz / (oversampling * targetBaudRate);
        if (!double.IsFinite(idealDivider) || idealDivider > int.MaxValue / 16.0)
        {
            error = "分频系数超出计算范围，请检查外设时钟与目标波特率单位";
            return false;
        }

        var intDiv = Math.Max(1, (int)Math.Round(idealDivider, MidpointRounding.AwayFromZero));
        var actualBaud = peripheralClockHz / (oversampling * (double)intDiv);
        var errorPercent = (actualBaud - targetBaudRate) / targetBaudRate * 100.0;
        var absErr = Math.Abs(errorPercent);
        var isSafe = absErr <= SafeBaudErrorPercentLimit;

        var ratingZh = absErr switch
        {
            <= 0.5 => "极佳 (≤0.5%，高精度匹配)",
            <= 1.5 => "良好 (≤1.5%，通信稳定)",
            <= 2.0 => "安全临界 (≤2.0%，可用)",
            <= 3.5 => "误差偏大 (>2.0%，存在误码风险)",
            _ => "误差超标 (>3.5%，通信不可靠)",
        };

        // STM32 分数 BRR 计算：将理想分频乘以过采样倍率后四舍五入，自动处理小数进位
        var totalSubTicks = Math.Max(oversampling, (int)Math.Round(idealDivider * oversampling, MidpointRounding.AwayFromZero));
        var brrMantissa = totalSubTicks / oversampling;
        var brrFraction = totalSubTicks % oversampling;

        result = new McuBaudResult(
            IdealDivider: idealDivider,
            IntegerDivider: intDiv,
            ActualBaudRate: actualBaud,
            ErrorPercent: errorPercent,
            IsSafe: isSafe,
            RatingZh: ratingZh,
            BrR_Mantissa: brrMantissa,
            BrR_Fraction: brrFraction);
        return true;
    }

    private static bool IsValidStopBits(double stopBits)
        => Math.Abs(stopBits - 1.0) < 1e-9
        || Math.Abs(stopBits - 1.5) < 1e-9
        || Math.Abs(stopBits - 2.0) < 1e-9;
}
