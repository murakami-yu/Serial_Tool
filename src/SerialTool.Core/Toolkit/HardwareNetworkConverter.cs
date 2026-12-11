using System.Buffers.Binary;
using System.Globalization;
using System.Text;

namespace SerialTool.Core.Toolkit;

/// <summary>RGB565 / RGB888 颜色转换结果。</summary>
public sealed record Rgb565Result(
    byte InputR,
    byte InputG,
    byte InputB,
    string InputRgb888Hex,
    ushort Value565,
    string Hex565,
    string BigEndianBytesHex,
    string LittleEndianBytesHex,
    string CMacro,
    byte ExpandedR,
    byte ExpandedG,
    byte ExpandedB,
    string ExpandedRgb888Hex,
    bool HasQuantizationLoss);

/// <summary>ADC 原始码值、采样电压与电阻分压计算结果。</summary>
public sealed record AdcCalculationResult(
    int ResolutionBits,
    double VrefV,
    ulong MaxCode,
    double LsbMv,
    double LsbUv,
    ulong RawCode,
    string RawDec,
    string RawHex,
    double PinVoltageV,
    double PinVoltageMv,
    double FullScalePercent,
    bool HasDivider,
    double? DividerRatio,
    double? InputVoltageV,
    double? MaxInputVoltageV,
    double? DividerCurrentMa,
    double? DividerCurrentUa);

/// <summary>IPv4 与 CIDR 子网分析及字节序转换结果。</summary>
public sealed record Ipv4AnalysisResult(
    string IpAddress,
    int CidrPrefix,
    byte[] BytesBigEndian,
    string BigEndianHex,
    string LittleEndianHex,
    uint UInt32BigEndian,
    string UInt32BigEndianHex,
    uint UInt32LittleEndian,
    string UInt32LittleEndianHex,
    string SubnetMask,
    string WildcardMask,
    string NetworkAddress,
    string BroadcastAddress,
    string FirstHost,
    string LastHost,
    ulong UsableHostCount);

/// <summary>MAC 地址多格式输出与标志位解析结果。</summary>
public sealed record MacAddressResult(
    byte[] Bytes,
    string ColonFormat,
    string DashFormat,
    string DotFormat,
    string SpacedHex,
    string CompactHex,
    string CArray,
    bool IsMulticast,
    bool IsBroadcast,
    bool IsLocallyAdministered,
    string TransmissionTypeZh,
    string AdministrationTypeZh);

/// <summary>
/// 嵌入式硬件与网络实用转换器：RGB565 颜色、ADC/电阻分压、IPv4/CIDR 字节序与 MAC 地址格式化。
/// </summary>
public static class HardwareNetworkConverter
{
    // ===================== RGB565 =====================

    /// <summary>将 RGB888 (8-8-8) 量化为 RGB565 16 位无符号值。</summary>
    public static ushort Rgb888ToRgb565(byte r, byte g, byte b)
        => (ushort)(((r & 0xF8) << 8) | ((g & 0xFC) << 3) | (b >> 3));

    /// <summary>将 RGB565 16 位无符号值按高位复制法还原为 RGB888 (0..255)。</summary>
    public static (byte R, byte G, byte B) Rgb565ToRgb888(ushort rgb565)
    {
        var r5 = (rgb565 >> 11) & 0x1F;
        var g6 = (rgb565 >> 5) & 0x3F;
        var b5 = rgb565 & 0x1F;
        var r = (byte)((r5 << 3) | (r5 >> 2));
        var g = (byte)((g6 << 2) | (g6 >> 4));
        var b = (byte)((b5 << 3) | (b5 >> 2));
        return (r, g, b);
    }

    /// <summary>从 RGB888 分量生成完整 RGB565 转换结果。</summary>
    public static Rgb565Result FromRgb888(byte r, byte g, byte b)
    {
        var val565 = Rgb888ToRgb565(r, g, b);
        var (er, eg, eb) = Rgb565ToRgb888(val565);
        return BuildRgb565Result(r, g, b, val565, er, eg, eb);
    }

    /// <summary>从 RGB565 16 位值生成完整颜色结果。</summary>
    public static Rgb565Result FromRgb565(ushort rgb565)
    {
        var (er, eg, eb) = Rgb565ToRgb888(rgb565);
        return BuildRgb565Result(er, eg, eb, rgb565, er, eg, eb);
    }

