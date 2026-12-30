# 构建说明

仅支持在 Windows x64 上构建与运行，发行产物为免安装单文件程序 `SerialTool.exe`（纯 Rust 编译，零外部运行时依赖）。

## 1. 环境

| 工具 | 版本要求 | 说明 |
|---|---|---|
| Windows | 10 / 11 x64 | 本地 ConPTY 终端需 Windows 10 1809 及以上；DWM 原生圆角窗口需 Windows 11 |
| Rust 工具链 | `1.95+`（`x86_64-pc-windows-msvc`，Edition 2024） | 包含 `rustc`、`cargo`；使用 `--locked` 对齐 `Cargo.lock` |
| MSVC 构建工具 | Visual Studio 2022/2026 Build Tools（C++ 桌面开发工具与 Windows SDK） | 提供链接器与 Windows 原生库 |
| PowerShell | Windows PowerShell 5.1 或 PowerShell 7 | 用于执行单文件发布脚本 `scripts/publish.ps1` |
| SEGGER J-Link 驱动 | 任意 64 位版本（可选） | 仅开发或运行 RTT 会话时需要 `JLink_x64.dll` / `JLinkARM.dll`，不参与编译 |

首次构建时会从 `crates.io` 自动下载并编译锁定依赖，需要可访问 crates.io（或镜像源）的网络环境。

## 2. 编译与运行

在仓库根目录执行构建：

```powershell
cargo build --workspace --locked
cargo build --workspace --release --locked
```

应用关闭了 `eframe` 的默认特性，两个渲染后端都需保留 `clipboard`。缺少此特性时，复制粘贴仅能在应用内部使用。可运行 `cargo tree --locked -p serialtool-app -i clipboard-win` 核对 Windows 剪贴板依赖。

直接启动桌面主程序：

```powershell
cargo run --locked -p serialtool-app
```

支持使用独立临时配置目录进行调试或验收（不污染实机 `Config/`）：

```powershell
cargo run --locked -p serialtool-app -- --config-dir "$env:TEMP\serialtool_dev"
```

无头自检与串口扫描 CLI：

```powershell
cargo run --locked -p serialtool-cli -- scan
```

## 3. 测试

运行全工作区单元与集成回归测试（涵盖核心协议解析、校验算法、流式解码、波形重解码、过滤与查找、串口/蓝牙枚举与中断、TCP/SSH/Telnet/RTT 生命周期、在线自更新回滚、52 项调色与多帧 UI 回归测试）：

```powershell
cargo test --workspace --locked
```

若本机连接了物理 `COM4` 串口设备，可额外运行实机硬件自检：

```powershell
cargo test -p serialtool-backends --test category_c_tests hardware_com4_cancellable_open_signals_and_close --locked -- --ignored --nocapture
```

## 4. 一键发布与本地打包

### 双击发布

每个版本单独确认发布范围后，在仓库根目录双击对应入口。启动即执行发布，完成后窗口保留结果。运行前请保存工作并结束正在使用的连接，脚本会请求关闭旧版应用。

| 入口 | 版本 | 发布范围 |
| --- | --- | --- |
| [发布预览版.cmd](发布预览版.cmd) | 自动取下一预览序号，如 `1.9.4-preview.10` | GitHub 预发布及 README 预览链接，保留正式版和镜像 |
| [发布正式版.cmd](发布正式版.cmd) | 使用待发布的工作区版本，已发布时递增修订号 | GitHub Latest、公开下载链接、官方镜像与更新清单 |

需要 Git、已登录且有发布权限的 GitHub CLI、curl 和上述 Rust 环境。正式版还需要第 5 节的 SSH 配置。请在 `main` 上运行，确保工作区只包含本版改动。脚本会提交已跟踪文件和识别到的新源码、文档及入口文件。其他新文件需先核对并手动纳入版本控制。跨主版本或次版本时，明确授权后通过 `-Version X.Y.Z` 指定版本。

脚本根据界面决策记录和提交摘要整理更新说明，也可预先在 `target/release-notes-v<版本号>.md` 写入 2～5 条以 `- ` 开头的 UTF-8 中文要点。加 `-Title "一句话摘要"` 可指定标题。可先在 PowerShell 只读演练两个入口，检查目标及说明。

