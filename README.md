# Serial Tool

Windows 10/11 专用通用串口与多协议调试工具，采用单窗口五视图架构，集成串口与网络收发调试、协议帧解析、VT 终端仿真、时序波形与字段实时曲线以及内置嵌入式开发工具箱能力。

发行版采用自包含单文件程序（`SerialTool.exe`），零外部运行时依赖，免安装双击即用。

**当前公开版本：v1.8.5** · [官方高速镜像下载 (Windows x64)](https://app.cor2m4tes.com/serial-tool/latest/SerialTool.exe) · [GitHub Releases 下载](https://github.com/murakami-yu/Serial_Tool/releases/download/v1.8.5/SerialTool.exe) · [版本说明](https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.8.5) · [构建说明](BUILDING.md)

## 功能

- **多协议连接与热切换**：支持 UART / RS232 / RS485 串口（WMI 友好设备名识别、USB 热插拔自动刷新、自定义波特率、RTS/DTR 控制与 CTS/DSR 电平指示、断线自动重连）、TCP 透传与 SSH 交互连接，已连接状态下支持参数与通道热切换。
- **串口收发与自动化调试**：支持文本与 HEX 双模式显示和发送、UTF-8 / GBK 自动及手动流式解码、HEX 实时分组格式化与非法字符/奇数位校验提示、定时发送、多帧循环发送、发送历史与按规则触发的自动应答，支持超时分帧、实时收发速率统计与会话日志异步落盘。
- **接收筛选与双重高亮查找**：支持文本与 HEX 字节双模式实时筛选（「仅看匹配 / 高亮全部」切换），以及独立浮动查找（`Ctrl+F`，区分大小写、带 ReDoS 防护的正则表达式与跨分隔符智能 HEX 匹配），筛选与查找采用独立双层高亮叠显。
- **协议帧解析与模板工作室**：内置可视化协议模板编辑器与实时报文测试台，支持二进制与 ASCII 协议，提供按长度域、固定长度、帧尾扫描与空闲超时四种定界方式及多模板并行仲裁，内置 XOR、Sum8、CRC-8、CRC-16（Modbus / CCITT-FALSE）与 CRC-32 查表校验，支持载荷子字段物理量解码（`u8` / `i8` / `u16` / `i16` / `u32` / `i32` / `f32` / `ascii`）。
- **多会话终端与 SEGGER RTT**：内置原生 WPF 自绘 VT100/xterm 终端，支持主连接透传监控、本地 PowerShell / CMD（ConPTY）、SSH（密码、OpenSSH/PEM 私钥、Keyboard-Interactive 认证与主机指纹 TOFU 校验）、Telnet（RFC 854 IAC 协商）及 J-Link SEGGER RTT 会话，支持多标签管理、会话收藏、UTF-8 / GB18030 编码切换、中文 IME 光标跟随、滚回搜索、实时时间戳、会话日志与滚回导出。
- **时序波形与字段实时曲线**：提供逻辑分析仪式 UART 8N1 逐位方波时序图（支持手动波特率重解码与帧错误检出）以及协议帧字段实时物理量曲线，支持悬停十字游标与锚点差值测量（时间差、等效频率与幅值差），支持导出 CSV 与高清 PNG。
- **内置嵌入式开发工具箱**：顶栏一键切入（`Alt+5`）的纯独立第五视图，提供 7 大常用嵌入式开发工具（ASCII / UTF-8 / GBK 文本与 HEX / C 数组 / Base64 互转、16 种常用校验和与 Rocksoft 自定义 CRC、8–64 位四进制同步与交互式位图/位段提取、IEEE-754 浮点四字节序与位域解剖、时间戳 / 6–7 字节 BCD RTC 互转与 128 项 ASCII 速查表、Modbus RTU/TCP 帧构造反解与 UART 耗时/T3.5/MCU 波特率误差计算、RGB565 颜色/ADC 分压/IPv4 CIDR 与 MAC 字节换算），统一支持一键复制与界面偏好记忆。
- **外观定制与性能模式**：采用 Windows 11 DWM 原生圆角单主窗，顶栏原地切换「调试 / 终端 / 图表 / 模板 / 工具」五视图；内置 6 套主题预设、52 项支持透明通道（`#AARRGGBB`）的全元素实时调色与全局字体字号联动，并提供自动 / 标准 / 省电三档性能配置。
- **多源在线自更新与运行诊断**：内置支持用户自由切换下载源的在线更新引擎（`自动（优先官方镜像 app.cor2m4tes.com，失败自动回退 GitHub）` / `仅官方镜像` / `仅 GitHub Releases`），配合 ETag 条件请求、流式 SHA-256 与 PE64 完整性校验及无黑框 NTFS 原子替换重启；集成按天滚动的运行日志、全局异常捕获与 UI 挂起看门狗（支持自动生成 `.dmp` 线程转储）。
- **反馈与诊断日志**：标题栏内嵌「提交日志 / 意见反馈」双页签浮层，自动提示未读崩溃与卡顿日志，支持自动隐私脱敏、脱敏摘要预览与免登录 HTTP 一键直传（「一键提交日志」自动打包 `.zip` 直传、「提交反馈」JSON 直传，内置服务器地址配置与连通性测试，配套零费用 Cloudflare Workers 中转服务端 [`server/cloudflare-worker/`](server/cloudflare-worker/)）；同时保留离线导出 `.zip` 诊断包（`.dmp` 与会话日志按需勾选）、复制摘要 / Markdown 与打开日志目录作为断网兜底。

## 技术

| 领域 | 技术选型 |
|---|---|
| 语言与运行时 | C# / .NET 10（`net10.0` / `net10.0-windows`），自包含单文件 + ReadyToRun 预编译分发 |
| 桌面界面与架构 | WPF + CommunityToolkit.Mvvm 8.4.2（MVVM 架构、细线矢量图标字典、动态画刷实时换肤） |
| 串口与设备监听 | RJCP.SerialPortStream 3.0.5 + System.Management 10.0.11（WMI 设备名）+ Win32 `WM_DEVICECHANGE` 热插拔 |
| 网络与远程协议 | `System.Net.Sockets`（TCP 透传、Telnet RFC 854 IAC 协商）+ SSH.NET 2026.0.0（交互式 Shell 与 TOFU 指纹校验） |
| 终端仿真与本地 Shell | XTerm.NET 2.0.2（状态机引擎 + WPF `DrawingVisual` 三层脏行自绘）+ Windows ConPTY（P/Invoke 托管 PowerShell / CMD） |
| J-Link RTT 通信 | `NativeLibrary` 动态加载 64 位 `JLink_x64.dll` / `JLinkARM.dll`（运行时定位，进程级常驻串行调用） |
| 波形与曲线渲染 | ScottPlot.WPF 5.1.59（基于 SkiaSharp，常驻 `SignalXY` 零大对象堆原位更新） |
| 核心解析引擎 | 纯 C# 零外部依赖核心库（`Span<T>`、`SearchValues`、`System.Text.Json`，涵盖帧状态机、查表校验、流式解码、波形重解码、过滤查找与嵌入式工具算法库） |
| 异步存储与运行保障 | `Channel<T>` 异步日志批量落盘、防抖原子配置写盘与损坏备份、按天滚动运行日志、`dbghelp.dll` 崩溃/挂起自转储 |
| 系统集成与在线更新 | Windows 11 DWM 原生圆角与沉浸式主题（`dwmapi.dll`）、`WindowChrome` 分屏贴靠、官方镜像（`app.cor2m4tes.com`）与 GitHub Releases 双源 ETag 增量检测、流式 SHA-256 + PE64 校验与 NTFS 原位替换 |
| 测试框架 | xUnit 2.9.3（覆盖核心解析、后端生命周期与 WPF 控件/视图模型回归测试） |

完整的第三方开源组件版本与许可明细见 [`THIRD-PARTY.md`](THIRD-PARTY.md)。

## 目录

| 入口 | 内容 |
|---|---|
| [`src/`](src/) | 应用主程序（`SerialTool.App`）、核心解析库（`SerialTool.Core`）与硬件/通信后端（`SerialTool.Backends`） |
| [`tests/`](tests/) | xUnit 单元测试套件（`SerialTool.Core.Tests`） |
| [`server/`](server/) | 零费用 Cloudflare Workers 免登录日志与反馈直传中转服务端（`server/cloudflare-worker/`） |
| [`scripts/`](scripts/) | 单文件发布脚本（`publish.ps1`）与辅助验证工具 |
| [`Docs/`](Docs/) | 架构设计、帧解析指导与界面决策文档索引 |
| [`legacy/`](legacy/) | 早期原型代码归档（不参与当前构建） |
| [`BUILDING.md`](BUILDING.md) | 环境要求、编译、测试与单文件发布说明 |
| [`THIRD-PARTY.md`](THIRD-PARTY.md) | 第三方组件清单、许可与外部运行库说明 |

## 外部运行库

RTT 终端会话需要本机提供 64 位 SEGGER `JLink_x64.dll`（或 64 位 `JLinkARM.dll`，32 位版本与本 64 位程序不兼容）。受 SEGGER 许可要求限制，该动态库不随本仓库或单文件发行包分发；程序运行时按「程序所在目录 → 系统注册表 → 环境变量 `SEGGER_JLINK_ROOT_PATH` → `Program Files` / `Program Files (x86)` / `%LOCALAPPDATA%\Programs` 下的 `SEGGER\JLink*`」顺序自动探测加载，未安装 J-Link 驱动不影响串口、TCP、SSH、Telnet 与本地终端等其他功能。

## 构建

见 [`BUILDING.md`](BUILDING.md)。
