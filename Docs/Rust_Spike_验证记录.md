# Serial Tool v1.9.0 Rust 重构 Spike 验证记录

> **验证分支**：`rust`（基于 `main` `14e275d` / WPF `v1.8.5`）  
> **对照规格书**：`Docs/Rust重构_v1.9.0详细设计规格书.md`（第 6.2 节 Spike 交付与验收清单）  
> **验证原则**：严格区分「自动化测试通过」「本机真实进程/硬件实测通过」与「待机主手工/物理硬件复核」，**绝不将未执行或模拟项计作实机通过**。

---

## 1. 基准测试环境（实机采集）

| 项目 | 实测值 |
|---|---|
| 操作系统 | Microsoft Windows 11 家庭版 `10.0.26300`（Build `26300`） |
| CPU | `12th Gen Intel(R) Core(TM) i9-12900HX`（24 逻辑核心） |
| 显卡与驱动 | `NVIDIA GeForce RTX 4060 Laptop GPU`（驱动 `32.0.16.2147`）+ 虚拟显示适配器（OrayIdd / GameViewer） |
| Rust 工具链 | `rustc 1.100.1` / `cargo 1.100.1`，Workspace `edition = "2024"`、`rust-version = "1.95"` |
| 核心锁定版本 | `egui / eframe 0.38.1`、`alacritty_terminal 0.26.0`、`serial2 0.2.41`、`fontdb 0.23.0`、`tiny-skia 0.11.4`、`png 0.17.16`、`windows 0.101.0` |
| 本机已连接串口 | `COM4 · USB-SERIAL CH340`（`VID=0x1A86`, `PID=0x7523`） |

---

## 2. `glow` vs `wgpu` 同功能集双渲染器实测对比

在完全一致的 Spike 功能集（自定义无边框顶栏、Win11 DWM/WndProc、三套系统字体、ConPTY + `alacritty_terminal` + `egui 0.38` IME、60K 点波形 + `tiny-skia` PNG、6 分类 52 项调色预览、串口/后台会话）下，分别以 `--features glow-renderer` 与 `--no-default-features --features wgpu-renderer` 构建 Release 单文件并运行 `--bench-ui` 实测：

| 指标 | `glow`（OpenGL） | `wgpu`（DX12/Vulkan） | 目标 / 基线对比 |
|---|---:|---:|---|
| Release 单文件体积 | **7.97 MiB**（8,360,960 B） | **14.10 MiB**（14,781,952 B） | 目标 `< 20 MiB` ✅（WPF v1.8.5 为 85.75 MiB；`glow` 缩小 **90.7%**） |
| 冷启动至首帧时间 | **354.7 ms** | **580.8 ms** | `glow` 快 **226.1 ms**（快 38.9%） |
| 空载 Working Set | **158.76 MiB** | **246.50 MiB** | ⚠️ 均高于 `< 80 MiB` 目标（已定位根因，见下） |
| 空载 Private Bytes | **157.95 MiB** | **462.06 MiB** | `glow` 显著更低（低 **304.1 MiB**） |
| 60,000 点波形拖动 FPS | **211.7 FPS**（529 帧） | **236.4 FPS**（591 帧） | 目标 `≥ 55 FPS` ✅ |
| 60,000 点单帧耗时 p95 / p99 | **5.51 ms / 7.84 ms** | **4.94 ms / 5.15 ms** | 均远低于 `16 ms` ✅ |
| 1 MiB/s 终端显示流 FPS（3s） | **238.6 FPS**（716 帧，3.15 MB） | **240.8 FPS**（723 帧，3.15 MB） | 目标 `≥ 55 FPS` ✅ |
| `tiny-skia` 1920×640 PNG 导出 | **76.6 ms** | **54.8 ms** | CPU 离屏 2× PNG，单次 < 80 ms ✅ |
| 系统字体加载 | `Cascadia Mono` + `Microsoft YaHei UI` + `SimSun`（23.8 ms） | 同左（15.5 ms） | 零内嵌字库 ✅ |
| Win11 DWM（圆角/深浅/边框） | `true / true / true` | `true / true / true` | 完整通过 ✅ |
| `SetWindowSubclass` 安装 | `true` | `true` | 完整通过 ✅ |

