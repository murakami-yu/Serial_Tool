# Serial Tool v1.9.0 Rust 重构 — M0 用例映射清单与核心验证报告

> **分支**：`rust`（C# v1.8.5 `src/`、`tests/`、`SerialTool.slnx`、`scripts/publish.ps1` 保持原样零改动，并存对照）
> **基线规格书**：`Docs/Rust重构_v1.9.0详细设计规格书.md`（第 2、3、6.2 节）
> **完成状态**：Milestone M0 全部交付与验收门禁通过（0 错误、0 警告）

---

## 1. M0 验收门禁实测总览

| 验收项 | 门禁要求 | 实测结果 | 状态 |
|---|---|---|---|
| `src/SerialTool.Core/` 1:1 迁移 | 100% 迁移至 `crates/serialtool-core/`（零 OS/GUI/异步运行时依赖） | Checksum / Hex / TextDecode / RxFilter / RxTextSearch / Framing (10 模块) / Updating (4 模块) / Diagnostics (4 模块) / Toolkit (9 模块) / Config (11 份) 全部完成 | **PASS** |
| `cargo test --locked -p serialtool-core -p serialtool-platform` | ≥ 440 项全绿、0 警告 | **481 passed, 0 failed, 0 ignored**（0 警告） | **PASS** |
| `cargo test --workspace --locked` | 全工作区测试全绿、0 警告 | **490 passed, 0 failed, 0 ignored**（含 `serialtool-backends` 5 项、`serialtool-ui` 4 项） | **PASS** |
| `cargo build --workspace --locked` | Debug 零错误、零新增警告 | 0 errors, 0 warnings | **PASS** |
| `cargo build --workspace --release --locked` | Release 零错误、零新增警告 | 0 errors, 0 warnings | **PASS** |
| 11 份 `Config/*.json` 双向兼容测试 | 22 项双向测试 + 11 份脱敏黄金样例 | `config_compat_tests` **22/22** + `config_storage_tests` **3/3** 全绿；`fixtures/config_v185/` 11 份脱敏样例齐全 | **PASS** |
| C# 基线零侵入 | `src/`、`tests/`、`SerialTool.slnx`、`scripts/publish.ps1` 零改动 | `git status` 核验零变更 | **PASS** |

---

## 2. 全量 27 份 C# 测试文件（536 用例）→ Rust 追溯映射表

### 2.1 Category A：纯核心算法与协议库（15 文件 / 377 用例 — M0 100% 完成）

| # | C# 测试文件 (`tests/SerialTool.Core.Tests/`) | C# 用例数 | Rust 目标测试文件 | M0 实测通过 | 阶段 |
|---:|---|---:|---|---:|---|
| 1 | `ChecksumTests.cs` | 16 | `crates/serialtool-core/tests/pass_a_tests.rs` | 16 / 16 | M0 完成 |
| 2 | `HexTests.cs` | 36 | `crates/serialtool-core/tests/pass_a_tests.rs` | 36 / 36 | M0 完成 |
| 3 | `TextDecodeTests.cs` | 10 | `crates/serialtool-core/tests/pass_a_tests.rs` | 10 / 10 | M0 完成 |
| 4 | `RxFilterTests.cs` | 31 | `crates/serialtool-core/tests/pass_a_tests.rs` | 31 / 31 | M0 完成 |
| 5 | `RxTextSearchTests.cs` | 40 | `crates/serialtool-core/tests/pass_a_tests.rs` | 40 / 40 | M0 完成 |
| 6 | `FrameParserTests.cs` | 29 | `crates/serialtool-core/tests/pass_b_tests.rs` | 29 / 29 | M0 完成 |
| 7 | `FrameTesterAndExtensionsTests.cs` | 13 | `crates/serialtool-core/tests/pass_b_tests.rs` | 13 / 13 | M0 完成 |
| 8 | `RxTimeoutAssemblerTests.cs` | 6 | `crates/serialtool-core/tests/pass_b_tests.rs` | 6 / 6 | M0 完成 |
| 9 | `TerminalFrameBreakTrackerTests.cs` | 9 | `crates/serialtool-core/tests/pass_b_tests.rs` | 9 / 9 | M0 完成 |
| 10 | `UartWaveDecoderTests.cs` | 20 | `crates/serialtool-core/tests/pass_b_tests.rs` | 20 / 20 | M0 完成 |
| 11 | `FieldPlotTests.cs` | 17 | `crates/serialtool-core/tests/pass_b_tests.rs` | 17 / 17 | M0 完成 |
| 12 | `ChartExportTests.cs` | 8 | `crates/serialtool-core/tests/pass_b_tests.rs` | 8 / 8 | M0 完成 |
| 13 | `AutoReplyTests.cs` | 9 | `crates/serialtool-core/tests/pass_b_tests.rs` | 9 / 9 | M0 完成 |
| 14 | `UpdatingTests.cs` | 46 | `crates/serialtool-core/tests/pass_c_tests.rs` | 46 / 46 | M0 完成 |
| 15 | `Toolkit/CoreToolkitMathTests.cs` | 56 | `crates/serialtool-core/tests/pass_d_tests.rs` | 56 / 56 | M0 完成 |
| 16 | `Toolkit/CoreToolkitProtocolHwTests.cs` | 31 | `crates/serialtool-core/tests/pass_d_tests.rs` | 31 / 31 | M0 完成 |
| | **Category A 合计** | **377** | `pass_a` (133) + `pass_b` (111) + `pass_c` (46) + `pass_d` (87) | **377 / 377** | **100%** |