```powershell
.\发布预览版.cmd -DryRun
.\发布正式版.cmd -DryRun
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File .\scripts\test-release.ps1
```

如需只发布手工核对并暂存的客户端改动，使用 `发布预览版.cmd -StagedOnly`。该模式只额外暂存自动生成的 README 预览链接，遇到未暂存改动或未跟踪文件时停止。

两个入口都会执行工作区构建、测试、独立临时配置下的界面自检，在检测到 COM4 的 CH340 时执行对应硬件测试。验证后推送主分支，打包并检查版本与提交号，创建标签、上传附件、回下载校验 SHA-256，再同步本机知识库。提交后的发布进度记录在 `target/release-<Preview 或 Stable>.pending.json`。网络中断后保留该文件、源码与构建产物，重新启动同一入口即可续发。遇到源码变化或校验失败时先核对原因。

### 仅在本地打包

以下命令只生成免安装单文件，不提交或上传。

```powershell
./scripts/publish.ps1
```

若需要构建预发布标签版本或指定图形后端，可附加 `-ReleaseLabel` / `-Renderer` 参数：

```powershell
./scripts/publish.ps1 -ReleaseLabel 1.9.1-rc.1
./scripts/publish.ps1 -Renderer wgpu
```

发布行为说明：

- 版本号自动读取自根目录 `Cargo.toml` 中的 `[workspace.package].version`（`-ReleaseLabel` 可覆盖注入编译期 `SERIALTOOL_RELEASE_LABEL` 与输出目录名）。
- 输出路径为 `dist/v<版本号或标签>/SerialTool.exe`（重复发布同版本号或标签时自动追加 `_yyyyMMdd_HHmmss` 后缀，不覆盖历史产物），并在 `dist/LATEST.txt` 记录最新输出目录。
- 默认采用 `glow`（OpenGL）渲染后端与 `opt-level = "s"` + `lto = true` + `strip = "symbols"` 优化配置，单文件体积约 16 MiB。
- 从正式版 v1.9.5 起，意见反馈默认直达 `https://app.cor2m4tes.com/serial-tool-feedback`。未指定标签的普通 Cargo 构建也采用该默认值，日志仍需手动配置。这类构建如未设置打包覆盖，可在运行时用 `SERIALTOOL_FEEDBACK_ENDPOINT` 指向两页共用的本地服务。无效的显式设置会阻止提交。
- 发布脚本注入 `SERIALTOOL_RELEASE_LABEL`。两个一键发布入口均使用 `publish.ps1 -Official`，隔离私有打包配置，验证产物含有上述反馈地址及日志地址 `https://serialtool-intake.cor2m4tes.workers.dev`。v1.9.4 的意见反馈仍使用原服务。发布客户端不会部署或更改收件服务。
- VPS 收件服务及离线联调使用 Python 3.12+ 标准库。仅运行合成数据测试，禁止在真实服务试投。客户端不需要管理员读取凭据。
- 仅在本地独立打包时，可通过 `-FeedbackEndpointUrl` / `-FeedbackAppKey` 或环境变量 `SERIALTOOL_FEEDBACK_ENDPOINT` / `SERIALTOOL_FEEDBACK_APP_KEY` 覆盖打包配置。本地参数可放在 Git 忽略的 `scripts/publish.local.ps1` 中。用户在应用中保存的自定义地址优先于包内地址。

## 5. 阅读、多设备验证和官方镜像

用 `cargo test --locked -p serialtool-ui shortcuts` 检查按键录制、作用域冲突和配置往返。以独立配置打开合成文件，在查找框聚焦时按 Ctrl+G 跳转原文行，检查隐藏行揭示、空行和 HEX 每行 16 字节的偏移。通过「设置 → 快捷键」改键，确认新提示、旧键失效、重启保留和恢复默认，检查调试及终端焦点隔离。

