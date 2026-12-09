# 第三方组件

本仓库的 .NET 依赖在构建时从 `nuget.org` 还原，各第三方组件保留其原有开源许可。以下清单按当前解决方案（`SerialTool.slnx`）的实际引用关系整理。

## 直接依赖（运行期）

| 组件 | 版本 | 许可 | 所属项目 | 用途 |
|---|---|---|---|---|
| CommunityToolkit.Mvvm | 8.4.2 | MIT | `SerialTool.App` | MVVM 源码生成（`ObservableObject`、`RelayCommand` 等） |
| ScottPlot.WPF | 5.1.59 | MIT | `SerialTool.App` | UART 时序波形与协议字段实时曲线绘制 |
| XTerm.NET | 2.0.2 | MIT | `SerialTool.App` | VT100/xterm 终端状态机与滚回缓冲区仿真 |
| RJCP.SerialPortStream | 3.0.5 | MS-PL | `SerialTool.Backends` | 串口收发、参数热切换与 RTS/DTR/CTS/DSR 信号线访问 |
| SSH.NET | 2026.0.0 | MIT | `SerialTool.Backends` | SSH 交互式 Shell、密码/私钥/Keyboard-Interactive 认证与主机指纹校验 |
| System.Management | 10.0.11 | MIT | `SerialTool.Backends` | 通过 Windows WMI 查询串口友好设备名称 |

## 主要传递依赖（运行期）

| 组件 | 版本 | 许可 | 引入来源 | 说明 |
|---|---|---|---|---|
| ScottPlot | 5.1.59 | MIT | `ScottPlot.WPF` | 图表绘图核心引擎 |
| SkiaSharp / SkiaSharp.Views.WPF / SkiaSharp.Views.Desktop.Common / SkiaSharp.HarfBuzz / SkiaSharp.NativeAssets.Win32 | 3.119.0 | MIT（内嵌 Skia/ANGLE 等见包内 `THIRD-PARTY-NOTICES.txt`） | `ScottPlot.WPF`、`ScottPlot` | 2D 图形渲染后端与 Windows 原生库 `libSkiaSharp.dll` |
| HarfBuzzSharp / HarfBuzzSharp.NativeAssets.Win32 | 8.3.1.1 | MIT（内嵌 HarfBuzz 见包内 `THIRD-PARTY-NOTICES.txt`） | `ScottPlot`（经 `SkiaSharp.HarfBuzz`） | 文本字形塑形与 Windows 原生库 `libHarfBuzzSharp.dll` |
| OpenTK（含 `OpenTK.*` 子包） / OpenTK.GLWpfControl | 4.9.4 / 4.3.3 | MIT | `ScottPlot.WPF` | OpenGL WPF 托管绑定 |
| OpenTK.redist.glfw | 3.4.0.44 | zlib | `OpenTK`（经 `OpenTK.Windowing.GraphicsLibraryFramework`） | Windows 原生库 `glfw3.dll`（许可原文见包内 `COPYING.md`） |
| BouncyCastle.Cryptography | 2.7.0 | MIT | `SSH.NET` | SSH 密钥解析与密码学算法支持 |
| RJCP.IO.Device / RJCP.IO.Buffer / RJCP.Core.Environment / RJCP.Core.SysCompat / RJCP.Diagnostics.Trace | 0.2.1–0.8.4 | MIT | `RJCP.SerialPortStream` | 底层设备信息与串口缓冲支持库 |
| Microsoft.Extensions.Logging.Abstractions / Microsoft.Extensions.DependencyInjection.Abstractions | 10.0.0 | MIT | `RJCP.SerialPortStream`、`SSH.NET` | .NET 标准日志与依赖注入抽象 |
| System.CodeDom | 10.0.11 | MIT | `System.Management` | .NET 代码对象模型支持库 |

## 测试依赖（仅测试工程）

| 组件 | 版本 | 许可 | 所属项目 | 用途 |
|---|---|---|---|---|
| xunit | 2.9.3 | Apache-2.0 | `SerialTool.Core.Tests` | 单元测试框架 |
| xunit.runner.visualstudio | 3.1.4 | Apache-2.0 | `SerialTool.Core.Tests` | 测试运行器适配器 |
| Microsoft.NET.Test.Sdk | 17.14.1 | MIT | `SerialTool.Core.Tests` | .NET 测试宿主与执行框架（传递引入 `Newtonsoft.Json 13.0.3` 等 MIT 组件） |
| coverlet.collector | 6.0.4 | MIT | `SerialTool.Core.Tests` | 代码覆盖率采集器 |

## 外部与系统组件（不随仓库分发）

| 组件 | 获取方式 | 说明 |
|---|---|---|
| SEGGER J-Link DLL（64 位 `JLink_x64.dll` / `JLinkARM.dll`） | 用户自行安装 64 位 SEGGER J-Link 驱动或放置于程序目录 | 仅 RTT 终端会话在运行时通过 `NativeLibrary.Load` 动态加载（不兼容 32 位 DLL）；按 SEGGER 许可要求不随本仓库或单文件发行包分发 |
| Windows 系统动态库（`kernel32.dll`、`user32.dll`、`dwmapi.dll`、`dbghelp.dll`） | Windows 10 / 11 系统自带 | 用于 ConPTY 本地伪终端、USB 设备热插拔通知、Windows 11 DWM 原生圆角与崩溃/挂起 MiniDump 转储 |

另注：`legacy/` 目录保存早期 Go 原型代码归档（`legacy/go.mod`），不参与当前 .NET 解决方案的编译、测试与发行打包。
