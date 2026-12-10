# SerialTool 免登录日志与反馈中转服务（Cloudflare Workers）

本目录提供 **免费、零服务器运维、客户端免登录 GitHub** 的无服务器中转接口（纯 ESM，零运行时依赖），用于配合 `SerialTool.exe` 实现「一键提交诊断日志（`.zip`）」与「一键提交意见反馈」。

终端用户点击提交后，无需注册或登录 GitHub；开发者可在 GitHub Issues 与私有日志仓库中统一查看和下载归档。

---

## 架构与隐私保护设计

```text
SerialTool.exe（免登录）
   │
   ├─ GET  /api/v1/health   ──▶ 健康检查与上传上限探测
   ├─ POST /api/v1/feedback ──▶ 在公开仓库创建意见反馈 Issue（ISSUES_OWNER/ISSUES_REPO）
   └─ POST /api/v1/logs     ──▶ 1. 校验 ZIP 魔数与体积（≤ 12 MB）
                                2. 上传 .zip 至私有归档仓库 logs/YYYY/MM/<id>_<name>.zip
                                3. 默认在私有日志仓库创建诊断 Issue（保护用户隐私）
```

- **零成本运行**：基于 Cloudflare Workers 免费额度（每日 100,000 次请求）+ GitHub 免费 Private 仓库，无需购买服务器或域名。
- **默认日志私有化**：只要配置了 `LOG_REPO_OWNER` / `LOG_REPO_NAME` 且保持 `LOG_ISSUE_IN_MAIN_REPO = "false"`（默认），诊断 `.zip` 包和对应的诊断 Issue **均只保存在私有仓库中**，外人无法看到用户的脱敏日志与硬件环境。
- **防滥用与密钥隔离**：支持可选的 `APP_CLIENT_KEY` 恒定时间校验、按 IP 每小时固定窗口限流，以及严格的文件名清洗与上游错误信息脱敏，绝不向客户端泄露 `GITHUB_TOKEN`。

---

## 快速部署步骤（约 5 分钟）

### 第 1 步：创建私有日志归档仓库（推荐）

1. 在 GitHub 创建一个 **Private（私有）** 仓库，例如 `murakami-yu/Serial_Tool_Logs`。
2. 勾选 **Add a README file** 初始化默认分支（例如 `main`），避免空仓库首次写入时出现分支未初始化问题。
3. 如仅需收集意见反馈与日志文本摘要（不保存 `.zip` 附件），可跳过此步。

### 第 2 步：生成最小权限 GitHub Fine-Grained Token

1. 打开 GitHub **Settings → Developer settings → Personal access tokens → Fine-grained tokens → Generate new token**。
2. **Repository access** 选择 **Only select repositories**，勾选：
   - 公开主仓库（如 `Serial_Tool`，用于接收意见反馈 Issue）
   - 私有日志仓库（如 `Serial_Tool_Logs`，用于归档 `.zip` 与私有诊断 Issue）
3. **Repository permissions** 仅开启以下最小权限：
   - **Issues**：`Read and write`
   - **Contents**：`Read and write`（用于上传 `.zip` 诊断包）
   - **Metadata**：`Read-only`（GitHub 自动附带）
4. 生成并复制 Token（后续通过 `wrangler secret put` 安全注入，**切勿写入 `wrangler.toml` 或提交到 Git**）。

### 第 3 步：修改 `wrangler.toml` 配置

编辑 [`wrangler.toml`](wrangler.toml) 中的 `[vars]`：

```toml
[vars]
ISSUES_OWNER = "murakami-yu"
ISSUES_REPO = "Serial_Tool"

# 启用私有日志归档时取消以下两行注释，并改为你的私有仓库：
LOG_REPO_OWNER = "murakami-yu"
LOG_REPO_NAME = "Serial_Tool_Logs"
LOG_ISSUE_IN_MAIN_REPO = "false"

MAX_UPLOAD_BYTES = "12582912"
RATE_LIMIT_PER_HOUR = "20"
```

### 第 4 步：登录 Cloudflare、注入密钥并部署

在 `server/cloudflare-worker` 目录下执行：

```powershell
# 1. 登录 Cloudflare 账号（首次使用会自动打开浏览器授权）
npx wrangler login

# 2. 注入必填密钥 GITHUB_TOKEN（按提示粘贴第 2 步生成的 Token）
npx wrangler secret put GITHUB_TOKEN

# 3.（可选）注入客户端共享校验密钥 APP_CLIENT_KEY
#    配置后客户端需携带相同的 X-SerialTool-App-Key 请求头
npx wrangler secret put APP_CLIENT_KEY

# 4. 部署 Worker
npx wrangler deploy
```

部署成功后，控制台会输出类似如下的 HTTPS 地址：