    /// <summary>宽容解析 RGB888 输入（支持 <c>#RRGGBB</c>、<c>RRGGBB</c>、<c>0xRRGGBB</c> 或 <c>R, G, B</c>）。</summary>
    public static bool TryParseRgb888(string? input, out Rgb565Result? result, out string? error)
    {
        result = null;
        error = null;
        if (string.IsNullOrWhiteSpace(input))
        {
            error = "请输入 RGB888 颜色值（如 #FF8800 或 255, 136, 0）";
            return false;
        }

        var s = input.Trim();

        // 形式 1：R, G, B（逗号/分号/空格分隔三个 0..255 十进制分量）
        var parts = s.Split([',', ';', ' ', '\t', '，'], StringSplitOptions.RemoveEmptyEntries);
        if (parts.Length == 3)
        {
            if (byte.TryParse(parts[0], NumberStyles.Integer, CultureInfo.InvariantCulture, out var r)
                && byte.TryParse(parts[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out var g)
                && byte.TryParse(parts[2], NumberStyles.Integer, CultureInfo.InvariantCulture, out var b))
            {
                result = FromRgb888(r, g, b);
                return true;
            }

            error = $"RGB 分量 \"{s}\" 无效（每个通道须为 0~255 的整数）";
            return false;
        }

        // 形式 2：#RRGGBB / 0xRRGGBB / RRGGBB
        var hex = s;
        if (hex.StartsWith('#'))
            hex = hex[1..];
        else if (hex.StartsWith("0x", StringComparison.OrdinalIgnoreCase))
            hex = hex[2..];

        if (hex.Length == 6 && uint.TryParse(hex, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var rgb))
        {
            result = FromRgb888((byte)(rgb >> 16), (byte)((rgb >> 8) & 0xFF), (byte)(rgb & 0xFF));
            return true;
        }

        error = $"无法解析 RGB888 颜色 \"{s}\"（支持 #RRGGBB、RRGGBB 或 R, G, B）";
        return false;
    }

    /// <summary>宽容解析 RGB565 输入（支持 <c>0xFFFF</c>、<c>FFFF</c> 或双字节 HEX <c>FF FF</c>）。</summary>
    public static bool TryParseRgb565(string? input, out Rgb565Result? result, out string? error, bool littleEndianBytes = false)
    {
        result = null;
        error = null;
        if (string.IsNullOrWhiteSpace(input))
        {
            error = "请输入 RGB565 数值（如 0xF800 或 F8 00）";
            return false;
        }

        var s = input.Trim();
        if (s.StartsWith("0x", StringComparison.OrdinalIgnoreCase) && !s.Contains(' ') && !s.Contains(','))
        {
            if (ushort.TryParse(s.AsSpan(2), NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var u16))
            {
                result = FromRgb565(littleEndianBytes ? BinaryPrimitives.ReverseEndianness(u16) : u16);
                return true;
            }

            error = $"RGB565 十六进制值 \"{s}\" 超出 0x0000~0xFFFF 范围";
            return false;
        }

        if (!ToolkitHexParser.TryParseBytes(s, out var bytes, out var hexErr))
        {
            error = $"RGB565 解析失败：{hexErr}";
            return false;
        }

        if (bytes.Length != 2)
        {
            error = $"RGB565 须为 2 个字节（4 位十六进制），当前为 {bytes.Length} 字节";
            return false;
        }

        var val565 = littleEndianBytes
            ? BinaryPrimitives.ReadUInt16LittleEndian(bytes)
            : BinaryPrimitives.ReadUInt16BigEndian(bytes);
        result = FromRgb565(val565);
        return true;
    }

    /// <summary>自动识别 RGB888（#RRGGBB / RRGGBB / R,G,B）或 RGB565（0xXXXX / 2 字节 HEX）。</summary>
    public static bool TryParseColorAuto(string? input, out Rgb565Result? result, out string? error)
    {
        result = null;
        error = null;
        if (string.IsNullOrWhiteSpace(input))
        {
            error = "请输入颜色值（支持 #RRGGBB、R,G,B、0xXXXX 或 2 字节 HEX）";
            return false;
        }

        var s = input.Trim();
        if (s.StartsWith('#') || s.Split([',', ';', ' ', '\t', '，'], StringSplitOptions.RemoveEmptyEntries).Length == 3)
            return TryParseRgb888(s, out result, out error);

        if (TryParseRgb565(s, out result, out _))
            return true;

        if (TryParseRgb888(s, out result, out _))
            return true;

        error = $"无法识别颜色输入 \"{s}\"（支持 #RRGGBB、R,G,B、0xXXXX 或 2 字节 HEX）";
        return false;
    }

    private static Rgb565Result BuildRgb565Result(byte inR, byte inG, byte inB, ushort val565, byte exR, byte exG, byte exB)
    {
        var hi = (byte)(val565 >> 8);
        var lo = (byte)(val565 & 0xFF);
        return new Rgb565Result(
            InputR: inR,
            InputG: inG,
            InputB: inB,
            InputRgb888Hex: $"#{inR:X2}{inG:X2}{inB:X2}",
            Value565: val565,
            Hex565: $"0x{val565:X4}",
            BigEndianBytesHex: $"{hi:X2} {lo:X2}",
            LittleEndianBytesHex: $"{lo:X2} {hi:X2}",
            CMacro: $"RGB565({inR}, {inG}, {inB})",
            ExpandedR: exR,
            ExpandedG: exG,
            ExpandedB: exB,
            ExpandedRgb888Hex: $"#{exR:X2}{exG:X2}{exB:X2}",
            HasQuantizationLoss: inR != exR || inG != exG || inB != exB);
    }

    // ===================== ADC & 分压 =====================

    /// <summary>根据 ADC 原始码值计算采样电压及可选电阻分压参数（单位：电阻为 Ω，电压为 V）。</summary>
    public static AdcCalculationResult AdcFromRaw(int resolutionBits, double vrefV, ulong rawCode, double? r1Ohm = null, double? r2Ohm = null)
    {
        if (!TryAdcFromRaw(resolutionBits, vrefV, rawCode, r1Ohm, r2Ohm, out var result, out var error) || result is null)
            throw new ArgumentException(error ?? "ADC 参数无效");
        return result;
    }

    /// <summary>非抛出式：根据 ADC 原始码值计算采样电压及可选电阻分压参数（电阻单位 Ω）。</summary>
    public static bool TryAdcFromRaw(
        int resolutionBits,
        double vrefV,
        ulong rawCode,
        double? r1Ohm,
        double? r2Ohm,
        out AdcCalculationResult? result,
        out string? error)
    {
        result = null;
        if (!ValidateAdcCommon(resolutionBits, vrefV, r1Ohm, r2Ohm, out var maxCode, out var hasDivider, out var dividerRatio, out error))
            return false;

        if (rawCode > maxCode)
        {
            error = $"ADC 原始码值 {rawCode} 超过 {resolutionBits} 位满量程最大值 {maxCode}";
            return false;
        }

        var pinV = rawCode * vrefV / maxCode;
        result = BuildAdcResult(resolutionBits, vrefV, maxCode, rawCode, pinV, hasDivider, dividerRatio, r1Ohm, r2Ohm);
        return true;
    }

    /// <summary>根据采样引脚电压计算 ADC 码值及可选分压输入电压（电阻单位 Ω）。</summary>
    public static AdcCalculationResult AdcFromPinVoltage(int resolutionBits, double vrefV, double pinVoltageV, double? r1Ohm = null, double? r2Ohm = null)
    {
        if (!TryAdcFromPinVoltage(resolutionBits, vrefV, pinVoltageV, r1Ohm, r2Ohm, out var result, out var error) || result is null)
            throw new ArgumentException(error ?? "ADC 电压参数无效");
        return result;
    }

    /// <summary>非抛出式：根据采样引脚电压计算 ADC 码值及可选分压输入电压（电阻单位 Ω）。</summary>
    public static bool TryAdcFromPinVoltage(
        int resolutionBits,
        double vrefV,
        double pinVoltageV,
        double? r1Ohm,
        double? r2Ohm,
        out AdcCalculationResult? result,
        out string? error)
    {
        result = null;
        if (!ValidateAdcCommon(resolutionBits, vrefV, r1Ohm, r2Ohm, out var maxCode, out var hasDivider, out var dividerRatio, out error))
            return false;

        if (!double.IsFinite(pinVoltageV) || pinVoltageV < 0)
        {
            error = "采样引脚电压不能为负数或非有效数值";
            return false;
        }

        if (pinVoltageV > vrefV * (1.0 + 1e-9))
        {
            error = $"采样引脚电压 {pinVoltageV:G6} V 超过参考电压 Vref（{vrefV:G6} V）";
            return false;
        }

        var clampedPinV = Math.Min(pinVoltageV, vrefV);
        var raw = (ulong)Math.Round(clampedPinV / vrefV * maxCode, MidpointRounding.AwayFromZero);
        if (raw > maxCode) raw = maxCode;

        result = BuildAdcResult(resolutionBits, vrefV, maxCode, raw, clampedPinV, hasDivider, dividerRatio, r1Ohm, r2Ohm);
        return true;
    }

    /// <summary>根据分压前实际输入电压 Vin 计算引脚电压与 ADC 码值（要求 R1 > 0 且 R2 > 0，单位 Ω）。</summary>
    public static AdcCalculationResult AdcFromInputVoltage(int resolutionBits, double vrefV, double inputVoltageV, double r1Ohm, double r2Ohm)
    {
        if (!TryAdcFromInputVoltage(resolutionBits, vrefV, inputVoltageV, r1Ohm, r2Ohm, out var result, out var error) || result is null)
            throw new ArgumentException(error ?? "ADC 分压输入参数无效");
        return result;
    }

    /// <summary>非抛出式：根据分压前实际输入电压 Vin 计算引脚电压与 ADC 码值（电阻单位 Ω）。</summary>
    public static bool TryAdcFromInputVoltage(
        int resolutionBits,
        double vrefV,
        double inputVoltageV,
        double r1Ohm,
        double r2Ohm,
        out AdcCalculationResult? result,
        out string? error)
    {
        result = null;
        if (!ValidateAdcCommon(resolutionBits, vrefV, r1Ohm, r2Ohm, out var maxCode, out var hasDivider, out var dividerRatio, out error))
            return false;

        if (!hasDivider || !dividerRatio.HasValue)
        {
            error = "按输入电压反推须先启用分压并填写大于 0 的 R1 与 R2";
            return false;
        }

        if (!double.IsFinite(inputVoltageV) || inputVoltageV < 0)
        {
            error = "实际输入电压 Vin 不能为负数或非有效数值";
            return false;
        }

        var ratio = dividerRatio.Value;
        var pinV = inputVoltageV * ratio;
        var maxVin = vrefV / ratio;
        if (pinV > vrefV * (1.0 + 1e-9))
        {
            error = $"分压后引脚电压 {pinV:F4} V 超过参考电压 Vref（{vrefV:G6} V），当前分压最大允许输入 {maxVin:F4} V";
            return false;
        }

        var clampedPinV = Math.Min(pinV, vrefV);
        var raw = (ulong)Math.Round(clampedPinV / vrefV * maxCode, MidpointRounding.AwayFromZero);
        if (raw > maxCode) raw = maxCode;

        result = BuildAdcResult(resolutionBits, vrefV, maxCode, raw, clampedPinV, true, ratio, r1Ohm, r2Ohm, explicitInputVoltageV: inputVoltageV);
        return true;
    }

    private static bool ValidateAdcCommon(
        int resolutionBits,
        double vrefV,
        double? r1Ohm,
        double? r2Ohm,
        out ulong maxCode,
        out bool hasDivider,
        out double? dividerRatio,
        out string? error)
    {
        maxCode = 0;
        hasDivider = false;
        dividerRatio = null;
        error = null;

        if (resolutionBits < 8 || resolutionBits > 24)
        {
            error = $"ADC 分辨率 {resolutionBits} 位超出范围（仅支持 8~24 位）";
            return false;
        }

        if (!double.IsFinite(vrefV) || vrefV <= 0)
        {
            error = "参考电压 Vref 须大于 0 V";
            return false;
        }

        maxCode = (1UL << resolutionBits) - 1UL;

        if (r1Ohm.HasValue || r2Ohm.HasValue)
        {
            if (!r1Ohm.HasValue || !r2Ohm.HasValue
                || !double.IsFinite(r1Ohm.Value) || !double.IsFinite(r2Ohm.Value)
                || r1Ohm.Value <= 0 || r2Ohm.Value <= 0)
            {
                error = "分压电阻 R1（上拉）与 R2（下拉）均须大于 0 Ω";
                return false;
            }

            var sum = r1Ohm.Value + r2Ohm.Value;
            if (!double.IsFinite(sum) || sum <= 0)
            {
                error = "分压电阻阻值之和溢出，请检查输入";
                return false;
            }

            hasDivider = true;
            dividerRatio = r2Ohm.Value / sum;
        }

        return true;
    }

    private static AdcCalculationResult BuildAdcResult(
        int resolutionBits,
        double vrefV,
        ulong maxCode,
        ulong rawCode,
        double pinVoltageV,
        bool hasDivider,
        double? dividerRatio,
        double? r1Ohm,
        double? r2Ohm,
        double? explicitInputVoltageV = null)
    {
        var lsbV = vrefV / maxCode;
        var hexDigits = (resolutionBits + 3) / 4;
        var rawHex = "0x" + rawCode.ToString($"X{hexDigits}", CultureInfo.InvariantCulture);

        double? inputVoltageV = null;
        double? maxInputVoltageV = null;
        double? currentMa = null;
        double? currentUa = null;

        if (hasDivider && dividerRatio.HasValue && r1Ohm.HasValue && r2Ohm.HasValue)
        {
            var ratio = dividerRatio.Value;
            var vin = explicitInputVoltageV ?? (pinVoltageV / ratio);
            var totalR = r1Ohm.Value + r2Ohm.Value;
            inputVoltageV = vin;
            maxInputVoltageV = vrefV / ratio;
            currentMa = vin / totalR * 1000.0;
            currentUa = vin / totalR * 1_000_000.0;
        }

        return new AdcCalculationResult(
            ResolutionBits: resolutionBits,
            VrefV: vrefV,
            MaxCode: maxCode,
            LsbMv: lsbV * 1000.0,
            LsbUv: lsbV * 1_000_000.0,
            RawCode: rawCode,
            RawDec: rawCode.ToString(CultureInfo.InvariantCulture),
            RawHex: rawHex,
            PinVoltageV: pinVoltageV,
            PinVoltageMv: pinVoltageV * 1000.0,
            FullScalePercent: (double)rawCode / maxCode * 100.0,
            HasDivider: hasDivider,
            DividerRatio: dividerRatio,
            InputVoltageV: inputVoltageV,
            MaxInputVoltageV: maxInputVoltageV,
            DividerCurrentMa: currentMa,
            DividerCurrentUa: currentUa);
    }

    // ===================== IPv4 / CIDR =====================

    /// <summary>分析 IPv4 地址、CIDR 子网与网络序/主机序字节表示；无效输入抛出 <see cref="ArgumentException"/>。</summary>
    public static Ipv4AnalysisResult AnalyzeIpv4(string ipText, int cidrPrefix = 24)
    {
        if (!TryAnalyzeIpv4(ipText, cidrPrefix, out var result, out var error) || result is null)
            throw new ArgumentException(error ?? "IPv4 参数无效");
        return result;
    }

    /// <summary>非抛出式分析 IPv4 地址与 CIDR 子网（支持 0..32，兼容 /0、/31 RFC 3021 与 /32 单主机）。</summary>
    public static bool TryAnalyzeIpv4(string? ipText, int cidrPrefix, out Ipv4AnalysisResult? result, out string? error)
    {
        result = null;
        error = null;

        if (cidrPrefix < 0 || cidrPrefix > 32)
        {
            error = $"CIDR 前缀长度 /{cidrPrefix} 超出合法范围（0~32）";
            return false;
        }

        if (!TryParseStrictIpv4(ipText, out var ipU32Be, out error))
            return false;

        result = BuildIpv4Result(ipU32Be, cidrPrefix);
        return true;
    }

    /// <summary>从 4 字节 HEX（大端或小端）或 32 位整数反向还原 IPv4 地址及子网分析。</summary>
    public static Ipv4AnalysisResult Ipv4FromHexOrUInt32(string input, bool isLittleEndian = false, int cidrPrefix = 24)
    {
        if (!TryIpv4FromHexOrUInt32(input, isLittleEndian, out var result, out var error, cidrPrefix) || result is null)
            throw new ArgumentException(error ?? "IPv4 HEX/数值无效");
        return result;
    }

    /// <summary>非抛出式：从 4 字节 HEX（如 <c>C0 A8 01 64</c> / <c>0xC0A80164</c>）或 32 位十进制整数还原 IPv4。</summary>
    public static bool TryIpv4FromHexOrUInt32(
        string? input,
        bool isLittleEndian,
        out Ipv4AnalysisResult? result,
        out string? error,
        int cidrPrefix = 24)
    {
        result = null;
        error = null;

        if (cidrPrefix < 0 || cidrPrefix > 32)
        {
            error = $"CIDR 前缀长度 /{cidrPrefix} 超出合法范围（0~32）";
            return false;
        }

        if (string.IsNullOrWhiteSpace(input))
        {
            error = "请输入 4 字节 HEX（如 C0 A8 01 64）或 32 位无符号整数";
            return false;
        }

        var s = input.Trim();
        uint rawVal;

        var hasHexPrefix = s.StartsWith("0x", StringComparison.OrdinalIgnoreCase);
        var hasSeparators = s.IndexOfAny([' ', ',', ':', '-', '\t', '{', '}']) >= 0;
        var hasHexAlpha = HasAsciiHexAlpha(s);

        if (hasHexPrefix && !hasSeparators)
        {
            if (!uint.TryParse(s.AsSpan(2), NumberStyles.HexNumber, CultureInfo.InvariantCulture, out rawVal))
            {
                error = $"十六进制值 \"{s}\" 无效或超出 32 位无符号范围（0x00000000~0xFFFFFFFF）";
                return false;
            }
        }
        else if (hasSeparators || hasHexAlpha || (s.Length == 8 && s[0] == '0'))
        {
            if (!ToolkitHexParser.TryParseBytes(s, out var bytes, out var hexErr))
            {
                error = $"IPv4 HEX 解析失败：{hexErr}";
                return false;
            }

            if (bytes.Length != 4)
            {
                error = $"IPv4 字节流须为 4 字节，当前为 {bytes.Length} 字节";
                return false;
            }

            rawVal = BinaryPrimitives.ReadUInt32BigEndian(bytes);
        }
        else
        {
            if (!uint.TryParse(s, NumberStyles.Integer, CultureInfo.InvariantCulture, out rawVal))
            {
                error = $"数值 \"{s}\" 无效或超出 32 位无符号范围（0~4294967295）";
                return false;
            }
        }

        var ipBe = isLittleEndian ? BinaryPrimitives.ReverseEndianness(rawVal) : rawVal;
        result = BuildIpv4Result(ipBe, cidrPrefix);
        return true;
    }

    private static Ipv4AnalysisResult BuildIpv4Result(uint ipBe, int cidrPrefix)
    {
        var ipLe = BinaryPrimitives.ReverseEndianness(ipBe);
        var bytesBe = new byte[4];
        BinaryPrimitives.WriteUInt32BigEndian(bytesBe, ipBe);

        Span<byte> bytesLe = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(bytesLe, ipBe);

        // 注意：C# 对 uint 左移 32 位会取模为 0，须单独处理 cidrPrefix == 0
        var mask = cidrPrefix == 0 ? 0u : 0xFFFF_FFFFu << (32 - cidrPrefix);
        var wildcard = ~mask;
        var network = ipBe & mask;
        var broadcast = network | wildcard;

        uint firstHost;
        uint lastHost;
        ulong usableHosts;

        if (cidrPrefix == 32)
        {
            firstHost = ipBe;
            lastHost = ipBe;
            usableHosts = 1UL;
        }
        else if (cidrPrefix == 31)
        {
            // RFC 3021 点对点链路：两个地址均可作为主机使用
            firstHost = network;
            lastHost = broadcast;
            usableHosts = 2UL;
        }
        else
        {
            firstHost = network + 1u;
            lastHost = broadcast - 1u;
            usableHosts = (1UL << (32 - cidrPrefix)) - 2UL;
        }

        return new Ipv4AnalysisResult(
            IpAddress: FormatIpv4(ipBe),
            CidrPrefix: cidrPrefix,
            BytesBigEndian: bytesBe,
            BigEndianHex: Hex.Encode(bytesBe),
            LittleEndianHex: Hex.Encode(bytesLe),
            UInt32BigEndian: ipBe,
            UInt32BigEndianHex: $"0x{ipBe:X8}",
            UInt32LittleEndian: ipLe,
            UInt32LittleEndianHex: $"0x{ipLe:X8}",
            SubnetMask: FormatIpv4(mask),
            WildcardMask: FormatIpv4(wildcard),
            NetworkAddress: FormatIpv4(network),
            BroadcastAddress: FormatIpv4(broadcast),
            FirstHost: FormatIpv4(firstHost),
            LastHost: FormatIpv4(lastHost),
            UsableHostCount: usableHosts);
    }

    private static bool TryParseStrictIpv4(string? ipText, out uint ipBe, out string? error)
    {
        ipBe = 0;
        error = null;
        if (string.IsNullOrWhiteSpace(ipText))
        {
            error = "请输入 IPv4 地址（如 192.168.1.100）";
            return false;
        }

        var parts = ipText.Trim().Split('.');
        if (parts.Length != 4)
        {
            error = $"IPv4 地址 \"{ipText.Trim()}\" 格式错误（须为 4 段点分十进制，如 192.168.1.100）";
            return false;
        }

        uint acc = 0;
        for (var i = 0; i < 4; i++)
        {
            if (parts[i].Length == 0 || !byte.TryParse(parts[i], NumberStyles.None, CultureInfo.InvariantCulture, out var octet))
            {
                error = $"IPv4 第 {i + 1} 段 \"{parts[i]}\" 无效（每段须为 0~255 的十进制整数）";
                return false;
            }

            acc = (acc << 8) | octet;
        }

        ipBe = acc;
        return true;
    }

    private static string FormatIpv4(uint ipBe)
        => $"{(ipBe >> 24) & 0xFF}.{(ipBe >> 16) & 0xFF}.{(ipBe >> 8) & 0xFF}.{ipBe & 0xFF}";

    private static bool HasAsciiHexAlpha(string s)
    {
        for (var i = 0; i < s.Length; i++)
        {
            var c = s[i];
            if ((c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F'))
                return true;
        }

        return false;
    }

    // ===================== MAC 地址 =====================

    /// <summary>宽容解析 MAC 地址并生成多种常用格式与单播/组播、全局/本地标志；无效输入抛出 <see cref="ArgumentException"/>。</summary>
    public static MacAddressResult ConvertMac(string input)
    {
        if (!TryConvertMac(input, out var result, out var error) || result is null)
            throw new ArgumentException(error ?? "MAC 地址无效", nameof(input));
        return result;
    }

    /// <summary>非抛出式：宽容解析 MAC 地址（支持 <c>:</c>、<c>-</c>、<c>.</c>、空格、<c>0x</c> 及 C 数组）。</summary>
    public static bool TryConvertMac(string? input, out MacAddressResult? result, out string? error)
    {
        result = null;
        if (!ToolkitHexParser.TryParseBytes(input, out var bytes, out error, allowDots: true, allowCArrayWrapper: true))
            return false;

        if (bytes.Length != 6)
        {
            error = $"MAC 地址须包含 6 个字节（12 位十六进制），当前解析到 {bytes.Length} 字节";
            return false;
        }

        var colon = $"{bytes[0]:X2}:{bytes[1]:X2}:{bytes[2]:X2}:{bytes[3]:X2}:{bytes[4]:X2}:{bytes[5]:X2}";
        var dash = $"{bytes[0]:X2}-{bytes[1]:X2}-{bytes[2]:X2}-{bytes[3]:X2}-{bytes[4]:X2}-{bytes[5]:X2}";
        var dot = $"{bytes[0]:X2}{bytes[1]:X2}.{bytes[2]:X2}{bytes[3]:X2}.{bytes[4]:X2}{bytes[5]:X2}";
        var spaced = Hex.Encode(bytes);
        var compact = $"{bytes[0]:X2}{bytes[1]:X2}{bytes[2]:X2}{bytes[3]:X2}{bytes[4]:X2}{bytes[5]:X2}";
        var cArray = $"{{ 0x{bytes[0]:X2}, 0x{bytes[1]:X2}, 0x{bytes[2]:X2}, 0x{bytes[3]:X2}, 0x{bytes[4]:X2}, 0x{bytes[5]:X2} }}";

        var isBroadcast = bytes[0] == 0xFF && bytes[1] == 0xFF && bytes[2] == 0xFF
            && bytes[3] == 0xFF && bytes[4] == 0xFF && bytes[5] == 0xFF;
        var isMulticast = (bytes[0] & 0x01) != 0;
        var isLocal = (bytes[0] & 0x02) != 0;

        var txZh = isBroadcast
            ? "广播 (Broadcast)"
            : isMulticast ? "组播 (Multicast)" : "单播 (Unicast)";
        var adminZh = isLocal
            ? "本地管理 (LAA)"
            : "全局唯一 (UAA / OUI)";

        result = new MacAddressResult(
            Bytes: bytes,
            ColonFormat: colon,
            DashFormat: dash,
            DotFormat: dot,
            SpacedHex: spaced,
            CompactHex: compact,
            CArray: cArray,
            IsMulticast: isMulticast,
            IsBroadcast: isBroadcast,
            IsLocallyAdministered: isLocal,
            TransmissionTypeZh: txZh,
            AdministrationTypeZh: adminZh);
        return true;
    }
}

/// <summary>协议与硬件模块内部共用的宽容 HEX 解析器（支持 0x 前缀、分隔符与可选 C 数组外框）。</summary>
internal static class ToolkitHexParser
{
    public static bool TryParseBytes(
        string? input,
        out byte[] bytes,
        out string? error,
        bool allowDots = false,
        bool allowCArrayWrapper = false)
    {
        bytes = Array.Empty<byte>();
        error = null;
        if (string.IsNullOrWhiteSpace(input))
            return true;

        var span = input.AsSpan().Trim();
        if (allowCArrayWrapper)
        {
            var lBrace = span.IndexOf('{');
            var rBrace = span.LastIndexOf('}');
            if (lBrace >= 0 && rBrace > lBrace)
                span = span.Slice(lBrace + 1, rBrace - lBrace - 1);
            else if (lBrace >= 0 || rBrace >= 0)
            {
                error = "C 数组花括号不匹配";
                return false;
            }
        }

        // 将合法 HEX 字符收集出来，自动跳过 0x/0X 前缀与常见分隔符
        var sb = new StringBuilder(span.Length);
        var prevWasHex = false;
        for (var i = 0; i < span.Length; i++)
        {
            var c = span[i];
            if (IsSeparator(c, allowDots))
            {
                prevWasHex = false;
                continue;
            }

            if (!prevWasHex
                && c == '0'
                && i + 1 < span.Length
                && span[i + 1] is 'x' or 'X')
            {
                if (i + 2 >= span.Length || HexVal(span[i + 2]) < 0)
                {
                    error = "0x 前缀后缺少有效的十六进制数字";
                    return false;
                }

                i++; // 跳过 x/X
                prevWasHex = false;
                continue;
            }

            if (HexVal(c) >= 0)
            {
                sb.Append(c);
                prevWasHex = true;
                continue;
            }

            var display = char.IsControl(c) ? $"U+{(int)c:X4}" : $"'{c}'";
            error = $"包含非法十六进制字符 {display}（仅允许 0-9/A-F 及分隔符）";
            return false;
        }

        if (sb.Length == 0)
            return true;

        if ((sb.Length & 1) != 0)
        {
            error = $"十六进制字符总数为奇数（共 {sb.Length} 位，需成对输入）";
            return false;
        }

        var result = new byte[sb.Length / 2];
        for (var i = 0; i < result.Length; i++)
        {
            var hi = HexVal(sb[i * 2]);
            var lo = HexVal(sb[i * 2 + 1]);
            result[i] = (byte)((hi << 4) | lo);
        }

        bytes = result;
        return true;
    }

    private static bool IsSeparator(char c, bool allowDots)
        => c is ' ' or ',' or '-' or ':' or ';' or '\t' or '\r' or '\n' or '，' or '；'
        || (allowDots && c == '.');

    private static int HexVal(char c) => c switch
    {
        >= '0' and <= '9' => c - '0',
        >= 'a' and <= 'f' => c - 'a' + 10,
        >= 'A' and <= 'F' => c - 'A' + 10,
        _ => -1,
    };
}
