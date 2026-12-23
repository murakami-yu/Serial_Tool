# Serial Tool v1.9.0 Rust 重构 — Milestone M3 与全里程碑 (M0–M3) 验证记录

> 记录分支：`rust`（基于 M2 提交 `955092b`）
> 验证日期：2026-12-24
> 对齐规格：`Docs/Rust重构_v1.9.0详细设计规格书.md`（Sections 1.4, 5.3, 6.1, 6.2-M3）与 `src/SerialTool.App/` v1.8.5 WPF 原版

---

## 1. M3 交付范围总览（5 大视图 + 3 大浮层 1:1 完整齐备）

| 模块 | 实现文件 | v1.8.5 1:1 交付内容 |
|------|----------|--------------------|
| **视图 4：协议模板工作室 (`TemplateStudioView`)** | `crates/serialtool-app/src/template_view.rs` | 左侧模板列表（启用勾选、新建/复制/删除、恢复内置 5 套默认预设，300ms 防抖写入 `frame_templates.json`）；右侧 5 卡片：帧结构解剖图（彩色字节块 + 规范示例帧 + 结构实时校验）、帧边界与定界约定（`binary/ascii`、4 种定界模式 `length/fixed/footer/timeout`、帧头/帧尾/静默超时/默认字节序/最大帧长/并行仲裁开关）、可重排字段链（`addr/cmd/fixed/length/data` + 长度口径与偏移 + 内联 `data` 载荷子字段 `u8..f32/ascii`）、校验配置（7 算法 + 字节序 + 范围）、实时报文着色测试台（`FrameTester::test()` 彩色分段徽章 + 物理量解码表 + 校验预期/实收对比） |
| **视图 5：嵌入式开发工具箱 (`ToolkitView`)** | `crates/serialtool-app/src/toolkit_view.rs` | 左侧 7 项固定导航栏，300ms 防抖持久化 `ToolsSettingsDto` 至 `tools_settings.json`（严格不持久化任何用户输入草稿）：1. 编码互转（ASCII/UTF-8/GBK ↔ 5 种 HEX/C 数组/Base64 + 一键复制）；2. 校验与 CRC（HEX/文本切换、16 种常用校验实时全表 + 可折叠 Rocksoft 自定义 CRC）；3. 进制与位图（8/16/32/64 位、有符号切换、HEX/DEC/OCT/BIN 四进制联动、字节分组交互位网格、`[hi:lo]` 位段提取与移位）；4. 浮点与字节序（2/4/8B 整数与 IEEE-754 单/双精度、4 字节序对比、S/E/M 位解剖）；5. 时间与字符（Unix 秒/毫秒 ↔ 本地/UTC ↔ 6/7B BCD RTC + 128 项可搜索筛选 ASCII 表）；6. 串口与协议（Modbus RTU/TCP 构造器与粘贴反解树 + UART 字节耗时/Modbus T3.5/MCU 时钟波特率误差与 STM32 BRR）；7. 硬件与网络（RGB565 双色块实时预览、ADC 码值/引脚电压/分压 Vin 三向反推、IPv4 CIDR 与 MAC 格式化） |
| **交互式 `UpdateFlyout`** | `crates/serialtool-app/src/update_flyout.rs` | 显示当前编译标签版本（`SERIALTOOL_RELEASE_LABEL`）、升级后恢复状态横幅（`--updated-from`）、3 更新源切换（`自动/官方镜像/GitHub`）、启动自动检查/后台自动下载/预览通道开关（落盘 `update_settings.json`）、手动检查、Release Notes 滚动查看、流式下载实时进度条 + 严格 SHA-256 & PE64 校验、跳过此版、重启更新前活跃连接/日志录制中断提醒与取消、调用单文件临时助手自动替换与回滚 |
| **交互式 `SupportFlyout`** | `crates/serialtool-app/src/support_flyout.rs` | 双页签（`诊断日志` / `意见反馈`）、可折叠服务器设置抽屉（`feedback_settings.json`、`/api/v1/health` 连通测试、恢复默认）、4 类文件独立勾选（运行日志/崩溃报告/会话日志/二进制 `.dmp`；其中 `.dmp` **默认不勾选**，勾选后展示醒目红框不可脱敏隐私告警并要求单独二次确认框方可打包/上传）、实时 `PrivacyRedactor` 脱敏预览与脱敏计数、复制摘要、打开日志目录、离线导出脱敏 `.zip`、Cloudflare Worker 直传（`/api/v1/logs` 与 `/api/v1/feedback`）、未读崩溃检测与标题栏红点清除 |
| **浮层互斥状态机与受控崩溃测试** | `crates/serialtool-app/src/flyout_guard.rs`、`app.rs` | `FlyoutController` 保证 Palette / Update / Support 严格互斥（同锚点点击关闭不重弹、不同锚点一键切换、Escape 先关子菜单再关父浮层）；`--enable-crash-test` 下 `Ctrl+Alt+F12` 触发受控崩溃、`Ctrl+Alt+Shift+F12` 触发 UI 线程挂起看门狗，生成 `.log` + `.dmp` 并在下次启动点亮未读崩溃红点 |
| **Windows 资源打包与 `publish-rust.ps1`** | `assets/app.ico`、`crates/serialtool-app/build.rs`、`scripts/publish-rust.ps1` | 嵌入 v1.8.5 同款 `app.ico`、`VERSIONINFO`（`ProductName`/`ProductVersion`/`FileVersion`/`FileDescription`/`OriginalFilename`）、Per-Monitor V2 + Win10/11 + ComCtl32 v6 `app.manifest`、编译期注入 `SERIALTOOL_RELEASE_LABEL` / `SERIALTOOL_FEEDBACK_ENDPOINT` / `SERIALTOOL_FEEDBACK_APP_KEY` / `SERIALTOOL_GIT_SHA`；`scripts/publish-rust.ps1` 完全对齐原脚本参数并支持 gitignored `scripts/publish.local.ps1`，输出 `dist/v<pkgLabel>/SerialTool.exe` + `dist/LATEST.txt` |
| **系统字体惰性加载与体积优化** | `crates/serialtool-ui/src/fonts.rs`、`Cargo.toml` | 启动仅加载 `Cascadia Mono` + `Microsoft YaHei UI`，首次切入视图 2 终端时再惰性加载 `SimSun`（~17.5 MiB），空闲工作集从 `100.52 MiB` 下降至 **`83.09 MiB`**；Release 启用 `opt-level = "s"` + `lto = true`，最终单文件从 `19.56 MiB` 压缩至 **`13.99 MiB`**（对比 WPF 73 MB 缩小 **5.2 倍**） |

