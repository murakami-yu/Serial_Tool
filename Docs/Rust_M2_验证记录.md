# Serial Tool v1.9.0 Rust 重构 — Milestone M2 验证记录

> 记录分支：`rust`（基线提交 `18e4d5c` 之后）
> 验证日期：2026-12-24
> 对齐规格：`Docs/Rust重构_v1.9.0详细设计规格书.md`（Sections 5.2, 5.3, 5.5, 6.2-M2）与 `src/SerialTool.App/` v1.8.5 WPF 原版实现

---

## 1. M2 交付范围总览（1:1 对齐 v1.8.5 功能与 UI）

| 模块 | 实现文件 | v1.8.5 对齐交付项 |
|------|----------|------------------|
| 无边框 5 视图主壳与自定义标题栏 | `crates/serialtool-ui/src/title_bar.rs`、`crates/serialtool-app/src/app.rs` | 左侧 S1 矢量图标 + `Serial Tool` + `v1.9.0`；居中 5 视图分段胶囊（`调试/终端/图表/模板/工具`，支持 `Alt+1..5`）；跨视图连接/日志状态胶囊；右侧 `发送工具` 切换、反馈/更新/调色矢量图标与 Min/Max/Close；安全拖动热区不遮挡控件；Win11 DWM 圆角/深浅标题栏/动态边框色、`HTMAXBUTTON` Snap Layouts 与 300ms 防抖 `WM_DEVICECHANGE` 自动刷新+断线重连 |
| **视图 1：调试视图 (`DebugView`)** | `crates/serialtool-app/src/debug_view.rs` | 左侧可折叠/可重排 5 卡片栏（`conn` 串口/TCP/SSH 三模式 + SetupAPI 友好名 + 可编辑波特率实时改参与失败回滚 + 端点热切换、`pins` RTS/DTR 开关 + CTS/DSR 指示、`rxcfg` 文本/HEX/编码/超时分帧/时间戳/滚底/暂停、`parse` 协议解析开关与模板计数跳转、`log` 完整 `SessionLogger` 启停/路径/目录/实时统计）；中部虚拟化 `ScrollArea::show_rows` 接收区（筛选栏「仅看匹配/高亮全部」+ `Ctrl+F` 跨 `│` HEX/正则查找 + 双层高亮矩形 + 多行单时间戳续行缩进）；底部发送区（4 种行尾 + 智能 HEX 2 位分组/光标映射/红波浪错误下划线/HEX 模式禁用 IME + 定时发送 + 历史记录）；右侧可折叠抽屉（多帧发送 `send_frames.json` + 自动应答 `auto_reply.json`） |
| **视图 2：终端视图 (`TerminalView`) + 4 个连接弹窗** | `crates/serialtool-app/src/terminal_view.rs` | Windows Terminal 风格一体式标签栏（置顶主连接透传 `TerminalFrameBreakTracker` + `+` 新建本地 Shell ConPTY / SSH / Telnet / J-Link RTT + 收藏会话 `terminal_sessions.json`）；每标签独立 `UTF-8/GB18030`、时间戳注入、滚回搜索、滚回导出、持续实时日志 `TerminalSessionLogger`、断线重连横幅、多行粘贴确认弹窗；`alacritty_terminal` 16/256/TrueColor 网格渲染（`TermText` 跟随与 `#000000` 反色保护）、鼠标选区/SGR 追踪、`Ctrl+滚轮` 缩放、`egui 0.38` `ImeEvent` + 底部中文输入条；真实接入 M1 后端的 `SshConnectDialog` / `TelnetConnectDialog` / `RttConnectDialog`（异步 USB 探针扫描 + `rtt_last.json` 回填）/ `HostKeyConfirmModal`（代次绑定 TOFU oneshot + 密钥变更红警） |
| **视图 3：图表视图 (`ChartView`)** | `crates/serialtool-ui/src/waveform.rs` | **Tab 1 时序图**：上下双轨 RX/TX UART 8N1 逻辑分析仪示波画布（`UartWaveDecoder` + `PerformanceProfile` 60K/20K 容量 + 像素列 Min-Max 包络抽稀）、放大时显示 `START/D0..D7/STOP` 位标注、解码字节叠加框（HEX/文本切换）与红底帧错误（FE）高亮、光标中心滚轮缩放/左键平移/悬停十字准星与单击锚点 `Δt` + `1/Δt` 测距、可点击底部 RX/TX 字节胶囊快速居中定位；**Tab 2 字段曲线**：多通道协议字段实时曲线、左/底部曲线表、`从模板导入`、`field_plots.json` 持久化、悬停/锚点 `Δy`；2x 离屏 `tiny-skia` PNG 与 UTF-8 BOM CSV 导出 |
| **完整 6 预设 × 6 分类 × 52 项实时调色板 (`PaletteFlyout`)** | `crates/serialtool-ui/src/palette.rs`、`palette_flyout.rs`、`performance.rs` | 6 套预设微缩预览卡片（iOS 浅色/iOS 深色/经典浅色/深色夜间/护眼绿/高对比）、8 强调色环、全局字号（9..24pt）与字体族、3 档性能模式（`自动/标准/省电` + 硬件自动判定）；全部 **52 项** JSON 键按原版 6 类顺序（视图 7 / 控件 14 / 文字 8 / 高亮 8 / 数据 10 / 终端 5）实时编辑，含 2D HSV 色盘、低饱和彩度抬升彩虹色相条、棋盘格 Alpha 滑块+百分比、`#RRGGBB`/`#AARRGGBB` + R/G/B 输入、单项重置、下一帧全局即时生效与 300ms 防抖非预乘 ARGB 落盘 `ui_settings.json` |
| Win32 原生文件对话框 | `crates/serialtool-platform/src/windows/dialogs.rs` | 直接调用系统 `comdlg32.dll`（`GetOpenFileNameW` / `GetSaveFileNameW`）与 Explorer 目录打开（零新增外部 crate） |
| M3 视图与浮层占位预览 | `crates/serialtool-app/src/app.rs` | 视图 4（协议模板，支持直接勾选启用并实时驱动 `MultiFrameParser`）、视图 5（工具箱 7 面板预览）、反馈与更新浮层预览（完整交互将于 M3 交付） |

