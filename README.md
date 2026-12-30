# Serial Tool

Windows 10/11 专用通用串口与多协议调试工具，基于纯 Rust 原生桌面引擎打造，采用单窗口五视图架构，集成串口与网络收发调试、协议帧解析、VT 终端仿真、时序波形与字段实时曲线以及内置嵌入式开发工具箱能力。

发行版为免安装自包含单文件程序（`SerialTool.exe`，约 15 MB），零外部运行时依赖，兼容 v1.8.5 全部配置文件，双击即用。

**当前公开版本：v1.9.4** · [官方高速镜像下载 (Windows x64)](https://app.cor2m4tes.com/serial-tool/latest/SerialTool.exe) · [GitHub Releases 下载](https://github.com/murakami-yu/Serial_Tool/releases/download/v1.9.4/SerialTool.exe) · [版本说明](https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.9.4) · [构建说明](BUILDING.md)

**预览版 [v1.9.5-preview.1](https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.9.5-preview.1)** · [下载 Windows x64 单文件](https://github.com/murakami-yu/Serial_Tool/releases/download/v1.9.5-preview.1/SerialTool.exe) · 也可在应用更新设置中开启「接收预览版」，使用自动或 GitHub 更新源。

## 功能

- **Ultra Mode 多设备联调**。在调试页左侧「会话配置」旁点击设备名，可添加、切换、重命名或删除设备。侧栏收起后，点击双箭头图标可打开同一菜单。点击「Ultra Mode」在原窗口同屏监控最多 4 台串口、TCP 或 SSH 设备。左侧会话配置首次进入时默认展开，再次进入或重启程序后会恢复上次的展开、折叠或隐藏状态。单击窗格只切换设备，点击「配置连接」可重新展开。与主调试页共用连接、信号线、接收设置、帧解析和会话日志卡片，栏头可编辑设备名称。退出后回到原页面，已建立的连接继续运行。
- **进入 Ultra Mode 自动连接串口**。每次进入时，各可见窗格按当前设置尝试打开已选的可用串口。已连接或正在连接的设备保持原状。未选端口、端口缺失、TCP、SSH 和后台隐藏的设备会跳过。按 Esc 可取消选中设备的连接尝试。手动断开后，切换窗格或排版不会重新连接。
- **窗口与顶栏**。普通模式和 Ultra Mode 均可拖动窗口四边或四角调整大小。切换模式后，反馈与诊断日志、版本与在线更新、外观与资源管理、窗口置顶仍在右上角。
- **收发格式与发送操作**。Ultra Mode 在设备标题栏和发送框上方分别提供 ASCII / HEX 切换。长消息按窗格宽度换行，复制保留原始内容。各设备独立保留收发格式、发送草稿和历史，支持定时发送、Enter 发送和 Shift+Enter 换行。调试页与 Ultra Mode 的接收区均可右键复制、全选、查找、切换显示格式、回到底部或清空接收。主调试页发送框保留右键编辑菜单。
- **只读日志阅读**。在普通调试页点「打开日志」或将单个本地 TXT、LOG、MD、DAT、BIN 或 HEX 文件拖到接收正文。文本和 Intel HEX 按原文阅读，BIN 默认显示实际文件字节，DAT 自动判断。可切换文本与 HEX、选择编码，用 Ctrl+F 在文件内定位，拖选后按 Ctrl+C 复制。大文件分段显示，Ctrl+A 只选择本页。阅读期间设备仍按原设置收发，点击「返回实时」回到实时接收。
- **选中并复制日志**。调试接收区、Ultra Mode 分屏接收区和合并时间线均可拖选文字、HEX 字节或多条记录，按 Ctrl+C 或右键选择「复制」。长报文按可用宽度自动换行，复制时只保留原文换行。选中期间当前视图暂停自动滚动，后台继续收数。单击日志区或按 Esc 取消选择后恢复原来的跟随状态。
- **跨应用粘贴**。打开串口后也可以从其他程序复制文字，用 Ctrl+V 粘贴到发送框、过滤框等输入框。主调试发送框也可右键粘贴。粘贴多行内容时不会自动发送。
- **串口打开失败**。连接按钮下方会显示失败原因和处理建议。侧栏收起时，可在接收区或合并时间线查看并复制错误信息。
- **移除设备**。「会话配置」旁的设备菜单中的每台设备和 Ultra Mode 的每个窗格都保留删除按钮，确认后仅断开并移除所选设备。删除第一台时，由剩余编号最小的设备接替默认配置。只剩一台时，删除按钮置灰。
- **拖拽排版与日志对照**。拖动窗格标题到目标的左、右、上、下边缘即可分屏，拖到中央交换位置。分隔条可调整比例，双击恢复均分。点击日志时间戳可冻结画面、对照其他设备在前后 100 毫秒内的最近记录。合并时间线按自定义名称标明来源，未命名时显示设备编号。右键记录可复制内容或切换来源设备的显示格式，点击「回到实时」继续跟随新消息。
- **多协议连接与即时手动打断**：支持 UART / RS232 / RS485 串口（SetupAPI + `SERIALCOMM` 毫秒级扫描、蓝牙/虚拟串口友好设备名识别、USB 热插拔自动刷新、自定义波特率与 DCB 回读回滚、RTS/DTR 控制与 CTS/DSR 电平指示、断线自动重连）、TCP 透传与 SSH 交互连接；所有连接与端口切换均为异步非阻塞，**连接中可随时点击「取消连接」或按 `Esc` 立即打断**（含蓝牙虚拟串口阻塞打开的 Win32 内核级 `CancelSynchronousIo` 中断），无需苦等驱动超时。
- **串口收发与自动化调试**：支持文本与 HEX 双模式显示和发送、UTF-8 / GBK 自动及手动流式解码、HEX 实时分组格式化与非法字符/奇数位波浪线提示、定时发送、多帧发送（支持「内容 / 备注」列宽拖拽与双击还原）、发送历史、按规则触发的后台自动应答、超时分帧、收发区横向分隔条调节与界面几何记忆，以及独立会话日志异步落盘（在右上角设置与诊断浮层中无需开启日志开关即可随时查看、复制、打开或更改会话日志目录）。
- **接收筛选与双重高亮查找**：支持文本与 HEX 字节双模式实时筛选（「仅看匹配 / 高亮全部」切换），以及独立浮动查找（`Ctrl+F`，区分大小写、带 ReDoS 防护的正则表达式与跨分隔符智能 HEX 匹配），筛选与查找采用独立双层高亮叠显。
- **协议帧解析与模板工作室**：模板结构与示例帧固定在上方，可横向滚动，点击字段可跳转到对应设置。内置可视化协议模板编辑器与实时报文测试台，支持二进制与 ASCII 协议，提供按长度域、固定长度、帧尾扫描与空闲超时四种定界方式及多模板并行仲裁，内置 XOR、Sum8、CRC-8、CRC-16（Modbus / CCITT-FALSE）与 CRC-32 查表校验，支持载荷子字段物理量解码（`u8` / `i8` / `u16` / `i16` / `u32` / `i32` / `f32` / `ascii`）。
- **多会话终端与 SEGGER RTT**：内置原生 `alacritty_terminal` VT100/xterm 终端，支持主连接透传监控、本地 PowerShell / CMD（ConPTY）、SSH（密码、OpenSSH/PEM 私钥、Keyboard-Interactive 认证与主机指纹 TOFU 校验）、Telnet（RFC 854 IAC 协商）及 J-Link SEGGER RTT 会话，支持连接中一键取消、多标签管理、会话收藏、UTF-8 / GB18030 编码切换、中文 IME 光标跟随、滚回搜索、实时时间戳、连续实时日志与滚回导出。
- **调试页 SSH 直达终端**。当前设备的 SSH 连接成功后自动进入「终端」的「主连接」标签，可直接输入命令，无需再次登录。退出正在查看的 SSH 会话后自动回到「调试」，终端历史仍可查看。也可在「调试」手动断开主连接。后台设备和 Ultra Mode 保持当前视图，串口与 TCP 主连接保留只读监控。中文输入时，拼音预览与命令行对齐，选词确认后才发送。
- **时序波形与字段实时曲线**：提供逻辑分析仪式 UART 8N1 逐位方波时序图（支持手动波特率重解码与帧错误检出）以及协议帧字段实时物理量曲线，支持悬停十字游标与锚点差值测量（时间差、等效频率与幅值差），支持导出 CSV 与 2x 高清 PNG。
- **内置嵌入式开发工具箱**：顶栏一键切入（`Alt+5`）的纯独立第五视图，提供 7 大常用嵌入式开发工具（ASCII / UTF-8 / GBK 文本与 HEX / C 数组 / Base64 互转、16 种常用校验和与 Rocksoft 自定义 CRC、8–64 位四进制同步与交互式位图/位段提取、IEEE-754 浮点四字节序与位域解剖、时间戳 / 6–7 字节 BCD RTC 互转与 128 项 ASCII 速查表、Modbus RTU/TCP 帧构造反解与 UART 耗时/T3.5/MCU 波特率误差计算、RGB565 颜色/ADC 分压/IPv4 CIDR 与 MAC 字节换算），统一支持一键复制与界面偏好记忆。
- **外观定制与性能模式**：采用 Windows 11 DWM 原生圆角无边框主窗与顺滑交互动画，顶栏原地切换「调试 / 终端 / 图表 / 模板 / 工具」五视图。右上角图钉可开关窗口置顶，默认关闭。「外观预设」提供粒子消散、滑入滑出、淡入淡出、缩放过渡和百叶窗五种 Ultra Mode 切换效果。内置 6 套主题预设、52 项支持透明通道（`#AARRGGBB`）的全元素实时调色与全局字体字号联动，并提供自动 / 标准 / 省电三档性能配置。
- **多源在线自更新与运行诊断**：内置支持自由切换下载源的在线更新引擎（`自动（优先官方镜像 app.cor2m4tes.com，失败自动回退 GitHub）` / `仅官方镜像` / `仅 GitHub Releases`），配合 ETag 条件请求、流式 SHA-256 与 PE64 校验、原子单文件替换及首帧启动失败自动回滚保护。运行日志按天滚动，窗口持续无响应时仅写文字日志。崩溃转储最多保留最近 1 份，上限 8 MiB。
- **反馈与诊断日志**。仅在主动提交时上传。两页文字与反馈类别分别加密保存在本机，重启后可继续填写。提交期间仍能编辑，成功后只清除已提交且未继续编辑的草稿。可逐份选择会话日志，预览或复制摘要时核对附件清单。恢复草稿不会恢复附件授权。离线时可导出 `.zip` 诊断包、复制摘要或 Markdown、打开日志目录。
- **反馈的存放位置**。已发布的 v1.9.4 默认经 [Worker](server/cloudflare-worker/) 将意见反馈发布为公开 Issue。本分支改为直达官方 VPS 私有收件服务，默认保留 30 天，失败时保留草稿供手动重试。旧程序不会自动切换。诊断日志和附件仍经原服务写入私有仓库。自行保存的服务器地址对两页都生效，提交前请确认其隐私规则。

## 按需加载（预览版）

打开右上角调色板，选择「资源管理」可查看各设备已加载的主终端、波形缓存和解析器数量。设置适用于所有设备，数据和运行状态按设备隔离。

- **主连接终端**在后台默认暂存最近 64 KiB，打开主连接标签时再处理。需要从连接开始连续处理终端控制序列时，请提前选择「持续处理」。开启终端实时日志或时间戳后会持续处理，独立终端会话不受影响。
- **时序图**默认按接收、发送各保留最近 32 KiB 原始数据，查看时生成波形。也可选择「仅在时序页采集」。离开时序页 60 秒后默认释放边沿和解码结果，再次查看时可从近期数据恢复。
- **字段曲线**依赖帧解析。默认首次查看字段页后采集，切页可继续采集。希望记录查看前的数据时，请先选「开启解析即采集」再启动帧解析。关闭解析会释放该设备的解析器。

近期缓存有容量上限。需要完整记录时，请提前开启会话日志。工具箱、模板编辑和终端收藏首次使用时加载，切页保留编辑草稿。

## 技术

| 领域 | 技术选型 |
|---|---|
| 语言与构建 | Rust（Edition 2024，MSRV 1.95），Cargo Workspace 多 crate 架构，静态编译单文件 exe |
| 桌面界面与渲染 | `egui 0.38` + `eframe`（默认 `glow` OpenGL 后端，可选 `wgpu`）+ `tiny-skia` 矢量图标栅格化 + `fontdb` 系统字体按需加载 |
| 串口与设备监听 | `serial2` + Win32 DCB 扩展（Mark/Space 校验、1.5 停止位、自定义波特率回读回滚）+ SetupAPI / `SERIALCOMM` 毫秒级枚举 + `CancelSynchronousIo` 内核级中断 + `WM_DEVICECHANGE` 热插拔 |
| 网络与远程协议 | `tokio` + `socket2`（TCP 透传、Telnet RFC 854 IAC 协商）+ `russh 0.52`（纯 Rust 异步 SSH、PAM 回退与 TOFU 指纹校验） |
| 终端仿真与本地 Shell | `alacritty_terminal 0.26` + Windows ConPTY（原生 Win32 API 托管 PowerShell / CMD） |
| J-Link RTT 通信 | `libloading` 动态加载 64 位 `JLink_x64.dll` / `JLinkARM.dll`（进程级单槽位保护与预枚举防弹窗卡死） |
| 核心解析与工具库 | `serialtool-core` 纯 Rust 核心库（HEX 工具、查表校验、多模板帧解析、流式解码、波形重解码、过滤查找、SemVer 更新规划与嵌入式工具箱） |
| 异步存储与运行保障 | `crossbeam-channel` 后台会话与日志落盘、300ms 防抖原子配置写盘与损坏备份、按天滚动运行日志、`dbghelp.dll` 崩溃转储与界面无响应检测 |
| 系统集成与在线更新 | `windows 0.101`（Win11 DWM 原生圆角/边框色、`HTMAXBUTTON` 分屏贴靠、原生 `IFileOpenDialog` 目录选择）、`reqwest`（rustls）多源 ETag 增量更新、流式 SHA-256 + PE64 校验与带回滚保护的原位替换 |

完整的第三方开源组件版本与许可明细见 [`THIRD-PARTY.md`](THIRD-PARTY.md)。

## 目录

| 入口 | 内容 |
|---|---|
| [`crates/serialtool-core/`](crates/serialtool-core/) | 纯 Rust 核心算法、配置 DTO、帧解析、校验、波形与嵌入式工具箱 |
| [`crates/serialtool-platform/`](crates/serialtool-platform/) | Windows 系统抽象（SetupAPI/SERIALCOMM 串口枚举、ConPTY、DWM、WndProc、原生对话框、原子配置、自更新与诊断日志） |
| [`crates/serialtool-backends/`](crates/serialtool-backends/) | 统一 `BusBackend` 通信后端（Serial、TCP、SSH、Telnet、J-Link RTT、ConPTY）、`ConnectCancelToken` 与后台会话 actor |
| [`crates/serialtool-ui/`](crates/serialtool-ui/) | 52 项调色盘、矢量图标、动画引擎、控件库、标题栏、波形/曲线画布与外观浮层 |
| [`crates/serialtool-app/`](crates/serialtool-app/) | 桌面主程序、Ultra Mode 同屏监控与五视图协调器（调试 / 终端 / 图表 / 模板 / 工具）及回归测试 |
| [`tools/serialtool-cli/`](tools/serialtool-cli/) | 无头自检、串口扫描、性能基准与升级演练 CLI |
| [`fixtures/config_v185/`](fixtures/config_v185/) | v1.8.5 脱敏配置兼容基线样例（11 份 JSON） |
| [`server/`](server/) | Cloudflare 日志中转和旧版反馈兼容服务 |
| [`scripts/`](scripts/) | 单文件发布脚本（`publish.ps1`）与辅助脚本 |
| [`Docs/`](Docs/) | 架构设计、帧解析指导与界面决策文档 |
| [`legacy/`](legacy/) | 早期原型代码归档（不参与当前构建；v1.8.5 WPF 完整源码归档于 `archive/v1.8.5-wpf` 分支） |
| [`BUILDING.md`](BUILDING.md) | 环境要求、编译、测试与单文件发布说明 |
| [`THIRD-PARTY.md`](THIRD-PARTY.md) | 第三方组件清单、许可与外部运行库说明 |

## 外部运行库

RTT 终端会话需要本机提供 64 位 SEGGER `JLink_x64.dll`（或 64 位 `JLinkARM.dll`，32 位版本与本 64 位程序不兼容）。受 SEGGER 许可要求限制，该动态库不随本仓库或单文件发行包分发；程序运行时按「程序所在目录 → 系统注册表 → 环境变量 `SEGGER_JLINK_ROOT_PATH` → `Program Files` / `Program Files (x86)` / `%LOCALAPPDATA%\Programs` 下的 `SEGGER\JLink*`」顺序自动探测加载，未安装 J-Link 驱动不影响串口、TCP、SSH、Telnet 与本地终端等其他功能。

## 构建

见 [`BUILDING.md`](BUILDING.md)。
