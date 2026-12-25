# Serial Tool v1.9.0 Rust 重构 — Section 6.3 预览、候选版本与升级演练验收报告

- **执行日期**：2026-12-25
- **分支 / 基线提交**：`rust`（基线 `971ce9a`，本轮演练修复 7 个真实缺陷并补齐回归测试后重新封装候选包）
- **演练隔离范围**：全部演练均在独立临时目录 `dist/rehearsal/<run-id>/` 与本地 `127.0.0.1` 回环服务执行；未改动线上 `Config/`、历史 `src/` / `tests/`、`dist/v1.9.0/SerialTool.exe`，未执行任何 GitHub Releases / VPS 上传或 `git push` / 合并 `main`。
- **总体结论**：**GO（本机与升级闭环全部通过，具备进入 Section 6.4 正式切换准备条件；2 项外部环境检查列为外部待补项）**

---

## 一、候选版本产物清单

通过 `.\scripts\publish-rust.ps1 -ReleaseLabel ...` 独立构建，预发布标签已端到端传播至 `SERIALTOOL_RELEASE_LABEL`、窗口标题栏、`UpdateFlyout` 版本显示、`AppSemVer` 比较及 PE `VERSIONINFO.ProductVersion`：

| 候选标签 | 产物路径 | 字节数 / 体积 | PE `FileVersion` | PE `ProductVersion` | SHA-256（小写 64 hex） |
| --- | --- | --- | --- | --- | --- |
| `1.9.0-preview.1` | `dist/v1.9.0-preview.1/SerialTool.exe` | `14,999,552 B`（14.30 MiB） | `1.9.0` | `1.9.0-preview.1` | `bdb832f809f86d551aa48038bf177d926c77007127ede062b057a0045b41fba4` |
| `1.9.0-rc.1` | `dist/v1.9.0-rc.1/SerialTool.exe` | `14,999,552 B`（14.30 MiB） | `1.9.0` | `1.9.0-rc.1` | `60b07f6e53dfdf126208725d479a8db411bf2900e8bba5cfe18574941362ea3a` |
| `1.8.5`（WPF 基线） | `dist/v1.8.5/SerialTool.exe` | `89,999,799 B`（85.83 MiB） | `1.8.5.0` | `1.8.5` | `edfbe3c210299884d10b037b595ed8f21a15e6b1a4b3eafda59e7a7e01111cc4` |

> 体积对比：Rust 候选单文件 `14.30 MiB` vs WPF v1.8.5 单文件 `85.83 MiB`（减少 **83.3%**）。

---

## 二、Section 6.3 全场景演练结果矩阵（Scenarios A–E）

