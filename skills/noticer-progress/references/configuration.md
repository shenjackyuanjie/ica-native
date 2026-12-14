# 本地配置与协议行为

脚本从操作系统的本地配置目录读取 `config.toml`：

- Windows：`%LOCALAPPDATA%\noticer-progress\config.toml`
- Linux/macOS：`$XDG_CONFIG_HOME/noticer-progress/config.toml`
- 未设置 `XDG_CONFIG_HOME` 时：`~/.config/noticer-progress/config.toml`

可用 `NOTICER_PROGRESS_CONFIG` 指定另一个配置文件路径；该变量只保存路径，不要在环境变量中保存 Token。

运行 `uv run --no-project --no-cache --python 3.12 <skill-directory>/scripts/report_progress.py --init-config` 可创建模板，已有文件不会被覆盖。

## 配置模板

```toml
[noticer]
# CPUI 进程内 Noticer 的根地址；脚本拼接 /v1/send、/v1/send/direct、/v1/ask 等端点。
url = "http://127.0.0.1:10020"
# 多账号时选择默认 bridge；只有一个带令牌的账号时可省略。
# default_bridge = "main"
timeout_seconds = 10
# 只对明确未入队的 503 用同一 Idempotency-Key 重试；超时和 504 不重发。
retries = 2
ask_timeout_seconds = 300

# 按账号隔离：这里的名称只用于本地文档与 --bridge 选择，令牌必须与 CPUI
# 中对应 [[bridges]] 条目的 [bridges.noticer] token 一致。
[noticer.bridges.main]
token = "请填写 CPUI 为 main 账号配置的强随机令牌"
# 可选：该账号默认发送到的房间别名；不写则每次需用 --room/--group/--room-id。
room = "bot"

[noticer.bridges.second]
token = "另一个账号自己的令牌"
room = "notice"

[render]
binary = "D:/githubs/deepseek/web_craw/target/release/render-md.exe"
config = "D:/githubs/deepseek/web_craw/config.toml"
theme = "dark"
timeout_seconds = 60
```

已有配置没有 `[render]` 时脚本使用上述本机默认值；只有显式传入 `--render` 才会调用 renderer。

## 账号（bridge）与令牌

- `noticer.bridges.<名称>.token` 必填、非空；它与 CPUI 的 `[[bridges]]` 中启用的账号令牌一一对应，令牌即账号。
- 选择顺序：`--bridge <名称>` > `noticer.default_bridge` > 唯一一个账号。配置了多个账号又没有默认或 `--bridge` 时脚本报错，不会猜。
- 脚本只把令牌发给所选账号的请求头 `Authorization: Bearer ...`，不打印令牌，也不在错误信息、dry-run 或日志中回显。`/status` 响应正文在查询失败时不回显，避免带出房间数据。
- CPUI 中应在启用账号的 `[bridges.noticer]` 配置同一枚令牌，并在 `[bridges.noticer.rooms.<别名>]` 配置房间；旧全局 `auth_token/direct_token/default_bridge/rooms` 已失效。
- 房间别名到 `room_id` 的映射以 CPUI 配置为准；脚本不维护第二份映射，也不允许跨账号借用房间或令牌。

## URL 与端点

- `noticer.url` 是 http/https 根地址，可带反向代理前缀（例如 `https://host/prefix`）；脚本拼接 `/status`、`/v1/send`、`/v1/send/direct`、`/v1/ask`、`/v1/ask/direct`、`/v1/asks/{id}`、`/v1/asks/{id}/events`、`/v1/asks/{id}/cancel`。
- 兼容填写到 `/v1/send` 或 `/v1/send/direct` 的旧写法，脚本会自动剥离该后缀；查询参数与 fragment 不接受。
- `timeout_seconds`：单次普通 HTTP 请求（发送、提问创建、状态查询、取消）超时，1–120 秒；不用于 SSE 等待的总期限。
- `retries`：全局脚本配置（0–5 次额外重试，不是按账号独立设置）；POST 发送/提问创建只对明确拒绝且未入队的 HTTP 503 使用，SSE 连接把它作为额外重连次数。

## 路由选择