---

## 2. 构建与自动化测试结果（575 / 575 全绿，0 错误，0 警告）

执行命令与结果：
- `cargo build --workspace --locked`：**PASS（0 errors, 0 warnings）**
- `cargo build --workspace --release --locked`：**PASS（0 errors, 0 warnings）**
- `cargo test --workspace --locked`：**575 passed, 0 failed, 0 ignored**

### 2.1 按 Crate 统计

| Crate | 测试套件 | 通过数 | 失败数 |
|-------|----------|-------:|-------:|
| `serialtool-core` | unit + golden + perf + config compat | 475 | 0 |
| `serialtool-backends` | unit + `category_c_tests` | 45 | 0 |
| `serialtool-platform` | unit + `config_storage_tests` + `m1_platform_tests` | 16 | 0 |
| `serialtool-ui` | unit（52 项配色/系统字体/60K+双轨+字段 PNG 导出） | 5 | 0 |
| `serialtool-app` | `m2_tests`（33 项 D 类完整移植 + 312 组合调色矩阵） | 34 | 0 |
| **合计** | **全 Workspace** | **575** | **0** |

### 2.2 Category D（33 项 UI 行为与性能回归）1:1 映射清单

| C# 原测试文件 | C# 用例数 | Rust 移植用例（`crates/serialtool-app/src/m2_tests.rs`） | 结果 |
|--------------|----------:|----------------------------------------------------------|------|
| `RxFilterFindAndHighlightRegressionTests.cs` | 11 | `d_rx_01` ～ `d_rx_11`（6 预设与极端色 WCAG 对比度、5 高亮 Token 注入、筛选模式/暂停/零命中、HEX 切换编码、解析帧 `CmdOffset=-1` 与元信息筛选、可见/隐藏计数、16KB 折行 400 矩形预算、多行单时间戳续行缩进、终端主连接时间戳保留 ANSI、高对比徽章对比度） | **11/11 PASS** |
| `BaudComboBoxAndLiveReconfigTests.cs` | 7 | `d_baud_01` ～ `d_baud_07`（弹层开合状态机、15 预设覆盖、自定义 50–12M 校验与报错留驻、已连接实时改参不重开串口、驱动拒绝后仅调用一次且无损回滚、折叠自动关闭、F4/上下/Enter/Esc 键盘导航） | **7/7 PASS** |
| `PerformanceAndHangRegressionTests.cs` | 9 | `d_perf_01` ～ `d_perf_09`（低配/标准硬件阈值全覆盖、三档性能参数表、模式解析别名往返、阴影开关清零与恢复 `egui::Visuals`、`SessionLogger` 2000 行高速无阻塞零丢包、追加写入自动刷新与空闲关闭、10000 上限与取消快照统计、ReDoS 正则共享时间预算、终端滚回行数同步与无头渲染） | **9/9 PASS** |
| `AppearanceFullCustomizationTests.cs` | 6 | `d_app_01` ～ `d_app_06`（6 分类 52 项唯一键覆盖与 JSON 往返、12 项新增 ARGB 派生防覆盖与重置、旧版全 null 字段兼容恢复、Alpha 保留/8 位 HEX/快捷色块/单项重置、终端前景色保留 Alpha/纯黑反色/ANSI 亮白派生、低饱和色相拖动自动彩度抬升） | **6/6 PASS** |
| **M2 额外全矩阵自动化门禁** | +1 | `m2_palette_312_combinations_edit_render_alpha_reset_persist_roundtrip`（遍历 **6 预设 × 52 项 = 312 组合**：修改非预乘 ARGB、验证下一帧即时渲染 Token 生效、验证非 255 Alpha 保留、单项重置回预设基线、保存并重载 `ui_settings.json` 精确一致） | **312/312 PASS** |