| 场景 | 演练项 | 实测结果 | 关键实测证据 |
| --- | --- | --- | --- |
| **A1** | `WPF v1.8.5 → Rust 1.9.0-preview.1`（默认文件名 `SerialTool.exe` + `.lnk` + 全部 11 份脱敏配置） | **PASS** | 真实 `dist/v1.8.5/SerialTool.exe` 挂载 `--test-mirror-url` / `--test-update-api` 存活（`alive=True`）；原位切换至 `1.9.0-preview.1` 后 `exit=0`，`pending_upgrade.json` 写入 `stage=confirmed`、`from=1.8.5`、`to=1.9.0-preview.1`；配置加载前生成 11 份私有快照（`snapJsons=11`），加载后 11 份配置完整、0 损坏备份（`corrupt=0`）、52 项精细调色字段 + 2 项扩展色值全量无损（`colors=54->54`），首帧确认后旧 `.old` 清理完成（`oldCleaned=True`），`.lnk` 快捷方式目标保持不变（`lnkTargetMatch=True`）。 |
| **A2** | `WPF v1.8.5 → Rust 1.9.0-rc.1`（中文自定义文件名 `串口工具测试.exe` + `串口工具测试.lnk`） | **PASS** | 原位切换 `exit=0`，`stage=confirmed`、`from=1.8.5`、`to=1.9.0-rc.1`；11 份配置与 54 项颜色值完整无损；精确清理自身 `.old` 且保留同目录 `OtherApp.exe` / `OtherApp.exe.old`（`siblingOk=True`）；中文 `.lnk` 目标未破坏（`lnkTargetMatch=True`）。 |
| **B1** | 真实端到端 `Rust 1.9.0-preview.1 → 1.9.0-rc.1`（单文件临时辅助进程 `--update-helper`） | **PASS** | 重建并升级推广后的最终候选包实机演练：`exit=0`、`status=confirmed`、`confirmed=True`、`rolledBack=False`、替换后目标二进制 SHA-256 与 `dist/v1.9.0-rc.1/SerialTool.exe` 100% 匹配（`hashMatch=True`）、`updatedFrom=1.9.0-preview.1`、`targetVersion=1.9.0-rc.1`、`stage=confirmed`、无残留 `.old` 且不误删同目录其他文件。 |
| **B2** | SemVer 排序、预览版开关、`SkippedVersion`、ETag + 304（有效缓存与空缓存重试）、Mirror vs GitHub 同版本优先级、缺 SHA-256 / 403→302 降级拒绝自动替换 | **PASS** | 自动化本地回环集成测试 `m3_tests::section63_candidate_chain_preview_to_rc_to_stable_full_matrix` 全项通过：`1.9.0-preview.1 < 1.9.0-rc.1 < 1.9.0`；同版本 `1.9.0-rc.1` 时 `OfficialMirror` 优先于 GitHub；关闭预览版跳过 `rc.1` 仅命中 `1.9.0`；`SkippedVersion` 自动检查跳过、手动检查覆盖；`304` 空缓存自动剥离 `If-None-Match` 重试成功（命中 2 次）、有效缓存直接复用（仅 1 次请求）；GitHub `403 → 302` 降级标记 `downgraded_no_auto_replace=true` 且无 SHA-256 时 `download_and_verify` 明确拒绝对自动下载/替换放行。 |
| **C1** | 故障注入：WPF → Rust 首帧前失败（`--simulate-pre-first-frame-fail`） | **PASS** | `exit=42`，事务停留在 `stage=pendingFirstFrame`，配置写锁生效，旧 `.old` 与私有配置快照 100% 保留（`oldPreserved=True, snapPreserved=True`）；手工将 `.old` 移回后 SHA-256 与原 WPF v1.8.5 完全一致（`manualRestoreMatchesWpf=True`），同目录无关文件零触碰。 |
| **C2** | 故障注入：Rust `1.9.0-preview.1 → 1.9.0-rc.1` 首帧前崩溃自动回滚 | **PASS** | 单文件临时辅助进程检测到子进程首帧确认前早退，自动回滚旧版 `.exe` 并从私有快照恢复全部 11 份配置：`exit=2`、`status=rolled_back`、`rolledBack=True`、`oldRestored=True`、`cfgRestored=True`、`hashMatchesPrev=True`、`cfgJsons=11`、`siblingOk=True`。 |
| **C3** | 故障注入：替换中断（模拟异常中断 + 受损 `ui_settings.json`）后正常启动幂等自愈 | **PASS** | 再次启动时 `recover_interrupted_upgrade` 自动检测到未确认事务，从私有快照幂等还原 54 项颜色配置并写入 `stage=rolledBack`，应用正常启动退出 `exit=0`，同目录无关文件零触碰（`siblingOk=True`）。 |
| **C4** | 故障注入：篡改 SHA-256 / 写入失败保护 | **PASS** | `section63_readonly_fallback_and_write_failure_preserve_existing_files` 验证校验失败或写入受阻时拒绝落盘并清理 `.part`，原二进制与配置 100% 完好。 |
| **C5** | 同目录无关文件隔离（`OtherApp.exe` / `OtherApp.exe.old`） | **PASS** | 全部 Rust 演练（A2、B1、C1、C2、C3）与单元测试 `strict_cleanup_refuses_unrelated_old_files_in_same_directory` 均严格保留 `OtherApp.exe` 与 `OtherApp.exe.old`。（实测备注：A1 中先启动旧版 WPF v1.8.5 时，旧版 WPF 启动逻辑会清扫同目录 `*.old`；Rust 侧已彻底根除该行为，仅按精确事务路径清理自身备份。） |
| **D1** | 活动设备 / 定时发送 / 会话日志更新中断提示与取消/确认流程 | **PASS** | `section63_active_session_summary_and_all_11_fixtures_52_color_migration` 验证 `ActiveSessionSummary` 准确统计主连接、会话日志、定时发送任务（`tx_cyclic` + 多帧定时行）及终端/终端日志数量；取消时保持活动会话不受干扰，确认时先停定时器、落盘配置并刷盘关闭日志、断开连接再触发替换重启。 |
| **D2** | Windows ACL 只读安装目录回退（仿 `Program Files` `(OI)(CI)(RX)` 权限） | **PASS** | 实机通过 `icacls /inheritance:r /grant:r "<user>:(OI)(CI)(RX)"` 施加真实 NTFS 只读权限：目录写入被系统拦截（`aclWriteBlocked=True`），`1.9.0-rc.1` 正常启动退出 `exit=0` 且只读目录零改动（`filesUnchanged=True, exeIntact=True`）；`is_in_place_update_allowed` + `save_verified_fallback_update` 将校验通过的安装包保存至隔离 `Updates/SerialTool_v<tag>.exe`，绝不修改只读安装目录。 |
| **E1** | 真机 `COM4 (USB-SERIAL CH340)` 串口通信复检 | **PASS** | 实机打开 `COM4`，7 字节十六进制帧（`AA 55 01 81 00 02 7D`）发送成功（`txBytes=7`），在线热切波特率 `9600` / `115200` 均成功（`reconfig9600=True, reconfig115200=True`），实时读取控制线状态（`CTS=False, DSR=False`）正常。 |
| **E2** | 共存门禁（Debug + Release + 全量单元测试） | **PASS** | `cargo build --workspace --locked`、`cargo build --workspace --release --locked`、`cargo test --workspace --locked -- --test-threads=4` 全部通过：**635 passed / 0 failed / 0 ignored**，**0 errors / 0 warnings**。 |

