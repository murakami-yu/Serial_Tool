using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SerialTool.Core;

namespace SerialTool.App.ViewModels;

/// <summary>一条待发送帧：内容 + 模式 + 循环周期（0/关闭表示仅手动）。</summary>
public partial class SendFrameViewModel : ObservableObject
{
    private readonly MainViewModel _owner;

    [ObservableProperty]
    private string _content = string.Empty;

    /// <summary>帧备注：用户注释这条帧的用途。</summary>
    [ObservableProperty]
    private string _note = string.Empty;

    [ObservableProperty]
    private bool _isHex = true;

    /// <summary>循环周期（毫秒），仅循环开启时生效。</summary>
    [ObservableProperty]
    private int _periodMs = 1000;

    [ObservableProperty]
    private bool _isCyclic;

    /// <summary>行号（1 起，集合变动时由 MainViewModel 重排）。</summary>
    [ObservableProperty]
    private int _index;

    /// <summary>HEX 模式下存在非法字符（如 G-Z、符号）时为 true，触发红框警告。</summary>
    public bool IsInvalidHex { get; private set; }

    /// <summary>HEX 模式下仅末尾奇数位未补齐（无非法字符）时为 true，不触发红框警告。</summary>
    public bool IsIncompleteHex { get; private set; }

    /// <summary>HEX 校验失败或待补齐的中文原因，合法或非 HEX 模式时为空串。</summary>
    public string ValidationError { get; private set; } = string.Empty;

    /// <summary>下次应发送时刻（循环调度用，不通知 UI）。</summary>
    public DateTime NextDue;

    private byte[]? _cachedPayloadBytes;
    private int _cachedLineEndingIndex = -2;
    private bool _payloadDirty = true;

    public SendFrameViewModel(MainViewModel owner)
    {
        _owner = owner;
        RecomputeValidation(notify: false);
    }

    partial void OnContentChanged(string value)
    {
        _payloadDirty = true;
        RecomputeValidation(notify: true);
    }

    partial void OnIsHexChanged(bool value)
    {
        _payloadDirty = true;
        RecomputeValidation(notify: true);
    }

    /// <summary>获取或按需构建已编码的发送字节（内容/模式/行尾未变时零分配直接复用缓存数组）。</summary>
    internal byte[]? GetOrBuildPayloadBytes(int txLineEndingIndex, string lineEnding)
    {
        var keyIdx = IsHex ? -1 : txLineEndingIndex;
        if (!_payloadDirty && _cachedLineEndingIndex == keyIdx)
            return _cachedPayloadBytes;

        byte[]? built = null;
        if (IsHex)
        {
            if (Hex.TryParse(Content, out var hexBytes) && hexBytes.Length > 0)
                built = hexBytes;
        }
        else if (!string.IsNullOrEmpty(Content))
        {
            var payload = MainViewModel.UnescapeText(Content) + lineEnding;
            var utf8 = System.Text.Encoding.UTF8.GetBytes(payload);
            if (utf8.Length > 0)
                built = utf8;
        }

        _cachedPayloadBytes = built;
        _cachedLineEndingIndex = keyIdx;
        _payloadDirty = false;
        return built;
    }

    private void RecomputeValidation(bool notify)
    {
        var invalid = false;
        var incomplete = false;
        var errText = string.Empty;

        if (IsHex && !string.IsNullOrWhiteSpace(Content))
        {
            var diag = Hex.Diagnose(Content);
            if (diag.HasInvalidChar)
            {
                invalid = true;
                errText = diag.ErrorMessage ?? "HEX 格式无效";
            }
            else if (diag.HasOddNibble)
            {
                incomplete = true;
                errText = "末尾奇数位，请再输入 1 位 HEX 补齐字节";
            }
        }

        var invalidChanged = IsInvalidHex != invalid;
        var incompleteChanged = IsIncompleteHex != incomplete;
        var errChanged = ValidationError != errText;

        IsInvalidHex = invalid;
        IsIncompleteHex = incomplete;
        ValidationError = errText;

        if (!notify) return;
        if (invalidChanged) OnPropertyChanged(nameof(IsInvalidHex));
        if (incompleteChanged) OnPropertyChanged(nameof(IsIncompleteHex));
        if (errChanged) OnPropertyChanged(nameof(ValidationError));
    }

    [RelayCommand]
    private void Send() => _owner.SendFrame(this);
}