- 不传路由参数：使用所选账号的 `room` 作为房间别名走 `POST /v1/send`（或 `--ask` 时 `/v1/ask`）；未配置默认房间时要求显式指定路由。
- `--room <名称>`：覆盖本次默认房间，走命名接口；空名称或首尾带空白的错误不会悄悄回退到默认房间。
- `--room-id <ID>`：走 `POST /v1/send/direct`（或 `/v1/ask/direct`），`ID` 必须是非零整数且在该账号完整已加入房间目录内。仍使用该账号同一个令牌。
- `--group <QQ群号>`：用所选账号的令牌请求 `GET /status`，按 `rooms.<别名>.configured == true` 且 `room_id == -abs(群号)` 匹配本账号已配置的房间；同群多别名按名称排序取首项，随后走命名接口。正负群号都只匹配群聊，不匹配私聊；未命中、0 或状态查询失败都不发送，也不回退到默认房间/直连。
- `--resolve-room-id <QQ群号>`：相同匹配逻辑，只输出一个别名，不发送；未命中或失败非零退出。
- `--list-rooms`：用所选账号令牌请求 `/status`，输出该账号可用房间名（不输出 ID、不发送）；输出格式为 `可用房间（bridge名称）：a, b`。
- `--room`、`--group`、`--room-id`、`--resolve-room-id`、`--list-rooms` 互斥；后两项为只读查询，不能与 `--dry-run` 或发送/提问参数组合。

## 发送、重试与超时

- `POST /v1/send`、`POST /v1/send/direct` 的载荷为 `room`/`room_id`、`message`，以及可选的 `image`/`images`；图片对象使用 `base64` 与 `type`，与 CPUI 严格发送契约一致。
- 脚本为每次请求生成一个 `Idempotency-Key`，HTTP 503 重试沿用同一个键和同一份请求体；`noticer.retries` 是全局重试次数，按 `Retry-After`（最多 5 秒）或短退避等待。
- HTTP 504 `outcome_unknown`、除明确 503 外的 5xx、网络超时/断连等结果不确定的失败都不会自动重发；脚本报错退出，需先核对聊天记录再决定是否重新提交。
- `400`/`413` 的配图请求按技能说明降级（有本地图片时保留本地图片，否则降级纯文本）；仅当确实存在渲染图时降级。

## 提问与 SSE

- `--ask` 调用 `POST /v1/ask` 或 `/v1/ask/direct`，载荷在发送字段上追加 `responders`（正整数 QQ 数组，去重保序）与 `timeout_seconds`；返回 `ask_id`。
- 随后脚本读取 `GET /v1/asks/{ask_id}/events`：忽略注释行，按 SSE 空行分帧解析 `data:` 中的完整快照，状态为 `answered`、`expired`、`cancelled` 之一即终态。
- SSE 使用总期限 `提问 timeout_seconds + 15 秒`（提问超时取 `--ask-timeout` 或 `ask_timeout_seconds`，不是 HTTP `noticer.timeout_seconds`）；每次读取都把套接字超时收紧到剩余总期限，持续心跳也不能把等待无限延长。
- SSE 在终态前断开、分块截断（`IncompleteRead`）或网络异常时，使用同一个总期限和全局 `noticer.retries` 做有限次重连（最多 `retries + 1` 次尝试，重连会先收到当前完整快照）；401/403/404 不重试。
- 回复匹配由 CPUI Noticer 完成：群聊只认引用提问消息的回复，私聊认对端在待答期间的下一条消息；`responders` 之外、自发、系统、撤回或隐藏消息不算回复；首条有效回复定案，过期或取消后的回复丢弃。
- `answered` 快照的 `answer` 含 `text/sender_id/sender_name/room_id/message_id/answered_at`；脚本只打印 sender_name（有则显示）与答案原文。
- 同一账号同一房间同时只允许一个未决提问，第二个返回 `409 ask_pending`；记录数超限返回 `429 too_many_asks`；均不自动重试。Ctrl+C 会尽力调用 `POST /v1/asks/{id}/cancel` 后退出 130。

## Markdown 图片渲染

- `binary`：`render-md` 可执行文件，可由 `--render-bin` 单次覆盖。
- `config`：`web_craw` 配置文件，renderer 使用其中 `[render]` 的字号、行距、宽度和字体；相对字体路径按该配置文件目录解析。
- `theme`：`dark`（默认）或 `light`，可由 `--render-theme` 单次覆盖；`timeout_seconds` 为 renderer 超时，1–300 秒。
- 渲染结果最多 9 页、单页 8 MiB、总计 48 MiB；超限整体降级纯文本，不截断。与 `--image` 合计最多 9 张、48 MiB。

## 故障排查

- 已知群号但不知道别名：直接 `--bridge <名称> --group <群号>`；`--list-rooms` 只显示别名，不能据此推断同号私聊。
- `401`：所选账号令牌与 CPUI 不一致；`404 room_not_found` 或 `400 unknown_room`：房间不在该账号配置/目录，检查账号与别名。
- `503 client_not_ready`：该账号需先鉴权成功、在线、身份确认并完成 `setAllRooms` 目录同步；`503 queue_unavailable`：该账号发送队列/图片预算满，脚本会有限重试。
- `409 ask_pending` / `429 too_many_asks`：先等待已有提问结束或终态被淘汰，不要并发创建同房间新提问。
- Windows 中文乱码：通过 `uv run --no-project --no-cache --python 3.12` 运行脚本，不要在 PowerShell 中拼 `curl -d` JSON。