> 说明：上表按 16 份 `.cs` 文件逐一展开（`CoreToolkitMathTests` 与 `CoreToolkitProtocolHwTests` 分列），与规格书所统计的 377 项完全一致。

### 2.2 Category B / C：核心性能回归、诊断脱敏与后端/UI 专项测试（11 文件 / 159 用例）

| # | C# 测试文件 | C# 用例数 | Rust 映射位置 | M0 实测通过 | 归属阶段与说明 |
|---:|---|---:|---|---:|---|
| 17 | `DiagnosticSupportTests.cs` | 64 | `crates/serialtool-core/tests/pass_c_tests.rs`（纯逻辑 56 项）；剩余 8 项为 `AppLog`/`CrashLogger`/HTTP 直传（M1） | **56 / 56** | M0 已完成 56 项纯逻辑（9 阶段 `PrivacyRedactor` 含 28 UTF-16 码元回溯、`DiagnosticReportBuilder`、`DiagnosticEndpointValidator`、脱敏幂等性）；剩余 8 项随 M1 `AppLog`/`CrashLogger`/Worker 客户端交付 |
| 18 | `CorePerfRegressionTests.cs` | 17 | `crates/serialtool-core/tests/perf_regression_tests.rs`（纯核心 16 项）；剩余 1 项为 `TelnetBackend` 零拷贝写（M1） | **16 / 16** | M0 已完成全部 16 项纯核心性能回归；第 17 项随 M1 `TelnetBackend` 交付 |
| 19 | `KnownHostsTests.cs` | 6 | `crates/serialtool-core/src/config/known_hosts.rs` + `config_compat_tests.rs` + `config_storage_tests.rs` | 已覆盖核心 TOFU 与防覆盖语义 | M1 补齐与 `russh` 主机密钥回调集成测试 |
| 20 | `BackendLifecycleTests.cs` | 13 | `crates/serialtool-backends`（M1） | 待 M1 | 覆盖 TCP/SSH/Telnet/Serial 生命周期与状态机 |
| 21 | `SerialBackendTests.cs` | 4 | `crates/serialtool-backends`（M1） | 待 M1 | 串口实时参数重配、回滚与热插拔 |
| 22 | `TelnetNegotiatorTests.cs` | 10 | `crates/serialtool-backends`（M1） | 待 M1 | RFC 854 IAC 状态机与选项协商 |
| 23 | `AppearanceFullCustomizationTests.cs` | 6 | `crates/serialtool-ui`（M2） | 待 M2 | 6 套预设与 52 项配色实时级联与派生令牌 |
| 24 | `BaudComboBoxAndLiveReconfigTests.cs` | 7 | `crates/serialtool-ui`（M2） | 待 M2 | 波特率下拉输入校验、防抖与失败回滚 |
| 25 | `PerformanceAndHangRegressionTests.cs` | 9 | `crates/serialtool-backends` / `serialtool-ui`（M1–M2） | 待 M1–M2 | 高频流背压与防卡死回归 |
| 26 | `PopupToggleGuardTests.cs` | 12 | `crates/serialtool-ui`（M2–M3） | 待 M2–M3 | 顶部弹层防重入/点击外部关闭守卫 |
| 27 | `RxFilterFindAndHighlightRegressionTests.cs` | 11 | `crates/serialtool-ui`（M2） | 待 M2 | 接收区筛选、查找定位与高亮渲染联动 |
| | **原 C# 27 文件总计** | **536** | — | **449 / 536**（M0 范围 100% 完成） | M1–M3 补齐后端与 UI 集成用例 |

