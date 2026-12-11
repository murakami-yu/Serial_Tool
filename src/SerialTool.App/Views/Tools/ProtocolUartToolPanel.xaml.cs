using System.Globalization;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;
using SerialTool.App.Controls;
using SerialTool.App.Services;
using SerialTool.Core;
using SerialTool.Core.Checksum;
using SerialTool.Core.Toolkit;

namespace SerialTool.App.Views.Tools;

/// <summary>
/// 工具 6「串口与协议」面板：内嵌子页签「Modbus 助手」与「UART 时序」。
/// </summary>
public partial class ProtocolUartToolPanel : UserControl
{
    public event Action<string>? Copied;

    private sealed record ModbusFuncOption(ModbusFunctionCode Code, string Label)
    {
        public override string ToString() => Label;
    }

    private static readonly ModbusFuncOption[] ModbusFuncOptions =
    [
        new(ModbusFunctionCode.ReadCoils, "01 读线圈 (Read Coils)"),
        new(ModbusFunctionCode.ReadDiscreteInputs, "02 读离散输入 (Read Discrete Inputs)"),
        new(ModbusFunctionCode.ReadHoldingRegisters, "03 读保持寄存器 (Read Holding Registers)"),
        new(ModbusFunctionCode.ReadInputRegisters, "04 读输入寄存器 (Read Input Registers)"),
        new(ModbusFunctionCode.WriteSingleCoil, "05 写单个线圈 (Write Single Coil)"),
        new(ModbusFunctionCode.WriteSingleRegister, "06 写单个寄存器 (Write Single Register)"),
        new(ModbusFunctionCode.WriteMultipleCoils, "0F 写多个线圈 (Write Multiple Coils)"),
        new(ModbusFunctionCode.WriteMultipleRegisters, "10 写多个寄存器 (Write Multiple Registers)"),
    ];

    private static readonly int[] BaudPresets =
        [4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600, 1000000, 2000000, 3000000];

    private static readonly double[] ClockPresetsMhz =
        [16, 48, 72, 84, 120, 168, 240];

    private static readonly int[] DataBitsOptions = [5, 6, 7, 8];

    private static readonly (UartParityMode Mode, string Label)[] ParityOptions =
    [
        (UartParityMode.None, "None (无)"),
        (UartParityMode.Odd, "Odd (奇)"),
        (UartParityMode.Even, "Even (偶)"),
        (UartParityMode.Mark, "Mark (1)"),
        (UartParityMode.Space, "Space (0)"),
    ];

    private static readonly (double Value, string Label)[] StopBitsOptions =
    [
        (1.0, "1 位"),
        (1.5, "1.5 位"),
        (2.0, "2 位"),
    ];

    private bool _isInitializing = true;
    private bool _syncingBaud;
    private int _displayedSubTab;
    private int _subTabAnimVersion;
    private ModbusBuildResult? _lastBuildResult;
    private UartTimingResult? _lastUartResult;
    private McuBaudResult? _lastMcuResult;

    public ProtocolUartToolPanel()
    {
        try
        {
            InitializeComponent();

            var settings = ToolsSettings.Instance;

            // 顶部子页签
            SubTabSeg.ItemsSource = new[]
            {
                new SegmentItem("Modbus 助手"),
                new SegmentItem("UART 时序"),
            };
            var initialSub = Math.Clamp(settings.ProtocolUartSubTab, 0, 1);
            SubTabSeg.SetSelectedIndexImmediate(initialSub);
            _displayedSubTab = initialSub;
            SnapSubTabImmediate(initialSub);
            SubTabSeg.SelectionChanged += (_, idx) => OnSubTabChanged(idx);

            // Modbus 传输层分段器
            var transportItems = new[] { new SegmentItem("RTU"), new SegmentItem("TCP") };
            var initialTransport = Math.Clamp(settings.ModbusTransportIndex, 0, 1);
            MbBuildTransportSeg.ItemsSource = transportItems;
            MbBuildTransportSeg.SetSelectedIndexImmediate(initialTransport);
            MbBuildTransportSeg.SelectionChanged += (_, idx) => OnMbBuildTransportChanged(idx);

            MbDecodeTransportSeg.ItemsSource = new[] { new SegmentItem("RTU"), new SegmentItem("TCP") };
            MbDecodeTransportSeg.SetSelectedIndexImmediate(initialTransport);
            MbDecodeTransportSeg.SelectionChanged += (_, _) => RecalculateModbusDecode();

            MbSingleCoilSeg.ItemsSource = new[]
            {
                new SegmentItem("ON (0xFF00)"),
                new SegmentItem("OFF (0x0000)"),
            };
            MbSingleCoilSeg.SetSelectedIndexImmediate(0);
            MbSingleCoilSeg.SelectionChanged += (_, _) => RecalculateModbusBuild();

            MbFuncCombo.ItemsSource = ModbusFuncOptions;
            MbFuncCombo.SelectedIndex = 2; // 默认 03 读保持寄存器

            UpdateModbusTransportChrome(initialTransport == 1);
            UpdateModbusFuncFields();

            // UART 参数初始化（从 ToolsSettings 恢复）
            BuildPresetChips();
            UartDataBitsCombo.ItemsSource = DataBitsOptions.Select(static d => $"{d} 位").ToArray();
            UartDataBitsCombo.SelectedIndex = Math.Clamp(settings.UartDataBits - 5, 0, 3);

            UartParityCombo.ItemsSource = ParityOptions.Select(static p => p.Label).ToArray();
            UartParityCombo.SelectedIndex = Math.Clamp(settings.UartParityIndex, 0, ParityOptions.Length - 1);

            UartStopBitsCombo.ItemsSource = StopBitsOptions.Select(static s => s.Label).ToArray();
            UartStopBitsCombo.SelectedIndex = Math.Clamp(settings.UartStopBitsIndex, 0, StopBitsOptions.Length - 1);

            UartBaudInput.Text = FormatCompactNumber(settings.UartBaudRate);
            UartFrameBytesInput.Text = settings.UartFrameBytes.ToString(CultureInfo.InvariantCulture);

            McuClockInput.Text = FormatCompactNumber(settings.McuClockMhz);
            McuTargetBaudInput.Text = FormatCompactNumber(settings.UartBaudRate);
            McuOversamplingSeg.ItemsSource = new[]
            {
                new SegmentItem("16x (标准)"),
                new SegmentItem("8x (高速)"),
            };
            McuOversamplingSeg.SetSelectedIndexImmediate(settings.McuOversampling == 8 ? 1 : 0);
            McuOversamplingSeg.SelectionChanged += (_, idx) =>
            {
                if (_isInitializing) return;
                ToolsSettings.Instance.McuOversampling = idx == 1 ? 8 : 16;
                ToolsSettings.Instance.Save();
                RecalculateMcuBaud();
            };
        }
        finally
        {
            _isInitializing = false;
        }

        RecalculateModbusBuild();
        RecalculateUartTiming();
        RecalculateMcuBaud();
    }