### 2.1 渲染器选型建议

- **推荐以 `glow`（`glow-renderer`）作为默认桌面渲染后端**：体积比 `wgpu` 小 6.13 MiB（7.97 vs 14.10 MiB），冷启动快 226 ms，Working Set 低 87.7 MiB、Private Bytes 低 304 MiB，且 60K 波形（211.7 FPS）与 1 MiB/s 终端显示（238.6 FPS）性能已远超目标。
- 保留 `wgpu-renderer` 作为显式 Cargo feature（后续在 Win10/RDP/老旧核显矩阵验证后，再决定是否仅发 `glow` 单一默认后端）。

### 2.2 空载 Working Set 超出 80 MiB 目标的精确根因分析

1. **核心与后台引擎内存极低**：无头 60 秒 1 MiB/s 连续流控 + 181 MiB 会话日志压测（`serialtool-cli stream-bench`）测得峰值 Working Set 仅 **10.39 MiB**、结束 **7.12 MiB**。
2. **GUI 额外 ~148 MiB 构成**：
   - 本机 Windows 系统字库实测大小：`msyh.ttc` = **18.79 MiB**、`simsun.ttc` = **17.47 MiB**（合计 **36.26 MiB** 原始字节）；当前 Spike 启动即全量读入两份完整 TTC 并经 `epaint`/`harfrust` 展开字形与排版表（约占 70–80 MiB）；
   - 独显 RTX 4060 OpenGL 用户态驱动 DLL（`nvoglv64.dll` 等）映射约占 60–70 MiB（`wgpu` 下 DX12/Vulkan 驱动与显存分配器映射更高，达 ~160+ MiB）。
3. **M2 明确优化项**：
   - 将终端专用的 `simsun.ttc` 改为「首次打开终端视图时按需懒加载」（未开终端仅加载单份 `msyh.ttc`）；
   - Windows 下优先按已知字体路径直接定位目标文件，避免启动期 `fontdb::load_system_fonts()` 扫描全部 350+ 系统字体；
   - 在无独显核显/干净 Windows x64 环境复测空载 Working Set。

---

## 3. 第 6.2 节 Spike 六大检查项逐项验证结果

### 项 1：串口参数、行尾编号、DCB 扩展与端口枚举
- **已通过（自动化 + 本机真实 `COM4` CH340 物理回环硬件实测）**：
  - `serialtool-core` 单测与 CLI 实测确认 AT 指令 4 档行尾编号与 v1.8.5 100% 字节一致：`0=无 (41 54)`、`1=LF (41 54 0A)`、`2=CR (41 54 0D)`、`3=CRLF (41 54 0D 0A)`；HEX 模式 `41 54` 在全部 4 档下恒定原样发送 `41 54`。
  - 本机实测 `serialtool-cli scan`（合并 `HARDWARE\DEVICEMAP\SERIALCOMM` 与 SetupAPI `GUID_DEVCLASS_PORTS`）：耗时 **1.89–2.41 ms**，成功枚举 `COM4 · USB-SERIAL CH340` 并提取 `VID=0x1A86`、`PID=0x7523`。
  - **本机物理串口实测（`serialtool-cli serial-hw-test --port COM4`，实接 TX-RX 短接 CH340）全部通过**：
    - `Open COM4 @ 115200 8-N-1`（DCB 读回一致）✅
    - 在线热改标准与自定义波特率：`9600`、`74880`、`921600`、`2000000`、`3000000` 全部成功且 DCB 读回一致 ✅
    - 在线热改校验位与停止位：`Even`、`Odd`、`Mark`、`Space`、`8-N-2`、**`5-N-1.5`（5 数据位 + 1.5 停止位）** 全部成功且 DCB 读回一致 ✅
    - 非法组合前置拦截：`115200 8-N-1.5` 被 Windows 规范校验立即拦截，原配置保留（`config_preserved=true`）✅
    - 驱动拒绝参数自动回滚：`12000000 8-N-1` 触发 CH340 驱动 `SetCommState` 拒绝（`0x8007001F`），后端自动回滚至旧 DCB 并复核一致（`config_preserved=true`）✅
    - 信号线控制：`set_rts(true/false)`、`set_dtr(true/false)` 与 `signals()` (CTS/DSR) 读写正常 ✅
    - **真实物理收发回环**：发送文本 `AT\r\n`（`41 54 0D 0A`, 4 B）+ HEX `41 54`（2 B），实际回环收到完整 6 字节 `41 54 0D 0A 41 54`（`text="AT\r\nAT"`，`write_completed=2, write_failed=0`）✅
