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

## 4. 单文件发布

执行仓库自带发布脚本生成免安装单文件 Release 产物：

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
- 可通过 `scripts/publish.local.ps1`（已加入 `.gitignore`）或 `-FeedbackEndpointUrl` / `-FeedbackAppKey` 注入内建 Cloudflare Workers 诊断直传地址与客户端密钥。

## 5. 多设备验证和官方镜像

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
| `crates/serialtool-app/` | 桌面主程序与五视图 UI（调试 / 终端 / 图表 / 模板 / 工具）及 UI 回归测试 |
| `tools/serialtool-cli/` | 串口扫描、基准测试与升级演练无头 CLI |
| `fixtures/config_v185/` | v1.8.5 脱敏配置兼容测试夹具（11 份 JSON） |
| `server/` | Cloudflare Workers 免登录日志与反馈直传中转服务端 |
| `scripts/` | 单文件打包、官方镜像发布和辅助脚本 |
| `Docs/` | 架构设计、帧解析指导与界面决策文档 |
| `legacy/` | 早期原型代码归档（不纳入当前 Cargo Workspace 构建） |
