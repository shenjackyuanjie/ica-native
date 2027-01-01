# 进程内 Noticer（发送与提问上报）

[返回项目首页](../README.md) · [Bridge 配置](configuration.md#连接模式) · [本地数据与日志](data.md#目录布局)

## 进程生命周期与托盘

CPUI 把 Noticer 挂在桌面进程内运行，不提供单独的无头入口。它利用托盘常驻时仍存活的事件循环与 Tokio runtime：主窗隐藏到托盘期间 `App::update`/waker 继续应用 Bridge 事件，Noticer 不依赖窗口绘制。Windows 上托盘图标可用且「关闭主窗口后驻留系统托盘」开启时，关闭主窗后仍可收发；非 Windows 或托盘不可用时关闭主窗即退出进程，Noticer 随之停止（没有独立守护进程）。配置错误、端口占用或任务异常只更新启动页/状态行提示并记日志，不会退出程序，也不会挡住正常聊天连接。

## 服务管理与排障

首次设置见[界面操作步骤](usage.md#在界面中管理-noticer)。以下操作使用当前连接配置，不改变聊天账号的连接设置。

- **服务**：全局启停、监听地址与端口在「应用」或「完成」后生效。「重启服务」重新启动已保存的服务，不应用未提交的草稿。端口被占用时，释放端口后点重启，或更换端口并应用；聊天连接不受影响。非回环地址可能允许局域网或外部访问，请只在可信网络中使用。
- **账号与房间**：每个令牌只属于一个启用的 Bridge。旧配置省略 `allow_direct` 时沿用允许直发的行为；在界面首次配置空账号默认关闭。关闭后，`/v1/send/direct` 和 `/v1/ask/direct` 均返回 `403 direct_disabled`，只能按本账号配置的别名投递。开启时可指定该账号完整目录内的任一会话，不受别名表限制。
- **高级**：调整队列、发送超时、尝试次数、重试间隔、请求体、单图、多图、排队图片以及幂等记录限额。字节项同时显示 MiB 换算。「恢复默认限额」不会改动地址、账号授权或房间。
- **保存与重载**：未确认的房间或已输入的令牌草稿必须先确认或取消。校验或写盘失败时不会替换服务；配置被外部改写后需重新加载。重载会关闭旧连接、结束队列和待答提问并清空本次运行的幂等记录，不自动重发。已提交的消息仍可能送达，请先核实再重试。
- **投递统计**：查看当前账号是否就绪、排队数、待回复数、受理和失败计数以及最近失败类别。计数随服务重启而重置，受理仅表示 Bridge 已接收，不保证 QQ 投递成功。
- **连接进度工具**：在「服务」中选账号及可选的默认房间，确认「复制客户端配置」后，将单账号 TOML 合并到 [noticer-progress 本地配置](../skills/noticer-progress/references/configuration.md)。剪贴板含令牌，不要粘贴到聊天或日志。选好目标后可复制无密钥的 `--dry-run` 命令示例，在技能的 `scripts` 目录执行；示例使用导出的账号名和默认房间，不发消息。使用随机端口时，服务重启后需核对地址。

## 配置与校验

**令牌即账号，房间挂在账号下**。旧版全局 `[noticer]` 的 `auth_token`、`direct_token`、`default_bridge` 与全局 `rooms` 不再解析，也不会迁移到新结构；旧 TOML 里的这些字段会被 serde 忽略。需要按新结构在启用中的 `[[bridges]]` 条目下配置 `[bridges.noticer]`：

```toml
[noticer]
enabled = true
host = "127.0.0.1"          # 默认仅回环；发送、提问与私有状态要求 Bearer 令牌
port = 10020                # 0 可让系统分配临时端口
queue_capacity = 256        # 每个账号独立的有界队列容量
send_timeout_seconds = 60.0 # 超时返回 504 outcome_unknown，不自动重发
retry_attempts = 3          # 含首次尝试；只重试明确失败
retry_delay_seconds = 1.0
max_body_size_bytes = 75497472
max_image_size_bytes = 8388608
max_image_count = 9
max_total_image_size_bytes = 50331648
max_queued_image_bytes = 134217728
idempotency_ttl_seconds = 600
idempotency_max_entries = 2048

[[bridges]]
name = "main"
url = "ws://127.0.0.1:3000"
private_key = "…64 位十六进制…"

[bridges.noticer]
token = "请换成强随机令牌"
allow_direct = false  # 仅按已配置的房间别名发送或提问

[bridges.noticer.rooms.notice]
room_id = -123456
description = "提醒群"
```

校验规则：`enabled = false` 时忽略全部 Noticer 字段；启用时 `host` 不能为空白，至少一个启用账号配置非空令牌，令牌去首尾空白后非空、不含控制字符且长度不超过 1024，并在启用账号间唯一；配置了房间的账号必须有令牌；房间名非空且无首尾空白，`room_id` 非零；启用账号的稳定标识不得重复；`queue_capacity`、超时、重试、图片/队列/幂等限额须落在硬上限内，且单图上限 ≤ 单次多图总上限 ≤ 队列图片字节上限（`max_image_count` 1–32、`retry_attempts` 1–16、`queue_capacity` 1–4096 等）。令牌在 `Debug` 输出中脱敏，日志与响应均不输出令牌。`IcaCfg::validate_private_keys` 只校验 Bridge 私钥，不再因 Noticer 规则失败；Noticer 独立校验失败只更新 Noticer 状态。

## HTTP 端点

错误响应统一为 `{"status":"error","error":{"code","message"},"request_id"}`，401 带 `WWW-Authenticate: Bearer`。

- `GET /`、`GET /health`、`GET /ready`：说明与免鉴权摘要；`/ready` 要求至少一个账号就绪且队列可用。
- `GET /status`、`GET /config`：需 Bearer，只返回该令牌账号自己的房间、队列、限额与连接状态，不含令牌或其它账号信息。
- `POST /v1/send`（`room` 房间名只在当前令牌账号的 `rooms` 查）、`POST /v1/send/direct`（`room_id` 必须在当前账号完整已加入房间目录内）。字段：`room`/`room_id`、`message`、`image`、`image_base64`、`images`、`image_type`、`as_sticker`；支持 PNG/JPEG/GIF/WebP 且按文件头校验 MIME。成功返回 `{"status":"ok","request_id","room"|"room_id"}`。
- 就绪条件为鉴权成功 + 在线 + 登录身份确认 + `setAllRooms` 同步完整目录；未就绪返回 503 `client_not_ready`，目标不在目录返回 404 `room_not_found`。目录与句柄来自 Bridge 原始事件旁路，不依赖界面房间快照。
- 每个账号有独立的有界队列与图片字节预算，单账号过载只让该账号的新请求返回 503 `queue_unavailable`（带 `Retry-After: 1`）；同一账号有序发送，其他账号并行不受影响。超时返回 504 `outcome_unknown` 且不重发；重试只覆盖明确失败。`Idempotency-Key` 同键同内容共享同一任务结果与 `request_id`，同键不同内容返回 409 `idempotency_conflict`，记录只在内存里按 TTL 过期。
- `POST /v1/ask`、`POST /v1/ask/direct`：目标/消息字段与发送相同，另可带 `responders`（QQ 白名单数组）与 `timeout_seconds`（默认 300，最大 86400）；成功返回 `ask_id`。同账号同房间同时只允许一个未决提问，第二个返回 409 `ask_pending`；不同房间/账号可并行。待答记录每账号最多 32 条、全局最多 256 条，超限返回 429 `too_many_asks`（旧终态会先被淘汰）。
- `GET /v1/asks/{id}`：即时完整快照 `{"ask_id","state","expires_at","answer"?}`；`state` 为 `pending`/`answered`/`expired`/`cancelled`，`answered` 的 `answer` 含 `text/sender_id/sender_name/room_id/message_id/answered_at`。
- `GET /v1/asks/{id}/events`：按提问的 SSE。连接先推当前完整快照，变化推完整快照（`event: state`，`data` 为完整状态 JSON），answered/expired/cancelled 终态发送后关闭流；已 answered 后重连立即收到终态再关闭。不支持 `?wait`、全局流或 `Last-Event-ID` 补发。
- `POST /v1/asks/{id}/cancel`：取消未决提问并唤醒 SSE；终态取消幂等返回当前快照。

## 回复匹配与限制

Noticer 先通过机器人自发的 `addMessage` 回显绑定本次提问的远端 `msg_id`（发图/贴纸同样需要绑定，因为发送回执不含 `msg_id`）；群聊只认 `reply.msg_id` 等于被绑定提问消息 ID 的回复，私聊认待答期间对端（`sender_id` 不等于自身 UIN）的下一条消息；`responders` 只收名单内 QQ；系统、撤回、隐藏消息与自发回显不算回复；首个有效回复定案，后续忽略；过期或取消后的回复丢弃。回复原文只保存在内存快照里供查询，不写日志。队列、幂等记录、待答记录与答案全都不落盘，进程退出即清空。

限制：只保留确认契约中的严格发送/提问端点，不再提供旧版 `POST /send` 宽容解析与全局默认 Bridge；不提供无头常驻进程，非 Windows/托盘不可用环境无法在关闭主窗后继续服务；Noticer 与 CPUI 共用账号 runtime，连接断开、账号注销或进程退出会停止对应发送任务并清理在途回执，SSE 与待答记录随服务生命周期释放。

## 进度上报技能

仓库内提供适配 CPUI 进程内 Noticer 的进度上报技能：[skills/noticer-progress/SKILL.md](../skills/noticer-progress/SKILL.md)。脚本按 bridge 读取本地令牌并通过 `--bridge` 选择账号，支持进度/图片/渲染交付，以及 `--ask` 提问后用 SSE 等待 QQ 回复；本地配置格式、路由与错误处理见[配置参考](../skills/noticer-progress/references/configuration.md)。令牌只保存在本机配置目录，不写入仓库。
