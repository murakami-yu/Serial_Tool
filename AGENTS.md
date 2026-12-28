# Serial Tool — 仓库协作与发布规范

本项目为 Windows 专用通用串口与多协议调试工具（纯 Rust / Edition 2024 / `egui 0.38` + `eframe`，自包含单文件 `SerialTool.exe` 分发，v1.8.5 WPF 终版归档于 `archive/v1.8.5-wpf` 分支与 `v1.8.5` 标签）。所有后续迭代均须严格遵守以下规则。

## 改动前工作区核对（强制）

- 每次启动新改动或重新规划前，必须先读取 Git 状态（`git status -sb`、`git log -n 5 --oneline`、`git tag --sort=-v:refname`）并核对根 `Cargo.toml` 中 `[workspace.package]` 的当前 `version`，确认工作区分支、最新提交与版本号后再规划执行，严禁基于过时上下文误判版本或覆盖外部新提交。

## 发布前必须获得用户明确同意

- **每个版本都须单独获得用户明确的发布授权**，包括修订版、预发布版和正式版。指定版本号、同意实现、要求修复或打包测试、验收通过及以前版本的发布授权，均不代表同意发布本次版本。
- 默认完成本地开发、构建和测试后交给用户试用。未经授权，不自动递增正式版本号、改写公开下载信息、为发布推送主分支、创建或推送版本标签、发布 GitHub Release、更新官方镜像或在线更新清单。用户单独要求的本地打包、提交或推送仅按指定范围执行。
- **主版本或次版本升级**尤其需要明确确认目标版本和发布范围。请求发布确认时，说明主要变更、兼容性影响和验证结果。授权范围不清时先询问，等待明确答复。

## 获得本次发布授权后的交付流程

仅在用户明确同意发布本次版本，且工作区构建（`cargo build --workspace --locked` 和 `cargo build --workspace --release --locked` 零错误、零警告）、单元测试（`cargo test --workspace --locked` 全绿）与实机验证均通过后，按授权范围执行以下流程。

1. **升级版本号与文档**
   - 按三级语义版本规范递增根 `Cargo.toml` 中 `[workspace.package].version`（`主.次.修订`，即 `M.x.y`）：
     - **修复 BUG**：递增小版本号（修订号），`1.x.y` → `1.x.(y+1)`；
     - **新增关键功能**：递增次版本号（大版本号），`1.x.y` → `1.(x+1).0`；
     - **关键版本迭代**：递增主版本号，`1.x.y` → `2.0.0`。
   - 标题栏副标题、PE `VERSIONINFO` 与在线更新版本比较均由 `Cargo.toml` / `SERIALTOOL_RELEASE_LABEL` 自动注入。
   - 同步更新 `README.md` 中的当前公开版本号与下载链接（仅在功能、技术栈或构建/依赖变化时同步维护 `README.md` / `BUILDING.md` / `THIRD-PARTY.md`，不在 `README.md` 中堆叠版本提交记录，面向用户的简要更新日志写入 GitHub Release 说明）；若涉及界面交互或视觉决策，同步记录至 `Docs/UI_Redesign/决策记录.md`。
2. **Git 提交并推送主分支**
   - 使用 **UTF-8 中文提交信息** 将本版源码与文档 `git commit` 提交，并执行 `git push origin main` 推送至远端仓库。
3. **构建单文件 Release 产物**
   - 执行 `./scripts/publish.ps1` 生成免安装单文件产物：`dist/v<版本号>/SerialTool.exe`（v1.7.1 起固定无版本号单文件名，避免 GitHub Releases 空格转点并保住原位覆盖/快捷方式）。
   - `dist/` 与 `target/` 已在 `.gitignore` 中，**切勿将构建二进制提交至 Git**。
4. **创建并推送版本标签**
   - 执行 `git tag -a v<版本号> -m "<中文版本说明>"` 并 `git push origin v<版本号>`。
5. **推送 GitHub Release 与单文件附件**
   - **更新日志精简规范（强制）**：GitHub Release 正文会直接展示在应用内在线更新浮层及官方镜像 `manifest.json` 中，必须**面向最终用户、简要描述**：
     - 仅用 **2～5 条简短要点**（每条一句话），概括新增功能、修复问题或体验优化；
     - **不要写**内部类名/方法名/文件路径、单元测试数量与验证过程、SHA-256/文件大小及冗长下载说明（技术细节写入 Git 提交说明或知识库，不放进面向用户的更新日志）。
   - 将版本更新说明保存为 **UTF-8 无 BOM** 文件后，执行：
     ```powershell
     gh release create v<版本号> "dist/v<版本号>/SerialTool.exe#SerialTool.exe" `
       --title "Serial Tool v<版本号> — <一句话摘要>" `
       --notes-file "<utf8说明文件>"
     ```
   - 确认远端 GitHub Releases 页面可正常下载该版本单文件 exe（下载文件名恒为 `SerialTool.exe`），并校验重新下载的附件与本地 SHA-256 逐字节一致。
6. **同步更新 VPS 官方高速镜像（`https://app.cor2m4tes.com`）**
   - 执行 `deploy-vps.ps1 -App serial-tool -SerialToolVersion <版本号>`，原子覆盖 `serial-tool/latest/SerialTool.exe`、`.sha256` 与 `serial-tool/manifest.json`（仅托管最新版，不堆积旧版），并核对本地、GitHub、镜像与 `manifest.json` 四处 SHA-256 一致。
7. **同步更新知识库（如本机存在知识库仓库）**
   - 更新 `知识库\项目\Serial_Tool.md`（`status`/`updated`、技术栈、路线图、关键决策与踩坑记录）及 `知识库\HOME.md`。

## 本机开发环境注意

- **Rust 工具链**：工作区要求 Rust `1.95+`（Edition 2024），使用 `cargo --locked` 保证依赖锁文件一致；默认图形后端为 `glow`（OpenGL），亦可通过 `-Renderer wgpu` 切换构建。
- **PowerShell 5.1 中文编码**：Windows PowerShell 5.1 的 `Set-Content` / `Out-File` / 重定向默认采用系统 ANSI（GBK），写中文或生成发布说明文件时务必使用支持 UTF-8 无 BOM 的编辑工具或 `[System.IO.File]::WriteAllText(..., [System.Text.UTF8Encoding]::new($false))`，严防中文乱码。
- **验证与配置保护**：启动自动化自检或冒烟验证时务必使用独立临时 `--config-dir`，严禁改动仓库或用户实机 `Config/`；构建新版前确保已关闭正在运行的旧版 `SerialTool.exe` / `serialtool-app.exe`。
