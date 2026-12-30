# 第三方组件

本仓库的 Rust 依赖由根目录 `Cargo.toml` 声明并经 `Cargo.lock` 精确锁定，各第三方开源组件保留其原有许可。以下清单按当前 Cargo Workspace 的实际直接依赖整理。

## 直接依赖（运行期）

| 组件 | 版本 | 许可 | 主要所属 crate | 用途 |
|---|---|---|---|---|
| `egui` / `eframe` | 0.38 | MIT OR Apache-2.0 | `serialtool-ui`、`serialtool-app` | 即时模式原生桌面界面框架与窗口/渲染宿主（默认 `glow` OpenGL 后端，可选 `wgpu`，启用 `egui` 的 `experimental` 特性以统一输入框样式，通过 `eframe/clipboard` 接入 Windows 系统剪贴板） |
| `alacritty_terminal` | 0.26 | Apache-2.0 | `serialtool-app` | VT100/xterm 终端状态机、ANSI 解析与滚回缓冲 |
| `serial2` | 0.2.41 | BSD-2-Clause | `serialtool-backends` | 串口句柄打开与底层 I/O（配合 Win32 DCB 扩展与 `CancelSynchronousIo` 中断） |
| `russh` | 0.52 | Apache-2.0 | `serialtool-backends` | 纯 Rust 异步 SSH 客户端（密码、OpenSSH/PEM 私钥、Keyboard-Interactive 认证、TOFU 主机指纹校验与 PTY 交互） |
| `tokio` | 1.x | MIT | `serialtool-backends`、`serialtool-platform`、`serialtool-app` | 多线程异步 I/O 运行时（TCP、Telnet、SSH、HTTP 更新与诊断提交） |
| `reqwest` | 0.12 | MIT OR Apache-2.0 | `serialtool-platform` | HTTPS 客户端（基于 `rustls-tls`，支持在线更新多源探测、流式下载与诊断直传） |
| `windows` | 0.101.0 | MIT OR Apache-2.0 | `serialtool-platform`、`serialtool-backends` | Microsoft 官方 Win32/COM 绑定（SetupAPI、DCB、`CancelSynchronousIo`、ConPTY、DWM、WndProc、`IFileOpenDialog`、`dbghelp`） |
| `tiny-skia` | 0.11 | BSD-3-Clause | `serialtool-ui` | 2D 矢量路径反走样栅格化（58 枚细线矢量图标与高分 PNG 波形导出） |
| `fontdb` | 0.23 | MIT OR Apache-2.0 | `serialtool-ui` | 本机系统字体发现与按需加载（零内嵌字体二进制） |
| `image` | 0.25 | MIT OR Apache-2.0 | `serialtool-app` | 从应用 ICO 文件解码主窗和 Ultra Mode 共用的图标 |
| `png` | 0.17 | MIT OR Apache-2.0 | `serialtool-ui`、`serialtool-app` | 波形/曲线 2x 高清 PNG 导出与截图编码 |
| `crossbeam-channel` | 0.5 | MIT OR Apache-2.0 | `serialtool-backends`、`serialtool-platform`、`serialtool-app` | 后台会话 actor、日志落盘与跨线程事件通道 |
| `socket2` | 0.5 | MIT OR Apache-2.0 | `serialtool-backends` | TCP `TCP_NODELAY` 与 KeepAlive 套接字参数配置 |
| `libloading` | 0.8 | ISC | `serialtool-backends`、`serialtool-platform` | 运行时动态加载 64 位 SEGGER J-Link DLL 与 `dbghelp.dll` |
| `encoding_rs` | 0.8 | (Apache-2.0 OR MIT) AND BSD-3-Clause | `serialtool-core` | UTF-8 / GB18030 / GBK 流式文本解码与编码转换 |
| `regex` / `fancy-regex` | 1.x / 0.14 | MIT OR Apache-2.0 / MIT | `serialtool-core`、`serialtool-app`（仅 `regex`） | 接收查找正则引擎与带步数/时间预算的 ReDoS 防护。独立阅读页用 `regex` 做文本过滤和查找 |
| `regex-syntax` | 0.8 | MIT OR Apache-2.0 | `serialtool-app` | 分析阅读页正则的匹配长度和安全分块边界 |
| `serde` / `serde_json` | 1.x | MIT OR Apache-2.0 | 全工作区 | v1.8.5 兼容 `Config/*.json` 配置序列化、未知字段透传与诊断/更新 JSON 协议 |
| `bytes` / `memchr` | 1.x / 2.x | MIT / Unlicense OR MIT | `serialtool-backends`、`serialtool-platform`、`serialtool-app` | 零拷贝字节缓冲与 Telnet IAC / 分帧高速扫描 |
| `chrono` | 0.4 | MIT OR Apache-2.0 | `serialtool-core`、`serialtool-platform`、`serialtool-app` | 本地时间戳格式化、RTC/时间戳换算与按天滚动日志命名 |
| `sha2` / `hex` / `base64` | 0.10 / 0.4 / 0.22 | MIT OR Apache-2.0 | `serialtool-core`、`serialtool-platform`、`serialtool-backends` | 更新包流式 SHA-256 校验、HEX 编解码与 Base64 转换 |
| `tempfile` | 3.x | MIT OR Apache-2.0 | `serialtool-platform` | 诊断包临时文件与原子导出，也用于隔离配置和日志测试 |
| `zip` | 2.x | MIT | `serialtool-platform` | 离线脱敏诊断包 `.zip` 打包（deflate） |
| `url` / `thiserror` / `tracing` / `raw-window-handle` | 2.x / 2.x / 0.1 / 0.6 | MIT OR Apache-2.0 | 全工作区 | URL 校验、错误类型定义、结构化日志与窗口句柄提取 |
| `clap` | 4.x | MIT OR Apache-2.0 | `serialtool-cli` | 无头自检与基准 CLI 参数解析 |

## 构建期与测试依赖

| 组件 | 版本 | 许可 | 用途 |
|---|---|---|---|
| `winres` | 0.1 | MIT | 为 `SerialTool.exe` 嵌入应用图标与 Windows PE `VERSIONINFO` 资源 |

## 外部与系统组件（不随仓库分发）

| 组件 | 获取方式 | 说明 |
|---|---|---|
| SEGGER J-Link DLL（64 位 `JLink_x64.dll` / `JLinkARM.dll`） | 用户自行安装 64 位 SEGGER J-Link 驱动或放置于程序目录 | 仅 RTT 终端会话在运行时通过 `libloading` 动态加载（不兼容 32 位 DLL）；按 SEGGER 许可要求不随本仓库或单文件发行包分发 |
| Windows 系统动态库（`kernel32.dll`、`user32.dll`、`dwmapi.dll`、`setupapi.dll`、`comdlg32.dll`、`ole32.dll`、`shell32.dll`、`crypt32.dll`、`dbghelp.dll`） | Windows 10 / 11 系统自带 | 用于 ConPTY 本地伪终端、SetupAPI 串口枚举、`CancelSynchronousIo` 串口中断、USB 热插拔监听、Win11 DWM 原生圆角、原生文件/目录选择器、当前用户 DPAPI 草稿加密与 MiniDump 转储 |

另注：`legacy/` 目录保存早期 Go 原型代码归档（`legacy/go.mod`），不参与当前 Cargo Workspace 的编译、测试与发行打包；v1.8.5 C# WPF 终版源码完整归档于 `archive/v1.8.5-wpf` 分支。