---

## 三、演练过程中发现并修复的真实缺陷（共 7 项）

本轮 Section 6.3 演练切实暴露并修复了以下 7 个在线升级与容错链路缺陷（均已补充单元测试 / 集成回归测试并重新封装候选二进制）：

1. **单文件更新辅助进程 CLI 参数名不匹配**（`crates/serialtool-platform/src/self_update.rs`）：`spawn_single_file_update_helper` 原先传入 `--helper-mode`，而 `parse_startup_args` 解析 `--update-helper`，导致应用内 Rust → Rust 自更新无法进入辅助进程分支；已抽出 `build_update_helper_args` 统一使用 `--update-helper` 并新增往返单测。
2. **辅助进程 `--updated-from` 丢失预发布标签**（`crates/serialtool-platform/src/self_update.rs`、`crates/serialtool-app/src/app.rs`）：原实现硬编码 `CARGO_PKG_VERSION`（`1.9.0`），升级日志与事务记录会丢失 `1.9.0-preview.1` 标签；已新增 `--helper-from-version` 并由 `app.rs` 传入 `env!("SERIALTOOL_RELEASE_LABEL")`。
3. **只读安装目录缺少原位替换拦截与隔离回退**（`crates/serialtool-platform/src/self_update.rs`、`crates/serialtool-app/src/app.rs`）：新增 `is_in_place_update_allowed` 探测安装目录可写性及 `save_verified_fallback_update`，只读目录不再强行原位替换，而是校验后保存至隔离 `Updates/SerialTool_v<tag>.exe` 并给出明确提示。
4. **重启更新中断摘要遗漏定时发送任务**（`crates/serialtool-app/src/update_flyout.rs`、`crates/serialtool-app/src/app.rs`）：`ActiveSessionSummary` 新增 `active_cyclic_timers`（统计主发送区定时发送与多帧发送定时行），确认更新时先停止全部定时发送并刷盘日志/配置后再断开替换。
5. **启动阶段缺少替换中断后的幂等自动自愈**（`crates/serialtool-platform/src/self_update.rs`、`crates/serialtool-app/src/main.rs`）：新增 `recover_interrupted_upgrade` 并在 `main.rs` 正常启动早期执行，检测残留未确认 `pending_upgrade.json` 后幂等恢复私有配置快照与旧版文件，且严格不触碰同目录无关文件。
6. **`Auto` 模式开启预览版时未合并官方镜像候选**（`crates/serialtool-platform/src/update_service.rs`）：原实现在 `Auto + include_prerelease=true` 时跳过官方镜像直接查 GitHub，导致同版本时无法对齐 WPF v1.8.5 的「官方镜像优先」规则；现已对齐 WPF v1.8.5，将官方镜像候选排在 GitHub 预览候选之前合并选择。
7. **本地回环 `--test-update-api` 模式下 GitHub 解析器拒绝 `127.0.0.1` 下载地址**（`crates/serialtool-core/src/updating/github.rs`、`crates/serialtool-platform/src/update_service.rs`）：对齐 WPF v1.8.5 的 `ParseLoopbackCandidates`，新增 `*_with_loopback` 解析入口（生产默认 `allow_loopback = false` 仍严格限制 HTTPS GitHub 官方域名），保障回环自更新演练端到端打通。

