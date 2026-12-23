# Serial Tool v1.9.0 纯 Rust（`egui / eframe`）重构详细设计规格书

> **文档状态**　2026-12-23 审核修订版，作为实施计划使用。当前先做 Spike，正式切换取决于第 6 节的验收结果。  
> **唯一项目根目录**　`D:\WorkSpace\Build\SerialTool`。下文项目相对路径、构建命令、验收产物和发布入口均以此为准。用户运行时的便携配置和只读回退路径按第 3 节处理。  
> **代码基线**　`main` · `14e275d` · WPF `v1.8.5`。目标版本为 **v1.9.0**，开发分支为 `rust`。  
> **技术路线**　纯 Rust + `egui / eframe 0.38`，参考 Lyra 的设计系统。当前工具链为 `rustc / cargo 1.100.1`，依赖最低要求见第 5.1 节。  
> **必须保留**　五视图、全部连接方式、六大分类 **52 项实时调色**、11 份配置兼容、后台收发和日志、诊断与在线升级。先验证实机收发和失败恢复，再确定正式发布日。

---

## 目录

1. [分支、工作目录与发布流程](#project)
2. [Cargo Workspace、模块与并发模型](#workspace)
3. [配置兼容、在线更新与诊断](#compat)
4. [传输后端与 Windows 平台](#backends)
5. [桌面 UI 与完整调色功能](#desktop) · [52 项字段清单](#palette)
6. [分阶段实施、预览与正式发布](#milestones)

---

<a id="project"></a>

## 1. 分支策略、目录结构与 v1.9.0 切换方案

### 1.1 工作目录、分支与版本切换

#### 工作区核对

每次开始改动或重新规划前先执行以下命令。并存期核对 WPF 版本与 Rust 目标版本，完成切换后以根 `Cargo.toml` 的 `[workspace.package].version` 为准。

```powershell
$ProjectRoot = 'D:\WorkSpace\Build\SerialTool'
Set-Location -LiteralPath $ProjectRoot
git status -sb
git log -n 5 --oneline
git tag --sort=-v:refname
if (Test-Path -LiteralPath 'src/SerialTool.App/SerialTool.App.csproj') {
    Select-String -LiteralPath 'src/SerialTool.App/SerialTool.App.csproj' -Pattern '<Version>'
}
if (Test-Path -LiteralPath 'Cargo.toml') {
    Select-String -LiteralPath 'Cargo.toml' -Pattern '^\[workspace\.package\]$' -Context 0,8
}
```

| 用途 | 项目根目录下的相对位置 | 状态与约束 |
|---|---|---|
| 源码、工具、回归数据 | `crates/`、`tools/`、`fixtures/` | 只提交脱敏、可复现的数据及生成说明 |
| 演练、预览和正式包 | `dist/rehearsal/<run-id>/`、`dist/v1.9.0-rc.1/`、`dist/v1.9.0/` | 目录分离，正式包名恒为 `SerialTool.exe`。不提交构建产物 |
| 镜像部署入口 | `LOG_TRACKER\scripts\deploy-vps.ps1` | 计划目标路径。发布机须先核实脚本和版本选包规则 |
| 项目知识库与总览 | `知识库\项目\Serial_Tool.md`、`知识库\HOME.md` | 计划目标路径。每阶段结束和发版均更新项目状态、日期、路线图、关键决策、问题与待办 |

本次修订时，根目录下尚未找到部署入口和两份知识库文件。实施准备阶段须核实来源、配置项目内入口并同步 `AGENTS.md` 的目录约定。禁止用空文件替代实际知识库。未验证的部署和同步步骤保持待办，正式发布前须打通。配置、日志、密钥、转储和私有知识库内容不进入公开仓库。

#### 分支和发布顺序

1. **开发并存**　从经核对的 `main` 切出 `rust`。保留 `src/`、`tests/`、`SerialTool.slnx`、`scripts/publish.ps1`、`scripts/RttCheck/` 和 `scripts/SshCheck/`，新增 Workspace、`Cargo.lock`、`scripts/publish-rust.ps1` 与对照用例。若主分支有维护版本，合并后重新冻结受影响的样本和测试，始终保留 v1.8.5 升级用例。
2. **并存期验证**　执行 WPF Debug、Release 构建与 `dotnet test tests/SerialTool.Core.Tests`，执行 Rust 的 Debug、Release 构建和 Workspace 测试。构建零错误、零新增代码警告。自检前备份 `Config/`，在隔离副本上运行，结束或异常退出时恢复并核对。按仓库规范处理运行中的旧实例。保持用户现有配置与演练数据隔离。
3. **候选与归档**　M3 通过后在预览通道完成第 6.3 节演练。记录最后一个 WPF 维护版本及其提交，保留原标签、可复跑的对照程序或固定输出、脱敏样本与旧测试映射。确认后在 `rust` 单独提交清理，逐项移除已退役的 C# 代码和测试，保留迁移后的资源、回归数据和服务端。
4. **切换构建**　将 `scripts/publish-rust.ps1` 转正为 `scripts/publish.ps1`，同步更新 `AGENTS.md` 的版本核对、Debug/Release 构建、测试、自检备份与重启流程。维护 `README.md` 的公开版本及下载链接、`BUILDING.md`、`THIRD-PARTY.md` 和 `Docs/UI_Redesign/决策记录.md`。清理后重新构建和测试，确认无残留 C# 路径依赖。
5. **正式发布**　核对发布环境后按第 6.4 节依次执行中文提交、合并与推送、正式打包、验证、标签、GitHub Release、镜像与知识库同步。不得把发布后的操作列为合并前的验收条件。

### 1.2 仓库目录结构规划（保留项 vs 新增项 vs 退役项）

| 路径 | 归属状态 | 说明 |
|---|---|---|
| `Docs/` | **原样保留** | 架构文档、`帧解析使用指导.md`、`Docs/UI_Redesign/决策记录.md`（追加 v1.9.0 Rust/egui 决策记录） |
| `server/cloudflare-worker/` | **零改动保留** | 免登录反馈/日志中转 Worker（ESM JS，2,326 行），Rust 客户端严格对齐其 HTTP 契约 |
| `.github/ISSUE_TEMPLATE/` | **原样保留** | GitHub Issue 模板不受客户端重写影响 |
| `legacy/` | **原样保留** | 早期 Go 原型归档 |
| `assets/app.ico`（复制自 `src/SerialTool.App/Resources/app.ico`） | **新增/迁移** | 供 Rust `build.rs`（`winres`）与运行时窗口图标共享，v1.9.0 切换删 `src/` 后仍存在 |
| `Cargo.toml`、`Cargo.lock` | **新增** | Workspace 根配置与锁定文件（**二进制桌面应用必须提交 `Cargo.lock`** 保证构建可复现） |
| `crates/serialtool-core/` | **新增** | 纯逻辑、零平台依赖核心引擎 |
| `crates/serialtool-backends/` | **新增** | 串口 / TCP / SSH / Telnet / J-Link RTT / 本地 PTY 传输层 |
| `crates/serialtool-platform/` | **新增** | Windows/Unix 平台抽象（SetupAPI、DWM、WndProc、MiniDump、NTFS 自替换、ConPTY） |
| `crates/serialtool-ui/` | **新增** | 与 `lyra-ui` 同构的 `egui 0.38` 设计系统、系统字体加载器与通用控件 |
| `crates/serialtool-app/` | **新增** | 桌面主程序二进制（五视图 + 浮层 + 服务编排 + `build.rs` 资源嵌入） |
| `tools/serialtool-cli/` | **新增** | 无头压测与硬件自检 CLI（取代原 `scripts/RttCheck` 与 `scripts/SshCheck`） |
| `scripts/publish-rust.ps1` | **开发期新增，v1.9.0 替换 `scripts/publish.ps1`** | 单文件 Release 打包脚本 |
| `scripts/uia-*.ps1`、`scripts/feed_frames.py` | **保留并分类** | 记录依赖 WPF UIA 的旧脚本，切换前以无头测试、AccessKit 或实机步骤替代关键路径。保留串口与 TCP 联调输入 |
| `src/`、`tests/`、`SerialTool.slnx`、旧版硬件检查工具 | **并存期保留** | 预览验收后归档最后一个 WPF 基线，按 1.1 节逐项退役 |

### 1.3 `.gitignore` 增量更新规格

在现 `.gitignore` 基础上追加 Rust 构建与本地密钥忽略项（保持不提交 `dist/` 与任何本地密钥）：

```gitignore
# Rust 构建产物
/target/
**/*.rs.bk

# 本地私有构建环境变量（对应原 *.Local.props，绝不入 Git）
scripts/publish.local.ps1
.env.local
/LOG_TRACKER/
/知识库/
```

### 1.4 单文件 Release 打包与编译期注入规格（`publish-rust.ps1` + `build.rs`）

1. **Workspace Release Profile（根 `Cargo.toml`）**：
   ```toml
   [profile.release]
   opt-level = 3
   lto = "thin"           # 平衡构建速度与二进制体积（最终定版可测 "fat" 对比体积）
   codegen-units = 1
   strip = "symbols"      # Windows 发布时另外验证 PDB 与最终可执行文件匹配
   panic = "unwind"       # 必须保持 unwind！原因：J-Link FFI 回调依赖 catch_unwind，且 CrashLogger 需捕获 panic 写报告
   ```
   > 发布构建用 `CARGO_PROFILE_RELEASE_DEBUG=2` 生成独立 PDB。按实际构建产物定位符号，连同版本、提交、二进制摘要归档到 `dist/symbols/<版本>/<提交>/`。在测试转储上验证能还原函数和行号，GitHub 与镜像只发布 exe。

2. **`crates/serialtool-app/build.rs` 资源嵌入（`winres` / `embed-resource`）**：
   - 仅在 `CARGO_CFG_TARGET_OS == "windows"` 时执行：
     - 嵌入 `../../assets/app.ico` 作为主图标（ID 1）；
     - 注入 `VERSIONINFO` 资源：`ProductName = "Serial Tool"`、`FileDescription = "Serial Tool"`、`FileVersion` / `ProductVersion` 取自 `CARGO_PKG_VERSION`；
     - 嵌入应用程序清单 `app.manifest`：声明 **Per-Monitor V2 DPI Awareness**（`<dpiAwareness>PerMonitorV2</dpiAwareness>`）、**Windows 10/11 兼容性 GUID**（确保 `GetVersionEx`/ConPTY/DWM 行为正确）与 **Common Controls v6**、**UTF-8 进程代码页提示**（注意：不强制覆盖 `activeCodePage` 以免影响依赖 ANSI 的旧版 J-Link DLL，仍显式处理 ASCII/UTF-8 编码）；
     - 向编译期透传 `SERIALTOOL_RELEASE_LABEL`（默认等于 `CARGO_PKG_VERSION`，支持预发布后缀如 `1.9.0-rc.1`，对应原 `InformationalVersion`）、`SERIALTOOL_FEEDBACK_ENDPOINT`（默认 `https://serialtool-intake.cor2m4tes.workers.dev`）、`SERIALTOOL_FEEDBACK_APP_KEY`（默认空串，由 `scripts/publish.local.ps1` 或参数/环境变量注入）与 `SERIALTOOL_GIT_SHA`（短提交哈希），使用 `cargo:rerun-if-env-changed=...` 确保切换参数必定重编。
   - 在 `crates/serialtool-app/src/main.rs` 顶部添加：
     ```rust
     #![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
     ```
     保证 Release 双击运行零黑框；Debug 构建保留控制台便于开发调试。

3. **`scripts/publish-rust.ps1` 行为对齐原 `scripts/publish.ps1`**：
   - 保留 `-ReleaseLabel`、`-FeedbackEndpointUrl`、`-FeedbackAppKey` 和原有环境变量。新增可选 `-Rehearsal`，只写入 `dist/rehearsal/<run-id>/`，不改正式 `LATEST.txt`。可读取未入 Git 的 `scripts/publish.local.ps1`，避免将注入值写入日志。
   - 校验根清单版本、应用继承版本、预发布标签、PE 资源与界面显示。执行 `cargo build --locked --release -p serialtool-app --target x86_64-pc-windows-msvc`，记录选中的渲染器和功能开关。
   - 将生成的 `serialtool-app.exe` 复制到实际输出目录，统一命名 `SerialTool.exe`。正式目录已存在时保留历史版本，按既有规则增加时间戳，脚本须返回本次产物的完整路径，禁止按版本重新拼路径选择上传文件。
   - 正式包写入 `dist/LATEST.txt`（UTF-8 无 BOM）。生成内部验收记录，含实际路径、版本标签、提交号、构建参数和 SHA-256。部署脚本若仅按版本查找标准目录，必须先核对其解析结果与本次文件一致，避免历史包或演练包误发。

---

<a id="workspace"></a>

## 2. Cargo Workspace 与 Crate 架构设计

### 2.1 Workspace 成员与单向依赖拓扑

```mermaid
flowchart TD
    APP["crates/serialtool-app<br/>(主程序二进制: 五视图 + 浮层 + 服务编排 + build.rs)"]
    CLI["tools/serialtool-cli<br/>(无头硬件自检 / 压测 / 黄金比对 CLI)"]
    UI["crates/serialtool-ui<br/>(egui 0.38 设计系统 / 字体 / 主题 / 通用控件)"]
    PLAT["crates/serialtool-platform<br/>(Win32 SetupAPI / DWM / WndProc / MiniDump / 自替换 / ConPTY)"]
    BACK["crates/serialtool-backends<br/>(Serial / TCP / SSH / Telnet / J-Link RTT / PTY)"]
    CORE["crates/serialtool-core<br/>(纯逻辑零平台依赖: 帧解析/校验/解码/筛选/波形/工具箱/脱敏/更新/配置DTO)"]

    APP --> UI
    APP --> BACK
    APP --> PLAT
    APP --> CORE
    CLI --> BACK
    CLI --> PLAT
    CLI --> CORE
    UI --> CORE
    BACK --> PLAT
    BACK --> CORE
    PLAT --> CORE
```

**依赖约束**　`serialtool-core` 只负责纯逻辑，禁止依赖 `egui`、`tokio` 运行时、`windows` 和系统调用。用 `cargo test --locked -p serialtool-core` 无头验证。应用与 CLI 共用后端连接调度和会话处理代码。

### 2.2 六大 Crate 模块树与职责边界

```text
Cargo.toml                                  # [workspace.package] edition="2024", rust-version="1.95"（锁定后验证最低版本）, version="1.9.0"
├── crates/
│   ├── serialtool-core/                    # 对应原 SerialTool.Core + 纯配置 DTO
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── hex.rs                      # Hex 解析/格式化/2位分组/光标重映射/字符级错误诊断 (Hex.cs + HexEditBehavior 纯逻辑)
│   │       ├── text_decode.rs              # encoding_rs 有状态流式 UTF-8/GBK/GB18030/Auto 解码 + 跨包 \r\n 合并 (TextDecode.cs)
│   │       ├── rx_filter.rs                # 文本/HEX 实时筛选 + 行匹配区间 (RxFilter.cs)
│   │       ├── rx_search.rs                # Ctrl+F 查找 + HexRenderSegment 跨 │ 智能 HEX 匹配 + 避时间戳 (RxTextSearch.cs)
│   │       ├── checksum.rs                 # XOR/Sum8/CRC8/CRC16(Modbus/CCITT)/CRC32 查表校验 (Checksums.cs)
│   │       ├── framing/
│   │       │   ├── mod.rs
│   │       │   ├── template.rs             # FrameTemplate / FrameField / PayloadSubField / Validate / DefaultPresets / MigrateV1
│   │       │   ├── parser.rs               # 预编译多模板并行仲裁解析器 (FrameParser.cs)
│   │       │   ├── tester.rs               # 实时报文分段着色测试台与示例帧构造 (FrameTester.cs)
│   │       │   ├── timeout_assembler.rs    # SSCOM 风格超时分帧器 (RxTimeoutAssembler.cs)
│   │       │   ├── terminal_break.rs       # 主终端实时上屏超时/成帧补 \r\n 追踪器 (TerminalFrameBreakTracker.cs)
│   │       │   ├── uart_wave.rs            # 8N1 逐位方波边沿解码 + 手动波特率重解码 + FE 检出 (UartWaveDecoder.cs)
│   │       │   ├── field_plot.rs           # 协议载荷数值提取 Evaluator (FieldPlot.cs)
│   │       │   ├── chart_export.rs         # 波形/曲线 CSV 导出 (ChartExport.cs)
│   │       │   └── auto_reply.rs           # 自动应答匹配器 (AutoReply.cs)
│   │       ├── toolkit/                    # 原 SerialTool.Core/Toolkit 9 模块完整平移
│   │       │   ├── mod.rs
│   │       │   ├── encoding.rs             # EncodingConverter
│   │       │   ├── checksum_calc.rs        # 16 预设 + Rocksoft 自定义参数 CRC
│   │       │   ├── bit_register.rs         # 8/16/32/64 位同步与位段提取
│   │       │   ├── float_endian.rs         # IEEE-754 单双精度四字节序解剖
│   │       │   ├── timestamp_rtc.rs        # Unix 时间戳 & 6/7 字节 BCD RTC
│   │       │   ├── ascii_table.rs          # 128 项 ASCII 速查表
│   │       │   ├── modbus.rs               # Modbus RTU/TCP 构造与反解
│   │       │   ├── uart_timing.rs          # UART 耗时 / T3.5 / MCU 波特率误差
│   │       │   └── hardware_net.rs         # RGB565 / ADC 分压 / IPv4 CIDR / MAC
│   │       ├── diagnostics/
│   │       │   ├── mod.rs
│   │       │   ├── redactor.rs             # 9 阶段确定性幂等脱敏引擎 (PrivacyRedactor.cs)
│   │       │   ├── report_builder.rs       # 诊断摘要/反馈 Markdown 生成 (DiagnosticReportBuilder.cs)
│   │       │   └── protocol.rs             # EndpointValidator / SubmissionId / DirectSubmission DTO 与响应解析
│   │       ├── updating/
│   │       │   ├── mod.rs
│   │       │   ├── semver.rs               # AppSemVer 精确语义版本比对（含预发布后缀）
│   │       │   ├── mirror.rs               # MirrorManifestParser (app.cor2m4tes.com schemaVersion=1)
│   │       │   ├── github.rs               # GitHubReleaseParser + 302 Redirect 降级
│   │       │   └── plan.rs                 # UpdatePlanResolver + PE64 头校验 + 目标文件名决议
│   │       └── config/                     # 11 份 Config/*.json 的强类型 serde DTO 与默认/规范化逻辑
│   │           ├── mod.rs
│   │           ├── ui_settings.rs
│   │           ├── frame_templates.rs
│   │           ├── send_frames.rs
│   │           ├── field_plots.rs
│   │           ├── auto_reply.rs
│   │           ├── known_hosts.rs
│   │           ├── terminal_sessions.rs
│   │           ├── rtt_last.rs
│   │           ├── tools_settings.rs
│   │           ├── update_settings.rs
│   │           └── feedback_settings.rs
│   │
│   ├── serialtool-platform/                # 平台隔离层（Windows 完整实现 + Unix 条件编译骨架）
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── paths.rs                    # 便携 Config/Logs 探测、只读回落 %LOCALAPPDATA%\SerialTool、原子写盘、损坏备份
│   │       ├── hw_profile.rs               # 性能模式自动探测 (CPU核数 / 物理内存 / GPU 渲染适配器)
│   │       ├── self_update.rs              # NTFS 替换、兼容旧启动参数、启动成功确认、备份与恢复、只读回退
│   │       ├── crash.rs                    # panic hook + SEH SetUnhandledExceptionFilter + dbghelp MiniDumpWriteDump + 看门狗
│   │       └── windows/                    # #[cfg(windows)]
│   │           ├── mod.rs
│   │           ├── serial_enum.rs          # SetupAPI 串口枚举 + DEVPKEY_Device_FriendlyName + USB VID/PID
│   │           ├── conpty.rs               # Win32 ConPTY (CreatePseudoConsole + CancelSynchronousIo + Loader Lock 守卫)
│   │           ├── dwm.rs                  # DwmSetWindowAttribute 圆角/深浅标题栏/动态边框色
│   │           └── wndproc.rs              # SetWindowSubclass: WM_DEVICECHANGE (300ms防抖) + WM_NCHITTEST HTMAXBUTTON
│   │
│   ├── serialtool-backends/                # 传输与终端后端统一实现
│   │   └── src/
│   │       ├── lib.rs                      # BusBackend trait / TimedChunk / BackendEvent / ConnectionConfig / BackendError
│   │       ├── serial.rs                   # serial2 + Windows DCB 扩展、热切换与回滚、信号线
│   │       ├── tcp.rs                      # tokio TcpStream + ConnectTimeout + NODELAY + KeepAlive + WriteTimeout
│   │       ├── ssh.rs                      # russh + keyboard-interactive + OpenSSH/PEM 私钥 + TOFU oneshot + window_change
│   │       ├── telnet.rs                   # RFC 854/855 TelnetNegotiator + 共享写锁 + 0xFF 转义
│   │       ├── rtt/
│   │       │   ├── mod.rs
│   │       │   ├── jlink_ffi.rs            # libloading + OnceLock 常驻 + 264B #[repr(C)] + catch_unwind 回调 + 4级定位链
│   │       │   ├── jlink_backend.rs        # 单连接槽 + 前置探针拦截 + ResetAndRun + 有界64块/2s异步写队列
│   │       │   └── probe_rs_backend.rs     # #[cfg(feature = "probe-rs-rtt")] 可选未来增量实现
│   │       ├── local_pty.rs                # Windows -> serialtool_platform::windows::conpty; Unix -> portable-pty
│   │       └── session.rs                  # 连接代次、时钟、解析、应答、写队列和独立数据分发
│   │
│   ├── serialtool-ui/                      # 纯 Rust egui 0.38 设计系统（对齐 lyra-ui）
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── fonts.rs                    # fontdb 0.23 运行时加载系统等宽(Cascadia Mono/Consolas) + CJK(msyh/simsun)
│   │       ├── tokens.rs                   # 六分类 52 项完整颜色映射、6 套预设、派生值与单项恢复
│   │       ├── theme.rs                    # Palette -> egui::Visuals / egui::Style 实时注入
│   │       ├── icons.rs                    # 矢量描边图标（对标原 LineIcon.cs，零位图缩放模糊）
│   │       └── widgets/                    # segmented / switch / badge / card / hex_editor / color_swatch / toast / modal
│   │
│   └── serialtool-app/                     # 桌面主程序
│       ├── build.rs                        # winres 图标/版本/manifest + 编译期环境变量透传
│       ├── app.manifest                    # PerMonitorV2 DPI + Win10/11 兼容声明
│       └── src/
│           ├── main.rs                     # CLI 参数解析 + CrashLogger/AppLog 初始化 + eframe 启动与退出刷盘
│           ├── app.rs                      # eframe App::logic / ui、心跳响应、按需重绘、五视图路由与快捷键 Alt+1..5
│           ├── services/
│           │   ├── config_store.rs         # 300ms 防抖异步落盘调度器 + 退出同步 FlushAllPending
│           │   ├── app_log.rs              # 16,384 有界异步日滚运行日志（30天清理）
│           │   ├── session_logger.rs       # 独立日志线程、按字节计量、溢出可见、500ms 刷盘与退出排空
│           │   ├── update_service.rs       # 双源检查/ETag304/流式下载+单遍SHA256+PE64校验/状态机
│           │   └── support_service.rs      # 隐私脱敏预览/离线zip打包/Cloudflare Worker 直传
│           ├── views/
│           │   ├── debug_view.rs           # 视图 1：侧栏卡片 + 虚拟滚动收发区 + 双层高亮 + 多帧/自动应答抽屉
│           │   ├── terminal_view.rs        # 视图 2：多标签 + alacritty_terminal 自绘网格 + IME 适配
│           │   ├── chart_view.rs           # 视图 3：60K点 UART 方波 + 字段曲线 + 游标差值 + tiny-skia PNG 导出
│           │   ├── template_view.rs        # 视图 4：协议模板可视化工作室 + 实时报文着色测试台
│           │   └── toolkit_view.rs         # 视图 5：嵌入式工具箱 7 面板
│           └── overlays/
│               ├── title_bar.rs            # 自定义无边框顶栏 + 视图切换胶囊 + 窗口按钮矩形上报（供 Snap Layouts）
│               ├── palette_flyout.rs       # 6 套预设、8 色强调环、6 分类全部 52 项精细调色、字体与性能模式
│               ├── update_flyout.rs        # 在线更新浮层
│               ├── support_flyout.rs       # 日志直传与意见反馈浮层 + 未读崩溃徽章
│               └── dialogs.rs              # SSH / Telnet / RTT 连接弹窗 + SSH HostKey TOFU 确认模态
│
└── tools/
    └── serialtool-cli/                     # 无头测试与硬件诊断工具
        └── src/main.rs                     # scan / serial-bench / ssh-check / rtt-check / conpty-stress / golden-diff
```

### 2.3 Cargo Feature Flags 设计

| Crate | Feature Flag | 默认开启 | 作用 |
|---|---|:---:|---|
| `serialtool-backends` | `jlink-dll` | 是 | 通过 `libloading` 加载本机 SEGGER `JLink_x64.dll` |
| `serialtool-backends` | `probe-rs-rtt` | 否 | 预留可选免驱 RTT 后端（支持 J-Link/ST-Link/CMSIS-DAP，作为 v1.9.x 增量特性，不拖累 v1.9.0 编译体积） |
| `serialtool-app` | `glow-renderer` | Spike 候选 | 显式选择 eframe 的 glow 特性并控制默认依赖，验证驱动、RDP、虚拟机及干净系统启动 |
| `serialtool-app` | `wgpu-renderer` | Spike 候选 | 与 glow 以相同功能集对比。选定默认后端并实测启动失败路径，只有实际包含且验证过两者的单文件才可声明支持自动回退 |
| `serialtool-app` | `crash-test` | 否（也可运行时 `--enable-crash-test`） | 允许测试构建一键触发崩溃/挂起自检 |

### 2.4 核心 Trait 与数据模型（`serialtool-backends`）

```rust
use std::time::SystemTime;
use bytes::Bytes;

/// 总线无关的设备枚举条目（对应原 DeviceInfo）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,           // 如 "COM3" 或 "601012345"
    pub display_name: String, // 如 "COM3 · USB-SERIAL CH340" 或 "J-Link S/N 601012345"
    pub usb_vid: Option<u16>, // SetupAPI 附带，便于未来精准识别与脱敏保留
    pub usb_pid: Option<u16>,
}

/// 统一数据块：精确到微秒的单调+墙钟时间戳 + 零拷贝共享字节切片（对应原 TimedData）
#[derive(Debug, Clone)]
pub struct TimedChunk {
    pub wall_time: SystemTime,
    pub mono_us: u64, // 相对进程/连接启动的微秒单调时钟，供示波器波形与超时分帧精确计算，不受系统校时跳变影响
    pub data: Bytes,
}

/// 后台连接任务产生的事件。跨任务传递时统一携带连接标识与代次。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionKey { pub id: u64, pub generation: u64 }

#[derive(Debug, Clone)]
pub struct SessionEvent { pub key: SessionKey, pub event: BackendEvent }

#[derive(Debug, Clone)]
pub enum BackendEvent {
    Data(TimedChunk),
    WriteCompleted { request_id: u64, bytes: usize },
    WriteFailed { request_id: u64, written: usize, reason: String },
    Disconnected { reason: String },
    Warning(String),
}

/// 统一连接配置枚举（供连接调度与会话恢复使用）
#[derive(Clone)] // 日志只输出脱敏后的连接摘要，排除密码和私钥口令
pub enum ConnectionConfig {
    Serial(SerialPortConfig),
    Tcp(TcpConfig),
    Ssh(SshConfig),
    Telnet(TelnetConfig),
    Rtt(RttConfig),
    LocalPty(LocalPtyConfig),
}

/// 硬件/网络传输后端统一抽象（对应原 IBusBackend）
pub trait BusBackend: Send + Sync {
    fn name(&self) -> &'static str;
    fn is_open(&self) -> bool;
    /// 非阻塞提交，成功返回请求号。队列已满或代次已失效时立即返回错误。
    fn try_write(&self, key: SessionKey, data: Bytes) -> Result<u64, BackendError>;
    /// 幂等发起关闭。实际拆卸由后台任务完成，释放后再上报终态。
    fn close(&self);
}

/// 串口扩展能力（对应原 ISerialBackend）
pub trait SerialBackendExt: BusBackend {
    fn current_config(&self) -> Option<SerialPortConfig>;
    fn update_parameters(&self, params: SerialLineParams) -> Result<(), BackendError>;
    fn switch_port(&self, cfg: SerialPortConfig) -> Result<(), BackendError>;
    fn set_rts(&self, enabled: bool) -> Result<(), BackendError>;
    fn set_dtr(&self, enabled: bool) -> Result<(), BackendError>;
    fn signals(&self) -> (bool, bool); // (CTS, DSR)，底层异常静默返回缓存值
}

/// 交互式终端尺寸变更扩展（SSH / LocalPty 共用）
pub trait TerminalResizeExt {
    fn resize(&self, cols: u16, rows: u16);
}
```

### 2.5 线程、异步运行时与背压并发模型

#### 连接处理与 UI 的职责

```text
串口 / RTT / ConPTY 读线程         TCP / Telnet / SSH 异步任务
                 └──────────┬──────────┘
                        到达时间、连接代次、原始字节
                            ↓
           每连接一个后台会话任务，按序处理数据和定时事件
           ├── 解析、超时分帧、自动应答、定时发送 → 串行写任务
           ├── 会话记录 → 独立日志线程 → 持久化与完成计数
           ├── 边沿、曲线、统计 → 有界快照
           └── 调试显示、终端显示副本 → 合并唤醒 → egui 按预算绘制

独立控制通道负责关闭、断线、写入结果、SSH 信任确认和异常通知。
```

1. **收发时序**　阻塞 I/O 使用专用线程。Tokio 初始配置 2–4 个工作线程，负责异步连接、下载和上传。后台按连接维护解析器、跨包解码器和单调时钟。收到新块前先结算已到期的帧，静默期间由定时器结算最后一帧。记录时使用墙钟时间。最小化、遮挡、切换视图或关闭某个显示标签均不暂停协议处理、应答、日志及定时发送。主发送与多帧循环默认沿用 50 ms 最小调度粒度。
2. **写入与切换**　每个连接仅一个写任务。手动、定时、自动应答和协议回复按序写入，明确区分入队、完成、部分写入、失败、取消及超时。成功写入表示底层写操作已完成，设备确认需按上层协议另判。切换时先停旧代次新写入，处理在途写入，再发布新代次。取消旧代次未执行的延迟回复、计时器和握手，拒绝迟到数据改变新连接。失败维持原连接或明确报告实际状态。终态只通知一次。
3. **队列预算**　按块数与有效字节数双重限制，每连接接收队列目标为 4,096 块、16 MiB，先触达者生效。另设进程总预算，并计入共享切片保留的底层分配。异步任务采用可取消的异步等待或非阻塞发送，禁止在 Tokio 工作线程上阻塞等候同步队列。可靠控制通道与数据通道分离，队列饱和仍能断开。网络可施加背压。硬件无法继续接收时记录缺口、重置对应解析状态、暂停不可靠应答并显式提示。
4. **日志**　显示筛选、裁剪或丢弃前分流。会话写入队列初始最多 65,536 块并设字节上限，16 KiB 缓冲、500 ms 刷盘。常规负载必须无缺号。慢盘、磁盘满或写失败时明确显示未写数量与记录中断状态，禁止静默丢旧记录。正常关闭先停生产再排空，3 秒仍未完成须报告未落盘数量并提供继续等待或导出选项。退出前同步排空防抖配置。日滚运行日志单独限 16,384 块，清理 30 天前的旧日志，过载计数独立展示。
5. **显示预算**　调试区每次最多取 64 KiB 或 4 ms，按较早达到的限制停止。标准档最多 2,000 行，240K 字符裁至 180K，省电档 1,000 行，120K 裁至 90K。每个终端的 `Term` 由单一显示消费者持有，展示队列上限 4 MiB，每次每标签最多 64 KiB，多标签共用全局时间预算并轮转。仅显示副本允许裁剪，记录丢弃数，最多每 5 秒提示一次并重置受影响的解码与转义状态。后台日志与协议状态不受显示截断影响。
6. **唤醒和心跳**　用 `AtomicBool` 合并重绘请求，清标志后重查积压，避免漏唤醒。`eframe::App::logic` 处理轻量状态与心跳响应，`ui` 只负责界面交互及绘图。看门狗每 5 秒发带编号的轻量探针并请求重绘，仅在预期可响应时累计连续 3 次未应答。调试器、系统休眠跳变超过 8 秒和已识别的系统模态状态需排除。验证隐藏窗口空闲和真实挂起两种情况。
7. **后端入口**　后台工厂提供设备枚举、打开、取消、参数变更和异步关闭。所有可能阻塞的 `SerialBackendExt` 调用只在后台执行。UI 接收结果快照，禁止在绘制回调内执行设备访问、长时间锁等待、序列化、磁盘操作和 HTTP 请求。

---

<a id="compat"></a>

## 3. 11 份 `Config/*.json` 的兼容规则、更新与恢复

### 3.1 `ConfigStorage` 路径探测与防损坏落盘契约

以 `src/SerialTool.App/Services/ConfigStorage.cs` 的路径、原子写入与防抖行为为基线。首次升级先遵循第 3.3 节快照和启动确认约束，确认前保持配置只读。
1. **配置目录解析顺序**：
   - 首选 `<exe 所在目录>/Config/`（便携模式），启动时以创建并删除 `.probe_<pid>_<uuid>` 文件验证可写性；
   - 若只读（如 `Program Files`），自动回落 `%LOCALAPPDATA%\SerialTool\Config\`；
   - **只读种子继承（`resolve_read_path`）**：回落后若主配置目录尚无目标文件，仍尝试从 `<exe 所在目录>/Config/<file>` 读取初始只读配置，首次保存时写入可写目录。
   - **日志目录同理**：首选 `<exe 目录>/Logs/`，只读回落 `%LOCALAPPDATA%\SerialTool\Logs\`。
2. **原子写入与防抖**：
   - UTF-8 **无 BOM** 编码，2 空格缩进（`serde_json::to_string_pretty`）；
   - 先写入同目录 `<file>.<uuid>.tmp`，再执行 `std::fs::rename`（Windows 上使用 `MoveFileExW(..., MOVEFILE_REPLACE_EXISTING)` 确保覆盖原文件原子性），失败清理 `.tmp`；
   - 高频配置变更（`ui_settings.json`、`send_frames.json`、`field_plots.json`、`auto_reply.json`、`tools_settings.json`、`update_settings.json`）走 **300ms 防抖异步合并写盘**；升级事务确认后才允许提交配置，主窗关闭 / 进程退出必须同步调用 `flush_all_pending()`。
3. **抗损坏备份**：
   - 区分字段错误、单条模板错误、整份损坏和权限错误。整份无效时先保全原件并生成带时间戳的 `.corrupt.*.bak` 副本，记录并提示后使用内存缺省值。只读源、备份失败、升级尚未确认时禁止写回默认值。已知主机库损坏时不得自动信任或自动覆盖。

### 3.2 11 份配置文件与双向兼容规则

核对 v1.8.5 的 DTO 和现有文件，只有 `frame_templates.json` 使用 camelCase，其余 10 份使用 PascalCase。`field_plots.json` 和 `auto_reply.json` 以 `MainViewModel.cs` 的 PlotDto、ReplyDto 为准。对历史拼写使用显式别名，写出时只保留规范键。特别检查 `AdcR1KOhm`、`AdcR2KOhm`、`MirrorETag`、`StableETag`、`PreviewETag` 和 `GitHub` 等大小写。

读取时先按 JSON 对象检查每一项，再构造存储 DTO。将缺失、显式 null、类型错误和越界值分别记录，先使用宽类型，再按旧版范围逐字段还原。`serde(default)` 仅处理缺失字段。保存时生成符合旧版默认值和必填类型的完整快照，禁止将 null 写入旧版非空字段。未知字段可按文件保留，认证凭据、密码和草稿遵循原有禁止落盘规则。

| # | 文件名 | 顶层结构 | 实际 JSON 命名风格 | C# 权威 DTO 来源 | 缺省/损坏回退行为 | Rust `serde` 兼容策略 |
|---:|---|---|---|---|---|---|
| 1 | `ui_settings.json` | Object | **PascalCase** | `MainViewModel.UiSettings` + `SendHistoryDto` | 逐字段恢复，预设和颜色规则见 5.5 节 | 52 项均为显式字段，额外映射只承接未知项 |
| 2 | `frame_templates.json` | Array | **camelCase** | `FrameTemplate` / `FrameField` / `PayloadSubField` | 逐项迁移、反序列化、校验并隔离无效项，全部无效或空时才用 5 套默认预设 | 保留 `lengthBytes` 等 v1 迁移入口。保留有效模板顺序及启用状态 |
| 3 | `send_frames.json` | Array | **`PascalCase`** | `MainViewModel.FrameDto` | 空/损坏自动生成 8 条空 HEX 帧（`PeriodMs=1000`） | `#[serde(rename_all = "PascalCase", default)]` + `extra` |
| 4 | `field_plots.json` | Array | **`PascalCase`** | `MainViewModel.PlotDto` | 空/损坏生成 1 条默认 `temp` 曲线（`AA55 传感器遥测帧`, `81`, `0.01 °C`） | 写出强制 `PascalCase`，读取对所有字段加 `camelCase` `#[serde(alias = "...")]` 双兼容 |
| 5 | `auto_reply.json` | Array | **`PascalCase`** | `MainViewModel.ReplyDto` | 空/损坏生成 2 条禁用样例 `reply1`、`reply2` | 写出强制 `PascalCase`，读取加 `camelCase` alias 双兼容 |
| 6 | `known_hosts.json` | Array | **`PascalCase`** | `KnownHostsStore.KnownHostEntry` | 损坏按空库处理（不主动覆盖，Trust 时才重写） | `#[serde(rename_all = "PascalCase")]`：`Host`, `Port`, `Algorithm`, `FingerprintSha256` |
| 7 | `terminal_sessions.json` | Array | **`PascalCase`** | `SavedSessionsStore.SavedSession` | 过滤 `Name`/`Host` 为空项；`Notes` 缺省空串；**密码绝不落盘** | `#[serde(rename_all = "PascalCase", default)]`：`Name`, `Kind`, `Host`, `Port`, `User`, `AuthIndex`, `KeyPath`, `Notes` |
| 8 | `rtt_last.json` | Object | **`PascalCase`** | `RttLastUsed` | 缺省/损坏返回 `None`；`Sn` 缺省空串（按探针 S/N 绑定记忆） | `#[serde(rename_all = "PascalCase", default)]`；v1.9.0 统一改走 `ConfigStorage` 以支持只读目录 |
| 9 | `tools_settings.json` | Object | **`PascalCase`** | `ToolsSettings.ToolsSettingsDto`（34 项参数） | 所有字段可空，加载/保存均做范围 clamp；绝不存输入草稿 | `#[serde(rename_all = "PascalCase", default)]` + 严格复刻 34 项默认值与 clamp 边界 |
| 10 | `update_settings.json` | Object | **`PascalCase`**（`SourceMode` 枚举串 `PascalCase`） | `UpdateSettingsData`（12 项） | `SourceMode` 未知值回落 `Auto`；缓存 JSON 上限 256 KiB | `#[serde(rename_all = "PascalCase", default)]`；`SourceMode` 为 `Auto`、`OfficialMirror`、`GitHub` |
| 11 | `feedback_settings.json` | Object | **`PascalCase`** | `FeedbackSettingsData`（4 项） | `PreferRedactPrivacy` 默认 `true`；时间统一转 UTC | `#[serde(rename_all = "PascalCase", default)]`：`LastAcknowledgedCrashUtc`, `PreferRedactPrivacy`, `SubmissionEndpointUrl`, `SubmissionAppKey` |

#### 发送行尾与配置往返

`TxLineEndingIndex` 采用 v1.8.5 的固定编号，依据 `MainViewModel.cs` 的 `CurrentLineEndingString`。不能从新版下拉框的视觉顺序推断编号。

| 保存值 | 模式 | 文本 AT 的实际出线字节（HEX） |
|---|---|---|
| 0 | 无 | `41 54` |
| 1 | LF | `41 54 0A` |
| 2 | CR | `41 54 0D` |
| 3 | CRLF | `41 54 0D 0A` |

测试主发送、文本多帧和循环发送。HEX 输入 `41 54` 在四档下始终只发送两个字节。按旧版处理文本多帧转义、奇数位与非法输入。对配置比较字段语义、实际行为与旧版可读性，对通信结果逐字节比较。

#### Rust 存储 DTO 示例

下例接收经过逐项清洗的值，注释中的默认值在规范化阶段应用。对 `Baud` 保持字符串格式，端口先读为有符号宽整数再校验 1–65535。旧配置缺失颜色时依照 5.5 节补齐。

```rust
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UiSettingsFile {
    // --- 连接与收发 ---
    pub conn_type_index: Option<i64>,          // 0=Serial, 1=TCP, 2=SSH
    pub selected_port_name: Option<String>,
    pub baud: Option<String>,                  // 默认 "115200"（注意：v1.8.5 为字符串！）
    pub data_bits: Option<i64>,                // 5..=8, 默认 8
    pub stop_bits_index: Option<i64>,          // 0=1, 1=1.5, 2=2
    pub parity_index: Option<i64>,             // 0=None, 1=Even, 2=Odd, 3=Mark, 4=Space
    pub tcp_host: Option<String>,              // 默认 "192.168.1.100"
    pub tcp_port: Option<i64>,                 // 默认 8899
    pub tcp_timeout_ms: Option<i64>,           // 200..=30000, 默认 3000
    pub ssh_host: Option<String>,
    pub ssh_port: Option<i64>,                 // 默认 22
    pub ssh_user: Option<String>,
    pub ssh_auth_index: Option<i64>,           // 0=Password, 1=KeyFile
    pub ssh_key_path: Option<String>,
    pub show_hex: Option<bool>,
    pub rx_encoding_mode_index: Option<i64>,   // 0=Auto, 1=UTF-8, 2=GBK
    pub rx_timeout_ms: Option<i64>,            // 0..=5000, 默认 20
    pub tx_hex_mode: Option<bool>,
    pub tx_line_ending_index: Option<i64>,     // 0=None, 1=LF, 2=CR, 3=CRLF
    pub tx_cyclic: Option<bool>,
    pub tx_period_ms: Option<i64>,             // 默认 1000
    pub auto_reconnect: Option<bool>,
    pub send_history: Option<Vec<SendHistoryEntry>>, // { Content: String, IsHex: bool }

    // --- 窗口与面板几何 ---
    pub window_left: Option<f64>,
    pub window_top: Option<f64>,
    pub window_width: Option<f64>,
    pub window_height: Option<f64>,
    pub window_maximized: Option<bool>,
    pub tools_panel_width: Option<f64>,
    pub composer_height: Option<f64>,
    pub multi_frame_content_weight: Option<f64>,
    pub multi_frame_note_weight: Option<f64>,
    pub show_frames_panel: Option<bool>,
    pub show_wave_panel: Option<bool>,
    pub show_terminal_panel: Option<bool>,
    pub sidebar_collapsed: Option<bool>,
    pub sidebar_card_order: Option<Vec<String>>, // 默认 ["conn","pins","rxcfg","parse","log"]

    // --- 波形与曲线 ---
    pub wave_follow: Option<bool>,
    pub field_follow: Option<bool>,
    pub wave_window_sec: Option<f64>,          // 默认 0.1
    pub field_window_sec: Option<f64>,         // 默认 60.0
    pub wave_decode_baud: Option<i64>,         // 默认 115200
    pub wave_hex_mode: Option<bool>,
    // 外观预设、全部 52 个 JSON 颜色字段和旧版别名
    pub active_preset_name: Option<String>,
    // 视图
    pub main_bg: Option<String>,                    // MainBg · 调试视图背景
    pub terminal_bg: Option<String>,                // TerminalBg · 终端视图背景
    pub chart_bg: Option<String>,                   // ChartBg · 图表视图背景
    pub template_bg: Option<String>,                // TemplateBg · 模板视图背景
    pub tools_bg: Option<String>,                   // ToolsBg · 工具视图背景
    pub bar_bg: Option<String>,                     // BarBg · 顶部 / 状态栏
    pub pop_bg: Option<String>,                     // PopBg · 弹层 / 菜单底

    // 控件
    pub panel: Option<String>,                      // Panel · 面板 / 卡片
    pub sub_card: Option<String>,                   // SubCard · 次级卡片
    pub input_bg: Option<String>,                   // InputBg · 输入框底色
    pub sel_bg: Option<String>,                     // SelBg · 下拉框底色
    pub button_bg: Option<String>,                  // ButtonBg · 按钮底色
    pub border: Option<String>,                     // Border · 边框
    pub control_border: Option<String>,             // ControlBorder · 控件外框
    pub separator: Option<String>,                  // Separator · 分割 / 网格线
    pub fill: Option<String>,                       // Fill · 柔底 / 胶囊
    pub fill2: Option<String>,                      // Fill2 · 滚动条 / 悬停
    pub seg_bg: Option<String>,                     // SegBg · 分段底槽
    pub seg_active: Option<String>,                 // SegActive · 分段选中
    pub sw_on: Option<String>,                      // SwOn · 开关开启
    pub sw_off: Option<String>,                     // SwOff · 开关关闭

    // 文字
    pub text: Option<String>,                       // Text · 正文文字
    pub muted: Option<String>,                      // Muted · 次要文字
    pub accent: Option<String>,                     // Accent · 强调色
    pub accent_fg: Option<String>,                  // AccentFg · 高亮按钮字
    pub tint_text: Option<String>,                  // TintText · 浅底高亮字
    pub tint_bg: Option<String>,                    // TintBg · 浅底胶囊底
    pub hover: Option<String>,                      // Hover · 悬停高亮
    pub selected: Option<String>,                   // Selected · 选中高亮

    // 高亮
    pub filter_match_bg_hex: Option<String>,        // FilterMatchBgHex · 筛选词高亮
    pub filter_match_row_bg_hex: Option<String>,    // FilterMatchRowBgHex · 筛选命中行
    pub find_match_bg_hex: Option<String>,          // FindMatchBgHex · 查找命中底
    pub find_current_bg_hex: Option<String>,        // FindCurrentBgHex · 查找当前底
    pub find_current_border_hex: Option<String>,    // FindCurrentBorderHex · 查找当前框
    pub ok_bg_hex: Option<String>,                  // OkBgHex · 成功浅底
    pub danger_bg_hex: Option<String>,              // DangerBgHex · 错误行 / 浅底
    pub warn_bg_hex: Option<String>,                // WarnBgHex · 警告浅底

    // 数据
    pub tx: Option<String>,                         // Tx · 发送行 TX
    pub rx: Option<String>,                         // Rx · 接收行 RX
    pub auto: Option<String>,                       // Auto · 自动应答
    pub cmd: Option<String>,                        // Cmd · 命令字节
    pub tail: Option<String>,                       // Tail · 校验字节
    pub ok: Option<String>,                         // Ok · 连接 / 通过
    pub warn: Option<String>,                       // Warn · 警告色
    pub err: Option<String>,                        // Err · 错误 / 断开
    pub wave_rx_hex: Option<String>,                // WaveRxHex · 时序 RX 波
    pub wave_tx_hex: Option<String>,                // WaveTxHex · 时序 TX 波

    // 终端
    pub term_content_bg: Option<String>,            // TermContentBg · 终端内容底
    pub term_text: Option<String>,                  // TermText · 终端正文
    pub term_muted: Option<String>,                 // TermMuted · 终端弱化字
    pub term_cursor_hex: Option<String>,            // TermCursorHex · 终端光标
    pub term_tab_strip_bg_hex: Option<String>,      // TermTabStripBgHex · 终端标签栏

    pub tx_color: Option<String>,  // 旧键 TxColor
    pub rx_color: Option<String>,  // 旧键 RxColor
    pub ui_font_family: Option<String>,
    pub ui_font_size: Option<String>,
    pub performance_mode: Option<String>, // auto / standard / lowpower

    // 只保留经检查可回写的未知字段，禁止覆盖上述已知字段。
    #[serde(flatten)]
    pub extra: std::collections::BTreeMap<String, serde_json::Value>,
}
```

### 3.3 双源更新、首次迁移与失败恢复

1. **双源检查协议**：
   - **源策略**　保留 `Auto`、`OfficialMirror` 和 `GitHub`。自动模式稳定版先查镜像，无有效候选时再查 GitHub。启用预览后即使镜像成功也查询 GitHub，合并有效候选并筛选通道和跳过版本，选择最高可用版本，同版本优先镜像。单源模式不跨源。
   - **官方镜像清单**：`GET https://app.cor2m4tes.com/serial-tool/manifest.json`
     - 支持 `If-None-Match`（`MirrorETag`），收到 `304 Not Modified` 时复用有效的 `CachedMirrorJson`；
     - 严格验证 `schemaVersion == 1`、`packages` 中按当前架构选包（`win-x64` 优先，ARM64 回退 `win-x64`）、相对下载路径（如 `"./latest/SerialTool.exe"`）基于 `manifestUri` 解析为绝对 URL；
     - **主机安全白名单**：必须 `https://` 且 Host 为 `app.cor2m4tes.com` 或 `*.cor2m4tes.com`（仅测试模式允许 loopback HTTP）。
   - **GitHub Releases 回退**：
     - 正式版通道：`GET https://api.github.com/repos/murakami-yu/Serial_Tool/releases/latest`；预览版通道：`GET .../releases?per_page=8`；
     - 必带 `User-Agent: SerialTool/<version>`、`Accept: application/vnd.github+json` 与 `If-None-Match`（`StableETag` / `PreviewETag`）；
     - 遇到 `403` / `429` 匿名限流时，自动请求 `https://github.com/murakami-yu/Serial_Tool/releases/latest`（禁用自动重定向），解析 `302 Location: .../releases/tag/vX.Y.Z` 推导 `https://github.com/murakami-yu/Serial_Tool/releases/download/vX.Y.Z/SerialTool.exe`。此分支只提供版本及推导地址，预期长度和哈希均可能缺失。
     - **主机安全白名单**：仅放行 `https://` 下的 `github.com`、`*.github.com`、`*.githubusercontent.com`；
     - 解析 Asset 的 `digest` 字段（`"sha256:<64位hex>"`）提取预期哈希。
   - **启动自动检查冷却**：距 `LastCheckedUtc` 不足 **30 分钟**跳过启动自动检查，手动点「检查更新」忽略冷却与 `SkippedVersion`。

2. **下载、校验和安装资格**
   - 校验来源和每次跳转，正式模式限定 HTTPS。仅在显式测试参数下允许回环源，测试数据与正式缓存分离。`304` 遇到缺失或无效缓存时取消条件头并完整重取一次。
   - 要自动替换，必须先获得与目标版本、包名、架构相符的有效 SHA-256 元数据。302 降级或摘要缺失时可展示版本和发布页，先补齐可信元数据，否则仅提供手动下载。不得把计算出的本地哈希当作预期哈希。
   - 同盘暂存 `.update_staging/SerialTool_v<ver>.<pid>.part`。流式写入并计算 SHA-256，实际大小至少 4096 B，声明大小大于零时必须相等。校验 MZ、PE 偏移及签名、可执行文件头和目标架构。当前发布包为 win-x64，要求 AMD64 与 PE32+，ARM64 主机仅在支持 x64 兼容运行的情况下接受该包。保留旧格式识别测试，另测安装资格。
   - 校验通过后改名为 `.verified.exe`。复用缓存和应用更新前重新核对候选信息及文件完整性。下载中断保留现有程序，安全清理本次临时文件。

3. **升级事务与回滚**
   - **安装前**　保护 Cargo 与 .NET 开发输出目录。只读目录将核验后的程序另存到 `%LOCALAPPDATA%\SerialTool\Updates\` 并定位，原目录保持不动。有活跃收发、定时任务、终端或日志时先显示摘要并允许取消。确认后停收发、排空日志和配置，保留原文件名与配置快照，记录本次版本、路径、阶段和摘要。
   - **原位替换**　先保留旧文件为 `<原名>.old` 或 `<原名>.<pid>.old`，再移入新文件。保持自定义文件名，旧式带版本名的官方包按既有规则迁移。两个重命名操作间可被中断，须能据记录恢复。移入或启动失败时先移走失败的新文件，再恢复原路径。目标文件冲突时停止并保留可恢复副本。
   - **旧版启动参数**　兼容下列参数，路径通过参数列表传递。等待旧 PID 只用于释放句柄，不能据此判断升级成功。

     ```text
     SerialTool.exe --wait-pid <old_pid> --cleanup-old "<old_backup_path>" --updated-from <old_version>
     ```

   - **WPF v1.8.5 → Rust**　旧版只能判断进程是否创建。新版在初始化图形和加载配置前记录未完成状态，在实际可写配置目录旁创建私有快照并保留只读种子来源。快照失败时保持只读，禁止以默认配置覆盖原件。完成配置读取、关键服务初始化和主窗首帧成功呈现后才标记启动成功，并开放保存。启动异常或标记缺失时保留旧文件，在下次启动图形初始化前提供恢复入口。若新程序完全无法启动，恢复说明须指导用户关闭相关进程、保留故障 exe、将已确认属于本次更新的旧文件恢复原名，按需恢复原快照再启动。不得承诺已发布的 WPF 能自动回滚。
   - **Rust → 后续版本**　由同一单文件的临时副本担任后台更新助手，保持单文件分发。助手等待旧进程退出并执行替换，校验本次事务的成功确认。超时或提前退出时先确认新进程已停止，再恢复旧程序及确有变更的配置。若仍占用，保留备份并显示恢复选项。对中断后的各个阶段实现幂等恢复。
   - **清理**　仅在确认成功且回退保留期结束后删除本次记录中归属当前应用的备份。校验规范化目录、原文件名、PID 与事务记录，对首次 WPF 迁移按严格旧版命名识别。禁止通配清扫同目录其他 exe 备份。对暂存区仅清理已确认不再使用的本应用文件，失败留待下次重试。

### 3.4 Cloudflare Worker 免登录直传与 `PrivacyRedactor` 兼容规格

服务端 `server/cloudflare-worker/src/index.mjs` **零改动复用**，确保直传至 `Serial_Tool_Logs` 私有归档库、`Serial_Tool` Issue 及 `LOG_Tracker` 自动拉取链路完全兼容：

| 接口 | 方法与编码 | 请求头 | 体积上限与校验 | 负载字段（严格 `camelCase`） |
|---|---|---|---|---|
| `/api/v1/health` | `GET` | `X-SerialTool-Version` | — | 响应解析 `{ ok, service, version, maxUploadBytes, issuesEnabled, message }` |
| `/api/v1/feedback` | `POST` `application/json` | `X-SerialTool-Version`, `X-SerialTool-App-Key`（有值才发） | ≤ 128 KiB（131,072 B） | `submissionId`(`FB-YYYYMMDD-XXXXXX`), `category`, `categoryLabel`, `labels`, `title`, `description`, `expectedOutcome`, `includeEnvironmentInfo`, `appVersion`, `osVersion`, `markdown` |
| `/api/v1/logs` | `POST` `multipart/form-data` | 同上 | `metadata` ≤ 256 KiB，`.zip` ≤ `min(服务端 maxUploadBytes, 12 MiB)` | Part 1 名称 `"metadata"` (`application/json`): `submissionId`(`LOG-YYYYMMDD-XXXXXX`), `title`, `problemDescription`, `reproductionSteps`, `appVersion`, `osVersion`, `redacted`, `redactionCount`, `packagedFileCount`, `bundleFileName`, `markdown`；<br>Part 2 名称 `"bundle"` (`application/zip`, filename=`<bundleFileName>`): 校验 `PK\x03\x04` 魔数的 `.zip` 诊断包 |

- **地址安全校验（`DiagnosticEndpointValidator`）**：
  - 默认内置地址：`https://serialtool-intake.cor2m4tes.workers.dev`（支持编译期注入与 `feedback_settings.json` 覆盖）；
  - 远程地址强制 `https://`，仅严格回环（`localhost` / `127.0.0.1` / `::1`）允许 `http://`；
  - 拒绝空白/控制字符、userinfo（`@`）、query（`?`）、fragment（`#`），裁剪末尾 `/`；
  - 客户端密钥作用域保护：仅当目标地址等于内置默认地址或用户显式配置的自定义地址时才附带对应 `X-SerialTool-App-Key`，严防密钥泄露给第三方 URL。
- **`PrivacyRedactor` 9 阶段确定性幂等脱敏管线**（必须与 C# 版逐条一致并通过全部脱敏单测，且 `redact(redact(x)) == redact(x)`）：
  1. URI 凭据（`scheme://user[:pass]@host` → `scheme://<user>[:<secret>]@<host>`）；
  2. 密钥/令牌键值对（`password`/`token`/`secret`/`api_key` 等 → `<secret>`，跳过 `null`/`none`/`unknown`/`<secret>`）与 `Authorization: Bearer/Basic ...`；
  3. 裸 `user@host[:port]` → `<user>@<host>[:port]`（当 host 全为 ASCII 数字时跳过，避免误伤 `COM3@115200`）；
  4. Windows/Unix 用户目录路径（`C:\Users\<name>\` → `C:\Users\<user>\`，`/Users/<name>/` → `/Users/<user>/`，保留 `Public`/`Default`/`Default User`/`All Users`/`Shared`）；
  5. USB 实例序列号（`USB\VID_xxxx&PID_xxxx\<sn>` 保留 VID/PID，序列号替换为 `<serial>`）、FTDI 总线序列号及 `S/N` / `SerialNumber` 键值；
  6. IPv6 地址（必须在 IPv4 之前执行，确保 `::ffff:192.168.1.1` 整体脱敏为 `<ipv6>`，跳过 `::`）；
  7. 非回环 IPv4（保留 `127.0.0.1` 和 `0.0.0.0`，且向前检查最多 28 个 UTF-16 单元的上下文跳过 `Version=1.8.5.0`、`Windows NT 10.0.22631.1` 等版本号）；
  8. 显式 `MachineName`（长度 ≥ 2，替换为 `<machine>`，动态正则按 LRU ≤ 64 缓存）；
  9. 显式 `UserName` 与 `BaseDirectory` 推断用户名（仅在路径段/认证/域/主机上下文中替换为 `<user>`，不破坏常规英文单词，且跳过 `app`/`logs`/`config`/`windows` 等内置系统/工程目录名）。
  > Rust 正则匹配位置使用 UTF-8 字节偏移。先取匹配位置之前的合法字符串，从末尾按 `char_indices().rev()` 迭代并用 `len_utf16()` 累计，最多回看 28 个 UTF-16 单元，遇到跨越边界的字符时在其后停止。禁止将固定字节偏移直接用作字符串边界。验收覆盖中文、emoji、版本号和 IP 混排、超长单行、幂等性及换行保持。启用脱敏时若处理失败，中止本次导出或上传并明确提示。

- **附件隐私与测试**　默认开启文本脱敏。会话日志须逐项选择，二进制转储默认不选，勾选时明确告知不能文本脱敏并单独确认。预览展示实际附件、脱敏范围与目标地址。自检使用合成数据和回环 Worker 模拟，联调用隔离测试目标，避免向正式仓库写入测试 Issue 或上传真实转储。验证超限、取消、超时、临时文件清理和密钥作用域。

---

<a id="backends"></a>

## 4. 传输后端与 Windows 平台实现

### 4.1 串口后端（`serialtool-backends/src/serial.rs` + `serialtool-platform/src/windows/serial_enum.rs`）

1. **SetupAPI 端口枚举与友好名（替代慢速 WMI）**：
   - 使用 `windows::Win32::Devices::DeviceAndDriverInstallation` 调用 `SetupDiGetClassDevsW(&GUID_DEVCLASS_PORTS, DIGCF_PRESENT)` 遍历设备实例；
   - 读取 `SetupDiGetDeviceRegistryPropertyW(SPDRP_FRIENDLYNAME)` 与注册表 `PortName`（`SetupDiOpenDevRegKey` → `RegQueryValueExW("PortName")`），同时解析 `SPDRP_HARDWAREID` 提取 `VID_xxxx` / `PID_xxxx`；
   - 以实际 COM 号清单为基础，用 SetupAPI 补充设备名称，过滤非串口设备，按 COM 号数值排序。权限不足、缺少友好名或虚拟串口未列入 Ports 类时保留可用端口。通过实测记录枚举延迟和热插拔结果。
2. **串口配置与在线修改**
   - 以 [serial2 0.2.41](https://docs.rs/serial2/0.2.41/serial2/struct.Settings.html#method.as_raw_dbc_mut) 为 Spike 验证基线，锁定实际采用版本并启用 Windows 所需特性。自定义波特率输入按 v1.8.5 接受 50–12,000,000，实际可用值由驱动决定。实测 74880、921600、2000000 和 3000000。
   - 显式转换旧编号。校验 0/1/2/3/4 对应 None/Even/Odd/Mark/Space，停止位 0/1/2 对应 1/1.5/2。[Parity](https://docs.rs/serial2/0.2.41/serial2/enum.Parity.html) 和 [StopBits](https://docs.rs/serial2/0.2.41/serial2/enum.StopBits.html) 的通用枚举无法完整表达后两种校验及 1.5 停止位。通过原始 DCB 扩展或 Win32 GetCommState/SetCommState 配置，实际读回参数。按 Windows 限制验证 5 数据位配 1.5 停止位，非法组合或硬件不支持时明确报错。
   - 首次打开、热修改与换口使用同一参数映射。修改前保留完整 DCB 和引脚状态，写入成功且读回一致才提交新状态。失败时回滚、复查并同步 UI，恢复失败则停止发送并报告端口状态，禁止静默降级。
   - **信号线**：`set_rts` / `set_dtr` 直接映射 `serial2` 方法；`read_cts` / `read_dsr` 异常时静默收敛返回上次缓存值，绝不因 USB 转串口廉价芯片不支持查询而弹窗崩溃。
3. **原子端口热切换（`switch_port`）**：
   - 同端口名直接走 `update_parameters`（防止二次打开同一 COM 口触发 `ERROR_ACCESS_DENIED`）；
   - 异端口先打开并读回新口配置、继承 RTS/DTR，验证成功后按 2.5 节切换连接代次。激活新读线程并关闭旧句柄，后台有界等待旧线程退出。新口失败时保持旧会话，不发送误断线事件。
4. **拔线即释放句柄防僵尸 COM 口**：
   - 读线程捕获 `ERROR_GEN_FAILURE` / `ERROR_BAD_COMMAND` / `ERROR_ACCESS_DENIED` / `ERROR_OPERATION_ABORTED` / EOF 时，立即执行 `close_session_if_current` 关闭并 drop `SerialPort`（释放内核文件句柄），随后发送 `BackendEvent::Disconnected`，确保用户重插同一 USB 串口后不会出现 COM 占用死锁。
5. **USB 热插拔监听**：
   - 主窗 `WndProc` 子类拦截 `WM_DEVICECHANGE`（`0x0219`），仅对 `DBT_DEVNODES_CHANGED (0x0007)`、`DBT_DEVICEARRIVAL (0x8000)`、`DBT_DEVICEREMOVECOMPLETE (0x8004)` 触发 **300ms 防抖**后台静默刷新串口列表，并在开启 `AutoReconnect` 且目标端口重新出现时触发重连。

### 4.2 TCP 透传后端（`serialtool-backends/src/tcp.rs`）

- 基于 `tokio::net::TcpStream` + `socket2::SockRef`：
  - 连接超时：`tokio::time::timeout(Duration::from_millis(cfg.connect_timeout_ms.max(200)), TcpStream::connect(...))`（默认 3000ms）；
  - `set_nodelay(true)`；
  - `socket2::TcpKeepalive::new().with_time(20s).with_interval(5s).with_retries(3)`（失败静默忽略，兼容回环套接字）；
  - 写通道受 `Mutex` / 专用写任务保护并套 3000ms 写超时；读循环 8 KiB 缓冲，读取 `0` 字节或 I/O 错误时释放流并发送 `BackendEvent::Disconnected`。
- 已连接时支持串口、TCP、SSH 方式切换。TCP 地址、端口、超时和 SSH 主机、端口、用户名、认证等变更在回车、失焦或切换认证时校验并热切换。相同端点跳过，失败后真实显示原连接或已断开状态，成功后在接收区插入切换分隔行。

### 4.3 SSH 交互终端后端（`serialtool-backends/src/ssh.rs`）

- 采用 `russh`，依锁定版本选择配套的密钥接口。Spike 验证目标工具链、加密提供程序和干净系统动态库依赖。
  - **认证链顺序**：
    1. 私钥模式：加载 OpenSSH / PEM 私钥（支持口令解密）；若文件头含 `PuTTY-User-Key-File-` 则立即返回明确中文提示「暂不支持 PuTTY .ppk 格式，请先使用 PuTTYgen 转换为 OpenSSH 格式」；
    2. 密码模式：先尝试 `authenticate_password`，若服务端返回支持 `keyboard-interactive` 且密码认证被拒，自动回退 `authenticate_keyboard_interactive_start` / `_respond`（自动以密码应答 PAM 提示，兼容仅开 PAM KbdInt 的嵌入式 Linux/路由器）。
  - **TOFU 主机指纹异步挂起确认（绝不死锁 UI）**：
    - 在 `russh::client::Handler::check_server_key(&mut self, server_public_key)` 中计算 OpenSSH SHA-256（无填充 Base64，`SHA256:...`）与 MD5 指纹；
    - 查询 `KnownHostsStore`：若 `Trusted` 直接返回 `Ok(true)`；若 `New` 或 `Changed`，构造 `(oneshot::Sender<bool>, oneshot::Receiver<bool>)`，将 `HostKeyChallenge`（含 `changed: bool`）连同 `Sender` 通过连接代次关联的独立控制通道送达 UI并触发 `ctx.request_repaint()`，`await` `Receiver` 等待用户点击「信任并继续」或「拒绝」；关闭、切换、取消或超时默认拒绝，旧会话的确认不能授权新连接。用户确认信任后持久化写入 `Config/known_hosts.json`。
  - **PTY 与窗口变更**：连接成功后 `channel_open_session` → `request_pty(false, "xterm-256color", cols.max(10), rows.max(2), cols * 10, rows * 20, &[])` → `request_shell(false)`；运行期尺寸变化通过有界控制通道发送 `channel.window_change(...)`，断线竞态静默忽略；启用 `keepalive_interval: Some(Duration::from_secs(20))`。

### 4.4 Telnet 后端（`serialtool-backends/src/telnet.rs`）

- 在 `serialtool-backends` 中将 `TelnetNegotiator` 逐行平移为纯 Rust 5 状态机（`Data | Iac | Negotiate | Sub | SubIac`）：
  - 快速路径：当 `state == Data` 且 `memchr::memchr(0xFF, chunk).is_none()` 时零状态机扫描直出净数据；
  - 策略完全对齐现网：`WILL ECHO(1)` / `WILL SGA(3)` → 回 `IAC DO <opt>`；其他 `WILL` → 回 `IAC DONT <opt>`；一切 `DO` → 回 `IAC WONT <opt>`；`WONT`/`DONT` 不回复；`IAC IAC` 解为 `0xFF`；`SB ... IAC SE` 完整丢弃；
  - 发送侧 `escape_iac(data)` 对每个 `0xFF` 双写 `0xFF 0xFF`；
  - 底层 TCP 写流由同一把异步 `Mutex` 保护，保证自动协商回包与用户输入绝不字节交错。

### 4.5 SEGGER J-Link RTT 后端（`serialtool-backends/src/rtt/`）

严格封堵 `JLinkNative.cs` 与 `RttBackend.cs` 实机踩出的全部 6 个致命 ABI / 线程雷区：

1. **进程级常驻永不卸载（`OnceLock<JLinkNative>`）**：
   - 使用 `static INSTANCE: OnceLock<JLinkNative> = OnceLock::new();`（外加初始化期 `Mutex` 允许重试未安装场景）；
   - `JLinkNative` 持有 `libloading::Library` 直到进程退出，**严禁在断开连接时 `drop(Library)` / `FreeLibrary`**（防止 J-Link 内部残留线程跳入已卸载内存瞬崩）；仅在初始化期符号绑定失败回滚时释放 `Library`；断开连接只调 `JLINKARM_Close`。
   - 4 级定位链 100% 复刻：exe 同目录 → 注册表 `HKLM` / `HKCU` ×（64位视图 / `KEY_WOW64_32KEY`）`SOFTWARE\SEGGER\J-Link\InstallPath` → 环境变量 `SEGGER_JLINK_ROOT_PATH` → `Program Files` / `Program Files (x86)` / `%LOCALAPPDATA%\Programs` 下 `SEGGER\JLink*` 倒序；遇到 32 位 DLL（`ERROR_BAD_EXE_FORMAT = 193`）记录诊断原因并继续尝试下一个候选。

2. **精确 264 字节 `#[repr(C)]` `JLINK_EMU_CONNECT_INFO` 结构体**：
   ```rust
   #[repr(C)]
   #[derive(Clone, Copy)]
   pub struct JLinkEmuConnectInfo {
       pub serial_number: u32,
       _reserved: [u8; 260],
   }
   const _: () = assert!(std::mem::size_of::<JLinkEmuConnectInfo>() == 264);
   ```
   两步协议：`count = JLINKARM_EMU_GetList(1 /* USB */, ptr::null_mut(), 0)` → 分配 `vec![zeroed; min(count, 16)]` → 再次调用读取 `serial_number`（彻底杜绝 128B 堆越界踩崩溃）。

3. **FFI 回调签名精确对齐 + `catch_unwind` 防护**：
   - `extern "C" fn on_unsecure_dialog(title: *const c_char, msg: *const c_char, flags: u32) -> i32`：内部全量包在 `std::panic::catch_unwind(|| { ... })` 中，仅做安全日志转发，**恒定返回 `2`（`DLG_BUTTON_NO`）**；
   - `extern "C" fn on_dll_log(msg: *const c_char)` 与 `on_dll_err(msg: *const c_char)`：同样 `catch_unwind`，绝不持任何业务锁、绝不触碰 UI，只向无锁 `AppLog` 通道投递字符串。

4. **GUI 进程 `OpenEx` 挂死拦截与精确调用顺序（全局 `Gate: Mutex<()>` 串行）**：
   - 进程级单连接槽 `static ACTIVE_SESSION: AtomicU64`（拦截同进程并发二次连接）；
   - **前置拦截**：进入 `OpenEx` 前必须先调 `enum_usb_serial_numbers()`，在线探针为空或不含目标 S/N 时毫秒级直接返回错误，**绝不把无探针状态送进 `OpenEx`**；
   - 先注册 `JLINKARM_SetErrorOutHandler` / `SetWarnOutHandler` → `SelectByUSBSN` / `SelectUSB(0)` → `JLINKARM_OpenEx` → 再注册 `JLINK_SetHookUnsecureDialog`（兼容 `JLINKARM_SetHookUnsecureDialog`）→ `TIF_Select(SWD=1 / JTAG=0)` → `SetSpeed` → 软检查 `DEVICE_GetIndex`（不在库仅告警不拦截，兼容 N32WB031 等小众芯片）→ `ExecCommand("Device = ...")` → 若 `!IsConnected()` 则 `Connect()` → 若 `reset_target` 则 `ResetAndRun(10ms)` → `RTTERMINAL_Control(START, cfg_or_null)`（若 `cfg` 有地址传 16 字节 `#[repr(C)] [u32; 4]`）。

5. **有界异步下行写队列（防目标固件不读下行缓冲卡死 UI）**：
   - 独立写线程消费 `crossbeam::channel::bounded::<Bytes>(64)`；
   - `try_write()` 非阻塞入队。队列满时返回错误，累计拒绝次数并提示，禁止记作发送成功。
   - 写线程按实际返回值处理部分写入，返回 0 时每 10 ms 重试。单块累计超过 2,000 ms 则报告已写字节数与失败原因，取消积压并为每个受影响请求返回结果。
   - 读线程以 4096 B 缓冲 + 10ms 空闲轮询读取上行通道，返回 `< 0` 触发自关闭并上报 `Disconnected`。

6. **未来扩展位（`probe-rs`）**：
   - 在 `serialtool-backends/src/rtt/` 下将 `RttBackend` 实现抽象为后端枚举/Trait（`RttEngine::SeggerDll` | `#[cfg(feature = "probe-rs-rtt")] RttEngine::ProbeRs`），v1.9.0 默认交付 100% 兼容现网的 `SeggerDll`，后续版本无需改 UI/接口即可勾选开启 `probe-rs` 免驱支持 ST-Link / CMSIS-DAP / DAPLink。

### 4.6 本地 Shell / ConPTY 后端（`serialtool-platform/src/windows/conpty.rs`）

- **选型决定**：Windows 下**直接基于 `windows 0.101` crate 复刻 `ConPtySession.cs` 的精确拆卸序列**，非 Windows 平台（macOS/Linux）使用 `portable-pty`。原因：通用封装库往往在 Win10 1809–22H2 关窗退出的 `ClosePseudoConsole` 顺序与 `LdrShutdownProcess` 竞态上处理不够彻底，而仓库已有经过真机验证的 430 行精确实现。
- **Shell 探测顺序**：`%ProgramFiles%\PowerShell\7\pwsh.exe -NoLogo` → `powershell.exe -NoLogo` → `cmd.exe`。
- **自然退出**　监听子进程句柄。Shell 执行 `exit` 后即使 conhost 仍持有输出管道，也能触发退出处理。短暂排空末尾输出后统一进入幂等拆卸，自然退出、读 EOF、主动关标签和应用关窗共用一次性通知与释放逻辑。
- **Win10 死锁规避拆卸序列（必须在后台线程池执行）**：
  1. 关闭父进程持有的输入写端 `_hInWrite`（向子 Shell 发送 EOF）；
  2. 非退出态等待子进程自然退出（短暂宽限），超时或应用退出态立即 `TerminateProcess(_hProc, 0)`；
  3. 对读线程记录的 Win32 TID 调用 `OpenThread(THREAD_TERMINATE | THREAD_SUSPEND_RESUME | SYNCHRONIZE, ...)` + **`CancelSynchronousIo(h_read_thread)`** 强制打断阻塞在 `ReadFile(_hOutRead)` 上的读线程；
  4. `join` 读线程（有界超时）；
  5. 调用 `ClosePseudoConsole(_hPC)`，释放 `_hOutRead`、`_hProc`、`_hThread` 与 `DeleteProcThreadAttributeList` / `HeapFree`。
- **应用退出期 Loader Lock 守卫**：主窗关闭触发退出前，先调用所有活跃 `ConPtySession::dispose_for_exit()` 并在**主线程退出前有界等待（例如 1500ms）后台拆卸完成**，彻底杜绝后台线程在 Win32 `LdrShutdownProcess`（持有 Loader Lock）期间调用 `ClosePseudoConsole` 导致进程残留僵尸状态。

---

<a id="desktop"></a>

## 5. `egui / eframe` 桌面 UI 与完整调色功能

### 5.1 技术栈与最低编译器版本

Lyra 用作设计系统与 Windows 集成参考。Serial Tool 从项目根目录独立构建，实际依赖版本与最低编译器以本项目的锁文件和构建验证为准。

| 维度 | `Lyra` 实际配置 | `SerialTool v1.9.0` 对齐策略 |
|---|---|---|
| Rust Edition / MSRV | edition 2024 | 使用 `edition = "2024"`。egui、egui-winit、epaint 0.38.0 的 Cargo.toml 标注最低 Rust 1.95。以 1.95 为下限，用锁定依赖实测并按需提高，记录发布工具链版本。 |
| 桌面框架 | egui 0.38、winit 0.30、wgpu 30 | 候选 `eframe 0.38`，[App::logic / ui](https://docs.rs/eframe/0.38.0/eframe/trait.App.html) 分别承担状态响应和绘图。使用同一功能集测试 glow、wgpu 及无图形后端的恢复路径。窗口控制不足时评估直接使用 winit 与 egui-winit，并复测 IME。 |
| 系统字体发现 | `fontdb = "0.23"`（零内嵌字体二进制） | **直接复用 `lyra-ui/src/fonts.rs` 模式**，使用 `fontdb = "0.23"` 运行时按优先级加载系统字体 |
| 离线光栅导出 | `tiny-skia = "0.11"` + `png = "0.17"` | **完全一致**：图表高清 PNG 导出使用 `tiny-skia = "0.11"` + `ab_glyph = "0.2"` + `png = "0.17"` |
| Windows API | `windows = "0.101.0"` | **完全一致**：单一 Workspace 版本 `windows = "0.101.0"` |
| 动态库加载 / HTTP | `libloading = "0.8"`, `reqwest = "0.12"` (`rustls-tls`) | **完全一致**：零 OpenSSL 依赖 |
| 设计系统组织 | `lyra-ui`（`tokens.rs` / `theme.rs` / `fonts.rs` / `icons.rs` / `widgets/`） | 新建同构 crate `serialtool-ui`，复用其 `Palette → egui::Visuals`、`segmented_control`、`mac_switch`、`status_badge`、`grouped_section`、`sheet_modal`、`ephemeral_toast` 与无头单测风格（`ctx.run_ui(...)`） |

### 5.2 运行时 Windows 系统字体加载与 HiDPI 规范

1. **三套字体族注册**　优先加载系统字体，随完整打包版本复测体积和缺字回退。
   - `FontFamily::Proportional`（界面正文与按钮）：`Segoe UI` / `Microsoft YaHei UI` → `Microsoft YaHei` → `SimHei` → `DengXian`（同时保留 `egui` 内置基础 Latin/符号兜底，确保图标/特殊字符不出现豆腐块）。
   - `FontFamily::Monospace`（接收区、HEX 编辑器、工具箱数值、遥测计数）：`Cascadia Mono` → `Consolas` → `Lucida Console` → `Courier New`（**置前保证等宽数字零水平抖动**）+ 系统 CJK 字体（`Microsoft YaHei UI` / `SimSun`）作为末尾回退。
   - `FontFamily::Name("terminal".into())`（终端网格专用）：严格复刻 v1.8.5 用户验证的 VS Code 终端方案 —— **`Cascadia Mono`（英文等宽）+ `SimSun`（宋体，中文双宽格对齐）**，缺失时分别回退 `Consolas` 与 `Microsoft YaHei`。
   - **用户自定义字体**：读取 `ui_settings.json` 的 `UiFontFamily` 与 `UiFontSize`（支持 `9..24pt`），非空时优先经 `fontdb` 查找用户指定字体插入族首并即时 `ctx.set_fonts(...)`。
2. **HiDPI 与字形图集纪律**：
   - 通过 `app.manifest` 声明 `PerMonitorV2`；
   - 终端网格单元格宽高 `(cell_w, cell_h)` 经 `pixels_per_point` 对齐物理像素边界（`round(v * ppp) / ppp`），消除 125%/150% 缩放下行列缝隙与模糊；
   - 终端局部缩放（`Ctrl + 滚轮`，`9..28pt`）按 0.5pt 或 1pt 步进量化，避免连续浮点字号导致 `egui` 字体图集（Texture Atlas）瞬时膨胀爆显存。

### 5.3 五大视图、三个浮层与连接弹窗

#### 1. 顶栏与单主窗五视图壳层（`overlays/title_bar.rs` + `app.rs`）
- 无边框自定义标题栏（`ViewportBuilder::default().with_decorations(false)`，高 38–40pt）：
  - 左侧：应用图标 + `Serial Tool` + 自动读取的 `v1.9.0` 版本徽章；
  - 中央：5 视图分段胶囊导航（`调试` / `终端` / `图表` / `模板` / `工具`，支持快捷键 `Alt+1..5`）；
  - 右侧：外观调色按钮、诊断反馈按钮（有未读崩溃日志时显示红点徽章）、在线更新按钮（有新版本时显示蓝点/徽章）、最小化 / 最大化 / 关闭原生窗口按钮；
  - 顶栏空白区域拖拽走 `ViewportCommand::StartDrag`，双击切换最大化。
- **Win11 DWM & Snap Layouts 原生集成（`serialtool-platform/src/windows/{dwm,wndproc}.rs`）**：
  - 首次帧通过 `eframe::CreationContext` 获取 `HWND`，安装 `SetWindowSubclass` 钩子：
    - `DwmSetWindowAttribute(DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2)` 开启 Win11 原生圆角阴影；
    - 主题/视图切换时动态计算背景相对亮度更新 `DWMWA_USE_IMMERSIVE_DARK_MODE = 20`，并将 `Border` 颜色与背景 Alpha 合成后写入 `DWMWA_BORDER_COLOR = 34`（`COLORREF 0x00BBGGRR`）；
    - UI 每帧将最大化按钮的物理屏幕矩形写入原子/共享状态，`WndProc` 拦截 `WM_NCHITTEST`（`0x0084`），当鼠标落于最大化按钮内时返回 `HTMAXBUTTON (9)`，触发 Win11 原生 **Snap Layouts** 悬浮菜单，同时拦截 `WM_NCLBUTTONDOWN`/`UP`（`wParam == HTMAXBUTTON`）交由应用自身切换最大化状态避免系统重绘旧按钮。

#### 2. 视图 1：`DebugView`（主调试视图）
- **左侧可折叠卡片栏（`egui::Panel::left`）**：
  - 按 `ui_settings.json` 的 `SidebarCardOrder`（默认 `["conn", "pins", "rxcfg", "parse", "log"]`）渲染 5 张卡片；支持折叠为窄条与简单的上移/下移/手柄拖拽重排；
  - `conn` 卡片：连接类型切换（串口 / TCP / SSH）、串口列表（带 SetupAPI 友好名与刷新按钮）、**可编辑波特率下拉组合框**（预设列表 + 任意自定义波特率回车生效，已连接时触发 `update_parameters` 热修改，切换串口触发原子 `switch_port`）、数据位/校验/停止位、TCP/SSH 参数在线切换、连接/断开主按钮、自动重连开关；
  - `pins` 卡片：RTS / DTR 切换开关 + CTS / DSR 实时状态指示灯（按 `PerformanceProfile::stats_interval_ms` 250ms/500ms 轮询）；
  - `rxcfg` 卡片：文本/HEX 切换、编码（Auto/UTF-8/GBK）、超时分帧（`RxTimeoutMs`）、时间戳/自动滚底/暂停滚动；
  - `parse` 卡片：协议解析总开关 + 已启用模板计数 + 快速跳转模板工作室；
  - `log` 卡片：会话日志开启/停止、路径选择、异步写入计数。
- **中央接收区（高吞吐虚拟滚动 + 双层高亮）**：
  - 固定行高时使用 `ScrollArea::show_rows(ui, row_height, total_rows, ...)` 仅绘制可见行。换行文本按视觉行维护索引，在列宽、字号、DPI 变化时重排。长行、跨行选择与搜索定位须有实测覆盖。
  - 每行记录结构保留 `HexRenderSegment` 字节索引映射，使 `serialtool-core::rx_search` 可在 `AA BB │ CC DD` 中跨 `│` 精确匹配 HEX 字节并自动跳过行首 `[HH:mm:ss.SSS]` 时间戳；
  - **双层高亮绘制**：先计算当前可见行中「筛选命中背景（`FilterMatchBg` / `FilterMatchRowBg`）」与「`Ctrl+F` 查找命中（`FindMatchBg` / 当前项 `FindCurrentBg` + 边框，遵守 `PerformanceProfile::adorner_max_rects` 400/200 上限）」，通过 `ui.painter().rect_filled(...)` 绘制底层高亮矩形，再绘制等宽 `LayoutJob` 彩色文本（TX/RX/CMD/TAIL/AUTO 分色）；
  - 顶部内嵌常驻筛选条（「仅看匹配 / 高亮全部」+ 文本/HEX 模式）及 `Ctrl+F` 弹出查找浮条（大小写敏感、正则、上下跳转、命中计数）。
- **底部发送区**：
  - 模式切换（文本 / HEX）、换行符（无/LF/CR/CRLF，固定编号见 3.2 节）、定时循环发送（周期 ms）、发送历史下拉；
  - **HEX 智能编辑器**：输入时自动按 2 位空格分组并保持光标映射（调用 `serialtool-core::hex`），对奇数位或非法字符在对应字符下方用 `Painter` 绘制红波浪下划线并展示诊断提示，同时处于 HEX 模式时主动通知关闭输入法（`ViewportCommand::IMEAllowed(false)`）。
- **右侧可抽拉面板（`egui::Panel::right`）**：双页签切换「多帧发送列表（支持单发/循环/编辑/备注/权重持久化）」与「自动应答规则列表（模板/命令/匹配/回复/延时/单次/命中计数）」。

#### 3. 视图 2：`TerminalView`（多会话 VT 终端与中文 IME 攻坚方案）
- **标签管理栏**：固定主连接透传监控标签（集成 `TerminalFrameBreakTracker`，原始字节不等待成帧即可显示 + 超时/成帧自动补 `\r\n` 且全屏 TUI 备用缓冲自动跳过）+ `+ 本地 Shell (ConPTY)` / `+ SSH` / `+ Telnet` / `+ J-Link RTT` + 会话收藏抽屉（`terminal_sessions.json`）；支持 UTF-8 / GB18030 切换、时间戳注入、滚回搜索、导出文本、断线原位重连横幅、多行粘贴安全确认弹窗。
- **逐会话实时记录**　每个可记录标签独立启停和显示记录状态。启动时先保存已有滚回文本，再按相同会话的序号接续实时解码内容，保持跨块字符连续，避免重叠、漏行和插入标记行。切换编码时同步更新日志解码器。日志分流早于显示裁剪，导出当前滚回与持续记录分别验收。
- **核心自绘终端控件（`alacritty_terminal` → `egui::Painter`）**：
  - 引擎：`alacritty_terminal::Term`（滚回行数随 `PerformanceProfile`: 5000 / 2000，开启 `EventListener` 处理标题变化、Bell、剪贴板/响应写回）；
  - 渲染时依据 `Term::damage()` 更新行内容和样式缓存，优先交由 egui 做布局缓存。若复用 `Galley`，在字号、列数、主题、字体、跨屏 DPI、纹理尺寸、字形图集重建或填满时使旧布局失效。不能可靠获知图集状态时不跨帧持有布局。
  - 颜色映射：完整支持 16 色 ANSI、256 色与 24-bit TrueColor；复刻 v1.8.5 修复 —— 常规默认前景与 ANSI 常规/高亮白字随 `TermText` 实时联动且保留红绿黄等彩色，纯黑 `#000000` 反显正确处理；
  - 交互：鼠标左键拖选 / 双击选词 / 三击选行、右键复制/粘贴、鼠标跟踪模式透传（SGR 1006 / X10，供 TUI 应用使用）、`Ctrl+滚轮` 缩放（`9..28pt`）、窗口尺寸变化 80ms 防抖 Reflow 并同步 `ResizeTerminal`。
- **中文输入与组合态**
  - 终端聚焦时通过 `PlatformOutput.ime` 提供 `IMEOutput`，使用当前视口逻辑坐标和 `cursor_rect`。底层直接发送窗口指令时使用 `ViewportCommand::IMERect` 与 `IMEAllowed`。确保同一帧只有一个 IME 所有者，避免重复缩放或覆盖。
  - 按 [egui 0.38 ImeEvent](https://docs.rs/egui/0.38.0/egui/enum.ImeEvent.html) 处理 `Preedit { text, active_range_chars }`、`Commit(String)` 和 `DeleteSurrounding`，不依赖弃用的 Enabled/Disabled。非空预编辑冻结候选框锚点并绘制带下划线的预编辑条。空预编辑、取消、失焦和切换标签清空对应状态。提交文本只向原聚焦会话写入一次。删除范围使用字符数，仅在本地可编辑范围内处理。
  - 用微软拼音、微信和搜狗分别记录测试结果。内联定位异常时验证固定候选浮条或 Win32 Edit 兜底路径，并提供切换开关。覆盖全屏 TUI、连续选词、取消、跨屏缩放、重连和切换标签。

#### 4. 视图 3：`ChartView`（逻辑分析仪式 UART 方波 + 实时字段曲线）
- **Tab 1：UART 8N1 逐位方波示波器**：
  - 复用预分配缓冲（上限随 `PerformanceProfile`: **60,000 点 / 20,000 点**），按 100ms / 250ms 节流刷新；
  - 使用自绘 `egui::Painter` 高性能阶跃波形画布（相比 `egui_plot` 更易精准叠加字节边框框、帧错误 FE 红色高亮段与像素级 Min-Max 包络降采样——当视口内边沿数 > 像素宽度的 2 倍时按每 1px 列合并垂直竖线，60,000 点缩放拖动目标 60 FPS，验收见第 6 节）；
  - 支持手动调整重解码波特率（`WaveDecodeBaud`）、HEX/ASCII 字节标注切换、底部可点击字节定位芯片条。
- **Tab 2：多通道协议字段实时曲线**：
  - 复用 `egui_plot` 或同一套自绘折线引擎（66ms / 200ms 节流刷新），支持左侧曲线列表增删、一键从协议模板导入（`ImportPlotsFromTemplates`）、通道显隐与颜色配置（持久化至 `field_plots.json`）。
- **公共能力**：
  - 跟随最新开关（`WaveFollow` / `FieldFollow`）、时间窗切换（`WaveWindowSec` / `FieldWindowSec`）；
  - 悬停十字游标 + 左键点击锚定测距游标（实时显示 `Δt`、等效频率 `1/Δt`、`Δy`）；
  - **高清 PNG 导出（`tiny-skia 0.11` + `ab_glyph 0.2` + `png 0.17`）**：离屏 2× 分辨率绘制网格、坐标轴、波形/曲线与图例，输出无损 PNG；CSV 导出复用 `serialtool-core::framing::chart_export`。

#### 5. 视图 4：`TemplateStudioView`（协议模板可视化工作室）
- 左侧模板列表（启用勾选、新建/复制/删除/恢复默认 5 套预设）；
- 中央结构化编辑器：基础信息（名称、`binary/ascii`、4 种定界模式 `length/fixed/footer/timeout`、默认字节序、超时 ms、最大帧长）、帧头/帧尾 HEX 框、可拖拽/上下移动的字段链编辑器（`addr/cmd/fixed/length/data` + 长度口径与偏移补偿 + `data` 载荷子字段表 `u8..f32/ascii`）、校验配置（算法/字节序/范围）；
- 底部/右侧实时报文着色测试台：输入或一键填入示例报文（`SampleHex`），实时调用 `FrameTester` 逐段彩色徽章展示帧头/地址/命令/长度/载荷/校验/帧尾，以及解码后的物理量表格与校验诊断信息。

#### 6. 视图 5：`ToolkitView`（嵌入式开发工具箱 7 面板）
- 左侧固定宽导航栏（7 项工具，记忆 `SelectedToolIndex`），右侧滚动工作区，所有偏好经 `tools_settings.json` 300ms 防抖保存（严格不存用户输入草稿）：
  1. **编码互转**：ASCII / UTF-8 / GBK ↔ 5 种 HEX/C 数组/Base64 格式双向实时互转 + 一键复制；
  2. **校验与 CRC**：HEX/文本输入切换、16 种常用校验一次性实时全表展示（带单行复制）、可折叠 Rocksoft 自定义参数 CRC 卡片；
  3. **进制与位图**：8/16/32/64 位宽度与有符号切换、四进制（HEX/DEC/OCT/BIN）联动输入、交互式位按钮网格（点击翻转每一位，按字节分组着色）、位段 `[hi:lo]` 提取与移位运算；
  4. **浮点与字节序**：2/4/8 字节整数与 IEEE-754 单/双精度浮点互转、4 种字节序（ABCD / DCBA / BADC / CDAB）实时对比、符号位/指数位/尾数位可视化解剖；
  5. **时间与字符**：子页签 1（Unix 秒/毫秒 ↔ 本地/UTC 时间 ↔ 6/7 字节 BCD RTC 互转）；子页签 2（128 项可搜索/按控制/可打印筛选的 ASCII 速查表）；
  6. **串口与协议**：子页签 1（Modbus RTU/TCP 帧构造器与粘贴反解树）；子页签 2（UART 字节耗时、Modbus T3.5 静默时间、MCU 外设时钟波特率误差计算）；
  7. **硬件与网络**：3 子页签（RGB565 互转 + 实时色块预览、ADC 码值/电压/分压电阻反推、IPv4 CIDR 子网掩码与 MAC 格式化）。

#### 7. 三个浮层与连接、确认弹窗
- **`PaletteFlyout`**　提供 6 套预设、8 色强调环、全部 52 项分类调色、全局字体与字号、性能模式及硬件自动探测结果。完整交互和测试要求见第 5.5 节。
- **`UpdateFlyout`**　显示当前版本、三种更新源、启动自动检查、后台自动下载、预览通道、手动检查、下载进度、发布说明、跳过、重启更新和恢复状态。有活跃会话时明确提示中断范围并允许取消。
- **`SupportFlyout`**　提供诊断日志与意见反馈双页签、服务器设置、健康检查与恢复默认。运行日志、崩溃日志、会话日志、转储分开选择，展示文本脱敏预览和转储风险，可复制摘要、打开日志目录、离线导出 ZIP 或按第 3.4 节直传。反馈保留分类、标题、描述、期望结果和环境信息选项。
- **连接与安全模态窗**：`SshConnectDialog`、`TelnetConnectDialog`、`RttConnectDialog`（自动触发探针异步扫描、按探针 S/N 匹配回填 `rtt_last.json`、保存至收藏）、`HostKeyConfirmModal`（SSH TOFU 挂起弹窗，指纹变更时标红警告）。

### 5.4 v1.9.0 的界面交付范围

UI 可以简化动效和布局。已有调色范围、交互能力、配置兼容和可见效果均属于 v1.9.0 的交付范围。

| 特性域 | v1.9.0 **100% 完整保留** | v1.9.0 **以 `egui` 原生风格务实简化** | **延后至 v1.9.x+** |
|---|---|---|---|
| **核心业务功能** | 五大视图全部核心能力、所有 5+1 传输后端、11 份配置零损读写、在线双源更新与原位自替换、Cloudflare Worker 诊断/反馈直传、三层日志与 MiniDump 崩溃诊断 | — | `probe-rs` 免驱多探针 RTT 后端；macOS / Linux 正式打包发布 |
| **主题与调色系统** | 6 套预设、8 色强调环、全局字体与字号、六分类 **52 项全部可编辑**、透明度、单项恢复、实时预览、持久化和双向兼容 | 允许调整分组排版及动画，所有项目须可直接访问 | 无 |
| **动效与视觉细节** | Win11 DWM 原生圆角、深浅模式同步边框色、Snap Layouts 最大化悬停分屏、三档性能模式 | **移除** WPF 专属补丁与重特效：不复刻 `DragCursors.cs` 高 DPI 矢量白手套拖拽光标（改用系统抓手光标）；不复刻 `BitmapCache` 视图切换截图渐变动画（改用即时切换或轻量 120ms 过渡）；不需要 `PopupToggleGuard.cs`（无 WPF 150ms Fade 竞态）；阴影使用 `egui` 轻量单层 Shadow（省电档置零） | 高级自定义动效 |
| **侧栏卡片重排** | 保持 `SidebarCardOrder` 配置读写与 5 卡片折叠/展开 | 卡片顺序调整提供轻量的标题栏拖拽句柄或上/下移微按钮，不做 WPF 浮空半透明快照跟手特效 | 浮空卡片拖拽预览 |
| **终端视图** | 多标签、收藏、重连横幅、UTF-8/GB18030、时间戳、搜索、导出、多行粘贴确认、逐会话实时日志、4 MiB / 64 KiB 显示预算、鼠标跟踪、Ctrl+滚轮缩放 | 若某款第三方 IME 在 `winit` 内联预编辑存在兼容性问题，启用「底部内联组合浮条」作为确定性兜底方案 | Ligature 连字渲染、Sixel 图像协议 |
| **图表视图** | 60K 点 UART 8N1 方波、手动波特率重解码、FE 标红、字节定位条、多通道字段曲线、十字/差值测距游标、PNG & CSV 导出 | 采用轻量 `egui::Painter` 自绘网格 + `tiny-skia` 离线 PNG 导出（替代沉重的 `ScottPlot` + `SkiaSharp` + `HarfBuzzSharp` + `OpenTK` 依赖链） | FFT 频谱分析、双 Y 轴联动 |

<a id="palette"></a>

### 5.5 六分类完整调色与 52 项验收

以 v1.8.5 的 `Appearance.PaletteCategories` 和 `MainViewModel.UiSettings` 为基线。下表列出 **52 个独立且可编辑的 JSON 键**，对应的控件名称见第 3.2 节 DTO 注释。所有项目在 v1.9.0 一次性交付，禁止以隐藏、自动推导或只读回写替代编辑能力。

| 分类 | 项数 | ui_settings.json 中的精确键名 |
|---|---:|---|
| 视图 | 7 | `MainBg`、`TerminalBg`、`ChartBg`、`TemplateBg`、`ToolsBg`、`BarBg`、`PopBg` |
| 控件 | 14 | `Panel`、`SubCard`、`InputBg`、`SelBg`、`ButtonBg`、`Border`、`ControlBorder`、`Separator`、`Fill`、`Fill2`、`SegBg`、`SegActive`、`SwOn`、`SwOff` |
| 文字 | 8 | `Text`、`Muted`、`Accent`、`AccentFg`、`TintText`、`TintBg`、`Hover`、`Selected` |
| 高亮 | 8 | `FilterMatchBgHex`、`FilterMatchRowBgHex`、`FindMatchBgHex`、`FindCurrentBgHex`、`FindCurrentBorderHex`、`OkBgHex`、`DangerBgHex`、`WarnBgHex` |
| 数据 | 10 | `Tx`、`Rx`、`Auto`、`Cmd`、`Tail`、`Ok`、`Warn`、`Err`、`WaveRxHex`、`WaveTxHex` |
| 终端 | 5 | `TermContentBg`、`TermText`、`TermMuted`、`TermCursorHex`、`TermTabStripBgHex` |
| **合计** | **52** | 六组顺序与现版一致，`TxColor`、`RxColor` 为旧版兼容键，不计入 52 项 |

#### 交互与存储

1. 保留 iOS 浅色、iOS 深色、经典浅色、深色夜间、护眼绿和高对比六套预设。保留预设预览、选中与自定义状态、强调色环、快捷色块和六个分类入口。每一项均展示中文名称、当前色块与数值，可独立选中、精调和恢复基准预设值。支持整套应用预设，保留重置当前主题及恢复默认字号的入口。
2. 保留色相条、饱和度与明度调节、透明度控制、`#RRGGBB` 与 `#AARRGGBB` 输入。R/G/B 三个数值框和快捷色块保留当前 Alpha。六位 HEX 表示不透明色，八位 HEX 使用显式 Alpha。透明度以百分比显示，输入与预览双向同步。纯黑、全透明和低饱和颜色按原版回归用例验证。使用非预乘 ARGB 保存，渲染时再转换，确保透明色原始 RGB 在回写时仍可恢复。
3. 首次加载按 `ActivePresetName` 建立基准，再批量覆盖用户显式颜色。新键 `Tx`、`Rx` 优先，缺失时读取旧别名。旧配置缺少 `ToolsBg` 时按原版继承已修改的 `TemplateBg` 或使用预设。边框、分隔线、高亮、终端与波形派生只补缺省项，派生刷新不得擦除用户明确设置的值。单项恢复与整套切换分开处理。
4. 调色时下一绘制帧即呈现效果，五视图、浮层、折叠卡片、搜索高亮、终端、波形和图表同步刷新。切换视图后仍保留当前配置。300 ms 合并保存，退出排空。保留 v1.8.5 的终端白字跟随、语义 ANSI 色、纯黑反显、透明度和低饱和色相拖动行为。

#### 通过条件

- [ ] 六组分别为 7、14、8、8、10、5 项，键名唯一。每项均有编辑控件、真实渲染使用点和独立恢复入口。
- [ ] 执行 6 套预设 × 52 项共 312 个组合检查。逐项验证修改、实际显示、透明度、单项恢复、保存重启和旧版复读，记录预设、键名、预期值与实际值。组合检查与测试用例数分别统计。
- [ ] 迁移 `AppearanceFullCustomizationTests` 全部 6 例。用旧版缺字段配置、全部显式色、自定义透明色和切换预设后的恢复数据做往返测试。任何一项不可编辑、只保存不显示或重启失效，均阻止发版。每次交互决策变更记录到 `Docs/UI_Redesign/决策记录.md`。

---

<a id="milestones"></a>

## 6. 可执行分阶段实施计划与验收门禁（Spike → M0 → M1 → M2 → M3 → 预览与 RC → v1.9.0）

### 6.1 原有 536 个用例的迁移分配

按 v1.8.5 测试源码静态统计，27 个文件共有 **536 个用例**。下表用于分配迁移任务。M0 建立逐例清单，记录原用例与数据行、Rust 测试、阶段、等价断言和结果。分配数量与实际执行结果分开记录。

| 迁移类别 | 原测试文件（精确用例数） | 合计 | 目标 Rust Crate 与阶段 | 迁移方式 |
|---|---|---:|---|---|
| **A. 纯核心引擎（1:1 黄金翻译）** | `FrameParserTests`(29), `FrameTesterAndExtensionsTests`(13), `RxFilterTests`(31), `RxTextSearchTests`(40), `HexTests`(36), `TextDecodeTests`(10), `ChecksumTests`(16), `UartWaveDecoderTests`(20), `FieldPlotTests`(17), `ChartExportTests`(8), `AutoReplyTests`(9), `RxTimeoutAssemblerTests`(6), `TerminalFrameBreakTrackerTests`(9), `UpdatingTests`(46), `Toolkit/CoreToolkitMathTests`(56), `Toolkit/CoreToolkitProtocolHwTests`(31) | **377** | `serialtool-core`（**M0**） | 按原断言移植，通信字节逐一相等，结构化结果与浮点误差使用原测试判据 |
| **B. 隐私脱敏与直传协议（从 App 测试下沉至 Core）** | `DiagnosticSupportTests`(64) | **64** | `serialtool-core`（**M0**: 脱敏/协议/报告构建 ~48）+ `serialtool-app`（**M3**: zip 打包/HTTP Mock 上传 ~16） | 拆分为纯逻辑单测 + `wiremock`/本地回环集成测 |
| **C. 后端协议与性能基准** | `TelnetNegotiatorTests`(10), `KnownHostsTests`(6), `SerialBackendTests`(4), `BackendLifecycleTests`(13), `CorePerfRegressionTests`(17) | **50** | `serialtool-backends` + `serialtool-core`（**M0/M1**） | 单元测试 + `criterion` 吞吐/分配基准防回退 |
| **D. 平台/配置/UI 行为回归** | `BaudComboBoxAndLiveReconfigTests`(7), `RxFilterFindAndHighlightRegressionTests`(11), `PerformanceAndHangRegressionTests`(9), `AppearanceFullCustomizationTests`(6), `PopupToggleGuardTests`(12) | **45** | `serialtool-platform` / `serialtool-ui` / `serialtool-app`（**M2/M3**） | 按 `egui` 无头测试（`ctx.run_ui`）与状态机单测等价重写；其中 `PopupToggleGuardTests`(12) 转为 `egui` 浮层切换确定性测试（验证点按钮关闭不重弹与多浮层互斥） |
| **总计** | **27 个文件** | **536** | **M0–M3 逐例核对** | 以下新增检查单独登记 |

- **新增 22 例配置兼容测试**　每份配置至少两例。第一例从 WPF 读取到 Rust 并核对行为。第二例由 Rust 修改、保存、重启，再由 WPF 读回。每例在独立目录执行，补充越界值、显式 null、缺失键、旧别名、损坏单项和只读目录的边界数据。
- **新增两例独立回归**　第一例模拟首帧前失败，旧 exe、配置快照及无关文件应保留。第二例在 A 口排队延迟回复后切换 B 口，B 口不得收到旧回复。用可控时钟和故障注入自动复现，另做实机演练。
- **最低覆盖**　536 + 22 + 2 = **560 例**。每条都要有可核对的结果。若参数化测试合并执行，必须能展开到独立用例并核对覆盖。第 5.5 节的 312 个组合检查及性能测量单独报告。新增测试不能抵消旧测试遗漏，合入维护版本后相应增加基线。

### 6.2 分阶段实施与验收

Spike 预留 5–7 个工作日，M0 至 M3 合计初估 9–12 周。预览与候选版本观察时间单列。首条实际收发链和升级失败恢复跑通后，根据硬件覆盖、输入法和渲染器实测重估工期。所有方框在有可追溯结果后才能勾选。

#### 共用验证方法

- 每次自检前备份实际生效的 `Config/`，记录文件清单和摘要。在 `dist/rehearsal/<run-id>/` 下分别创建旧版和新版副本，隔离日志与更新缓存。只读目录回退测试使用隔离账户或独立测试环境。利用清理逻辑恢复原状态并核对摘要。真实主机、用户名、密钥、指纹、历史指令及诊断附件不得进入公开测试数据。
- 固定 CPU、显卡与驱动、Windows 版本、显示分辨率、DPI、终端尺寸、标签数、流量与构建参数。两版回放同一份带序号、时间戳和校验的输入。每组预热后至少重复 3 次，记录首帧时间、帧耗时 p95/p99、吞吐、端到端应答延迟、显示与记录丢弃数、峰值积压字节和稳定期内存。用独立吞吐基准补充分配量断言。
- 所有阶段完成时同步第 1.1 节指定的项目知识库和总览。需实机的项目记录系统、硬件、驱动及结果，缺设备时明确标记待验证，不将模拟结果计作实机通过。

#### Spike　第一条完整收发链与升级恢复（5–7 个工作日）

交付可在 Windows x64 启动的最小单文件、回环更新服务、日志核对工具和试验记录。先从旧设置驱动串口发送，完成接收、解析、记录、最小化和恢复，再验证图形与终端。

- [ ] 按 3.2 节验证 AT 指令四个行尾编号与 HEX 原样发送。验证标准及自定义波特率、Mark、Space、合法的 1.5 停止位、驱动拒绝后的回滚和虚拟串口枚举。确认 Windows DCB 扩展或 Win32 实现可行。
- [ ] 后台接收最后一包后保持静默，仍能按时分帧、自动应答和记录。最小化期间收发继续，切换端口无串数据。原型能报告写失败和真实落盘结果。
- [ ] 用 v1.8.5 的 `--test-mirror-url` 指向本地回环清单，配合 `--test-update-api` 隔离 GitHub 通道，验证正常启动和首帧前故障均可保住用户配置。实测手动恢复路径。对 Rust 更新助手完成确认超时的最小演练。
- [ ] 同一功能集比较 glow、wgpu 的单文件体积、冷启动、工作集、Win10/11、RDP、虚拟机和低配核显表现。验证无可用渲染器时提示及恢复。验证 `WM_DEVICECHANGE`、DWM、Snap Layouts 和多屏 DPI。
- [ ] 用 Cascadia Mono、Consolas 与宋体、微软雅黑，在 100% / 125% / 150% DPI 及跨屏场景验证中英混排。用 ConPTY 跑 PowerShell 和全屏 TUI，微软拼音及至少一种主流第三方输入法连续输入、候选定位、取消与提交通过。记录微信与搜狗的各自覆盖状态。
- [ ] 基准机前台以 1 MiB/s 连续输出 60 秒和 60,000 点波形拖动分别测量，目标均 ≥55 FPS，记录 PNG 离屏导出耗时。原型单文件目标 <20 MiB、空载工作集 <80 MiB。未达标须定位原因并在完整构建复测。

串口参数、数据一致性、中文输入、干净系统启动和恢复路径存在未解决阻断时暂停扩大迁移范围。性能或界面目标未达时保留改进任务和复测条件，分别评估原因。

#### M0　Workspace、对照基线与配置兼容（1.5–2 周）

- [ ] 建立六个 Crate 与 `Cargo.lock`，用锁定依赖验证最低工具链与发布工具链。建立独立于 C# 源码位置的用例清单、回放工具及固定输出。
- [ ] 完成第 2.2 节核心逻辑、配置模型和路径层。覆盖 A 类 377 例、B 类纯逻辑部分、C 类核心性能部分及 22 例配置测试。执行 `cargo test --locked -p serialtool-core -p serialtool-platform`，至少 440 例通过并核对分项。
- [ ] v1.8.5 样本目录当前只有 `ui_settings.json`、`frame_templates.json`、`send_frames.json`、`field_plots.json`、`auto_reply.json`、`update_settings.json`。在隔离环境使用旧版生成并脱敏补齐 `known_hosts.json`、`terminal_sessions.json`、`rtt_last.json`、`tools_settings.json`、`feedback_settings.json`，随样本提供再生说明。
- [ ] 11 份配置两向验证，52 项颜色逐键比较。验证两个有效模板夹一个损坏模板、端口越界、旧配置缺颜色和显式透明色。验证中文、emoji、版本号和 IP 混排脱敏及行尾实际字节。
- [ ] 独立测量解析、解码、HEX 与查找吞吐，基准工况达到 WPF 基线。对序列化差异按字段比较，保留性能原始结果。

#### M1　传输后端、Windows 平台和无头 CLI（1.5–2 周）

- [ ] 实现串口、TCP、SSH、Telnet、SEGGER J-Link RTT、ConPTY。后台会话任务、控制通道、定时事件及日志分流可无界面运行。CLI 覆盖 scan、serial-bench、ssh-check、rtt-check、conpty-stress 和 golden-diff。
- [ ] C 类 50 例全部通过，M0 已计的性能用例只计一次。验证切换端口后旧回复隔离、并发关闭、写入失败、队列饱和、目标端停读和积压处理。
- [ ] 实机验证串口热插拔、重插、在线改参及失败回滚，TCP/SSH 端点切换，SSH 密码、交互认证、私钥与指纹确认，Telnet 分片协商。J-Link 无探针不挂起，有探针连续收发 10 分钟，停读可取消。
- [ ] Win10/Win11 分别进行 50 次 ConPTY 开关，覆盖 Shell 自然退出、末行输出、退出与关窗并发，验证无死锁、重复通知和残留进程。
- [ ] 完成 AppLog、SessionLogger、CrashLogger、看门狗及更新助手。支持启动失败、在途替换中断、磁盘写入失败的可重复测试。

#### M2　调试、终端、图表与完整外观（3.5–4.5 周）

- [ ] 交付五视图导航、顶栏、连接与确认弹窗、调试收发、终端、图表、PNG/CSV 导出和最小发布脚本。完成三档性能模式和 **六分类全部 52 项调色面板**。对照第 5.5 节执行 312 个组合检查，保留真实界面的效果核对记录。
- [ ] 完成 D 类筛选查找 11 例、波特率与热修改 7 例、性能与挂起 9 例、外观 6 例，共 33 例。验证长行、跨屏、图集刷新、纯黑与透明终端、输入法取消与组合、后台标签及日志起录边界。
- [ ] 921600 bps 下前台、最小化、多会话各连续灌流 10 分钟。逐号核对接收、解析、应答和日志，常规负载无缺号、无重复、无持续内存增长。前台基准机主线程单帧处理 p95 <16 ms，记录 p99、最大值及掉帧原因。隐藏窗口只考核后台时序与数据完整性。
- [ ] 另测慢盘、磁盘满和超载时提示、丢弃计数、内存上限及可关闭性。真实运行验证 60K 波形交互、跨视图主题同步和导出结果。

#### M3　模板、工具、诊断与发布准备（2.5–3.5 周）

- [ ] 完成模板工作室、7 个工具面板、更新和诊断浮层。联调调色面板、会话活动时的重启确认、未读崩溃提示及只读模式。
- [ ] 完成 B 类剩余 ZIP/HTTP 测试与 D 类浮层互斥 12 例，验证日志与转储分别勾选、回环服务归档、超限、取消、临时文件清理与密钥隔离。启动 `--enable-crash-test` 后分别用 `Ctrl+Alt+F12` 和 `Ctrl+Alt+Shift+F12` 触发受控崩溃和 UI 挂起，检查日志、转储、符号化和下次启动徽章。
- [ ] 完成资源清单、图标、版本、发布参数注入及隔离输出。最终功能集在无 Rust、无 .NET、未装 J-Link 的干净 Windows x64 上独立启动，未装驱动只影响 RTT。复测冷启动、内存与体积，单文件目标 10–18 MiB。
- [ ] 在 WPF 仍保留时执行第 1.1 节并存验证，同时执行以下命令。确认 Debug 和 Release 零错误、零新增代码警告，全部 Rust 用例通过且映射覆盖 ≥560 例。任何跳过或未执行的必要场景不得标记为通过。

```powershell
cargo build --workspace --locked
cargo build --workspace --release --locked
cargo test --workspace --locked
```

### 6.3 预览、候选版本与升级演练

先使用 `1.9.0-preview.1`，通过后准备 `1.9.0-rc.1`。预发布标签传递至程序显示、更新比较、包目录和发布元数据。预览仅面向主动加入的用户或隔离测试机。若发布到 GitHub，使用 `--prerelease` 标为预发布版，禁止覆盖稳定镜像或正式版下载入口。

| 场景 | 必须取得的结果 |
|---|---|
| WPF v1.8.5 → Rust 候选包 | 用填齐的 11 份脱敏配置，验证旧参数兼容、首次呈现、全部 52 色、会话与模板、快捷方式及中文自定义文件名。用最后一版 WPF 补测 |
| Rust 预览 → RC → 正式候选 | 使用本地回环源验证版本排序、预览开关、跳过、ETag、304 空缓存、镜像与 GitHub 同版本选择、无摘要降级和启动成功确认 |
| 首帧失败、进程创建失败、磁盘满、断电模拟 | 各阶段注入失败，确认旧文件与配置可恢复，重试幂等且不误删同目录其他应用文件。分别记录旧 WPF 手动恢复和 Rust 更新助手自动恢复结果 |
| 设备活动中更新 | 确认提示准确，取消不影响原连接。继续时先刷盘、断开并验证重启。只读目录不原位替换 |
| 预览退出 | 所有数据完整性、52 项调色、功能兼容、安装和失败恢复阻断项关闭，保留硬件矩阵、实际输出路径及候选摘要。确认可进入版本切换 |

### 6.4 正式版发布与核对

1. 完成归档、构建入口切换、版本与文档更新。确认 `D:\WorkSpace\Build\SerialTool` 下的部署入口、知识库和发布权限可用，清理后重新执行 Rust Debug、Release 和全部测试。用 UTF-8 中文提交信息提交，合并 `rust` 至 `main`，核对提交后执行 `git push origin main`。
2. 运行 `.\scripts\publish.ps1`，从脚本返回结果取得本次 exe 的实际完整路径 `$Artifact`。核对版本、提交、文件名及 SHA-256。对最终二进制重做干净系统启动、WPF 原位升级、Rust 后续更新、首帧故障恢复和关键收发验收。重新构建后须重新验证，禁止用演练结果代替最终文件验收。
3. 对已验证的同一提交创建带中文说明的附注标签 `git tag -a v1.9.0 -m "发布 v1.9.0，完成 Rust 桌面版迁移"`，再执行 `git push origin v1.9.0`。
4. 用 UTF-8 无 BOM 写入发布说明 `$NotesFile`，仅保留 2–5 条面向用户的简短要点，每条一句。去除内部实现、测试数量、路径、校验摘要及下载操作说明。执行 `gh release create v1.9.0 "$Artifact" --title "Serial Tool v1.9.0 — 全新桌面版与完整调色体验" --notes-file "$NotesFile"`。重新下载附件，确认文件名和内容摘要。
5. 确认部署脚本选中的是上述文件，再从项目根目录执行 `.\LOG_TRACKER\scripts\deploy-vps.ps1 -App serial-tool -SerialToolVersion 1.9.0`。若解析出的文件不同，先修正选包逻辑并重新核对。原子更新 `serial-tool/latest/SerialTool.exe`、`.sha256` 及 `serial-tool/manifest.json`，仅保留最新稳定版。核对 GitHub、镜像、manifest 和本次构建四处摘要一致。
6. 更新 `知识库\项目\Serial_Tool.md` 与 `知识库\HOME.md` 的状态、日期、技术栈、关键决策、已知问题、路线图和待办，记录最终提交、版本与回退说明。完成全部远端核验与知识库同步后再标记发布完成。
