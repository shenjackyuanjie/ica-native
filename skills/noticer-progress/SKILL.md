---
name: noticer-progress
description: 通过本机 CPUI 进程内 Noticer 按账号向 QQ/Bot 上报 Agent 任务进度、暂停/完成状态，交付图片，或用 --ask 发起提问并等待 QQ 回复。适用于多步骤/长耗时任务，或用户明确要求通过 noticer、Bot、QQ 上报、提问等待回复时。多账号用 --bridge 选择，指定 QQ 群号或要求“发回原群”时用 --group 按所选账号白名单匹配，不猜房间名、不默认直连。启用后，只要停下来等用户回复、确认、操作或任务结束，都必须先发通知再结束本轮，不能只在对话里提问而漏报。
---

# Noticer 进度上报（CPUI 进程内 Noticer）

使用随附脚本 `scripts/report_progress.py` 通过 CPUI 的进程内 Noticer 服务发送进度通知、交付图片，或发起提问并等待 QQ 回复。

**先确定账号与目标**：

- 本地配置按 bridge 保存令牌（令牌即账号）。用 `--bridge <名称>` 选择账号；只有一个带令牌的账号时可省略，多账号则先设 `noticer.default_bridge` 或每次显式传入。
- 用户给了 QQ 群号，或说“发回这个群”且上下文已有唯一群号，直接给本任务的每次通知加 `--group <群号>`；脚本查所选账号的白名单，不会先试 `--room-id`，也不会因为 `--list-rooms` 只显示名称就猜别名。
- 用户指定房间别名时用 `--room <名称>`；只有明确要求直连时才用 `--room-id <房间_ID>`。房间名与群号不要硬编码进技能。
- 令牌只存在于本地配置文件，不写进技能目录、日志、提交信息或对话。

**统一启动方式**（不要用裸 `python`）：

```powershell
uv run --no-project --no-cache --python 3.12 <skill-directory>\scripts\report_progress.py ...
```

- `--no-project` 避免读取当前工作区环境；`--no-cache` 防止全局缓存目录不可写。
- 通知属于旁路能力：发送失败时在对话里说明即可，只要安全就继续主任务，但**不能因为通知失败而跳过必要的用户确认或任务收尾**。

## 何时上报与状态选择

一旦决定为当前任务启用上报，整个过程都遵守以下规则（哪怕某轮对话很短、只是问一句话）：

| 状态 | 自动标题前缀 | 适用时机 |
| --- | --- | --- |
| `start` | `🛠️ ▶️ 开始` | 预计耗时超过几分钟的任务，在明确范围后发一次 |
| `progress` | `🔄 ▶️ 进行中` | 到达关键节点时发（如编码完成、开始长构建、完成主要验证），不要每次调工具都发 |
| `blocked` | `⚠️ ⏸️ 暂停 · 等待继续` | **任何未完成但要停下来等人的节点**，不一定代表报错 |
| `complete` | `✅ ⏹️ 结束 · 已完成` | **仅当目标已达成且验证通过后**发送，附带结果与关键验证/commit 信息 |

### 停下来之前必须先通知

只要你准备停下来、等用户接管，就必须**先发完通知**，再调用阻塞式提问工具或输出回复结束本轮：

1. 向用户提问、等用户选方案或确认、需要用户手动操作/授权、遇到无法自行解决的报错、用户要求暂停，或一个阶段做完等下一步指令，都算 `blocked`。未完成就停下必须发 `blocked`，严禁伪报 `complete`。
2. `--message` 直接写清停下原因、具体问题或选项、需要用户回复/做什么、还剩哪些未完成；让用户只看 QQ 消息就能拍板，不要只写“请回会话查看”。
3. 本次任务每次新的暂停或结束都要发；同一个等待节点还在等回复时不要重复催发，恢复工作后若再次停下就重新上报。
4. 严禁在消息、任务名、补充或日志里写入密码、Token、私钥、完整私有标识符、原始数据转储或长日志。

## 发送方式

### 1. 纯文本进度