### 2.3 M0 新增 Rust 专属测试汇总

| 测试模块 | 用例数 | 通过 | 说明 |
|---|---:|---:|---|
| `serialtool-core` 单元测试 (`src/lib.rs`) | 4 | 4 | 4 档 AT 行尾索引（0..3）、HEX 原样发送、PE64/AMD64 校验 |
| `serialtool-core/tests/config_compat_tests.rs` | 22 | 22 | 全部 11 份 `Config/*.json` 双向兼容测试（每份 2 项） |
| `serialtool-platform` 单元测试 (`src/lib.rs`) | 3 | 3 | COM/VID/PID 枚举解析、升级事务配置快照守卫、严格 `.old` 清理隔离 |
| `serialtool-platform/tests/config_storage_tests.rs` | 3 | 3 | 原子无 BOM 写盘、`.corrupt.<ts>.bak` 备份、`known_hosts.json` 损坏不覆盖、只读目录回落种子继承 |
| `serialtool-backends` 单元测试（Spike 延续） | 5 | 5 | 后台会话隔离、超时分帧、自动应答、日志完整性、代数切换 |
| `serialtool-ui` 单元测试（Spike 延续） | 4 | 4 | 52 项调色令牌映射、60K 点波形导出与 PNG 渲染 |
| **当前 Rust 工作区总实测用例数** | **490** | **490** | 其中 `serialtool-core` + `serialtool-platform` = **481 项**（门禁 ≥ 440） |

---

## 3. 11 份 `Config/*.json` 双向兼容与脱敏样例核验

黄金样例目录：`fixtures/config_v185/`（含 `README.md` 脱敏与重生成说明）。

| # | 配置文件 | 命名风格 | 黄金样例来源 | M0 双向兼容用例 | 覆盖边界 |
|---:|---|---|---|---|---|
| 1 | `ui_settings.json` | `PascalCase` | `dist/v1.8.5/Config/` | `cfg01`, `cfg02` | 全 52 项颜色令牌、`#AARRGGBB` 透明通道、`TxColor`/`RxColor`/`ToolsBg` 旧别名、越界端口/波特率、显式 `null`、未知字段保真 |
| 2 | `frame_templates.json` | `camelCase` | `dist/v1.8.5/Config/` | `cfg03`, `cfg04` | 唯一 `camelCase` 校验、v1 迁移、**2 有效 + 1 损坏项隔离保留 2 有效模板**、空数组回退 5 预设 |
| 3 | `send_frames.json` | `PascalCase` | `dist/v1.8.5/Config/` | `cfg05`, `cfg06` | 显式 `null`、负 `PeriodMs` 归正为 1000、空数组回退 8 空 HEX 帧、未知字段保真 |
| 4 | `field_plots.json` | `PascalCase` 写 / 兼容 `camelCase` 读 | `dist/v1.8.5/Config/` | `cfg07`, `cfg08` | `camelCase` 别名读取、`PascalCase` 落盘、`IsFloat=true` 强制 `Width=4, Signed=false`、空名/坏色回退调色板 |
| 5 | `auto_reply.json` | `PascalCase` 写 / 兼容 `camelCase` 读 | `dist/v1.8.5/Config/` | `cfg09`, `cfg10` | `camelCase` 别名读取、`PascalCase` 落盘、负 `DelayMs` 归零、显式 `null` |
| 6 | `known_hosts.json` | `PascalCase` | 按 `KnownHostsStore.cs` 脱敏补齐 | `cfg11`, `cfg12` + `config_storage_tests` | TOFU `Trusted`/`New`/`Changed`、空主机/越界端口过滤、**损坏文件绝不自动覆盖原盘文件** |
| 7 | `terminal_sessions.json` | `PascalCase` | 按 `SavedSessions.cs` 脱敏补齐 | `cfg13`, `cfg14` | `ssh`/`telnet`/`rtt` 三类会话、空名/空主机过滤、注入 `Password`/`Passphrase` 强制剥离、未知非敏感字段保留 |
| 8 | `rtt_last.json` | `PascalCase` | 按 `RttLastUsed.cs` 脱敏补齐 | `cfg15`, `cfg16` | 旧版缺省 `Sn` 回退空串、越界 `SpeedKhz`/`Iface`/`Channel` 归一化 |
| 9 | `tools_settings.json` | `PascalCase` | 按 `ToolsSettings.cs` 脱敏补齐 | `cfg17`, `cfg18` | 全部 34 字段精确大小写（`AdcR1KOhm`/`AdcR2KOhm`）、CRC 位宽/十六进制令牌清洗、越界夹紧、零草稿落盘 |
| 10 | `update_settings.json` | `PascalCase` | `dist/v1.8.5/Config/` | `cfg19`, `cfg20` | 全部 12 字段、`MirrorETag`/`StableETag`/`PreviewETag` 精确大小写、未知 `SourceMode` 回落 `Auto`、256 KiB 缓存截断 |
| 11 | `feedback_settings.json` | `PascalCase` | 按 `FeedbackSettings.cs` 脱敏补齐 | `cfg21`, `cfg22` | 全部 4 字段、`PreferRedactPrivacy` 缺省/`null` 回落 `true`、空白地址/密钥归一化为 `null` |