---

## 3. 实机 Release 截图视觉验收与缺陷修复记录

使用隔离配置目录 `--config-dir <scratch>/cfg` 与 `--qa-screenshots <scratch>/shots` 启动正式 Release 二进制 `target/release/serialtool-app.exe`，对 6 个核心界面进行了实机截图并逐像素人工目视审查。

### 3.1 首轮视觉审查发现并根治的 7 项缺陷

| # | 缺陷现象 | 根因定位 | 修复方案与复检结果 |
|---|----------|----------|------------------|
| 1 | `05_palette_presets.png` / `06_palette_custom52.png` 中 `PaletteFlyout` 半透明发虚、右侧抽屉透显 | `egui 0.38` `Area` 默认 `fade_in: true`（83ms 渐显）；200+ FPS 下 6 帧仅 25ms，`ui.multiply_opacity` 将整个弹层背景与文字压暗至半透明 | 对全部浮层/弹层 `Area`（`PaletteFlyout`、`Support/Update` 预览、`InlineBaudComboBox`、`term_new_session_menu`）显式设置 `.fade_in(false)`，复检 **100% 实心不透明、层级置顶、阴影锐利** |
| 2 | `02_terminal_view.png`（`GB18030 \| UTF-8`）与 `03_chart_waveform.png`（`文本 \| HEX`）分段控件顺序反转，且修复中一度在 `with_layout` 下发生纵/横向撑满 | 在 `Layout::right_to_left` 父容器内调用 `ui.horizontal` 会继承右到左方向；而直接 `ui.with_layout` 会占满 `available_size` | `segmented_control` 改为预先测量各项精确宽度并调用 `ui.allocate_ui_with_layout(vec2(total_inner_w, btn_h), Layout::left_to_right(Align::Center), ...)`，复检方向与紧凑尺寸在全部 6 图中 **100% 精确无重叠** |
| 3 | 3 处 Unicode Emoji/特殊箭头渲染为方块豆腐（`⚡`、`⚠`、`▾` 及新建菜单 `💻🔐🌐⚡`） | Windows 系统字体（Cascadia Mono + 微软雅黑 + 宋体）不包含彩色 Emoji/部分三角符号 | 统一替换为清晰 ASCII/符号前缀（`» `、`[提示]`、`其他 v`、`[PS]`/`[SSH]`/`[TEL]`/`[RTT]`），复检 **零豆腐块** |
| 4 | `03_chart_waveform.png` 右侧最末时间刻度（`2.25 ms`）贴边裁切 | `pad_right = 14.0` 且所有刻度均使用 `Align2::CENTER_CENTER` | 增大 `pad_right = 24.0`，首末刻度分别采用 `LEFT_CENTER` / `RIGHT_CENTER`（同步应用于字段曲线 X 轴），复检无任何裁切 |
| 5 | `04_chart_field_plot.png` 演示仅显示默认 1 条温度曲线 | `seed_demo_data()` 仅在 `field_plots.is_empty()` 时填充，未覆盖默认 1 通道配置 | 改为 `field_plots.len() <= 1` 时展示 `温度 / 湿度 / 电压` 三通道曲线，复检三色曲线与底部实时数值列清晰完整 |
| 6 | `02_terminal_view.png` 截屏过早，PowerShell 尚未输出提示符 | 固定 24 帧在 200 FPS 下仅 ~120ms，早于 ConPTY PowerShell 启动时间 | QA 捕获器对终端步骤增加 `>= 1400ms` 稳定等待，复检完整显示实时 `PS C:\Users\cor2m4tes>` 提示符与光标 |
| 7 | `01_debug_view.png` 右侧抽屉略宽导致长解析帧贴右，演示二进制 TX 在文本模式下显示乱码 | 默认抽屉宽 `340px`，示例自动应答为原始非 ASCII 字节 | 右抽屉默认宽度收窄至 `316px`，示例行采用 `AT+READ_ENV=1` / `ACK_OK`，复检清晰易读 |