```text
https://serialtool-intake.<your-subdomain>.workers.dev
```

### 第 5 步：验证健康检查接口

```powershell
curl.exe https://serialtool-intake.<your-subdomain>.workers.dev/api/v1/health
```

期望返回 `200 OK`：

```json
{
  "ok": true,
  "service": "serial-tool-intake",
  "version": "1.0.0",
  "maxUploadBytes": 12582912,
  "logArchiveEnabled": true,
  "issuesEnabled": true
}
```

确认 `issuesEnabled`（以及如配置了私有仓库时的 `logArchiveEnabled`）为 `true` 即表示服务端就绪。

---

## 与 `SerialTool.exe` 客户端对接

### 方式 A：发布打包时内置默认地址（推荐）

在仓库根目录执行发布脚本，传入 Worker 地址（及可选的 `APP_CLIENT_KEY`）：

```powershell
./scripts/publish.ps1 `
  -FeedbackEndpointUrl "https://serialtool-intake.<your-subdomain>.workers.dev" `
  -FeedbackAppKey "<如设置了 APP_CLIENT_KEY 则填写，否则省略>"
```

也支持通过环境变量 `SERIALTOOL_FEEDBACK_ENDPOINT` / `SERIALTOOL_FEEDBACK_APP_KEY` 注入。这样分发的单文件 `SerialTool.exe` 开箱即用，终端用户无需任何配置即可一键提交。

### 方式 B：在客户端界面内手动配置（适合测试或私有部署）

1. 打开 `SerialTool.exe`，点击标题栏「日志与反馈」按钮打开弹窗。
2. 点击弹窗右上角的服务器设置图标，展开服务器配置抽屉。
3. 输入 Worker 的 HTTPS 地址，点击 **测试连接** 验证连通性，随后点击 **保存**。

---

## 环境变量与密钥参考

| 变量名 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `GITHUB_TOKEN` | Secret | 是 | 无 | GitHub Fine-Grained PAT（仅通过 `wrangler secret put` 注入） |
| `APP_CLIENT_KEY` | Secret | 否 | 空（不校验） | 非空时要求请求头 `X-SerialTool-App-Key` 与之完全匹配 |
| `ISSUES_OWNER` | Var | 否 | `murakami-yu` | 意见反馈 Issue 目标仓库所有者 |
| `ISSUES_REPO` | Var | 否 | `Serial_Tool` | 意见反馈 Issue 目标仓库名称 |
| `LOG_REPO_OWNER` | Var | 否 | 空 | 私有诊断日志归档仓库所有者（与 `LOG_REPO_NAME` 同时填写生效） |
| `LOG_REPO_NAME` | Var | 否 | 空 | 私有诊断日志归档仓库名称 |
| `LOG_REPO_BRANCH` | Var | 否 | 仓库默认分支 | 指定归档提交的分支名（如 `main`） |
| `LOG_ISSUE_IN_MAIN_REPO` | Var | 否 | `false` | `false` 时日志 Issue 创建于私有日志仓库；`true` 时创建于主仓库并附私有归档链接 |
| `MAX_UPLOAD_BYTES` | Var | 否 | `12582912`（12 MB） | 单次 `.zip` 诊断包大小上限（字节） |
| `RATE_LIMIT_PER_HOUR` | Var | 否 | `20` | 单 IP 每小时最大提交次数（反馈与日志共享限额） |
| `CORS_ALLOW_ORIGIN` | Var | 否 | `*` | 可选自定义 CORS 允许来源 |

---

## HTTP 接口契约速查

| 端点 | 方法 | 请求格式 | 成功响应 | 常见错误码 |
| --- | --- | --- | --- | --- |
| `/api/v1/health` | `GET` | 无 | `200 OK` JSON | `405` |
| `/api/v1/feedback` | `POST` | `application/json`（≤ 128 KB） | `201 Created` JSON（含 `submissionId`、`issueNumber`） | `400`、`401`、`413`、`429`、`502`、`503` |
| `/api/v1/logs` | `POST` | `multipart/form-data`（`metadata` JSON + `bundle` `.zip`） | `201 Created` JSON（含 `submissionId`、`issueNumber`、`bundleUploaded`） | `400`、`401`、`413`、`429`、`502`、`503` |

---

## 本地测试与调试

本服务不依赖任何运行时 npm 包，直接使用 Node.js（≥ 20）即可运行全套自动化单元测试：

```powershell
# 运行自动化单元测试
node --test server/cloudflare-worker/test/worker.test.mjs

# 本地模拟运行 Worker（需先安装或通过 npx 使用 wrangler）
cd server/cloudflare-worker
npx wrangler dev

# 查看线上实时日志
npx wrangler tail
```