- **待后续补充硬件验证**：
  - [ ] 虚拟串口驱动（如 `com0com`）枚举与双口热切换实测。

### 项 2：后台静默超时分帧、自动应答、日志与代次隔离切换
- **已通过（自动化 + 60 秒连续压测）**：
  - `serialtool-backends::session` 单元测试全部通过：
    - `silent_after_last_packet_frames_replies_and_logs_without_ui`：最后一包到达后总线完全静默且无 UI 消费，后台定时器按时完成分帧、触发自动应答并完整落盘日志；
    - `queued_delayed_reply_on_port_a_never_leaks_to_port_b_after_switch`：在 A 口排队 150 ms 延迟自动应答后切换至 B 口（代次递增），A 口未发回复 100% 取消，B 口收到 0 字节泄漏；
    - `write_failure_is_explicitly_reported_in_metrics`：写入失败显式累加 `write_failures` 并暴露错误原因。
  - **60 秒 1 MiB/s 连续后台流控与日志基准（真实发现在首测并修复）**：
    - 首测抓出一条真实并发竞争：`SetLogger` 经控制通道下发时，若后台循环已阻塞在 `backend_rx.recv_timeout`，首包数据会早于 `SetLogger` 生效导致少记第 1 行（`61,439 / 61,440`）；
    - 修复方案：`backend_rx` 唤醒后在处理数据前立即排空所有挂起的控制指令（`SetLogger` / `SwitchBackend`）；
    - 修复后复测结果：**60.25 s**、**1.00 MiB/s**、总计 **62,914,560 B（61,440 块）**，`frames_assembled = 61,440`，**`log_lines = 61,440`（100% 零丢行）**，落盘文件 **181.04 MiB**，`display_dropped = 0`，`write_failures = 0`，峰值工作集 **10.39 MiB**。
- **待机主交互确认**：
  - [ ] 使用真实串口设备连接 Spike GUI 并最小化窗口，验证收发与日志持续运行。

### 项 3：隔离回环升级、首帧前失败恢复与 Rust 单文件助手自动回滚
- **已通过（本机隔离目录 `dist/rehearsal/loopback-run-1/` 实测，未触碰任何现网 `Config/`）**：
  - 本地 HTTP 回环服务（`127.0.0.1:<随机端口>`）提供 `/manifest.json`（`schemaVersion: 1`）与 `/latest/SerialTool.exe`，客户端完成下载 + 大小 + **Windows PE64 (AMD64 / PE32+)** + **64 位 SHA-256** 三重门禁校验。
  - **Scenario A（WPF v1.8.5 → Rust Spike 正常首帧确认）**：携带 `--wait-pid` / `--cleanup-old` / `--updated-from 1.8.5` 启动真实 Spike GUI 进程 → 首帧前创建私有配置快照并锁定写入 → 首帧渲染成功后更新 `pending_upgrade.json` 为 `confirmed`、删除本事务对应的 `SerialTool.exe.old`、**完好保留同目录无关的 `UnrelatedTool.exe.old`**、用户 `ui_settings.json` SHA-256 零变动。
  - **Scenario B（首帧前故障恢复）**：注入 `--simulate-pre-first-frame-fail` 在图形初始化前退出（退出码 42）→ 确认 `pending_upgrade.json` 保持 `pendingFirstFrame`、`SerialTool.exe.old`（原 WPF v1.8.5 副本）完好保留、私有配置快照与原 `Config/ui_settings.json` 零损；按恢复步骤移走故障 exe 并将 `.old` 复原后 SHA-256 与原始 WPF v1.8.5 完全一致。
  - **Scenario C（Rust → 后续版本单文件临时助手自动回滚）**：复制同一单文件 Spike exe 到临时目录以 `--update-helper` 模式运行 → 校验 PE64+SHA-256、快照配置、原子换入新版并拉起 → 检测到新版首帧前退出（退出码 42）/ 超时 → 终止子进程、自动移走故障新版并**完整恢复旧版 `SerialTool.exe` 与原始配置快照**，无关 `.old` 文件零影响。
