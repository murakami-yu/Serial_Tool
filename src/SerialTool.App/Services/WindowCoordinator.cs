namespace SerialTool.App.Services;

/// <summary>单窗内置五视图标识（与顶部切换器「调试 / 终端 / 图表 / 模板 / 工具」0..4 一一对应）。</summary>
public enum AppWindowKind
{
    Debug = 0,
    Terminal = 1,
    Chart = 2,
    Template = 3,
    Tools = 4
}

/// <summary>单窗多视图导航协调器：在唯一主窗口内原地切换「调试 / 终端 / 图表 / 模板 / 工具」，不弹出新顶层窗口。</summary>
public sealed class WindowCoordinator
{
    public static WindowCoordinator Instance { get; } = new();

    private WindowCoordinator() { }

    /// <summary>当前激活视图（默认 Debug 调试视图）。</summary>
    public AppWindowKind ActiveView { get; private set; } = AppWindowKind.Debug;

    /// <summary>视图切换后触发，供 MainWindow 切换内容宿主、AppTitleBar 同步顶部滑块。</summary>
    public event Action<AppWindowKind>? ActiveViewChanged;

    /// <summary>切换到目标视图（原地切换，不创建新窗口）。</summary>
    public void NavigateTo(AppWindowKind target, AppWindowKind? from = null)
    {
        if (ActiveView == target)
        {
            ActiveViewChanged?.Invoke(target);
            return;
        }
        ActiveView = target;
        ActiveViewChanged?.Invoke(target);
    }

    /// <summary>应用退出钩子（单窗模式下各子视图由 MainWindow.Closed 统一 Dispose）。</summary>
    public void CloseAllForExit() { }
}