### 3.2 复检通过的 6 张实机 Release 截图（存放于会话 scratch 目录，不污染仓库）
- `01_debug_view.png`（659 KB）：无边框标题栏 + 左 5 卡片栏（自动识别 `COM4 · USB-SERIAL CH340`）+ 中部虚拟化接收区/发送区 + 右侧多帧发送抽屉
- `02_terminal_view.png`（361 KB）：收藏工具栏（`UTF-8 | GB18030` 正序）+ Windows Terminal 标签栏 + 实时 ConPTY `PS C:\Users\cor2m4tes>`
- `03_chart_waveform.png`（913 KB）：RX 蓝 / TX 橙双轨 8N1 物理方波 + 对齐 HEX 解码字节框 + 零裁切时间刻度 + 底部双行可点击字节胶囊
- `04_chart_field_plot.png`（456 KB）：无豆腐告警条 + 温度/湿度/电压三通道实时曲线 + 底部曲线配置与彩色实时读数
- `05_palette_presets.png`（685 KB）：100% 不透明锚定于标题栏下方 + 6 预设微缩预览卡片 + 8 强调色环 + 字号/字体/3 档性能模式
- `06_palette_custom52.png`（797 KB）：6 分类标签 + 52 项双列色块网格 + 8 快捷色块 + 2D HSV 色盘 + 彩虹色相条 + 棋盘格 Alpha 滑块 + HEX/RGB 输入

---

## 4. Release 性能指标与实机 COM4 验证

### 4.1 最终 Release 产物实测（`target/release/serialtool-app.exe`）

