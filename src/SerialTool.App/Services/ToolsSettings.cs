using System.IO;
using System.Text.Json;

namespace SerialTool.App.Services;

/// <summary>
/// 「工具」视图偏好设置持久化服务（Config/tools_settings.json）。
/// 严格仅保存界面偏好与默认计算参数，绝不保存任何用户原始文本或 HEX 输入草稿。
/// </summary>
public sealed class ToolsSettings
{
    private const string FileName = "tools_settings.json";

    private static readonly Lazy<ToolsSettings> LazyInstance =
        new(LoadOrDefault, LazyThreadSafetyMode.ExecutionAndPublication);

    /// <summary>全局懒加载单例（首次访问时从 Config/tools_settings.json 抗损坏读取）。</summary>
    public static ToolsSettings Instance => LazyInstance.Value;

    /// <summary>单例是否已初始化（用于窗口关闭时避免未打开工具视图却触发额外磁盘读取）。</summary>
    public static bool IsInitialized => LazyInstance.IsValueCreated;

    private volatile bool _hasPendingWrite;

    private ToolsSettings() { }

    // ---------- 导航与子页签偏好 ----------

    /// <summary>左侧工具列表选中索引（0..6）。</summary>
    public int SelectedToolIndex { get; set; } = 0;

    /// <summary>工具 5「时间与字符」子页签索引（0=时间戳/RTC，1=ASCII 速查表）。</summary>
    public int TimeAsciiSubTab { get; set; } = 0;

    /// <summary>工具 6「串口与协议」子页签索引（0=Modbus 助手，1=UART 时序）。</summary>
    public int ProtocolUartSubTab { get; set; } = 0;

    /// <summary>工具 7「硬件与网络」子页签索引（0=RGB565，1=ADC/分压，2=IP/MAC）。</summary>
    public int HardwareNetSubTab { get; set; } = 0;

    // ---------- 工具 1：编码互转偏好 ----------

    /// <summary>字符编码索引（0=ASCII，1=UTF-8，2=GBK）。</summary>
    public int EncodeCharsetIndex { get; set; } = 1;

    /// <summary>HEX 输出格式索引（0..4）。</summary>
    public int EncodeHexFormatIndex { get; set; } = 0;

    // ---------- 工具 2：校验与 CRC 偏好 ----------

    /// <summary>校验输入模式是否为 HEX（true=HEX，false=文本）。</summary>
    public bool ChecksumInputIsHex { get; set; } = true;

    /// <summary>校验文本模式字符集索引（0=ASCII，1=UTF-8，2=GBK）。</summary>
    public int ChecksumTextCharsetIndex { get; set; } = 1;

    /// <summary>自定义 Rocksoft CRC 折叠卡片是否展开。</summary>
    public bool CustomCrcExpanded { get; set; } = false;

    /// <summary>自定义 CRC 位宽（8 / 16 / 32）。</summary>
    public int CustomCrcWidth { get; set; } = 16;

    /// <summary>自定义 CRC 生成多项式（十六进制字符串）。</summary>
    public string CustomCrcPoly { get; set; } = "8005";

    /// <summary>自定义 CRC 初始值（十六进制字符串）。</summary>
    public string CustomCrcInit { get; set; } = "FFFF";

    /// <summary>自定义 CRC 输入按位反转（RefIn）。</summary>
    public bool CustomCrcRefIn { get; set; } = true;

    /// <summary>自定义 CRC 输出按位反转（RefOut）。</summary>
    public bool CustomCrcRefOut { get; set; } = true;

    /// <summary>自定义 CRC 结果异或值（十六进制字符串）。</summary>
    public string CustomCrcXorOut { get; set; } = "0000";

    // ---------- 工具 3：进制与位图偏好 ----------

    /// <summary>寄存器位宽索引（0=8位，1=16位，2=32位，3=64位）。</summary>
    public int BitWidthIndex { get; set; } = 2;

    /// <summary>进制与位图是否按有符号补码解释。</summary>
    public bool BitSigned { get; set; } = false;

    // ---------- 工具 4：浮点与字节序偏好 ----------

    /// <summary>浮点/整数宽度索引（0=2字节，1=4字节，2=8字节）。</summary>
    public int FloatByteWidthIndex { get; set; } = 1;

    // ---------- 工具 5：时间与字符偏好 ----------

    /// <summary>BCD RTC 是否使用 7 字节含星期模式（false=6字节，true=7字节）。</summary>
    public bool RtcSevenByteMode { get; set; } = false;

    /// <summary>ASCII 速查表筛选模式（0=全部，1=控制字符，2=可打印字符）。</summary>
    public int AsciiFilterMode { get; set; } = 0;

    // ---------- 工具 6：串口与协议偏好 ----------

