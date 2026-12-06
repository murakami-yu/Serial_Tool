using CommunityToolkit.Mvvm.ComponentModel;
using SerialTool.Core;
using SerialTool.Core.Framing;

namespace SerialTool.App.ViewModels;

/// <summary>
/// 一条自动应答规则（可编辑）+ 命中计数（运行时统计）+ 实时 HEX 校验状态。
/// Snapshot 为配置不可变副本：匹配逻辑只读快照，与 UI 编辑解耦；命中计数与校验派生属性变化不触发保存。
/// </summary>
public partial class AutoReplyViewModel : ObservableObject
{
    [ObservableProperty]
    private bool _enabled = true;

    [ObservableProperty]
    private string _name = "reply1";

    /// <summary>限定来源模板名，空 = 任意模板。</summary>
    [ObservableProperty]
    private string _template = string.Empty;

    /// <summary>命令域前缀（HEX 文本），空 = 不过滤。</summary>
    [ObservableProperty]
    private string _commandHex = string.Empty;

    /// <summary>帧内任意位置子串（HEX 文本），空 = 不过滤。</summary>
    [ObservableProperty]
    private string _matchHex = string.Empty;

    /// <summary>回复帧全文（HEX 文本）。</summary>
    [ObservableProperty]
    private string _replyHex = string.Empty;

    /// <summary>命中后延迟发送毫秒数（调度粒度 50ms）。</summary>
    [ObservableProperty]
    private int _delayMs;

    /// <summary>仅首次命中生效（命中后自动禁用，防握手类指令重复应答）。</summary>
    [ObservableProperty]
    private bool _once;

    /// <summary>命中计数（仅 UI 显示，不持久化）。</summary>
    [ObservableProperty]
    private long _hitCount;

    /// <summary>回复 HEX 存在非法字符或已启用但回复为空时为 true（奇数未补齐仅划下划线，不触发整框红警）。</summary>
    public bool IsInvalidReplyHex { get; private set; }

    /// <summary>回复 HEX 校验失败或待补齐的中文原因，合法时为空串。</summary>
    public string ValidationError { get; private set; } = string.Empty;

    /// <summary>规则是否真正处于有效激活态（已启用且回复/过滤 HEX 全部合法且回复非空）。</summary>
    public bool IsEffectivelyActive { get; private set; }

    /// <summary>预解析缓存的回复字节数组（合法且非空时有效，供自动应答热路径零分配复用）。</summary>
    public byte[] CachedReplyBytes { get; private set; } = Array.Empty<byte>();

    private long _pendingHits;
    internal long LastLogTick;
    internal int SuppressedLogCount;

    /// <summary>配置快照：任意配置属性变更后重建（命中计数与派生校验态除外）。</summary>
    public AutoReplyRule Snapshot { get; private set; }

    /// <summary>配置变化通知（MainViewModel 订阅：HEX 合法性提示 + 自动保存）。</summary>
    public event Action<AutoReplyViewModel>? ConfigChanged;

    public AutoReplyViewModel()
    {
        Snapshot = BuildSnapshot();
        RecomputeValidation(notify: false);
    }

    /// <summary>清空命中计数（不触发配置落盘）。</summary>
    public void ResetHitCount()
    {
        _pendingHits = 0;
        HitCount = 0;
    }

    internal long IncrementPendingHit()
    {
        _pendingHits++;
        return HitCount + _pendingHits;
    }

    internal void FlushPendingHits()
    {
        if (_pendingHits == 0) return;
        var delta = _pendingHits;
        _pendingHits = 0;
        HitCount += delta;
    }

    protected override void OnPropertyChanged(System.ComponentModel.PropertyChangedEventArgs e)
    {
        base.OnPropertyChanged(e);
        if (e.PropertyName is nameof(HitCount)
            or nameof(IsInvalidReplyHex)
            or nameof(ValidationError)
            or nameof(IsEffectivelyActive))
            return; // 运行时统计与派生校验态不算配置变化

        RecomputeValidation(notify: true);
        Snapshot = BuildSnapshot();
        ConfigChanged?.Invoke(this);
    }

    private void RecomputeValidation(bool notify)
    {
        var replyDiag = Hex.Diagnose(ReplyHex);
        var cmdDiag = string.IsNullOrWhiteSpace(CommandHex)
            ? new HexDiagnostic(true, false, false, 0, null, Array.Empty<HexErrorSpan>())
            : Hex.Diagnose(CommandHex);
        var matchDiag = string.IsNullOrWhiteSpace(MatchHex)
            ? new HexDiagnostic(true, false, false, 0, null, Array.Empty<HexErrorSpan>())
            : Hex.Diagnose(MatchHex);

        var replyEmpty = string.IsNullOrWhiteSpace(ReplyHex) || replyDiag.ByteCount == 0 && !replyDiag.HasInvalidChar && !replyDiag.HasOddNibble;
        var replyRedWarn = replyDiag.HasInvalidChar || (Enabled && replyEmpty);

        string errText;
        if (replyDiag.HasInvalidChar)
            errText = $"回复 HEX 无效：{replyDiag.ErrorMessage}";
        else if (replyDiag.HasOddNibble)
            errText = "回复 HEX 末尾奇数位，请再输入 1 位补齐字节";
        else if (replyEmpty)
            errText = "回复 HEX 不能为空";
        else
            errText = string.Empty;

        var allValid = replyDiag.IsValid && !replyEmpty && cmdDiag.IsValid && matchDiag.IsValid;
        var active = Enabled && allValid;
        CachedReplyBytes = allValid && Hex.TryParse(ReplyHex, out var replyBytes) && replyBytes.Length > 0
            ? replyBytes
            : Array.Empty<byte>();

        var invalidChanged = IsInvalidReplyHex != replyRedWarn;
        var errChanged = ValidationError != errText;
        var activeChanged = IsEffectivelyActive != active;

        IsInvalidReplyHex = replyRedWarn;
        ValidationError = errText;
        IsEffectivelyActive = active;

        if (!notify) return;
        if (invalidChanged) OnPropertyChanged(nameof(IsInvalidReplyHex));
        if (errChanged) OnPropertyChanged(nameof(ValidationError));
        if (activeChanged) OnPropertyChanged(nameof(IsEffectivelyActive));
    }

    private AutoReplyRule BuildSnapshot() => new()
    {
        Name = Name,
        Enabled = Enabled,
        Template = Template,
        CommandHex = CommandHex,
        MatchHex = MatchHex,
        ReplyHex = ReplyHex,
        DelayMs = DelayMs,
        Once = Once,
    };
}