---

## 2. 构建与全量自动化测试结果（604 / 604 全绿，0 错误，0 警告）

在 C# `src/`、`tests/`、`SerialTool.slnx` 与 `scripts/publish.ps1` 保持 100% 未改动并存的前提下，三条强制门禁命令全部通过：
- `cargo build --workspace --locked`：**PASS（0 errors, 0 warnings）**
- `cargo build --workspace --release --locked`：**PASS（0 errors, 0 warnings）**
- `cargo test --workspace --locked`：**604 passed, 0 failed, 0 ignored**

### 2.1 全 Workspace 测试分项统计（远超第 6.1 节 ≥560 例最低门禁）

| Crate | 测试文件 / 套件 | 通过数 | 覆盖阶段与映射类别 |
|-------|----------------|-------:|-------------------|
| `serialtool-core` | unit + golden + perf + 22 配置双向兼容 | **475** | M0：A 类 377 + B 类纯逻辑 ~48 + C 类核心性能 16 + 22 双向配置 + 辅助单测 |
| `serialtool-backends` | unit + `category_c_tests` | **45** | M1：C 类后端与生命周期 33 + 跨口延迟回复隔离/写失败等回归 |
| `serialtool-platform` | unit + `config_storage_tests` + `m1_platform_tests` | **16** | M0/M1：配置原子落盘/回退、双源更新/304/429、崩溃日志/看门狗、首帧前失败回滚 |
| `serialtool-ui` | unit | **5** | M2：52 项非预乘 ARGB、系统字体发现、60K/双轨/字段 PNG 导出 |
| `serialtool-app` | `m2_tests` (34) + `m3_tests` (29) | **63** | M2：D 类 33 例 + 312 调色矩阵；**M3：D 类浮层互斥 12 例 + B 类 ZIP/HTTP 回环 16 例 + 回环更新下载进度校验 1 例** |
| **合计** | **全 Workspace（0 跳过）** | **604** | **覆盖 ≥560 门禁（原 536 + 22 配置 + 2 独立回归），另含独立 312 调色组合验证** |