    /// <summary>Modbus 传输模式索引（0=RTU，1=TCP）。</summary>
    public int ModbusTransportIndex { get; set; } = 0;

    /// <summary>UART 时序默认波特率（bps）。</summary>
    public double UartBaudRate { get; set; } = 115200;

    /// <summary>UART 数据位（5..8）。</summary>
    public int UartDataBits { get; set; } = 8;

    /// <summary>UART 校验位索引（0=None，1=Odd，2=Even，3=Mark，4=Space）。</summary>
    public int UartParityIndex { get; set; } = 0;

    /// <summary>UART 停止位索引（0=1，1=1.5，2=2）。</summary>
    public int UartStopBitsIndex { get; set; } = 0;

    /// <summary>UART 估算整帧字节数。</summary>
    public int UartFrameBytes { get; set; } = 16;

    /// <summary>MCU 外设时钟频率（MHz）。</summary>
    public double McuClockMhz { get; set; } = 72.0;

    /// <summary>MCU UART 过采样倍率（16 或 8）。</summary>
    public int McuOversampling { get; set; } = 16;

    // ---------- 工具 7：硬件与网络偏好 ----------

    /// <summary>ADC 分辨率位数（8..24）。</summary>
    public int AdcResolutionBits { get; set; } = 12;

    /// <summary>ADC 参考电压 Vref（V）。</summary>
    public double AdcVref { get; set; } = 3.3;

    /// <summary>分压上拉电阻 R1（kΩ）。</summary>
    public double AdcR1KOhm { get; set; } = 10.0;

    /// <summary>分压下拉电阻 R2（kΩ）。</summary>
    public double AdcR2KOhm { get; set; } = 10.0;

    /// <summary>是否启用分压网络换算。</summary>
    public bool AdcDividerEnabled { get; set; } = false;

    /// <summary>IPv4 默认 CIDR 前缀长度（0..32）。</summary>
    public int IpCidrPrefix { get; set; } = 24;

    /// <summary>防抖异步保存当前偏好至 Config/tools_settings.json。</summary>
    public void Save()
    {
        try
        {
            _hasPendingWrite = true;
            ConfigStorage.ScheduleWriteJson(ConfigStorage.GetPath(FileName), CaptureSnapshot, debounceMs: 300);
        }
        catch (Exception ex)
        {
            AppLog.Warn("调度保存工具箱偏好失败", ex);
        }
    }

    /// <summary>同步排空并原子落盘已调度的工具箱偏好写入（主窗关闭时调用）。</summary>
    public void Flush()
    {
        if (!_hasPendingWrite)
            return;

        _hasPendingWrite = false;
        try
        {
            ConfigStorage.FlushAllPending();
        }
        catch (Exception ex)
        {
            AppLog.Warn("同步落盘工具箱偏好失败", ex);
        }
    }

    private ToolsSettingsDto CaptureSnapshot() => new()
    {
        SelectedToolIndex = Math.Clamp(SelectedToolIndex, 0, 6),
        TimeAsciiSubTab = Math.Clamp(TimeAsciiSubTab, 0, 1),
        ProtocolUartSubTab = Math.Clamp(ProtocolUartSubTab, 0, 1),
        HardwareNetSubTab = Math.Clamp(HardwareNetSubTab, 0, 2),
        EncodeCharsetIndex = Math.Clamp(EncodeCharsetIndex, 0, 2),
        EncodeHexFormatIndex = Math.Clamp(EncodeHexFormatIndex, 0, 4),
        ChecksumInputIsHex = ChecksumInputIsHex,
        ChecksumTextCharsetIndex = Math.Clamp(ChecksumTextCharsetIndex, 0, 2),
        CustomCrcExpanded = CustomCrcExpanded,
        CustomCrcWidth = NormalizeCrcWidth(CustomCrcWidth),
        CustomCrcPoly = SanitizeHexToken(CustomCrcPoly, "8005"),
        CustomCrcInit = SanitizeHexToken(CustomCrcInit, "FFFF"),
        CustomCrcRefIn = CustomCrcRefIn,
        CustomCrcRefOut = CustomCrcRefOut,
        CustomCrcXorOut = SanitizeHexToken(CustomCrcXorOut, "0000"),
        BitWidthIndex = Math.Clamp(BitWidthIndex, 0, 3),
        BitSigned = BitSigned,
        FloatByteWidthIndex = Math.Clamp(FloatByteWidthIndex, 0, 2),
        RtcSevenByteMode = RtcSevenByteMode,
        AsciiFilterMode = Math.Clamp(AsciiFilterMode, 0, 2),
        ModbusTransportIndex = Math.Clamp(ModbusTransportIndex, 0, 1),
        UartBaudRate = NormalizePositive(UartBaudRate, 115200, 1, 100_000_000),
        UartDataBits = Math.Clamp(UartDataBits, 5, 8),
        UartParityIndex = Math.Clamp(UartParityIndex, 0, 4),
        UartStopBitsIndex = Math.Clamp(UartStopBitsIndex, 0, 2),
        UartFrameBytes = Math.Clamp(UartFrameBytes, 1, 1_048_576),
        McuClockMhz = NormalizePositive(McuClockMhz, 72.0, 0.001, 10_000.0),
        McuOversampling = McuOversampling == 8 ? 8 : 16,
        AdcResolutionBits = Math.Clamp(AdcResolutionBits, 8, 24),
        AdcVref = NormalizePositive(AdcVref, 3.3, 0.001, 1_000.0),
        AdcR1KOhm = NormalizePositive(AdcR1KOhm, 10.0, 0.0001, 1_000_000.0),
        AdcR2KOhm = NormalizePositive(AdcR2KOhm, 10.0, 0.0001, 1_000_000.0),
        AdcDividerEnabled = AdcDividerEnabled,
        IpCidrPrefix = Math.Clamp(IpCidrPrefix, 0, 32),
    };

