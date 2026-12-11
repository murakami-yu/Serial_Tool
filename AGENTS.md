# Serial Tool — 仓库协作与发布规范

本项目为 Windows 专用通用串口调试工具（C# / .NET 10 / WPF，自包含单文件 exe 分发）。所有后续迭代均须严格遵守以下规则。

## 改动前工作区核对（强制）

- 每次启动新改动或重新规划前，必须先读取 Git 状态（`git status -sb`、`git log -n 5 --oneline`、`git tag --sort=-v:refname`）并核对 `src/SerialTool.App/SerialTool.App.csproj` 当前 `<Version>`，确认工作区分支、最新提交与版本号后再规划执行，严禁基于过时上下文误判版本或覆盖外部新提交。

## 每版改动交付闭环（强制）

每次完成一版改动，并通过构建（`Debug` + `Release` 零错误、零新增代码警告）、单元测试（`dotnet test tests/SerialTool.Core.Tests` 全绿）与实机验证后，**必须完整执行以下发布闭环**：

1. **升级版本号与文档**
   - 按三级语义版本规范递增 `src/SerialTool.App/SerialTool.App.csproj` 中的 `<Version>`（`主.次.修订`，即 `M.x.y`）：
     - **修复 BUG**：递增小版本号（修订号），`1.x.y` → `1.x.(y+1)`；
     - **新增关键功能**：递增次版本号（大版本号），`1.x.y` → `1.(x+1).0`；
     - **关键版本迭代**：递增主版本号，`1.x.y` → `2.0.0`。
     标题栏副标题会从程序集版本自动读取显示。
   - 同步更新 `README.md` 中的当前公开版本号与下载链接（仅在功能、技术栈或构建/依赖变化时同步维护 `README.md` / `BUILDING.md` / `THIRD-PARTY.md`，不在 `README.md` 中堆叠版本提交记录，面向用户的简要更新日志写入 GitHub Release 说明）；若涉及界面交互或视觉决策，同步记录至 `Docs/UI_Redesign/决策记录.md`。
2. **Git 提交并推送主分支**
   - 使用 **UTF-8 中文提交信息** 将本版源码与文档 `git commit` 提交，并执行 `git push origin main` 推送至远端仓库。
3. **构建自包含单文件 Release 产物**
   - 执行 `./scripts/publish.ps1` 生成自包含单文件产物：`dist/v<版本号>/SerialTool.exe`（v1.7.1 起固定无版本号单文件名，避免 GitHub Releases 空格转点并保住原位覆盖/快捷方式）。
   - `dist/` 已在 `.gitignore` 中，**切勿将大体积构建二进制提交至 Git**。
4. **创建并推送版本标签**
   - 执行 `git tag -a v<版本号> -m "<中文版本说明>"` 并 `git push origin v<版本号>`。
5. **推送 GitHub Release 与单文件附件**
   - **更新日志精简规范（强制）**：GitHub Release 正文会直接展示在应用内在线更新浮层及官方镜像 `manifest.json` 中，必须**面向最终用户、简要描述**：
     - 仅用 **2～5 条简短要点**（每条一句话），概括新增功能、修复问题或体验优化；
     - **不要写**内部类名/方法名/文件路径、单元测试数量与验证过程、SHA-256/文件大小及冗长下载说明（技术细节写入 Git 提交说明或知识库，不放进面向用户的更新日志）。
   - 将版本更新说明保存为 **UTF-8 无 BOM** 文件后，执行：
     ```powershell
     gh release create v<版本号> "dist/v<版本号>/SerialTool.exe" `
       --title "Serial Tool v<版本号> — <一句话摘要>" `
       --notes-file "<utf8说明文件>"
     ```
   - 确认远端 GitHub Releases 页面可正常下载该版本单文件 exe（下载文件名恒为 `SerialTool.exe`）。
6. **同步更新 VPS 官方高速镜像（`https://app.cor2m4tes.com`）**
   - 执行 `E:\AI_Build\LOG_TRACKER\scripts\deploy-vps.ps1 -App serial-tool -SerialToolVersion <版本号>`，原子覆盖 `serial-tool/latest/SerialTool.exe`、`.sha256` 与 `serial-tool/manifest.json`（仅托管最新版，不堆积旧版）。
7. **同步更新知识库（强制）**
   - **每完成一个项目阶段或发版，必须同步更新 `E:\AI_Build\知识库`**：
     - 更新 `E:\AI_Build\知识库\项目\Serial_Tool.md`（`status`/`updated`、技术栈、路线图、关键决策与踩坑记录）；
     - 更新 `E:\AI_Build\知识库\HOME.md`（项目总览表、`updated` 与当前待办条目）。

## 本机开发环境注意

- **dotnet CLI 路径**：本机 `dotnet` 位于 `C:\Program Files\dotnet\dotnet.exe`（部分 shell 默认 `PATH` 未包含时需显式调用；`scripts/publish.ps1` 已内置自动探测）。
- **PowerShell 5.1 中文编码**：Windows PowerShell 5.1 的 `Set-Content` / `Out-File` / 重定向默认采用系统 ANSI（GBK），写中文或生成发布说明文件时务必使用支持 UTF-8 的编辑工具或 `[System.IO.File]::WriteAllText(..., [System.Text.UTF8Encoding]::new($false))`，严防中文乱码。
- **WPF 禁止裁剪**：WPF 不支持 `PublishTrimmed`（开启会导致单文件 exe 启动崩溃），保持 `scripts/publish.ps1` 默认自包含压缩配置，切勿开启裁剪。
- **验证与迭代热更新**：启动自动化自检前备份并在结束后恢复 `Config/`；构建新版时若检测到用户正在运行旧版 `SerialTool.App.exe`，直接平滑关闭旧版（超时再结束进程），构建完成后自动重新启动新版。