---

## 4. 独立核心吞吐基准实测（`--release`）

复现命令：`cargo run --release --locked -p serialtool-cli -- core-bench --repeats 3`（1 次预热 + 3 次正式测量取中位数）。

| 核心模块 | 测试负载 | 实测中位数吞吐 | 3 次运行读数 |
|---|---|---:|---|
| `FrameParser`（AA55 传感器遥测帧 + CRC16-CCITT） | 100,000 帧（1.05 MiB），4 KiB 分块流式喂入 | **51.71 MiB/s**（**4,928,803 帧/秒**） | 46.11 / 51.71 / 59.95 MiB/s |
| `TextDecode`（`StreamTextDecoder` Auto/UTF-8） | 4 MiB 中英混合日志流，2 KiB 分块跨包解码 | **346.78 MiB/s** | 342.83 / 346.78 / 371.78 MiB/s |
| `TextDecode`（GBK 批量解码） | 4 MiB GBK 汉字日志流 | **327.21 MiB/s** | 322.49 / 327.21 / 342.04 MiB/s |
| `Hex::encode_to_ascii_bytes`（零分配查表） | 8 MiB 二进制，4 KiB 分块编码 | **1,747.72 MiB/s** | — |
| `Hex::try_parse_into`（零分配解析） | 8 MiB 空格分隔 HEX 还原 | **212.73 MiB/s** | — |
| `RxTextSearch`（字面量查找） | 10,000 行（616.00 KiB）带时间戳与 `│` 分隔日志 | **210.23 MiB/s** | — |
| `RxTextSearch`（智能 HEX 字节跨 `│` 查找） | 10,000 行（616.00 KiB）HEX 段字节定位 | **198.71 MiB/s** | — |

---

## 5. 下一阶段（M1）就绪度确认

M0 核心计算层、协议解析/测试/绘图/自动应答/更新/隐私脱敏/9 项嵌入式工具箱及全部 11 份 `Config/*.json` 存储契约已 100% 就位并全绿锁定，可直接切入 **Milestone M1**：
- 传输后端：`TcpBackend`、`SshBackend`（`russh` + `keyboard-interactive` + TOFU 已知主机回调）、`TelnetBackend`（RFC 854 协商状态机）、`JLinkRttBackend`（`libloading` + `OnceLock` 永不卸载 + 264B `#[repr(C)]`）、`ConPtyBackend`；
- 诊断与日志设施：`SessionLogger`、`AppLog`、`CrashLogger` 看门狗、Cloudflare Worker 直传客户端及补齐 `DiagnosticSupportTests` 剩余 8 项与 `BackendLifecycleTests` / `SerialBackendTests` / `TelnetNegotiatorTests`。
