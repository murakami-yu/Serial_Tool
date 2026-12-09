# 构建说明

仅支持在 Windows x64 上构建与运行，发行产物为免安装自包含单文件程序 `SerialTool.exe`。

## 1. 环境

| 工具 | 版本要求 | 说明 |
|---|---|---|
| Windows | 10 / 11 x64 | 本地 ConPTY 终端需 Windows 10 1809 及以上；DWM 原生圆角窗口需 Windows 11 |
| .NET SDK | 10.0（当前开发验证版本 `10.0.401`） | 目标框架为 `net10.0`（Core）与 `net10.0-windows`（App / Backends / Tests） |
| Visual Studio | 2026（可选） | 需安装「.NET 桌面开发」工作负载，可直接打开 `SerialTool.slnx` |
| PowerShell | Windows PowerShell 5.1 或 PowerShell 7 | 用于执行单文件发布脚本 `scripts/publish.ps1` |
| SEGGER J-Link 驱动 | 任意 64 位版本（可选） | 仅开发或运行 RTT 会话时需要 `JLink_x64.dll` / `JLinkARM.dll`，不参与编译 |

首次构建时会从 `nuget.org` 自动还原项目依赖包，需要可访问 NuGet 官方源的网络环境。若当前 shell 的 `PATH` 未包含 `dotnet`，可显式调用 `C:\Program Files\dotnet\dotnet.exe`。

## 2. 编译与运行

在仓库根目录执行构建：

```powershell
dotnet build SerialTool.slnx -c Debug
dotnet build SerialTool.slnx -c Release
```

直接启动桌面主程序：

```powershell
dotnet run --project src/SerialTool.App
```

也可以在 Visual Studio 中打开解决方案文件 `SerialTool.slnx` 进行调试。首次还原或构建时出现的 `NU1701`（针对传递依赖 `SkiaSharp.Views.WPF 3.119.0`）为已知上游兼容提示，属正常现象。

## 3. 测试

运行全部单元测试（涵盖核心协议解析、校验算法、流式解码、波形重解码、筛选与查找、在线更新引擎、后端生命周期及 WPF 控件/视图模型回归测试）：

```powershell
dotnet test tests/SerialTool.Core.Tests
```

## 4. 单文件发布

执行仓库自带发布脚本生成免安装自包含单文件产物：

```powershell
./scripts/publish.ps1
```

若需要构建预发布标签版本，可附加 `-ReleaseLabel` 参数（仅覆盖输出目录名与程序集 `InformationalVersion`）：

```powershell
./scripts/publish.ps1 -ReleaseLabel 1.7.5-preview.1
```

发布行为说明：

- 版本号自动读取自 `src/SerialTool.App/SerialTool.App.csproj` 中的 `<Version>`。
- 输出路径为 `dist/v<版本号或标签>/SerialTool.exe`（重复发布同版本号或标签时自动追加 `_yyyyMMdd_HHmmss` 后缀，不覆盖历史产物），并在 `dist/LATEST.txt` 记录最新输出目录。
- 发布参数固定启用 `--self-contained`、`PublishSingleFile=true`、`PublishReadyToRun=true`、`EnableCompressionInSingleFile=true` 与 `IncludeNativeLibrariesForSelfExtract=true`。
- **切勿开启 `PublishTrimmed`**：WPF 不支持裁剪，开启会导致单文件程序启动崩溃。

## 5. 目录结构

| 目录 / 文件 | 内容 |
|---|---|
| `SerialTool.slnx` | .NET 10 解决方案文件 |
| `src/SerialTool.App/` | WPF 桌面主程序（四视图界面、自定义控件、主题外观、ConPTY、在线自更新、日志与配置存储） |
| `src/SerialTool.Core/` | 零外部依赖核心库（HEX 工具、校验算法、协议帧解析、流式解码、筛选与查找、波形与曲线求值、SemVer 更新解析） |
| `src/SerialTool.Backends/` | 统一 `IBusBackend` 硬件与网络通信层（串口、TCP、SSH、Telnet、SEGGER RTT） |
| `tests/SerialTool.Core.Tests/` | xUnit 自动化单元测试工程 |
| `scripts/` | 单文件发布脚本 `publish.ps1` 与端到端辅助检查脚本 |
| `Docs/` | 架构设计、技术调研、帧解析使用指导与 UI 重构决策文档 |
| `legacy/` | 早期原型代码归档（不纳入 `SerialTool.slnx` 构建） |