- **待后续阶段补测**：
  - [ ] 由真实运行中的 WPF v1.8.5 GUI 人工传入 `--test-mirror-url` 与 `--test-update-api` 点击更新浮层触发完整交互式一键升级（列为 M3 / 预览演练必测项）。

### 项 4：`glow` vs `wgpu` 对比与 Windows 平台钩子
- **已通过（本机 Win11 实测）**：
  - 双渲染器对比数据完整记录于第 2 节；
  - Win11 DWM 原生圆角（`DWMWCP_ROUND = 2`）、深浅标题栏（`DWMWA_USE_IMMERSIVE_DARK_MODE = 20`）、动态 Alpha 合成边框色（`DWMWA_BORDER_COLOR = 34`）以及 `SetWindowSubclass`（`WM_DEVICECHANGE` 300ms 防抖 + `WM_NCHITTEST` `HTMAXBUTTON`）均在本机实测初始化成功；
  - 渲染器不可用时主程序将明确错误写入 `Logs/startup_renderer_error.log` 且保持 `Config/` 不被改写。
- **待机主多环境/交互验证**：
  - [ ] 鼠标悬停自定义最大化按钮呼出 Win11 原生 Snap Layouts 视觉验证；
  - [ ] 插拔 USB 串口设备触发 `WM_DEVICECHANGE` 计数刷新验证；
  - [ ] Win10、RDP、虚拟机、低配核显与无可用 GPU 渲染器环境实机验证，以及多屏不同 DPI 跨屏拖动验证。

### 项 5：系统 CJK 字体、ConPTY 50 次压测与 `egui 0.38` IME
- **已通过（本机实测）**：
  - `fontdb 0.23` 运行时发现并注册 `Cascadia Mono`、`Microsoft YaHei UI`、`SimSun`（零内嵌字库）；
  - **ConPTY 50 次真实开关压测全部通过**：`iterations=50, echoed_ok=50, natural_exits=50, teardown_timeouts=0, elapsed=4.34s`，测试前后系统 `conhost.exe` 进程数均为 `14`（**零死锁、零僵尸进程泄漏**）；
  - 终端控件已接入 `alacritty_terminal 0.26` + `egui 0.38` `ImeEvent`（`Preedit { text, active_range_chars }` / `Commit` / `DeleteSurrounding`），并在非空预编辑期冻结 `IMEOutput.cursor_rect` 锚点，同时提供「启用底部 IME 兜底输入条」切换开关与实时 IME 事件日志条。
- **待机主手工实测（关键）**：
  - [ ] 在 Spike GUI 的「2. 终端/IME」标签页启动 PowerShell 与全屏 TUI，使用**微软拼音、微信输入法、搜狗输入法**分别实测连续中文输入、候选框跟随、取消组合与提交，并核对 100% / 125% / 150% DPI 中英混排清晰度。

### 项 6：吞吐、60K 波形、PNG 导出、体积与内存
- **已达标**：
  - 60,000 点 UART 方波拖动：**211.7 FPS (`glow`) / 236.4 FPS (`wgpu`)**（远超 `≥ 55 FPS`）；
  - 1 MiB/s 60 秒后台流控 + 日志：**61,440 / 61,440 零丢行**；前台终端显示流 **238.6–240.8 FPS**；
  - `tiny-skia` 2× PNG 导出：**54.8–76.6 ms**；
  - Release 单文件体积：**7.97 MiB (`glow`) / 14.10 MiB (`wgpu`)**（远低于 `< 20 MiB`）。