```powershell
uv run --no-project --no-cache --python 3.12 <skill-directory>\scripts\report_progress.py `
  --bridge main --state progress --task "重构 noticer" `
  --message "核心逻辑已完成，正在跑回归测试"
```

- 常用参数：`--state`、`--message` 必填，`--task` 建议填简短任务名（默认取当前目录名），`--detail` 可选一行补充。
- 状态与中文标题由脚本自动加在消息首行，纯文本和图片配文都会保留。
- PowerShell 双引号内可用 `` `n ``；脚本也会把命令行单行参数中的 `\n` / `\r\n` 转成真实换行，反引号代码段与 Windows 路径如 `` `C:\new`` 会保留。

### 2. Markdown 渲染成图（`--render`）

正文里有表格、代码块或较长分节时加 `--render`。渲染结果最多 9 张 PNG，QQ 配文只保留状态、任务和项目标题；`--dry-run --render` 不发送、不输出 Base64，只显示页数、MIME、尺寸与字节数。

```powershell
uv run --no-project --no-cache --python 3.12 <skill-directory>\scripts\report_progress.py `
  --state progress --task "重构 noticer" --message "## 已完成`n- 多图协议`n- 分页渲染" --render
```

- 可用 `--render-theme dark|light`、`--render-bin`、`--render-config` 单次覆盖配置。
- 若 renderer 缺失、超时、输出超限，或图片请求明确收到 HTTP 400/413，脚本会按原规则降级；遇到超时等结果不确定的错误**不要手动重发**。

### 3. 交付本地图片（`--image`）

上传原图，按参数顺序，支持 PNG/JPEG/GIF/WebP（按文件头识别），最多 9 张、单张 ≤ 8 MiB、总计 ≤ 48 MiB；相对路径以当前工作目录为准。只传任务明确需要交付且无敏感信息的图片。

```powershell
uv run --no-project --no-cache --python 3.12 <skill-directory>\scripts\report_progress.py `
  --state complete --task "界面预览" --message "已完成，附上桌面端和移动端预览图。" `
  --image "D:\output\desktop.png" --image "D:\output\mobile.png"
```

- `--dry-run --image` 只校验并输出类型、数量和字节数，不发送，也不输出 Base64 或路径。
- 任意文件校验失败则整批不发；图片发送失败**不会降级成纯文本**，也绝不能声称图片已送达。
- 发图不等于完工：预览阶段用 `progress`，发图等确认用 `blocked`，确认并验证完毕才用 `complete`。

### 4. 同时渲染并附本地图片

`--render` 与 `--image` 可组合：渲染图在前、本地图片按参数顺序在后，合计最多 9 张。任何渲染/合并超限或 400/413 时，只保留本地图片并用纯文本完整配文降级；不会丢本地图片或悄悄变成纯文本。

## 房间、群号与账号路由

```powershell
# 查看所选账号的已配置房间名（不输出房间 ID，不发消息）
uv run --no-project --no-cache --python 3.12 <skill-directory>\scripts\report_progress.py --bridge main --list-rooms

# 只把群号解析成唯一别名，不发送
uv run --no-project --no-cache --python 3.12 <skill-directory>\scripts\report_progress.py --bridge main --resolve-room-id 123456789

# 发回原群：自动查所选账号白名单并发送
uv run --no-project --no-cache --python 3.12 <skill-directory>\scripts\report_progress.py `
  --bridge main --group 123456789 --state complete --task "问题核查" --message "已完成核查，结论见下。"
```

