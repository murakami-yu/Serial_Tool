# v1.8.5 黄金配置样例集（`fixtures/config_v185/`）

本目录包含 Serial Tool v1.8.5 全部 11 份 `Config/*.json` 的脱敏黄金样例，用于 Rust v1.9.0 双向配置兼容回归测试（`v1.8.5 → Rust` 加载与归一化，`Rust → v1.8.5` 落盘结构保真）。

## 样例来源与脱敏说明

| 配置文件 | 命名风格 | 来源 | 脱敏与生成说明 |
|---|---|---|---|
| `ui_settings.json` | `PascalCase` | `dist/v1.8.5/Config/ui_settings.json` 实机样例 | 仅含默认 `COM3` / `192.168.1.100` / 全部 52 项 iOS 浅色配色令牌，无真实密钥或本机私密路径 |
| `frame_templates.json` | `camelCase` | `dist/v1.8.5/Config/frame_templates.json` 实机样例 | 5 套内置协议模板（Modbus-RTU 读响应/读请求、AA55 遥测、EM 帧尾、NMEA/ASCII） |
| `send_frames.json` | `PascalCase` | `dist/v1.8.5/Config/send_frames.json` 实机样例 | 默认 8 条空 HEX 帧 |
| `field_plots.json` | `PascalCase` | `dist/v1.8.5/Config/field_plots.json` 实机样例 | 默认 1 条 `temp` 曲线 |
| `auto_reply.json` | `PascalCase` | `dist/v1.8.5/Config/auto_reply.json` 实机样例 | 默认 2 条未启用样例规则 |
| `update_settings.json` | `PascalCase` | `dist/v1.8.5/Config/update_settings.json` 实机样例 | 仅含公开 v1.8.5 Release 元数据与官方镜像公开清单缓存，无私密令牌 |
| `known_hosts.json` | `PascalCase` | 按 `KnownHostsStore.cs` (`KnownHostEntry`) 补齐 | 使用 RFC 5737 文档保留 IP (`192.0.2.10`)、`.invalid` 域名及全 `A`/`B` 占位指纹 |
| `terminal_sessions.json` | `PascalCase` | 按 `SavedSessions.cs` (`SavedSession`) 补齐 | 覆盖 `ssh` / `telnet` / `rtt` 三类会话，使用 RFC 5737 保留网段与占位路径，严格不含密码 |
| `rtt_last.json` | `PascalCase` | 按 `RttLastUsed.cs` (`RttLastUsed`) 补齐 | `STM32F407VG` / `4000 kHz` / `SWD` / 占位探针序列号 `000123456` |
| `tools_settings.json` | `PascalCase` | 按 `ToolsSettings.cs` (`ToolsSettingsDto`) 补齐 | 覆盖全部 34 个偏好字段（含 `AdcR1KOhm`/`AdcR2KOhm` 精确大小写），不含输入草稿 |
| `feedback_settings.json` | `PascalCase` | 按 `FeedbackSettings.cs` (`FeedbackSettingsData`) 补齐 | 覆盖全部 4 个字段，自定义直传地址与密钥均为 `null` |

## 重新生成方法

1. 若需更新前 6 份实机样例，可从干净启动后的 `dist/v1.8.5/Config/` 复制并检查确认未混入真实私钥路径、内网主机名或自定义 `SubmissionAppKey`。
2. 若需从 v1.8.5 真机重新生成后 5 份样例：
   - 在 v1.8.5 中使用测试靶机执行一次 SSH 主机指纹信任、保存会话、连接 RTT、修改工具箱偏好并打开一次反馈弹层；
   - 将生成文件复制到本目录后，将主机 IP 替换为 RFC 5737 (`192.0.2.0/24` / `198.51.100.0/24`)、序列号替换为 `000123456`、指纹替换为占位 Base64、密钥置 `null`。