    private void BuildPresetChips()
    {
        var chipStyle = TryFindResource("ChipBtnStyle") as Style;

        BaudPresetHost.Children.Clear();
        foreach (var baud in BaudPresets)
        {
            var b = baud;
            var label = b >= 1_000_000 ? $"{b / 1_000_000}M" : b.ToString(CultureInfo.InvariantCulture);
            var btn = new Button
            {
                Content = label,
                Style = chipStyle,
                ToolTip = $"设为 {b:N0} bps",
            };
            btn.Click += (_, _) =>
            {
                UartBaudInput.Text = b.ToString(CultureInfo.InvariantCulture);
            };
            BaudPresetHost.Children.Add(btn);
        }

        ClockPresetHost.Children.Clear();
        foreach (var mhz in ClockPresetsMhz)
        {
            var m = mhz;
            var btn = new Button
            {
                Content = $"{m:0} MHz",
                Style = chipStyle,
                ToolTip = $"设外设时钟为 {m:0} MHz",
            };
            btn.Click += (_, _) =>
            {
                McuClockInput.Text = m.ToString("0", CultureInfo.InvariantCulture);
            };
            ClockPresetHost.Children.Add(btn);
        }
    }

    // ---------- 子页签切换 ----------

    private (UIElement pane, TranslateTransform tr) GetSubTabSlot(int idx)
        => idx == 0 ? (ModbusPane, ModbusPaneTranslate) : (UartPane, UartPaneTranslate);

    private static void ClearTabAnim(UIElement el, TranslateTransform tr)
    {
        tr.BeginAnimation(TranslateTransform.XProperty, null);
        el.BeginAnimation(OpacityProperty, null);
    }

    private void SnapSubTabImmediate(int idx)
    {
        _subTabAnimVersion++;
        _displayedSubTab = idx;
        for (var i = 0; i < 2; i++)
        {
            var (pane, tr) = GetSubTabSlot(i);
            ClearTabAnim(pane, tr);
            tr.X = 0;
            pane.Opacity = 1;
            pane.IsHitTestVisible = i == idx;
            Panel.SetZIndex(pane, i == idx ? 2 : 0);
            pane.Visibility = i == idx ? Visibility.Visible : Visibility.Collapsed;
        }
        UpdateSubTabHint(idx);
    }

    private void UpdateSubTabHint(int idx)
    {
        SubTabHintText.Text = idx == 0
            ? "Modbus RTU / TCP 帧构造、CRC-16 / MBAP 校验与字段反解"
            : "UART 帧传输耗时、Modbus T1.5/T3.5 规范超时与 MCU 分频误差";
    }