| 指标项 | 目标值（规格书） | 实测值（M2 Release） | 结论 |
|--------|------------------|---------------------|------|
| 单文件 Release 体积 | `< 20 MiB` | **15.33 MiB** | PASS |
| 默认图形后端 | `glow` | **`glow`** | PASS |
| 冷启动至首帧耗时 | — | **153.28 ms** | PASS |
| 60,000 点 UART 波形帧率 | `>= 55 FPS` | **209.59 FPS**（P95 `4.59 ms` / P99 `4.92 ms`） | PASS |
| 1 MiB/s 连续流 UI 帧率 | 流畅无卡顿 | **241.67 FPS**（1.2s 吞吐 4.75 MiB） | PASS |
| 2x 离屏 `tiny-skia` PNG 导出 | `< 300 ms` | **44.94 ms** | PASS |
| 系统 CJK 字体加载（零内置字体文件） | 仅读取系统字体 | **15.20 ms**（`Cascadia Mono` + `Microsoft YaHei UI` + `SimSun`） | PASS |
| 空闲工作集内存（Working Set） | `< 80 MiB`（目标） | **100.52 MiB**（Private `105.63 MiB`） | **需 M3 继续优化**（加载完整 `msyh.ttc` + `simsun.ttc` 两套大体积 CJK 字体集合占约 48 MiB，M3 可探索仅按需加载单套系统 CJK 字体/瘦身字体索引） |
| Win11 DWM & `WndProc` 钩子 | 全通过 | `Rounded=true / Dark=true / Border=true / WndProc=true` | PASS |

### 4.2 实机物理硬件矩阵（诚实记录，不伪造未接入设备）

| 硬件/交互项 | 本机验证状态 | 详情 |
|-------------|--------------|------|
| 物理串口 `COM4 (USB-SERIAL CH340)` | **已实机通过** | `serialtool-app` 启动自动枚举 `COM4 · USB-SERIAL CH340`；`serialtool-cli serial-bench --port COM4` 验证 9600～3Mbps、Even/Odd/Mark/Space、5-N-1.5、非法 8-N-1.5 拒绝、12M 回滚、回环收发与 0.89 MiB/s 2048 帧零丢包 |
| 本地 ConPTY PowerShell | **已实机通过** | 视图 2 自动拉起 `PS C:\Users\cor2m4tes>` 并正常退出零残留进程 |
| 物理 SSH / Telnet 真机服务器 | **已通过本地 Loopback 测试**（M1）；外网/真机待人工验收 | 完整 `SshConnectDialog` / `TelnetConnectDialog` / `HostKeyConfirmModal` 已接入真实 M1 后端 |
| 物理 J-Link 探针 | **待实机接入硬件验证**（本机当前无探针，已确认无探针异步扫描不卡死） | `RttConnectDialog` 与 `rtt_last.json` 回填已就绪 |
| 微软拼音 / 微信 / 搜狗真实人工中文 IME 键入 | **待 Owner 实机手测** | `egui 0.38` `ImeEvent` + 底部中文输入条双通道已接入 |

---

## 5. 快速试跑命令（不污染现有 `Config/`）

```powershell
# 使用隔离配置目录启动 M2 正式 Release 版（不会改动现有 v1.8.5 Config/）
.\target\release\serialtool-app.exe --config-dir "$env:TEMP\serialtool_m2_try"
```

---

## 6. 下一步（Milestone M3）

- 视图 4 完整协议模板可视化工作室（`TemplateStudioView` 字段拖拽/增删/校验配置/报文着色测试台 `FrameTester`）
- 视图 5 嵌入式开发工具箱 7 面板交互界面（接入 M0 已完备的 9 套核心工具引擎）
- 完整 `UpdateFlyout`（双源检查/下载进度/SHA-256 + PE64 校验/单文件自动替换与回滚）与 `SupportFlyout`（反馈/日志脱敏直传 Cloudflare Worker + 崩溃报告回看）
- 闲置工作集内存进一步下压至 `< 80 MiB`、剩余 E 类测试迁移与 v1.9.0 切换准备
