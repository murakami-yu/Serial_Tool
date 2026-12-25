# Serial Tool v1.9.0 Rust 重构 — M1 后端、平台与生态契约验证记录

> **分支**：`rust`（C# v1.8.5 `src/`、`tests/`、`SerialTool.slnx`、`scripts/publish.ps1` 保持零改动并存）
> **基线规格书**：`Docs/Rust重构_v1.9.0详细设计规格书.md`（第 3.3、3.4、4.1–4.6、6.2 节）
> **完成状态**：Milestone M1 全部软件交付、自动化测试与本机可测硬件项均已通过（0 错误、0 警告）

---

## 1. M1 编译与自动化测试门禁总览

| 门禁命令 | 结果 | 统计 |
|---|---|---|
| `cargo test --workspace --locked` | **PASS**（0 警告） | **540 passed, 0 failed, 0 ignored** |
| `cargo build --workspace --locked` | **PASS**（0 错误、0 警告） | 全 6 个 workspace 成员 |
| `cargo build --workspace --release --locked` | **PASS**（0 错误、0 警告） | 全 6 个 workspace 成员 |

### 分 Crate 测试构成（540 项）

| Crate / 测试集 | 实测通过 | 覆盖范围 |
|---|---:|---|
| `serialtool-core`（M0 全量） | 475 | Category A 377 + Diagnostics 纯逻辑 56 + CorePerfRegression 纯核心 16 + 11 配置双向兼容 22 + 单元测试 4 |
| `serialtool-backends` 单元测试 | 5 | 串口校验/停止位规则、后台会话超时分帧、自动应答、日志完整性、代数隔离 |
| `serialtool-backends/tests/category_c_tests.rs`（**M1 新增**） | **40** | `TelnetNegotiatorTests` 10 + `KnownHostsTests` 6 + `SerialBackendTests` 4 + `BackendLifecycleTests` 13 + `CorePerfRegressionTests` #17 (1) + 回环 SSH (`russh::server`) 3 + Mock `RttEngine` 单槽/读写 1 + 跨口延迟自动应答隔离回归 1 + `TerminalSessionLogger` 滚动回放+编码切换 1 |
| `serialtool-platform` 单元测试 & `config_storage_tests` | 6 | 串口枚举、升级守卫、`.old` 严格隔离、原子无 BOM 写盘、损坏备份、`known_hosts` 不覆盖、只读回落种子继承 |
| `serialtool-platform/tests/m1_platform_tests.rs`（**M1 新增**） | **10** | `AppLog` 按天滚动与刷盘 1 + `CrashLogger` 报告/5 份 `.dmp` 轮转/UI 挂起看门狗与恢复追记 2 + `DiagnosticSupportService` 未读崩溃/离线脱敏 `.zip`/回环 Worker (`/health`/`/feedback`/`/logs` + 宿主作用域 `X-SerialTool-App-Key` 隔离) 2 + 双源自更新回环 (`Auto` 镜像 503 回退 GitHub、ETag 304 空缓存自动重试、GitHub 429→302 降级禁自动替换、30m 冷却) 4 + 首帧前失败自动回滚保护配置与旧 exe 回归 1 |
| `serialtool-ui` 单元测试 | 4 | 52 项调色映射、60K 点波形与 `tiny-skia` PNG 导出 |
| **工作区总计** | **540** | **540 passed, 0 failed** |

---

## 2. Category C 50 项测试与 M1 专项回归追溯表

| 原 C# 测试集 | C# 用例数 | Rust 位置 | 实测通过 | 状态 |
|---|---:|---|---:|---|
| `TelnetNegotiatorTests.cs` | 10 | `crates/serialtool-backends/tests/category_c_tests.rs` (`telnet_01..10`) | 10 / 10 | **PASS** |
| `KnownHostsTests.cs` | 6 | `crates/serialtool-backends/tests/category_c_tests.rs` (`known_hosts_01..06`) | 6 / 6 | **PASS** |
| `SerialBackendTests.cs` | 4 | `crates/serialtool-backends/tests/category_c_tests.rs` (`serial_01..04`) | 4 / 4 | **PASS** |
| `BackendLifecycleTests.cs` | 13 | `crates/serialtool-backends/tests/category_c_tests.rs` (`lifecycle_01..13`) | 13 / 13 | **PASS** |
| `CorePerfRegressionTests.cs` | 17 | M0 `perf_regression_tests.rs` (16) + M1 `category_c_tests.rs` (`perf_17`, 1) | 17 / 17 | **PASS** |
| **Category C 合计** | **50** | — | **50 / 50** | **100%** |
| 必补回归 #1：首帧前失败恢复 | 新增 | `m1_platform_tests.rs::m1_regression_pre_first_frame_failure_restores_old_exe_and_config_snapshot` | 1 / 1 | **PASS** |
| 必补回归 #2：跨口延迟自动应答隔离 | 新增 | `category_c_tests.rs::regression_cross_port_delayed_auto_reply_never_leaks_from_port_a_to_port_b` | 1 / 1 | **PASS** |
| 回环 SSH (`russh::server`) 全链路 | 新增 | TOFU `New`/`Trusted`/`Changed`/`Reject`/过期代次拒绝、密码 + PAM `keyboard-interactive` 自动回落、PuTTY `.ppk` 中文引导、PTY 回显与 `window_change` | 3 / 3 | **PASS** |
| 回环双源更新 & Worker 直传 | 新增 | 官方镜像/GitHub `Auto` 回退、304 空缓存重试、429→302 降级禁自动替换、`/api/v1/{health,feedback,logs}` + 宿主隔离 `X-SerialTool-App-Key` | 6 / 6 | **PASS** |