    private void OnSubTabChanged(int idx)
    {
        var clamped = Math.Clamp(idx, 0, 1);
        var prev = _displayedSubTab;

        ToolsSettings.Instance.ProtocolUartSubTab = clamped;
        ToolsSettings.Instance.Save();
        UpdateSubTabHint(clamped);

        if (!IsLoaded || !IsVisible || prev == clamped || SubPaneHost.ActualWidth <= 20 || !PerformanceProfile.Instance.AnimationsEnabled)
        {
            SnapSubTabImmediate(clamped);
            return;
        }

        _displayedSubTab = clamped;
        var version = ++_subTabAnimVersion;
        var dir = clamped > prev ? 1.0 : -1.0;
        var travel = Math.Clamp(SubPaneHost.ActualWidth * 0.16, 80.0, 180.0);

        var (outPane, outTr) = GetSubTabSlot(prev);
        var (inPane, inTr) = GetSubTabSlot(clamped);

        ClearTabAnim(outPane, outTr);
        ClearTabAnim(inPane, inTr);

        outPane.IsHitTestVisible = false;
        Panel.SetZIndex(outPane, 1);
        outPane.Visibility = Visibility.Visible;

        inPane.IsHitTestVisible = true;
        Panel.SetZIndex(inPane, 2);
        inPane.Visibility = Visibility.Visible;
        inTr.X = dir * travel;
        inPane.Opacity = 0;

        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        var animOutX = new DoubleAnimation(0, -dir * travel * 0.55, TimeSpan.FromMilliseconds(180)) { EasingFunction = ease };
        var animOutO = new DoubleAnimation(1, 0, TimeSpan.FromMilliseconds(150)) { EasingFunction = ease };
        var animInX = new DoubleAnimation(dir * travel, 0, TimeSpan.FromMilliseconds(210)) { EasingFunction = ease };
        var animInO = new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(180)) { EasingFunction = ease };

        animOutX.Completed += (_, _) =>
        {
            if (version != _subTabAnimVersion) return;
            ClearTabAnim(outPane, outTr);
            outTr.X = 0;
            outPane.Opacity = 1;
            outPane.Visibility = Visibility.Collapsed;
            Panel.SetZIndex(outPane, 0);
        };
        animInX.Completed += (_, _) =>
        {
            if (version != _subTabAnimVersion) return;
            ClearTabAnim(inPane, inTr);
            inTr.X = 0;
            inPane.Opacity = 1;
        };

