using System.Windows;
using System.Windows.Controls;
using SerialTool.Backends;
using SerialTool.Backends.Rtt;

namespace SerialTool.App;

/// <summary>新建 RTT 会话结果。</summary>
public sealed record RttConnectRequest(
    string? SaveName, string Device, int SpeedKhz, int Iface, int Channel,
    uint? ControlBlockAddress, bool SaveToList, uint? SerialNumber = null, bool ResetTarget = true);

/// <summary>终端窗新建 RTT 会话对话框（J-Link 探针 + SEGGER RTT 目标）。
/// 探针检测在后台线程跑（首次会触发 J-Link DLL 定位加载，不卡 UI），检测结果落 AppLog。无凭据概念。</summary>
public partial class RttConnectDialog : Window
{
    public RttConnectRequest? Request { get; private set; }

    public RttConnectDialog()
    {
        InitializeComponent();
        Services.WindowChromeHelper.EnableRoundedCorners(this);
        // 默认值 + 上次使用记忆（RTT-T config.json 同款「自动选择」）：代码显式赋值——
        // IsEditable ComboBox 依赖 XAML IsSelected/Text 会在部分系统清空编辑框（真机截图实证），代码赋值才可靠。
        // 器件名按「探针 S/N 绑定记忆」回填：同一探针 = 同一块板子 = 同一芯片，在 DetectProbes 里匹配。
        _last = Services.RttLastUsedStore.Load();
        _suppressUserEditTrack = true;
        try
        {
            IfaceBox.SelectedIndex = _last?.Iface is 0 or 1 ? _last.Iface : 0;
            SpeedBox.Text = (_last?.SpeedKhz ?? 4000).ToString();
            DeviceBox.Text = string.IsNullOrWhiteSpace(_last?.Device) ? DefaultDevice : _last.Device;
            ChannelBox.SelectedIndex = _last is { Channel: >= 0 and <= 3 } lu ? lu.Channel : 0;
            ResetBox.IsChecked = _last?.Reset ?? true;
        }
        finally
        {
            _suppressUserEditTrack = false;
        }
        Loaded += (_, _) =>
        {
            DeviceBox.Focus();
            DeviceBox.SelectAll();
            DetectProbes();
        };
    }

    private readonly Services.RttLastUsed? _last;
    private bool _prefilled; // 已保存会话预填过 → 探针检测不再覆盖器件名
    private bool _snUserEdited;
    private bool _deviceUserEdited;
    private bool _suppressUserEditTrack;

    /// <summary>默认器件：项目实测配置——N32WB031（国民技术 Cortex-M0）不在 J-Link 器件库，
    /// 近似型号 nRF52840_xxAA 实测可正常连接+RTT（RTT-T 同款选择）。</summary>
    private const string DefaultDevice = "nRF52840_xxAA";

    /// <summary>按已保存会话预填（快速连接）。Notes 编码 RTT 附加参数："sn=xxx;reset=1"。</summary>
    public void Prefill(Services.SavedSession s)
    {
        _prefilled = true;
        _suppressUserEditTrack = true;
        try
        {
            NameBox.Text = s.Name;
            DeviceBox.Text = s.Host;
            SpeedBox.Text = s.Port.ToString();
            IfaceBox.SelectedIndex = s.AuthIndex is 0 or 1 ? s.AuthIndex : 0;
            if (int.TryParse(s.User, out var ch) && ch is >= 0 and <= 3)
                ChannelBox.SelectedIndex = ch;
            AddrBox.Text = s.KeyPath ?? "";
            foreach (var kv in (s.Notes ?? "").Split(';', StringSplitOptions.RemoveEmptyEntries))
            {
                var i = kv.IndexOf('=');
                if (i <= 0) continue;
                var (k, v) = (kv[..i].Trim(), kv[(i + 1)..].Trim());
                if (k == "sn") SnBox.Text = v;
                else if (k == "reset") ResetBox.IsChecked = v != "0";
            }
        }
        finally
        {
            _suppressUserEditTrack = false;
        }
    }

