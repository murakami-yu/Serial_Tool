using System.Runtime.InteropServices;
using System.Windows;
using SerialTool.App.Services;

namespace SerialTool.App;

/// <summary>
/// Interaction logic for App.xaml
/// </summary>
public partial class App : Application
{
    /// <summary>命令行传入 --enable-crash-test 时允许 Ctrl+Alt(+Shift)+F12 免二次确认直触自检。</summary>
    public static bool CrashTestEnabled { get; private set; }

    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);
        CrashTestEnabled = e.Args.Any(a => string.Equals(a, "--enable-crash-test", StringComparison.OrdinalIgnoreCase));
        // 崩溃/卡死诊断最先装：挂起看门狗 + 全局异常 → Logs/crash/（.log + .dmp 自转储）
        Services.CrashLogger.Install();
        // 运行日志：启动横幅（InformationalVersion/环境/PID）→ Logs/app/app_yyyyMMdd.log；与崩溃诊断互补
        var v = Services.CrashLogger.GetAppVersionString();
        Services.AppLog.Info($"===== 启动 v{v} | {Environment.OSVersion} | {RuntimeInformation.FrameworkDescription}" +
                             $" | PID {Environment.ProcessId} | 基目录 {AppContext.BaseDirectory} =====");

        // 自更新命令行配置与旧版 .old 残留文件静默清理（异步后台执行，零阻塞冷启动）
        Services.UpdateService.Instance.ConfigureCommandLineArgs(e.Args);
        Services.UpdateInstaller.HandleStartupCleanup(e.Args, Services.UpdateService.Instance.CurrentVersion);
        Exit += (_, _) =>
        {
            WindowCoordinator.Instance.CloseAllForExit();
            Services.ConfigStorage.FlushAllPending();
            Services.AppLog.Info("正常退出");
            Services.UpdateService.Instance.CommitPendingUpdateOnProcessExit();
            Services.AppLog.Flush();
        };
        // J-Link 原生层消息（被抑制的 DLL 弹窗文本等，多来自其内部线程）→ 运行日志留痕。
        SerialTool.Backends.Rtt.RttBackend.JLinkLog += msg => Services.AppLog.Warn($"[J-Link] {msg}");

        // 26+ 令牌主题画刷：启动即全量应用默认 iOS 浅色，后续属性变动实时整实例替换级联四窗。
        Appearance.Instance.ApplyAllToApplication(this);
        Appearance.Instance.PropertyChanged += (_, a) =>
            Appearance.Instance.ApplyPropertyToApplication(this, a.PropertyName);
    }
}