### 2.2 M3 新增 29 项测试清单（`crates/serialtool-app/src/m3_tests.rs`）

- **Category D 浮层互斥与开关确定性（12 例，1:1 对齐 `PopupToggleGuardTests.cs`）**：`d_flyout_01` ～ `d_flyout_12`（快点关闭不重弹与即时重开、慢按关闭、拖离取消不误吞下一次点击、窗外丢失抬起自动清理、外部点击后无延迟重开、多锚点单次切换、`InlineBaudComboBox` 开合周期、`PaletteFlyout` 与嵌套字号菜单 Escape 分级关闭、三大顶层浮层严格互斥、程序化关闭不抑制、跨锚点按下不误抑制、无头渲染视图 4/5 全部 7 工具面板与 Update/Support 浮层含活跃会话警告与 `.dmp` 二次确认门禁）。
- **Category B 诊断 ZIP 与 Cloudflare Worker 回环测试（16 例，1:1 对齐 `DiagnosticSupportTests.cs` 剩余项）**：`b_diag_01` ～ `b_diag_16`（400KB 单行大日志尾部不空、全流程扫描/未读崩溃/确认清红点/脱敏 ZIP、自定义端点优先级、`FeedbackSettingsData` 向后兼容、`/api/v1/health` 200 & 503 & 非 HTTPS 拦截、`/api/v1/logs` multipart 协议头与内置密钥、同源密钥隔离防泄露至第三方端点、未配置端点拦截、超限包拒收与临时 ZIP 清理、HTTP 429 与网络拒连临时文件零残留、`/api/v1/feedback` JSON 协议与 IP 脱敏、空白/超 128KB 本地拦截、`--enable-crash-test` 受控崩溃 + 看门狗挂起生成 `.log`/`.dmp` 与下次启动未读红点验证）。
- **在线更新回环验证（1 例）**：`m3_update_flyout_loopback_check_and_verified_download`（回环 `schemaVersion=1` `manifest.json` + 2 MiB 合法 PE64 包流式下载、实时进度回调与 SHA-256 严格校验）。

---

## 3. 正式 Release 打包产物与性能实测

使用 `powershell -ExecutionPolicy Bypass -File .\scripts\publish-rust.ps1 -ReleaseLabel "1.9.0"` 生成隔离发布产物 `dist/v1.9.0/SerialTool.exe`：

| 指标项 | 规格目标 | M2 实测 | **M3 最终实测 (`dist/v1.9.0/SerialTool.exe`)** | 结论 |
|--------|----------|---------|------------------------------------------------|------|
| 单文件 Release 体积 | **10–18 MiB** | 15.33 MiB（无更新/诊断直传） | **13.99 MiB**（SHA-256 `06857068...9192db9`，`opt-level="s"` + `lto=true`） | **PASS（比 WPF 73 MB 缩小 5.2×）** |
| Windows 资源元数据 | 图标 + Manifest + VERSIONINFO | 未注入标签 | `ProductName=Serial Tool`, `ProductVersion=1.9.0`, `OriginalFilename=SerialTool.exe`, `app.ico` + `PerMonitorV2` | **PASS** |
| 默认渲染后端 | `glow` | `glow` | **`glow`** | **PASS** |
| 冷启动至首帧耗时 | — | 153.28 ms | **153.25 ms** | **PASS** |
| 系统字体加载耗时 | 零内置字体二进制 | 15.20 ms | **11.12 ms**（启动 `Cascadia Mono` + `Microsoft YaHei UI`，进入终端视图按需加载 `SimSun`） | **PASS** |
| 空闲工作集内存 | `< 80 MiB`（目标） | 100.52 MiB | **83.09 MiB**（Private `88.75 MiB`，已通过惰性加载 `SimSun` 降低 **17.4 MiB**；余下由 18.8 MiB `msyh.ttc` + OpenGL 驱动常驻构成） | 接近目标（大幅改善） |
| 60,000 点 UART 波形帧率 | `>= 55 FPS` | 209.59 FPS | **208.05 FPS**（P95 `4.48 ms` / P99 `4.92 ms`） | **PASS** |
| 1 MiB/s 连续流 UI 帧率 | 流畅 | 241.67 FPS | **241.67 FPS**（1.2s 吞吐 4.75 MiB） | **PASS** |
| 2x 离屏 `tiny-skia` PNG 导出 | `< 300 ms` | 44.94 ms | **49.50 ms** | **PASS** |
| Win11 DWM & `WndProc` | 全通过 | 全通过 | `Rounded=true / Dark=true / Border=true / WndProc=true` | **PASS** |