        outTr.BeginAnimation(TranslateTransform.XProperty, animOutX);
        outPane.BeginAnimation(OpacityProperty, animOutO);
        inTr.BeginAnimation(TranslateTransform.XProperty, animInX);
        inPane.BeginAnimation(OpacityProperty, animInO);
    }

    // ---------- 子页签 0：Modbus 帧构造器 ----------

    private void OnMbBuildTransportChanged(int idx)
    {
        if (_isInitializing || !IsInitialized) return;
        var clamped = Math.Clamp(idx, 0, 1);
        ToolsSettings.Instance.ModbusTransportIndex = clamped;
        ToolsSettings.Instance.Save();
        UpdateModbusTransportChrome(clamped == 1);
        RecalculateModbusBuild();
    }

    private void UpdateModbusTransportChrome(bool isTcp)
    {
        MbTidGroup.Visibility = isTcp ? Visibility.Visible : Visibility.Collapsed;
        MbTidSpacerCol.Width = isTcp ? new GridLength(10) : new GridLength(0);
        MbTidCol.Width = isTcp ? new GridLength(126) : new GridLength(0);
        MbSlaveLabel.Text = isTcp ? "单元标识 (Unit ID)" : "从站地址 (0–247)";
        MbCopyExtraBtnText.Text = isTcp ? "复制 MBAP" : "复制 CRC";
    }

    private void MbFuncCombo_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_isInitializing || !IsInitialized) return;
        UpdateModbusFuncFields();
        RecalculateModbusBuild();
    }

    private void MbBuilderInput_Changed(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || !IsInitialized) return;
        RecalculateModbusBuild();
    }

    private ModbusFunctionCode SelectedModbusFunc
        => MbFuncCombo.SelectedItem is ModbusFuncOption opt
            ? opt.Code
            : ModbusFunctionCode.ReadHoldingRegisters;

    private void UpdateModbusFuncFields()
    {
        var fc = SelectedModbusFunc;
        MbQtyGroup.Visibility = fc is ModbusFunctionCode.ReadCoils
            or ModbusFunctionCode.ReadDiscreteInputs
            or ModbusFunctionCode.ReadHoldingRegisters
            or ModbusFunctionCode.ReadInputRegisters
            ? Visibility.Visible : Visibility.Collapsed;

        MbSingleCoilGroup.Visibility = fc == ModbusFunctionCode.WriteSingleCoil ? Visibility.Visible : Visibility.Collapsed;
        MbSingleValGroup.Visibility = fc == ModbusFunctionCode.WriteSingleRegister ? Visibility.Visible : Visibility.Collapsed;
        MbMultiCoilsGroup.Visibility = fc == ModbusFunctionCode.WriteMultipleCoils ? Visibility.Visible : Visibility.Collapsed;
        MbMultiRegsGroup.Visibility = fc == ModbusFunctionCode.WriteMultipleRegisters ? Visibility.Visible : Visibility.Collapsed;

        MbAddrLabel.Text = fc switch
        {
            ModbusFunctionCode.WriteSingleCoil => "线圈地址 (DEC / 0xHEX)",
            ModbusFunctionCode.WriteSingleRegister => "寄存器地址 (DEC / 0xHEX)",
            _ => "起始地址 (DEC / 0xHEX)",
        };

        MbQtyLabel.Text = fc is ModbusFunctionCode.ReadCoils or ModbusFunctionCode.ReadDiscreteInputs
            ? "读取线圈数量 (1–2000)"
            : "读取寄存器数量 (1–125)";
    }

    private void RecalculateModbusBuild()
    {
        var transport = MbBuildTransportSeg.SelectedIndex == 1 ? ModbusTransport.Tcp : ModbusTransport.Rtu;
        var fc = SelectedModbusFunc;

        if (!ModbusHelper.TryParseUInt16Token(MbSlaveInput.Text, out var slaveU16, out var slaveErr) || slaveU16 > 255)
        {
            ShowBuildError(slaveErr ?? "从站地址须为 0~255 的整数（RTU 模式为 0~247）");
            return;
        }

        ushort tid = 1;
        if (transport == ModbusTransport.Tcp)
        {
            if (!ModbusHelper.TryParseUInt16Token(MbTidInput.Text, out tid, out var tidErr))
            {
                ShowBuildError($"事务标识无效：{tidErr}");
                return;
            }
        }

        if (!ModbusHelper.TryParseUInt16Token(MbAddrInput.Text, out var startAddr, out var addrErr))
        {
            ShowBuildError($"地址无效：{addrErr}");
            return;
        }

        ModbusBuildResult res;
        switch (fc)
        {
            case ModbusFunctionCode.ReadCoils:
            case ModbusFunctionCode.ReadDiscreteInputs:
            case ModbusFunctionCode.ReadHoldingRegisters:
            case ModbusFunctionCode.ReadInputRegisters:
                if (!ModbusHelper.TryParseUInt16Token(MbQtyInput.Text, out var qty, out var qtyErr))
                {
                    ShowBuildError($"读取数量无效：{qtyErr}");
                    return;
                }
                res = ModbusHelper.BuildRead(transport, (byte)slaveU16, fc, startAddr, qty, tid);
                break;

            case ModbusFunctionCode.WriteSingleCoil:
                res = ModbusHelper.BuildWriteSingleCoil(transport, (byte)slaveU16, startAddr, MbSingleCoilSeg.SelectedIndex == 0, tid);
                break;

            case ModbusFunctionCode.WriteSingleRegister:
                if (!ModbusHelper.TryParseUInt16Token(MbSingleValInput.Text, out var val, out var valErr))
                {
                    ShowBuildError($"写入值无效：{valErr}");
                    return;
                }
                res = ModbusHelper.BuildWriteSingleRegister(transport, (byte)slaveU16, startAddr, val, tid);
                break;

            case ModbusFunctionCode.WriteMultipleCoils:
                if (!ModbusHelper.TryParseCoilValues(MbMultiCoilsInput.Text, out var coils, out var coilsErr))
                {
                    ShowBuildError(coilsErr ?? "线圈序列无效");
                    return;
                }
                res = ModbusHelper.BuildWriteMultipleCoils(transport, (byte)slaveU16, startAddr, coils, tid);
                break;

            case ModbusFunctionCode.WriteMultipleRegisters:
                if (!ModbusHelper.TryParseRegisterValues(MbMultiRegsInput.Text, out var regs, out var regsErr))
                {
                    ShowBuildError(regsErr ?? "寄存器列表无效");
                    return;
                }
                res = ModbusHelper.BuildWriteMultipleRegisters(transport, (byte)slaveU16, startAddr, regs, tid);
                break;

            default:
                ShowBuildError("不支持的功能码");
                return;
        }

        if (!res.IsSuccess)
        {
            ShowBuildError(res.ErrorMessage ?? "构造帧失败");
            return;
        }

        _lastBuildResult = res;
        MbBuildErrorBanner.Visibility = Visibility.Collapsed;
        MbBuildOutputCard.Visibility = Visibility.Visible;
        MbBuildFrameText.Text = res.FrameHex;
        MbBuildLenText.Text = $"{res.Frame.Length} 字节";
        MbBuildExtraText.Text = transport == ModbusTransport.Rtu
            ? $"CRC-16: {res.CrcHex}"
            : $"MBAP: {res.MbapHeaderHex}";
        MbBuildFieldsList.ItemsSource = res.Fields;
    }

    private void ShowBuildError(string message)
    {
        _lastBuildResult = null;
        MbBuildErrorText.Text = message;
        MbBuildErrorBanner.Visibility = Visibility.Visible;
        MbBuildOutputCard.Visibility = Visibility.Collapsed;
    }

    private void MbCopyBuiltFrame_Click(object sender, RoutedEventArgs e)
    {
        if (_lastBuildResult is { IsSuccess: true } r)
            CopyValue(r.FrameHex, "Modbus 帧 HEX");
    }

    private void MbCopyExtra_Click(object sender, RoutedEventArgs e)
    {
        if (_lastBuildResult is not { IsSuccess: true } r)
            return;
        if (!string.IsNullOrEmpty(r.CrcHex))
            CopyValue(r.CrcHex, "Modbus CRC-16");
        else if (!string.IsNullOrEmpty(r.MbapHeaderHex))
            CopyValue(r.MbapHeaderHex, "Modbus TCP MBAP");
    }

    private void MbSendToDecoder_Click(object sender, RoutedEventArgs e)
    {
        if (_lastBuildResult is not { IsSuccess: true } r)
            return;

        MbDecodeTransportSeg.SelectedIndex = MbBuildTransportSeg.SelectedIndex;
        MbDecodeInput.Text = r.FrameHex;
    }

    // ---------- 子页签 0：Modbus 帧反解与校验 ----------

    private void MbDecodeInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || !IsInitialized) return;
        RecalculateModbusDecode();
    }

    private void MbLoadSampleReq_Click(object sender, RoutedEventArgs e)
    {
        var isTcp = MbDecodeTransportSeg.SelectedIndex == 1;
        MbDecodeInput.Text = isTcp
            ? "00 01 00 00 00 06 01 03 00 00 00 0A"
            : "01 03 00 00 00 0A C5 CD";
    }

    private void MbLoadSampleEx_Click(object sender, RoutedEventArgs e)
    {
        var isTcp = MbDecodeTransportSeg.SelectedIndex == 1;
        if (isTcp)
        {
            MbDecodeInput.Text = "00 01 00 00 00 03 01 83 02";
        }
        else
        {
            // 动态计算标准 CRC-16/Modbus，确保异常示例帧 CRC 严格正确
            Span<byte> frame = stackalloc byte[5];
            frame[0] = 0x01;
            frame[1] = 0x83;
            frame[2] = 0x02;
            Checksums.Compute(ChecksumAlgorithm.Crc16Modbus, frame[..3], frame[3..]);
            MbDecodeInput.Text = Hex.Encode(frame);
        }
    }

    private void MbClearDecode_Click(object sender, RoutedEventArgs e)
    {
        MbDecodeInput.Text = string.Empty;
    }

    private void RecalculateModbusDecode()
    {
        var raw = MbDecodeInput.Text;
        if (string.IsNullOrWhiteSpace(raw))
        {
            MbDecodeStatusBanner.Visibility = Visibility.Collapsed;
            MbDecodeTableCard.Visibility = Visibility.Collapsed;
            MbDecodeFieldsList.ItemsSource = null;
            return;
        }

        var transport = MbDecodeTransportSeg.SelectedIndex == 1 ? ModbusTransport.Tcp : ModbusTransport.Rtu;
        var res = ModbusHelper.DecodeFrameHex(raw, transport);

        MbDecodeStatusBanner.Visibility = Visibility.Visible;
        MbDecodeDirText.Text = res.DirectionHint;

        // 状态视觉着色（严格使用主题 DynamicResource）
        if (!res.IsValid)
        {
            MbDecodeStatusBanner.SetResourceReference(Border.BackgroundProperty, "DangerBgBrush");
            MbDecodeStatusBanner.SetResourceReference(Border.BorderBrushProperty, "DangerBrush");
            MbDecodeStatusIcon.SetResourceReference(LineIcon.DataProperty, "IcoWarn");
            MbDecodeStatusIcon.SetResourceReference(LineIcon.ForegroundProperty, "DangerBrush");
            MbDecodeStatusTitle.SetResourceReference(TextBlock.ForegroundProperty, "DangerBrush");
            MbDecodeStatusTitle.Text = "帧校验失败";
        }
        else if (res.IsException)
        {
            MbDecodeStatusBanner.SetResourceReference(Border.BackgroundProperty, "WarnBgBrush");
            MbDecodeStatusBanner.SetResourceReference(Border.BorderBrushProperty, "WarnBrush");
            MbDecodeStatusIcon.SetResourceReference(LineIcon.DataProperty, "IcoWarn");
            MbDecodeStatusIcon.SetResourceReference(LineIcon.ForegroundProperty, "WarnTextBrush");
            MbDecodeStatusTitle.SetResourceReference(TextBlock.ForegroundProperty, "WarnTextBrush");
            MbDecodeStatusTitle.Text = "Modbus 异常响应帧（帧结构与校验正常）";
        }
        else
        {
            MbDecodeStatusBanner.SetResourceReference(Border.BackgroundProperty, "OkBgBrush");
            MbDecodeStatusBanner.SetResourceReference(Border.BorderBrushProperty, "OkBrush");
            MbDecodeStatusIcon.SetResourceReference(LineIcon.DataProperty, "IcoCheckCircle");
            MbDecodeStatusIcon.SetResourceReference(LineIcon.ForegroundProperty, "OkBrush");
            MbDecodeStatusTitle.SetResourceReference(TextBlock.ForegroundProperty, "OkTextBrush");
            MbDecodeStatusTitle.Text = "帧校验通过";
        }

        MbDecodeDirBadge.SetResourceReference(Border.BackgroundProperty, res.IsException ? "WarnBgBrush" : "PanelBrush");
        MbDecodeDirText.SetResourceReference(TextBlock.ForegroundProperty, res.IsException ? "WarnTextBrush" : "TextBrush");

        if (transport == ModbusTransport.Rtu && res.CrcValid.HasValue && res.ActualCrcHex is not null && res.ExpectedCrcHex is not null)
        {
            MbDecodeCrcBadge.Visibility = Visibility.Visible;
            if (res.CrcValid.Value)
            {
                MbDecodeCrcBadge.SetResourceReference(Border.BackgroundProperty, "PanelBrush");
                MbDecodeCrcText.SetResourceReference(TextBlock.ForegroundProperty, "OkTextBrush");
                MbDecodeCrcText.Text = $"CRC OK ({res.ActualCrcHex})";
            }
            else
            {
                MbDecodeCrcBadge.SetResourceReference(Border.BackgroundProperty, "PanelBrush");
                MbDecodeCrcText.SetResourceReference(TextBlock.ForegroundProperty, "DangerBrush");
                MbDecodeCrcText.Text = $"CRC 错误：实际 {res.ActualCrcHex} / 期望 {res.ExpectedCrcHex}";
            }
        }
        else if (transport == ModbusTransport.Tcp && res.Fields.Count > 0)
        {
            MbDecodeCrcBadge.Visibility = Visibility.Visible;
            MbDecodeCrcBadge.SetResourceReference(Border.BackgroundProperty, "PanelBrush");
            MbDecodeCrcText.SetResourceReference(TextBlock.ForegroundProperty, res.IsValid ? "OkTextBrush" : "DangerBrush");
            MbDecodeCrcText.Text = res.IsValid ? "MBAP 校验通过" : "MBAP / 帧格式异常";
        }
        else
        {
            MbDecodeCrcBadge.Visibility = Visibility.Collapsed;
        }

        if (!string.IsNullOrWhiteSpace(res.ErrorMessage))
        {
            MbDecodeDetailText.SetResourceReference(TextBlock.ForegroundProperty, "DangerBrush");
            MbDecodeDetailText.Text = res.ErrorMessage;
        }
        else if (res.IsException && res.ExceptionCode.HasValue)
        {
            MbDecodeDetailText.SetResourceReference(TextBlock.ForegroundProperty, "WarnTextBrush");
            MbDecodeDetailText.Text = $"从站 {res.SlaveId} · 原功能码 0x{res.FunctionCode:X2} {res.FunctionNameZh} · 异常码 0x{res.ExceptionCode.Value:X2} {res.ExceptionNameZh}";
        }
        else
        {
            MbDecodeDetailText.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
            MbDecodeDetailText.Text = $"从站 {res.SlaveId} · 功能码 0x{res.FunctionCode:X2} {res.FunctionNameZh}";
        }

        if (res.Fields.Count > 0)
        {
            MbDecodeFieldsList.ItemsSource = res.Fields;
            MbDecodeTableCard.Visibility = Visibility.Visible;
        }
        else
        {
            MbDecodeFieldsList.ItemsSource = null;
            MbDecodeTableCard.Visibility = Visibility.Collapsed;
        }
    }

    // ---------- 子页签 1：UART 时序与 MCU 波特率误差 ----------

    private void UartCombo_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_isInitializing || !IsInitialized) return;

        var settings = ToolsSettings.Instance;
        if (UartDataBitsCombo.SelectedIndex >= 0)
            settings.UartDataBits = DataBitsOptions[Math.Clamp(UartDataBitsCombo.SelectedIndex, 0, DataBitsOptions.Length - 1)];
        if (UartParityCombo.SelectedIndex >= 0)
            settings.UartParityIndex = Math.Clamp(UartParityCombo.SelectedIndex, 0, ParityOptions.Length - 1);
        if (UartStopBitsCombo.SelectedIndex >= 0)
            settings.UartStopBitsIndex = Math.Clamp(UartStopBitsCombo.SelectedIndex, 0, StopBitsOptions.Length - 1);
        settings.Save();

        RecalculateUartTiming();
    }

    private void UartParamInput_Changed(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || !IsInitialized) return;

        if (ReferenceEquals(sender, UartBaudInput) && !_syncingBaud)
        {
            _syncingBaud = true;
            try
            {
                McuTargetBaudInput.Text = UartBaudInput.Text;
            }
            finally
            {
                _syncingBaud = false;
            }
            RecalculateMcuBaud();
        }

        RecalculateUartTiming();
    }

    private void McuParamInput_Changed(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || !IsInitialized) return;
        RecalculateMcuBaud();
    }

    private void McuTargetBaudInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_isInitializing || !IsInitialized || _syncingBaud) return;
        RecalculateMcuBaud();
    }

    private void RecalculateUartTiming()
    {
        if (!TryParsePositiveDouble(UartBaudInput.Text, out var baud))
        {
            ShowUartTimingError("请输入有效的正数波特率（如 115200）");
            return;
        }

        if (!int.TryParse(UartFrameBytesInput.Text?.Trim(), NumberStyles.Integer, CultureInfo.InvariantCulture, out var frameBytes) || frameBytes < 1)
        {
            ShowUartTimingError("整帧长度须为正整数（1 ~ 10,000,000 字节）");
            return;
        }

        var dataBits = DataBitsOptions[Math.Clamp(UartDataBitsCombo.SelectedIndex, 0, DataBitsOptions.Length - 1)];
        var parity = ParityOptions[Math.Clamp(UartParityCombo.SelectedIndex, 0, ParityOptions.Length - 1)].Mode;
        var stopBits = StopBitsOptions[Math.Clamp(UartStopBitsCombo.SelectedIndex, 0, StopBitsOptions.Length - 1)].Value;

        var spec = new UartFrameSpec(baud, dataBits, parity, stopBits, frameBytes);
        if (!UartTimingCalculator.TryCalculateTiming(spec, out var res, out var err) || res is null)
        {
            ShowUartTimingError(err ?? "UART 参数无效");
            return;
        }

        _lastUartResult = res;
        UartTimingErrorBanner.Visibility = Visibility.Collapsed;

        // 持久化有效参数偏好
        var settings = ToolsSettings.Instance;
        settings.UartBaudRate = baud;
        settings.UartFrameBytes = frameBytes;
        settings.Save();

        var parityBitCount = parity == UartParityMode.None ? 0 : 1;
        KpiBitsPerByte.Text = $"{res.BitsPerByte:0.#} bit";
        KpiBitsDetail.Text = $"1 起始 + {dataBits} 数据 + {parityBitCount} 校验 + {stopBits:0.#} 停止";

        KpiBitUs.Text = FormatDurationUs(res.BitDurationUs);
        KpiBitSub.Text = $"1 / {baud:N0} s";

        KpiByteUs.Text = FormatDurationUs(res.ByteDurationUs);
        KpiByteMs.Text = $"{res.ByteDurationUs / 1000.0:F4} ms / B";

        KpiFrameMs.Text = FormatDurationMs(res.FrameDurationMs);
        KpiFrameSub.Text = $"共 {frameBytes:N0} 字节连续发送";

        KpiMaxBps.Text = $"{res.MaxBytesPerSecond:N1} B/s";
        KpiEffectiveBps.Text = res.MaxEffectivePayloadBps >= 1000.0
            ? $"有效载荷 {res.MaxEffectivePayloadBps / 1000.0:N2} kbps"
            : $"有效载荷 {res.MaxEffectivePayloadBps:N0} bps";

        KpiRxTimeout.Text = $"{res.SuggestedRxTimeoutMs} ms";

        // Modbus T1.5 / T3.5 规范对比
        if (res.UsesFixedHighBaudModbusTiming)
        {
            ModbusRuleBadge.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");
            ModbusRuleBadgeText.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
            ModbusRuleBadgeText.Text = ">19200 bps · 规范固定值";
            ModbusRecSubText.Text = $"{res.RecommendedModbusT15Us / 1000.0:F3} ms / {res.RecommendedModbusT35Us / 1000.0:F3} ms（Modbus 规范对 >19200 bps 固定要求）";
        }
        else
        {
            ModbusRuleBadge.SetResourceReference(Border.BackgroundProperty, "OkBgBrush");
            ModbusRuleBadgeText.SetResourceReference(TextBlock.ForegroundProperty, "OkTextBrush");
            ModbusRuleBadgeText.Text = "≤19200 bps · 按字符时间";
            ModbusRecSubText.Text = $"{res.RecommendedModbusT15Us / 1000.0:F3} ms / {res.RecommendedModbusT35Us / 1000.0:F3} ms（等于 1.5 / 3.5 倍单字节时间）";
        }

        ModbusRecText.Text = $"{FormatDurationUs(res.RecommendedModbusT15Us)} / {FormatDurationUs(res.RecommendedModbusT35Us)}";
        ModbusTheoText.Text = $"{FormatDurationUs(res.TheoreticalT15Us)} / {FormatDurationUs(res.TheoreticalT35Us)}";
        ModbusTheoSubText.Text = $"{res.TheoreticalT15Us / 1000.0:F3} ms / {res.TheoreticalT35Us / 1000.0:F3} ms（理论 1.5T / 3.5T 字符时间）";
    }

    private void ShowUartTimingError(string message)
    {
        _lastUartResult = null;
        UartTimingErrorText.Text = message;
        UartTimingErrorBanner.Visibility = Visibility.Visible;
    }

    private void RecalculateMcuBaud()
    {
        if (!TryParsePositiveDouble(McuClockInput.Text, out var clockMhz))
        {
            ShowMcuError("请输入有效的外设时钟频率（单位 MHz，如 72）");
            return;
        }

        if (!TryParsePositiveDouble(McuTargetBaudInput.Text, out var targetBaud))
        {
            ShowMcuError("请输入有效的目标波特率（如 115200）");
            return;
        }

        var oversampling = McuOversamplingSeg.SelectedIndex == 1 ? 8 : 16;
        var clockHz = clockMhz * 1_000_000.0;

        if (!UartTimingCalculator.TryEvaluateMcuBaud(clockHz, targetBaud, oversampling, out var res, out var err) || res is null)
        {
            ShowMcuError(err ?? "MCU 波特率评估失败");
            return;
        }

        _lastMcuResult = res;
        McuErrorBanner.Visibility = Visibility.Collapsed;

        ToolsSettings.Instance.McuClockMhz = clockMhz;
        ToolsSettings.Instance.McuOversampling = oversampling;
        ToolsSettings.Instance.Save();

        McuIdealDivText.Text = res.IdealDivider.ToString("F4", CultureInfo.InvariantCulture);
        McuIntDivText.Text = res.IntegerDivider.ToString(CultureInfo.InvariantCulture);
        McuActualBaudText.Text = $"{res.ActualBaudRate:N1} bps";
        McuActualBaudSub.Text = $"目标 {targetBaud:N0} bps · {oversampling}x 过采样";

        var sign = res.ErrorPercent >= 0 ? "+" : string.Empty;
        McuErrorPctText.Text = $"{sign}{res.ErrorPercent:F3}%";
        McuErrorPctText.SetResourceReference(TextBlock.ForegroundProperty, res.IsSafe ? "OkBrush" : "DangerBrush");

        McuRatingText.Text = res.RatingZh;
        McuRatingText.SetResourceReference(TextBlock.ForegroundProperty, res.IsSafe ? "OkTextBrush" : "DangerBrush");

        McuSafetyBadge.SetResourceReference(Border.BackgroundProperty, res.IsSafe ? "OkBgBrush" : "DangerBgBrush");
        McuSafetyBadgeText.SetResourceReference(TextBlock.ForegroundProperty, res.IsSafe ? "OkTextBrush" : "DangerBrush");
        McuSafetyBadgeText.Text = res.IsSafe ? "≤2% 安全" : ">2% 风险";

        McuBrrHexText.Text = res.BrrRegisterHex;
        McuBrrDetailText.Text = $"Mantissa={res.BrR_Mantissa} · Frac={res.BrR_Fraction} ({oversampling}x)";
    }

    private void ShowMcuError(string message)
    {
        _lastMcuResult = null;
        McuErrorText.Text = message;
        McuErrorBanner.Visibility = Visibility.Visible;
    }

    private void CopyUartSummary_Click(object sender, RoutedEventArgs e)
    {
        if (_lastUartResult is not { } r)
            return;

        var dataBits = DataBitsOptions[Math.Clamp(UartDataBitsCombo.SelectedIndex, 0, DataBitsOptions.Length - 1)];
        var parityChar = ParityOptions[Math.Clamp(UartParityCombo.SelectedIndex, 0, ParityOptions.Length - 1)].Mode switch
        {
            UartParityMode.Odd => "O",
            UartParityMode.Even => "E",
            UartParityMode.Mark => "M",
            UartParityMode.Space => "S",
            _ => "N",
        };
        var stopText = StopBitsOptions[Math.Clamp(UartStopBitsCombo.SelectedIndex, 0, StopBitsOptions.Length - 1)].Value.ToString("0.#", CultureInfo.InvariantCulture);

        var summary = $"UART {UartBaudInput.Text.Trim()} bps ({dataBits}{parityChar}{stopText}) | " +
                      $"单字节 {r.ByteDurationUs:F2} µs | {UartFrameBytesInput.Text.Trim()}B 帧耗时 {r.FrameDurationMs:F3} ms | " +
                      $"Modbus T1.5={r.RecommendedModbusT15Us:F1} µs, T3.5={r.RecommendedModbusT35Us:F1} µs | " +
                      $"建议超时分帧 {r.SuggestedRxTimeoutMs} ms";
        CopyValue(summary, "UART 时序摘要");
    }

    private void CopyMcuBrr_Click(object sender, RoutedEventArgs e)
    {
        if (_lastMcuResult is { } r)
            CopyValue(r.BrrRegisterHex, "STM32 BRR 参考值");
    }

    // ---------- 辅助格式化与安全剪贴板 ----------

    private static bool TryParsePositiveDouble(string? text, out double value)
    {
        value = 0;
        if (string.IsNullOrWhiteSpace(text))
            return false;
        var cleaned = text.Trim().Replace(",", string.Empty, StringComparison.Ordinal).Replace("_", string.Empty, StringComparison.Ordinal);
        return double.TryParse(cleaned, NumberStyles.Float, CultureInfo.InvariantCulture, out value)
            && double.IsFinite(value)
            && value > 0;
    }

    private static string FormatCompactNumber(double value)
    {
        if (Math.Abs(value - Math.Round(value)) < 1e-6)
            return Math.Round(value).ToString("0", CultureInfo.InvariantCulture);
        return value.ToString("G7", CultureInfo.InvariantCulture);
    }

    private static string FormatDurationUs(double us)
    {
        if (us >= 1000.0)
            return $"{us:N1} µs";
        if (us >= 10.0)
            return $"{us:F2} µs";
        return $"{us:F3} µs";
    }

    private static string FormatDurationMs(double ms)
    {
        if (ms >= 1000.0)
            return $"{ms / 1000.0:F3} s";
        if (ms >= 10.0)
            return $"{ms:F2} ms";
        return $"{ms:F3} ms";
    }

    private void CopyValue(string? value, string label)
    {
        if (string.IsNullOrEmpty(value))
            return;
        if (!TrySetClipboardText(value))
            return;

        var preview = value.Length > 36 ? value[..36] + "…" : value;
        Copied?.Invoke(string.IsNullOrEmpty(label) ? preview : $"{label}：{preview}");
    }

    private static bool TrySetClipboardText(string text)
    {
        for (var attempt = 0; attempt < 4; attempt++)
        {
            try
            {
                Clipboard.SetDataObject(text, copy: true);
                return true;
            }
            catch (ExternalException)
            {
                if (attempt < 3)
                    Thread.Sleep(15);
            }
            catch
            {
                return false;
            }
        }
        return false;
    }
}