---

## 四、硬件与外部环境矩阵（如实标注本机已测 vs 外部待补）

| 检查项 | 当前环境状态 | 结果 / 说明 |
| --- | --- | --- |
| Windows 11 x64 本机（已安装常规桌面运行库） | 已实测 | **PASS**（候选构建、635 项测试、WPF→Rust、Rust→Rust、故障注入、NTFS 只读 ACL 全通） |
| 真实 USB 串口芯片（`COM4 USB-SERIAL CH340`） | 已实测 | **PASS**（打开、HEX 发送、在线切波特率、控制线读取均正常） |
| 干净 Windows 10 / 11 x64 虚拟机（无 Rust / .NET / J-Link 环境） | **外部待补** | 本机无独立干净 VM；需在无开发运行库的干净 Win10/Win11 x64 环境验证单文件零依赖冷启动与图形渲染 |
| 实体 J-Link RTT 探针实机采集 | **外部待补** | 本机未连接实体 J-Link 硬件（仅验证未安装驱动时的降级提示与非阻塞行为） |
| 真实 GitHub `--prerelease` 公开页展示检查 | **外部待补** | 遵守本轮隔离约束未向远端推送任何 Release / VPS 产物，将在 Section 6.4 经负责人批准后执行 |

---

## 五、Section 6.4 正式切换与发布准入结论

- **本机工程与升级演练结论**：**GO**。
  - `1.9.0-preview.1` 与 `1.9.0-rc.1` 候选产物已隔离就绪于 `dist/v1.9.0-preview.1/SerialTool.exe` 与 `dist/v1.9.0-rc.1/SerialTool.exe`；
  - 635/635 项测试全绿（0 错误、0 警告），临时演练目录 `dist/rehearsal/` 已清理完毕；
  - 全部 11 份 v1.8.5 配置与 52 项颜色令牌迁移零失真，WPF → Rust 与 Rust → Rust 双路径升级、首帧确认、故障自动回滚、只读目录回退均已实测通过。
- **进入 Section 6.4 正式发布前的建议动作**：
  1. 若条件允许，在 1 台无开发环境的干净 Win10/11 x64 机器上双击实测 `dist/v1.9.0-rc.1/SerialTool.exe`（并视需要连接实体 J-Link 探针做一次 RTT 抽检）；
  2. 获负责人明确拍板后，按 Section 6.4 执行正式 `v1.9.0` 合并 `main`、Git Tag、GitHub Release、VPS 官方高速镜像同步及知识库更新。