---

## 3. 本机实测硬件与无头 CLI 验证结果

执行二进制：`.\target\release\serialtool-cli.exe`

### 3.1 串口枚举与真实物理串口 `COM4 (CH340)` 实测

- **`serialtool-cli scan`**：
  - 枚举耗时：**2.36 ms**，识别 `COM4 · USB-SERIAL CH340`（`VID=0x1A86`, `PID=0x7523`）。
  - 4 档 AT 行尾索引（`0=无, 1=LF, 2=CR, 3=CRLF`）与 HEX 原样发送核验一致。
- **`serialtool-cli serial-bench --port COM4 --stream-seconds 2`**：
  - 成功打开 `COM4 @ 115200 8-N-1`（Win32 DCB 回读一致）。
  - 实机驱动切换并通过 DCB 回读验证：`9600`、`74880`（ESP8266 自定义波特率）、`921600`、`2000000`、`3000000` (3 Mbps)、`8-E-1`、`8-O-1`、`8-M-1`（Mark）、`8-S-1`（Space）、`8-N-2`、`5-N-1.5`（5 数据位 + 1.5 停止位）全部 **[OK]**。
  - 非法组合 `8-N-1.5` 前置拦截，配置保持未破坏（`config_preserved=true`）。
  - 超过 CH340 驱动上限的 `12000000` 触发 `SetCommState` 拒绝（`0x8007001F`）并自动回滚旧 DCB（`config_preserved=true`）。
  - RTS/DTR 切换与 CTS/DSR 读取正常；实机发送 `AT\r\n`（4B）+ `HEX 41 54`（2B）均 `WriteCompleted`，物理回环收到 **6 字节** `41 54 0D 0A 41 54`（`"AT\r\nAT"`），零写失败。
  - 2 秒 1 MiB/s 后台会话流测试：`2048/2048` 帧组装、`2048/2048` 日志行落盘（`6.03 MiB`）、`display_dropped=0`、`write_failures=0`、`peak_ws=10.57 MiB`、`end_ws=7.38 MiB`。

### 3.2 ConPTY 50 次真机压测

- **`serialtool-cli conpty-stress --iterations 50`**：
  - 结果：**`iterations=50, echoed_ok=50, natural_exits=50, teardown_timeouts=0, elapsed=4.36s`**。
  - 默认工作目录 `USERPROFILE` 与 `dispose_for_exit_blocking()` 快速退出已在 `lifecycle_13` 中通过验证。

### 3.3 J-Link RTT 探针扫描与无探针不挂死验证

- **`serialtool-cli rtt-check`**：
  - 4 级 DLL 发现链耗时 **0.16 ms**；本机未安装 64 位 `JLink_x64.dll` 且未连接物理 J-Link 探针。
  - 前置防挂死守卫在 **0.07 ms** 内返回明确中文安装/排查指引，无原生阻塞或弹窗挂死。
  - `JLinkEmuConnectInfo` 264 字节布局在编译期通过 `const _: () = assert!(size_of == 264)` 强制锁定；单连接槽与有界写队列已通过 `MockRttEngine` 验证。

### 3.4 11 份黄金配置核验

- **`serialtool-cli golden-diff`**：全部 11 份 `fixtures/config_v185/*.json` 加载归一化通过，0 未建模字段。

---

## 4. 待实机硬件复核项（本机当前无对应硬件，如实标注）

| 待实机项 | 状态 | 说明 |
|---|---|---|
| SEGGER J-Link 真机探针 + `JLink_x64.dll` RTT 读写/复位 | **待实机** | 本机未装 `JLink_x64.dll` / 未插 J-Link；连接探针后可执行 `serialtool-cli rtt-check --device <MCU>` 验证 |
| FT232 / CP2102 / STM32 VCOM 多芯片串口热插拔矩阵 | **待实机** | 本机当前仅接入 `COM4 (CH340)` 并已完成全项实测 |
| 真实公网 OpenSSH 服务器与官方镜像/Worker 端到端冒烟 | **留待发布前** | M1 严格使用本地回环 mock 服务验证，未向生产接口发送测试数据 |

---

## 5. 下一阶段（M2）就绪度确认

6 套传输后端、无头会话管理器、三层日志（`SessionLogger` + `TerminalSessionLogger` + `AppLog` + `CrashLogger`）、双源更新服务与 Cloudflare Worker 直传客户端均已全绿锁定，可直接启动 **Milestone M2**（1:1 复刻 v1.8.5 五视图桌面 UI、TCP/SSH/日志面板接入、直观逻辑分析仪波形 + 字段曲线 + 52 项全量调色盘）。