    private static ToolsSettings LoadOrDefault()
    {
        var settings = new ToolsSettings();
        var readPath = ConfigStorage.ResolveReadPath(FileName);
        if (!File.Exists(readPath))
            return settings;

        try
        {
            var json = File.ReadAllText(readPath);
            var dto = JsonSerializer.Deserialize<ToolsSettingsDto>(json);
            if (dto is null)
            {
                var bak = ConfigStorage.BackupCorrupt(readPath);
                AppLog.Warn($"工具箱偏好配置为空或非法，已备份至 {bak ?? "（未备份）"}：{readPath}");
                return settings;
            }

            if (dto.SelectedToolIndex is { } toolIdx)
                settings.SelectedToolIndex = Math.Clamp(toolIdx, 0, 6);
            if (dto.TimeAsciiSubTab is { } tSub)
                settings.TimeAsciiSubTab = Math.Clamp(tSub, 0, 1);
            if (dto.ProtocolUartSubTab is { } pSub)
                settings.ProtocolUartSubTab = Math.Clamp(pSub, 0, 1);
            if (dto.HardwareNetSubTab is { } hSub)
                settings.HardwareNetSubTab = Math.Clamp(hSub, 0, 2);

            if (dto.EncodeCharsetIndex is { } encCs)
                settings.EncodeCharsetIndex = Math.Clamp(encCs, 0, 2);
            if (dto.EncodeHexFormatIndex is { } encFmt)
                settings.EncodeHexFormatIndex = Math.Clamp(encFmt, 0, 4);

            if (dto.ChecksumInputIsHex is { } csHex)
                settings.ChecksumInputIsHex = csHex;
            if (dto.ChecksumTextCharsetIndex is { } csTxt)
                settings.ChecksumTextCharsetIndex = Math.Clamp(csTxt, 0, 2);
            if (dto.CustomCrcExpanded is { } crcExp)
                settings.CustomCrcExpanded = crcExp;
            if (dto.CustomCrcWidth is { } crcW)
                settings.CustomCrcWidth = NormalizeCrcWidth(crcW);
            settings.CustomCrcPoly = SanitizeHexToken(dto.CustomCrcPoly, settings.CustomCrcPoly);
            settings.CustomCrcInit = SanitizeHexToken(dto.CustomCrcInit, settings.CustomCrcInit);
            if (dto.CustomCrcRefIn is { } refIn)
                settings.CustomCrcRefIn = refIn;
            if (dto.CustomCrcRefOut is { } refOut)
                settings.CustomCrcRefOut = refOut;
            settings.CustomCrcXorOut = SanitizeHexToken(dto.CustomCrcXorOut, settings.CustomCrcXorOut);

            if (dto.BitWidthIndex is { } bwIdx)
                settings.BitWidthIndex = Math.Clamp(bwIdx, 0, 3);
            if (dto.BitSigned is { } bSigned)
                settings.BitSigned = bSigned;

            if (dto.FloatByteWidthIndex is { } fIdx)
                settings.FloatByteWidthIndex = Math.Clamp(fIdx, 0, 2);

            if (dto.RtcSevenByteMode is { } rtc7)
                settings.RtcSevenByteMode = rtc7;
            if (dto.AsciiFilterMode is { } ascMode)
                settings.AsciiFilterMode = Math.Clamp(ascMode, 0, 2);

            if (dto.ModbusTransportIndex is { } mbIdx)
                settings.ModbusTransportIndex = Math.Clamp(mbIdx, 0, 1);
            if (dto.UartBaudRate is { } baud)
                settings.UartBaudRate = NormalizePositive(baud, settings.UartBaudRate, 1, 100_000_000);
            if (dto.UartDataBits is { } db)
                settings.UartDataBits = Math.Clamp(db, 5, 8);
            if (dto.UartParityIndex is { } par)
                settings.UartParityIndex = Math.Clamp(par, 0, 4);
            if (dto.UartStopBitsIndex is { } sb)
                settings.UartStopBitsIndex = Math.Clamp(sb, 0, 2);
            if (dto.UartFrameBytes is { } fb)
                settings.UartFrameBytes = Math.Clamp(fb, 1, 1_048_576);
            if (dto.McuClockMhz is { } clk)
                settings.McuClockMhz = NormalizePositive(clk, settings.McuClockMhz, 0.001, 10_000.0);
            if (dto.McuOversampling is { } ov)
                settings.McuOversampling = ov == 8 ? 8 : 16;

            if (dto.AdcResolutionBits is { } bits)
                settings.AdcResolutionBits = Math.Clamp(bits, 8, 24);
            if (dto.AdcVref is { } vref)
                settings.AdcVref = NormalizePositive(vref, settings.AdcVref, 0.001, 1_000.0);
            if (dto.AdcR1KOhm is { } r1)
                settings.AdcR1KOhm = NormalizePositive(r1, settings.AdcR1KOhm, 0.0001, 1_000_000.0);
            if (dto.AdcR2KOhm is { } r2)
                settings.AdcR2KOhm = NormalizePositive(r2, settings.AdcR2KOhm, 0.0001, 1_000_000.0);
            if (dto.AdcDividerEnabled is { } divEn)
                settings.AdcDividerEnabled = divEn;
            if (dto.IpCidrPrefix is { } cidr)
                settings.IpCidrPrefix = Math.Clamp(cidr, 0, 32);
        }
        catch (Exception ex)
        {
            var bak = ConfigStorage.BackupCorrupt(readPath);
            AppLog.Warn($"工具箱偏好加载失败，已备份至 {bak ?? "（未备份）"} 并恢复默认值：{readPath}", ex);
        }

        return settings;
    }