- **未达标（已登记 M2 优化复测，不阻断进入 M0）**：
  - 空载 Working Set：`158.76 MiB (glow)` / `246.50 MiB (wgpu)` 高于 `< 80 MiB` 目标（原因见 2.2 节，已在 M2 规划 `simsun.ttc` 按需懒加载与直接路径加载优化）。

---

## 4. 机主交互实测与复现命令

在 `D:\WorkSpace\Build\SerialTool`（分支 `rust`）下执行以下命令即可交互体验 Spike 窗口或复现全部基准：

```powershell
# 1. 启动交互式 Spike GUI（默认 glow 渲染器；进入「2. 终端/IME」即可实测微软拼音/微信/搜狗输入法，
#    「3. 60K波形/PNG」拖动缩放与导出，「4. 52项调色」体验 6 分类全部 52 色实时换肤）
cargo run --release --locked -p serialtool-app

# 2. 切换 wgpu 渲染器启动同一 Spike GUI 对比手感
cargo run --release --locked -p serialtool-app --no-default-features --features wgpu-renderer

# 3. 复现无头硬件/性能/回环演练命令
cargo run --release --locked -p serialtool-cli -- scan
cargo run --release --locked -p serialtool-cli -- serial-hw-test --port COM4
cargo run --release --locked -p serialtool-cli -- conpty-stress --iterations 50
cargo run --release --locked -p serialtool-cli -- stream-bench --seconds 60 --bytes-per-sec 1048576
cargo run --release --locked -p serialtool-cli -- loopback-rehearsal --spike-exe target/release/serialtool-app.exe --wpf-exe dist/v1.8.5/SerialTool.exe --work-dir dist/rehearsal/manual-run
```

---

## 5. 首轮交互审查发现与修复记录（Spike UI 与响应唤醒）

针对机主首轮打开 Spike 窗口后的实机反馈（顶栏重叠、缺字豆腐块、默认停在未启动的黑框终端页、串口/终端收发无即时刷新及 UI 与 v1.8.5 差距过大），已定位并完成以下全部修复：

1. **修复后台数据到达不唤醒 `egui` 重绘（核心功能不可用根因）**：为 `BackgroundSession::spawn_with_wakeup` 与 `ConPtySession::spawn_with_wakeup` 接入 `egui::Context::request_repaint()` 响应式唤醒回调，串口收到新字节或 PowerShell 输出新内容时 <1 ms 即时刷新界面，彻底消除「连上串口/启动 Shell 界面假死」问题。
2. **修复顶栏拖拽拦截点击与缺字豆腐块**：移除原先覆盖整个顶栏按钮区域的 `ui.interact(ui.max_rect(), ...)`，改为仅在标签栏与右侧按钮间的空白区域响应窗口拖拽；最小化/最大化/关闭按钮改用 `egui::Painter` 矢量线条绘制（彻底消除 `✕` 缺字方框与状态文字重叠）。
3. **重做 Tab 1「串口调试」为 v1.8.5 卡片式布局并完整打通真实串口**：默认首屏落于 Tab 1，左侧 304px 圆角卡片栏提供「串口连接（自动枚举 `COM4`、常用+自定义波特率、已连接在线改参+失败回滚）」「信号引脚（RTS/DTR 实时控制 + CTS/DSR 指示灯）」「接收与分帧（文本/HEX 切换、时间戳、自动滚底、分帧超时、实时波形联动）」，右侧提供彩色等宽接收区、4 档行尾发送区与快捷 `AT+CRLF` / `HEX 41 54` 实测按钮。
4. **增强 Tab 2 终端与 Tab 4 52 项调色**：切入 Tab 2 自动启动 PowerShell 并渲染完整 ANSI 16/256/RGB 色彩（同步 `TermText` 白字联动）；强制全应用字号底线 `>= 11.5pt`（消除底部微小裁切文字），Tab 4 6 分类 52 色实时联动主背景、卡片、顶栏、收发色、终端、波形与 Win11 DWM 边框。