- `--group` 接受正 QQ 群号或负群 `room_id`，只匹配群聊（`room_id == -abs(群号)`），不匹配同号私聊。同群有多个别名时按名称排序取第一项，只发一次。
- `--group <群号> --dry-run` 仍会只读查询白名单并预览，不实际投递。
- 未匹配、状态查询失败或账号未选明时，不猜别名、不退回默认房间、不改走直连，也不往别的群发暂停通知；说明未投递原因即可。
- `--room <名称>` 强制按房间名发送（`POST /v1/send`）；`--room-id <ID>` 走直连（`POST /v1/send/direct`），`room_id` 必须非零且在该账号的完整房间目录内。
- `--list-rooms` 与 `--resolve-room-id` 是只读查询，不能与 `--dry-run` 或发送/提问参数同用；它们和 `--room`、`--group`、`--room-id` 互斥。
- 脚本按所选账号的 Bearer 令牌访问 `/status`，不会泄露令牌或把某账号的房间映射给另一账号。

## 提问并等待回复（`--ask`）

需要对方回答问题时，用 `--ask` 发起提问式上报：先 `POST /v1/ask`（或 `/v1/ask/direct`）创建提问，再读取 `GET /v1/asks/{id}/events` 的 SSE，直到收到终态后打印回复。`--state` 与 `--message` 仍是必填，标题格式相同。

```powershell
uv run --no-project --no-cache --python 3.12 <skill-directory>\scripts\report_progress.py `
  --bridge main --group 123456789 --ask --ask-timeout 600 `
  --state blocked --task "发布确认" `
  --message "发布前需要确认：现在切预发布还是继续等长测？请直接回复选项。"

# 只接受指定 QQ 回复，可重复多次
uv run --no-project --no-cache --python 3.12 <skill-directory>\scripts\report_progress.py `
  --bridge main --room notice --ask --responder 10001 --responder 10002 `
  --state blocked --task "发布确认" --message "请确认是否继续。"
```

- `--responder <QQ>`：只接受该 QQ 号回复，可重复；不写则不限回复人。`--ask-timeout <秒>`：本次提问超时，范围 1–86400，不写则取配置 `ask_timeout_seconds`（默认 300）。两者只与 `--ask` 一起用。
- 回复匹配由服务端完成：群聊只认引用提问消息的回复；私聊认对端在待答期间的下一条消息；`responders` 之外的回复、自发消息、系统消息、撤回/隐藏消息都不算。首条有效回复定案，后续忽略。
- 同账号同房间同时只允许一个未决提问；第二个返回 `409 ask_pending`，待答记录超限返回 `429 too_many_asks`。脚本不会自动重发这类业务冲突。
- 已答、过期（`expired`）与取消（`cancelled`）都是终态；SSE 断开后重连会先收到当前完整快照，终态后流关闭。
- 收到 `answered` 时 stdout 打印回复人（有昵称时）与回复原文，退出码 0；过期或取消打印到 stderr 并退出 1。等待期间按 Ctrl+C 会尽力调用取消端点后退出 130。
- 提问仍可搭配 `--image` / `--render`；被 400/413 拒绝时的降级规则与发送相同。`--dry-run --ask` 只预览 URL、账号名、模式与脱敏载荷。

## 本地配置

脚本从系统配置目录读取 `config.toml`，按 bridge 分账号保存 URL 与令牌：

```powershell
uv run --no-project --no-cache --python 3.12 <skill-directory>\scripts\report_progress.py --show-config-path
uv run --no-project --no-cache --python 3.12 <skill-directory>\scripts\report_progress.py --init-config
```

模板、字段说明、路由优先级与错误码见 [references/configuration.md](references/configuration.md)。令牌不要复制到仓库或技能目录；需要修改配置时只编辑本机文件。

## 常见错误

- `401`：所选 bridge 的令牌与 CPUI 中该账号的 `[bridges.noticer] token` 不一致。
- `404 room_not_found` / `400 unknown_room`：房间不在该账号目录或配置的房间别名不匹配；核对账号与房间。
- `503 client_not_ready`：账号尚未在线、身份未确认或房间目录未同步；先确认 Bridge 已登录并同步完成后重试。
- `503 queue_unavailable`：该账号发送队列或图片预算已满，脚本会按 `Retry-After` 使用同一 `Idempotency-Key` 有限重试。
- `504 outcome_unknown` 或网络超时：消息是否送达未知，**脚本不会重发，也不要在未核对聊天记录前手动重试**。