    private static int NormalizeCrcWidth(int width) => width switch
    {
        8 => 8,
        32 => 32,
        _ => 16,
    };

    private static double NormalizePositive(double value, double fallback, double min, double max)
        => double.IsFinite(value) && value >= min && value <= max ? value : fallback;

    private static string SanitizeHexToken(string? raw, string fallback)
    {
        if (string.IsNullOrWhiteSpace(raw))
            return fallback;

        var trimmed = raw.Trim();
        if (trimmed.StartsWith("0x", StringComparison.OrdinalIgnoreCase))
            trimmed = trimmed[2..];

        if (trimmed.Length is 0 or > 8)
            return fallback;

        for (int i = 0; i < trimmed.Length; i++)
        {
            var ch = trimmed[i];
            var isHex = ch is (>= '0' and <= '9') or (>= 'a' and <= 'f') or (>= 'A' and <= 'F');
            if (!isHex)
                return fallback;
        }

        return trimmed.ToUpperInvariant();
    }

    private sealed class ToolsSettingsDto
    {
        public int? SelectedToolIndex { get; set; }
        public int? TimeAsciiSubTab { get; set; }
        public int? ProtocolUartSubTab { get; set; }
        public int? HardwareNetSubTab { get; set; }

        public int? EncodeCharsetIndex { get; set; }
        public int? EncodeHexFormatIndex { get; set; }

        public bool? ChecksumInputIsHex { get; set; }
        public int? ChecksumTextCharsetIndex { get; set; }
        public bool? CustomCrcExpanded { get; set; }
        public int? CustomCrcWidth { get; set; }
        public string? CustomCrcPoly { get; set; }
        public string? CustomCrcInit { get; set; }
        public bool? CustomCrcRefIn { get; set; }
        public bool? CustomCrcRefOut { get; set; }
        public string? CustomCrcXorOut { get; set; }

        public int? BitWidthIndex { get; set; }
        public bool? BitSigned { get; set; }

        public int? FloatByteWidthIndex { get; set; }

        public bool? RtcSevenByteMode { get; set; }
        public int? AsciiFilterMode { get; set; }

        public int? ModbusTransportIndex { get; set; }
        public double? UartBaudRate { get; set; }
        public int? UartDataBits { get; set; }
        public int? UartParityIndex { get; set; }
        public int? UartStopBitsIndex { get; set; }
        public int? UartFrameBytes { get; set; }
        public double? McuClockMhz { get; set; }
        public int? McuOversampling { get; set; }

        public int? AdcResolutionBits { get; set; }
        public double? AdcVref { get; set; }
        public double? AdcR1KOhm { get; set; }
        public double? AdcR2KOhm { get; set; }
        public bool? AdcDividerEnabled { get; set; }
        public int? IpCidrPrefix { get; set; }
    }
}