---

## 4. 实机 Release 7 截图视觉 QA 记录

对打包后的 `dist/v1.9.0/SerialTool.exe` 运行隔离参数 `--config-dir <scratch>/cfg_shots --qa-m3-screenshots <scratch>/shots`，逐张高分辨率人工目视审查：

1. **首轮视觉发现与修复**：
   - `03_toolkit_bit_register.png` 中 `HEX / DEC / OCT / BIN` 四个输入框在 `egui::Grid` 内被压缩至 ~42px 导致数值截断。修复方案：将 `tk_bit_radices` 与工具 5 的 `tk_ts_grid` 改为固定标签宽度的 `ui.horizontal` 行布局（输入框宽度自适应 240–560px）。复检 `03_toolkit_bit_register.png` 完整展示 `1A2B3C4D`、`439041101`、`3212636115` 与完整 32 位分组二进制串。
2. **复检全部 7 张截图通过（零裁切、零重叠、零豆腐块、浮层 100% 不透明置顶）**：
   - `01_template_studio.png`：左 5 模板列表 + 右帧结构解剖图（彩色块 + 规范帧）+ 边界约定 + 可重排段链与内联子字段
   - `02_toolkit_checksum.png`：左 7 工具导航栏 + 16 种常用校验实时全表与复制/整帧按钮
   - `03_toolkit_bit_register.png`：四进制宽输入框 + 32 位字节分组可点击位图 + `[15:8]` 高亮位段与 C 表达式
   - `04_toolkit_hardware_rgb565.png`：`#007AFF` 原始 RGB888 vs RGB565 双色块实时预览 + 字节序与 C 宏
   - `05_update_flyout.png`：标题栏蓝点 + `v1.9.0 → v1.9.1` 卡片 + Release Notes + 3 更新源 + 3 开关
   - `06_support_logs_flyout.png`：4 类独立日志复选框（`.dmp` 默认未勾选）+ 自动脱敏开关 + 脱敏预览 + 离线 ZIP/直传按钮
   - `07_support_feedback_flyout.png`：5 分类胶囊 + 标题/描述/期望结果 + 环境信息开关 + 复制 Markdown / 提交反馈

---

## 5. 立即试跑完整 5 视图 Release 单文件（不触碰现有 `Config/`）

```powershell
# 运行已打包的 13.99 MiB 完整 5 视图单文件（隔离配置目录，安全试玩）
.\dist\v1.9.0\SerialTool.exe --config-dir "$env:TEMP\serialtool_v190_try"
```

---

## 6. 进入第 6.3 节（`1.9.0-preview.1` / `rc.1` 与升级演练）就绪度

- **已全部闭环**：M0（核心库 + 11 份配置双向兼容）、M1（6 传输后端 + 三层日志 + 更新/Worker 客户端 + CLI）、M2（调试/终端/图表 3 视图 + 52 项完整调色板 + 312 组合校验）、M3（模板工作室 + 7 面板工具箱 + Update/Support 交互浮层 + 受控崩溃测试 + `publish-rust.ps1` 13.99 MiB 单文件打包），604/604 自动化用例 0 警告全绿。
- **待 Section 6.3 人工/真机核验项（未伪造结果）**：
  1. 干净无 Rust / 无 .NET / 无 J-Link Windows x64 机器独立启动核验；
  2. 物理 J-Link 探针接入后 10 分钟连续 RTT 收发与停读取消；
  3. 微软拼音 / 微信 / 搜狗输入法真实人工键入实机验收；
  4. WPF v1.8.5 → Rust `1.9.0-preview.1` / `1.9.0-rc.1` 隔离目录完整原位升级与回滚演练（使用完整 11 份配置）。