使用 `cargo test --locked -p serialtool-app reader` 检查独立阅读页。客户端验证使用隔离的 `--config-dir` 和临时合成文件。在调试接收正文和阅读页分别拖入 TXT、LOG、DAT、BIN、HEX。检查默认只读、启用编辑与切回保护、过滤叠加查找、结果定位、编辑和撤销后的重新计数。对照窄窗深色和普通浅色下调试与阅读页的下拉菜单。打开阅读查找框并展开、收起结果，比较正文边界、行号与滚动位置。分别在列表和正文滚动，检查右侧首尾命中避让、浮层拖放拦截、Esc 逐层关闭与快捷键改键后重新聚焦。逐字节核对过滤期间保存及另存的完整文件，包括隐藏行。避免在真实日志上做写入测试。

用独立临时 `--config-dir` 验证 Ultra Mode。设备 1 继续使用原有配置文件，设备 2～4 的参数、所有设备的别名和分屏布局保存在同目录的 `ultra.json`。使用 `cargo test --locked -p serialtool-app ultra::` 回放拖拽、调节分隔条、发送目标与日志回看。手工联调时，在「调试」下拉菜单和 Ultra Mode 中按需添加设备，分别连接四个 TCP 回环服务。退出再进入 Ultra Mode，确认连接和分屏保持。删除一台新增设备后，检查其余三路仍可独立收发。

正式版 GitHub Release 上传并复核附件后，使用 Windows PowerShell、GitHub CLI 和 OpenSSH 同步镜像。SSH 别名 `ai-vps` 应在本机或中转机上可用。若走中转机，在本机设置环境变量 `SERIALTOOL_VPS_JUMP` 或传入 `-JumpHost`。目标 Linux 服务器需要 Python 3 和支持 `renameat2(RENAME_EXCHANGE)` 的文件系统。

```powershell
./scripts/deploy-vps.ps1 -App serial-tool -SerialToolVersion 1.9.3
./scripts/deploy-vps.ps1 -App serial-tool -SerialToolVersion 1.9.3 -VerifyOnly
```

脚本校验本地单文件与 GitHub 正式版附件的大小和 SHA-256，读取发布说明生成更新清单。服务端在同一文件系统内准备完整目录并原子交换，校验失败会回滚。最后从公网重新下载校验。`-VerifyOnly` 仅检查已发布版本，不修改服务器文件。

打包与窗口图标都使用 `assets/app.ico`。替换图标时保留 16、32、48、256 像素的透明图层。检查文件图标，以及进出 Ultra Mode 前后的任务栏和 Alt+Tab 图标。切换模式应复用主窗口并保持用户选择的置顶状态。

## 6. 目录结构

| 目录 / 文件 | 内容 |
|---|---|
| `Cargo.toml` / `Cargo.lock` | Rust Workspace 根配置与依赖锁文件（唯一版本号来源） |
| `crates/serialtool-core/` | 纯 Rust 核心库（HEX 工具、校验算法、多模板协议帧解析、流式解码、过滤查找、波形与曲线、SemVer 更新与嵌入式工具箱） |
| `crates/serialtool-platform/` | Windows 系统层（SetupAPI/SERIALCOMM 枚举、ConPTY、DWM、WndProc、原生文件/目录对话框、原子配置、自更新事务、AppLog 与 CrashLogger） |
| `crates/serialtool-backends/` | 统一 `BusBackend` 通信后端（Serial、TCP、SSH、Telnet、SEGGER RTT、ConPTY）、`ConnectCancelToken` 与后台会话 actor |
| `crates/serialtool-ui/` | 52 项调色盘、矢量图标、动画系统、控件库、无边框标题栏、波形/曲线画布与外观浮层 |
| `crates/serialtool-app/` | 桌面主程序与六视图 UI（调试 / 终端 / 图表 / 模板 / 工具 / 阅读）及 UI 回归测试 |
| `tools/serialtool-cli/` | 串口扫描、基准测试与升级演练无头 CLI |
| `fixtures/config_v185/` | v1.8.5 脱敏配置兼容测试夹具（11 份 JSON） |
| `server/` | Cloudflare Workers 日志中转和旧版反馈兼容服务 |
| `scripts/` | 单文件打包、官方镜像发布和辅助脚本 |
| `Docs/` | 架构设计、帧解析指导与界面决策文档 |
| `legacy/` | 早期原型代码归档（不纳入当前 Cargo Workspace 构建） |
