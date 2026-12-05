using System.Windows;
using SerialTool.Backends.Ssh;
namespace SerialTool.App;

/// <summary>SSH 主机指纹确认对话框（TOFU 首次连接 / 指纹变更警告）。
/// 连接流程中同步 ShowDialog，关闭即回写 <see cref="SshHostKeyChallenge.Accepted"/>。</summary>
public partial class HostKeyConfirmWindow : Window
{
    private readonly SshHostKeyChallenge _challenge;
    private int _copyHintVersion;

    public HostKeyConfirmWindow(SshHostKeyChallenge challenge)
    {
        InitializeComponent();
        Services.WindowChromeHelper.EnableRoundedCorners(this);
        _challenge = challenge;
        DataContext = challenge;

        HostText.Text = $"{challenge.Host}:{challenge.Port}";
        AlgoText.Text = $"{challenge.Algorithm}";
        FpText.Text = challenge.FingerprintSha256;
        Md5Text.Text = $"MD5: {challenge.FingerprintMd5}";

        if (challenge.Changed)
        {
            Headline.Text = "警告：服务器指纹已变化";
            Warn.Visibility = Visibility.Visible;
            Warn.Text = "该主机的指纹与已保存记录不一致！可能是服务器重装/更换密钥，也可能是中间人攻击。"
                       + "请确认网络环境可信后再决定是否继续。";
            // 指纹变更警告时把默认回车安全切回「拒绝」，防止误按 Enter 覆盖旧指纹
            AcceptBtn.IsDefault = false;
            RejectBtn.IsDefault = true;
            Loaded += (_, _) => RejectBtn.Focus();
        }
    }

    private async void OnCopyFingerprint(object sender, RoutedEventArgs e)
    {
        var text = $"SHA256: {_challenge.FingerprintSha256}{Environment.NewLine}MD5: {_challenge.FingerprintMd5}";
        var copied = false;
        for (var attempt = 0; attempt < 3; attempt++)
        {
            try
            {
                Clipboard.SetText(text);
                copied = true;
                break;
            }
            catch (Exception) when (attempt < 2)
            {
                Thread.Sleep(20);
            }
            catch (Exception ex)
            {
                Services.AppLog.Warn("复制主机指纹到剪贴板失败", ex);
            }
        }

        var ver = ++_copyHintVersion;
        CopyFpLabel.Text = copied ? "已复制" : "复制失败";
        await Task.Delay(1600);
        if (IsLoaded && ver == _copyHintVersion)
            CopyFpLabel.Text = "复制指纹";
    }

    private void OnAccept(object sender, RoutedEventArgs e)
    {
        _challenge.Accepted = true;
        DialogResult = true;
    }

    private void OnReject(object sender, RoutedEventArgs e)
    {
        _challenge.Accepted = false;
        DialogResult = false;
    }
}