    private void SnBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (!_suppressUserEditTrack)
            _snUserEdited = true;
    }

    private void DeviceBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (!_suppressUserEditTrack)
            _deviceUserEdited = true;
    }

    private void ProbePickerBox_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (ProbePickerBox.SelectedItem is not DeviceInfo probe) return;
        _suppressUserEditTrack = true;
        try
        {
            SnBox.Text = probe.Id;
            if (!_prefilled && !_deviceUserEdited)
            {
                if (_last is { } lu && !string.IsNullOrWhiteSpace(lu.Device) && lu.Sn == probe.Id)
                    DeviceBox.Text = lu.Device;
                else if (_last is { Sn: not "" } && _last.Sn != probe.Id)
                    DeviceBox.Text = DefaultDevice;
            }
        }
        finally
        {
            _suppressUserEditTrack = false;
        }
    }

    /// <summary>后台枚举探针（J-Link DLL 定位 + USB 枚举），回 UI 线程更新状态行并预填 S/N。
    /// 通过 ScanDetailed() 精确区分「DLL 缺失 / 架构不匹配」与「DLL 已就绪但未检测到探针」。</summary>
    private async void DetectProbes()
    {
        var scan = await Task.Run(() => new RttBackend().ScanDetailed());
        if (!IsLoaded) return; // 弹窗已在后台检测期间关闭，不再触碰控件

        var probes = scan.Probes;
        if (probes.Count == 1)
        {
            ProbePickerBox.Visibility = Visibility.Collapsed;
            if (!_prefilled && !_snUserEdited && string.IsNullOrWhiteSpace(SnBox.Text))
            {
                _suppressUserEditTrack = true;
                try { SnBox.Text = probes[0].Id; } // 单探针自动填 S/N（绝不覆写用户已手改值）
                finally { _suppressUserEditTrack = false; }
            }
        }
        else if (probes.Count > 1)
        {
            ProbePickerBox.ItemsSource = probes;
            ProbePickerBox.Visibility = Visibility.Visible;
            var curSn = SnBox.Text.Trim();
            var matchIdx = -1;
            if (curSn.Length > 0)
            {
                for (var i = 0; i < probes.Count; i++)
                {
                    if (string.Equals(probes[i].Id, curSn, StringComparison.Ordinal)) { matchIdx = i; break; }
                }
            }
            if (matchIdx < 0 && !_prefilled && !_snUserEdited && !string.IsNullOrWhiteSpace(_last?.Sn))
            {
                for (var i = 0; i < probes.Count; i++)
                {
                    if (string.Equals(probes[i].Id, _last.Sn, StringComparison.Ordinal)) { matchIdx = i; break; }
                }
            }
            if (matchIdx >= 0)
            {
                ProbePickerBox.SelectedIndex = matchIdx;
            }
            else if (!_prefilled && !_snUserEdited && string.IsNullOrWhiteSpace(curSn))
            {
                ProbePickerBox.SelectedIndex = 0;
            }
            if (!_prefilled && !_deviceUserEdited && !_snUserEdited)
                ProbePickerBox.Focus();
        }
        else
        {
            ProbePickerBox.Visibility = Visibility.Collapsed;
        }

        // S/N 绑定的器件记忆：检测到的探针 = 上次用过的探针 → 自动带出该板的芯片型号（一键连接的关键）
        var sn = probes.Count == 1 ? probes[0].Id : SnBox.Text.Trim();
        if (!_prefilled && !_deviceUserEdited && probes.Count >= 1)
        {
            _suppressUserEditTrack = true;
            try
            {
                if (_last is { } lu && !string.IsNullOrWhiteSpace(lu.Device) && lu.Sn == sn)
                    DeviceBox.Text = lu.Device;                       // 同一探针 → 带出该板芯片
                else if (_last is { Sn: not "" } && _last.Sn != sn)
                    DeviceBox.Text = DefaultDevice;                   // 换了探针（=换板子）→ 回默认，不串配置
            }
            finally
            {
                _suppressUserEditTrack = false;
            }
        }

        if (!scan.DllLoaded)
        {
            var diag = string.IsNullOrWhiteSpace(scan.DiagnosticMessage)
                ? "未找到 J-Link 驱动 DLL（请安装 64 位 SEGGER J-Link 软件包）"
                : scan.DiagnosticMessage;
            Services.AppLog.Warn($"RTT 对话框：J-Link DLL 未就绪 — {diag}");
            ProbeStatus.SetResourceReference(TextBlock.ForegroundProperty, "DangerBrush");
            ProbeStatus.Text = $"J-Link DLL 未就绪：{diag}";
            return;
        }

        var names = string.Join("、", probes.Select(p => p.DisplayName));
        if (probes.Count > 1)
        {
            Services.AppLog.Info($"RTT 对话框：检测到 {probes.Count} 个 J-Link 探针（{names}）");
            ProbeStatus.SetResourceReference(TextBlock.ForegroundProperty, "OkBrush");
            ProbeStatus.Text = $"检测到 {probes.Count} 个探针：{names}（可在下方拉选或手填 S/N）";
        }
        else if (probes.Count == 1)
        {
            Services.AppLog.Info($"RTT 对话框：检测到 1 个 J-Link 探针（{names}）");
            ProbeStatus.SetResourceReference(TextBlock.ForegroundProperty, "OkBrush");
            ProbeStatus.Text = $"已就绪 · 检测到 {names}";
        }
        else
        {
            var diag = string.IsNullOrWhiteSpace(scan.DiagnosticMessage)
                ? "J-Link 驱动已就绪，但未检测到已连接的 USB 探针（请检查连接与供电，仍可尝试连接）"
                : $"{scan.DiagnosticMessage}（仍可尝试连接）";
            Services.AppLog.Info($"RTT 对话框：{diag}");
            ProbeStatus.SetResourceReference(TextBlock.ForegroundProperty, "WarnBrush");
            ProbeStatus.Text = diag;
        }
    }

    private void OnConnect(object sender, RoutedEventArgs e)
    {
        var device = DeviceBox.Text.Trim();
        if (device.Length == 0) { ShowErr("请输入 J-Link 器件名（小众芯片可用近似型号，见输入框提示）"); return; }
        if (!device.All(c => c < 128)) { ShowErr("器件名须为 ASCII"); return; }

        if (!int.TryParse(SpeedBox.Text.Trim(), out var speed) || speed is < 1000 or > 50000)
        { ShowErr("速度需为 1000–50000（kHz）"); return; }

        uint? sn = null;
        var snText = SnBox.Text.Trim();
        if (snText.Length > 0)
        {
            if (!uint.TryParse(snText, out var v))
            { ShowErr("探针 S/N 须为数字（留空 = 默认 USB 探针）"); return; }
            sn = v;
        }

        uint? addr = null;
        var addrText = AddrBox.Text.Trim();
        if (addrText.Length > 0)
        {
            var hex = addrText.StartsWith("0x", StringComparison.OrdinalIgnoreCase) ? addrText[2..] : addrText;
            if (!uint.TryParse(hex, System.Globalization.NumberStyles.HexNumber, null, out var a))
            { ShowErr("控制块地址须为十六进制（如 0x20000000），留空则自动搜索"); return; }
            addr = a;
        }

        Request = new RttConnectRequest(
            string.IsNullOrWhiteSpace(NameBox.Text) ? null : NameBox.Text.Trim(),
            device, speed, IfaceBox.SelectedIndex, ChannelBox.SelectedIndex,
            addr, SaveBox.IsChecked == true, sn, ResetBox.IsChecked != false);
        // 记忆本次参数（绑定探针 S/N：同一探针 = 同一块板子 = 同一芯片，下次一键连接）
        Services.RttLastUsedStore.Save(
            new Services.RttLastUsed(device, speed, IfaceBox.SelectedIndex, ChannelBox.SelectedIndex,
                ResetBox.IsChecked != false, snText));
        DialogResult = true;
    }

    private void ShowErr(string msg)
    {
        Err.Text = msg;
        Err.Visibility = Visibility.Visible;
    }
}
