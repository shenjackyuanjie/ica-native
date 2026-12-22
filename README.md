# ica-native

Icalingua 桌面客户端的 Rust 原生实现。

> 最初是 [shenbot](https://github.com/shenjackyuanjie/icalingua-bridge-bot) 的客户端版本，因此技术栈几乎是从那边复制过来的。

默认分支为 `main`。默认构建 CPUI 桌面客户端，Cargo 包名与本地可执行文件名均为 `ica-native`（当前版本 0.2.10-rc.11）。发行产物和历史变更见 [GitHub Releases](https://github.com/shenjackyuanjie/ica-native/releases) 与[更新日志](CHANGELOG.md)。

## 项目结构

本仓库是 Rust 2024 workspace：

- `cpui/`：默认成员 `ica-native`，CPUI 桌面客户端。界面使用 crates.io 发布的 CPUI 0.4.3 以 CPU 软件绘制，不依赖 GPU 图形后端。
- `ica-core/`：Socket.IO 协议核心与共享 WAV 编解码。
- `ica-config/`：`ica_native.toml` 配置模型（Bridge、Noticer、主窗几何与 CPUI 偏好）、统一数据路径与一次性数据迁移。
- `skills/`、`docs/`：Noticer 上报技能与开发文档。

功能对照见 [CPUI 与 ICA 桌面版对照](docs/cpui-parity.md)。旧滚轮倍率与光标修复的来历见 [CPUI fork 补丁记录](docs/cpui-fork.md)。

## 安装与构建

需要 Rust 工具链（Cargo；Bridge 传输依赖要求 Rust 1.95 或更新；本项目验证使用 stable 1.100.1）。在仓库根目录执行：

```powershell
cargo build --release
# Windows 产物：target\release\ica-native.exe
# Linux / macOS 产物：target/release/ica-native
```

首次构建需要联网获取依赖；依赖已缓存时可加 `--offline --locked`。也可以直接用 `cargo run --release -- <参数>` 运行，见下节。

### 应用内更新

Windows x64 / ARM64 和 Linux 便携版打开「偏好设置 → 关于 → 软件更新」，依次点击「检查更新」「更新」「重启并更新」。检查和下载只会在点击后访问官方 GitHub；用发布资产登记的长度和 SHA-256 核对下载内容，不依赖 Bridge。正式版只接收新正式版，预发布可接收较新的预发布或正式版，不降级。Linux 按本机架构选择独立 ELF；由包管理器安装、无原位写入权限或没有匹配附件时，继续用包管理器或发布页更新。macOS ARM64 支持检查并打开发布页，暂不原位更新。

新程序写回原位置，旧程序保留在同目录，文件名形如 `ica-native.previous-0.2.10-rc.6`（Windows 追加 `.exe`）。Linux 保留普通文件权限，替换前需要能在同目录创建备份。校验不符或备份已存在时不会覆盖；需要手动回退时，退出客户端，保留新程序后将旧备份恢复为原文件名。重启保留实际选中的连接配置或离线模式；更新不改账号配置和历史库。

发布 CI 构建 Windows x64、Windows ARM64、Linux x64 和 macOS ARM64。附件名都包含平台、架构与版本，不再单独上传固定名 `ica-native.exe`。Linux 和 macOS 首次下载需要 `chmod +x`；macOS 提供未签名的终端启动产物，不提供签名安装包。参见[发布流程](docs/releasing.md)。

## 启动与运行

```powershell
cargo run --release                                # 连接默认配置
cargo run --release -- --config "D:\path\ica_native.toml"
cargo run --release -- --offline                   # 离线演示
```

`cargo run --release -p ica-native` 可显式指定包名。注意 `cargo run --offline` 里的 `--offline` 属于 Cargo；要给客户端传离线模式，必须写在 `--` 之后（例如 `cargo run --offline --release --locked -- --offline`）。

构建后的客户端用法：

```text
ica-native                                         # 连接默认配置
ica-native --config <TOML>                         # 或 --bridge <TOML>（兼容别名）
ica-native --offline                               # 离线演示，兼容 offline、--demo
ica-native --read-only <账号或.db 路径>            # 只读打开本地历史库
ica-native --offline <账号或.db 路径>              # 同上，兼容 offline <目标>
```

有 `--config <路径>` / `--bridge <路径>` 或非空的 `ICA_NATIVE_CONFIG` 时，按指定路径打开。否则先找当前工作目录里的 `ica_native.toml`，没有再找程序旁边的同名文件。从 PowerShell、PowerToys Run、资源管理器或快捷方式启动时，工作目录可以不同；把配置放在程序旁边即可作为备用。`--config` 与 `--bridge` 只用于正常连接，不能和 `--offline`、`--read-only` 同时使用。

### 连接模式

无参数或双击启动会直接尝试连接配置中所有启用的 Bridge。CPUI 按完整 `ica_config::IcaCfg` 解析选定文件，并校验启用 Bridge 的地址与私钥：地址须包含主机，支持 `http://`、`https://`、`ws://` 和 `wss://`，CPUI 不改写协议、路径或查询参数。内部事件与会话按启用顺序生成的数字序号路由，重复的展示名称不影响路由；错误提示不回显地址或私钥片段。

找不到配置，或配置解析、校验失败时，启动页显示原因以及重试、重新选择入口，不会自动创建配置，也不会静默改连其他配置。启动页按 `Ctrl+O` 可手选 TOML 并确认连接；尚无可用账号和会话时可停止连接返回。启动页的「编辑配置」只编辑当前选中的 TOML，保存前校验语法、Bridge 私钥与端点，写入临时文件并校验通过后才原子替换，失败不改原文件；重新连接后生效。

#### 从 0.1 迁移配置

看到「检测到 0.1 旧版配置」时，点「迁移旧版配置」，核对两条路径后点「备份并迁移」。以 `ica_native.toml` 为例，新配置沿用原文件名，原文件（含注释）原样保留为同目录的 `ica_native.toml.bak`。已有同名备份时请先移走旧备份；文件如果在确认前被外部修改，请重新选择、核对后再试。迁移完成后再点「确认连接」。

Bridge 条目、主窗几何及有明确对应的偏好会保留；已废弃的渲染器、缓存设置、全局 Noticer 令牌和房间只留在备份中。旧 `[custom_chat]` 以及 `[ui_setting]` 中可对应的偏好会迁入 `[cpui.bridge]`，不会覆盖已经有的新版偏好。旧 CPUI TOML 中已知的历史加载、贴图排序和缩放别名也可经此入口转换。备份含原有私钥，请勿分享。要回退旧客户端，可先保留新配置，再把 `.bak` 恢复为原文件名。

Noticer 配置独立校验：Noticer 出错只阻止 Noticer 启动，并在状态行/日志提示，不影响 Bridge 连接与聊天。

**账号连接配置除偏好保存、手动编辑、确认迁移和注销外不会被改写；聊天不是只读的。** 真实模式下发送会提交给真实 Bridge；结果不明时请先核对聊天记录，避免重复发送。若提示「登录账号已变更，该连接已停止，请重新启动连接」，请确认 Bridge 当前登录账号，退出后用 `--config` 或 `--bridge` 重新启动。

### 离线演示与只读历史库

只有显式 `--offline`（或 `offline`、`--demo`）或在启动页点「离线体验」才进入离线演示：使用内置模拟会话，不连接 Bridge，也不对外发送。

离线演示，以及 `--read-only <账号或 .db 路径>` / `--offline <账号或 .db 路径>` 打开的本地历史库，也按同样的选址顺序读取并保存 `[cpui.demo]` 偏好与主窗初始尺寸：

- 配置缺失、损坏或校验失败时，离线演示仍可使用，不创建或覆盖原文件；偏好仅本次运行生效，并在偏好设置中提示。
- 只读历史库打不开时停在启动页显示原因，可改选配置文件或进入离线演示，不会新建空库顶替；只读模式下不写入历史库，也不能发送或执行会改动消息的操作。

## 配置与兼容

`ica_native.toml` 由 `ica-config` 中的 `IcaCfg` 定义，当前只保留以下结构：

| 顶层键 | 作用 |
| --- | --- |
| `lang` | 可选界面语言，供 CPUI「跟随配置」使用。 |
| `[[bridges]]` | 一个或多个 Bridge 账号条目，字段见下。 |
| `[screen]` | CPUI 主窗初始几何：只有 `width`、`height`、`centered`。 |
| `[noticer]` | 进程内 Noticer 全局配置；具体令牌与房间挂在各 Bridge 条目下。 |
| `[cpui.demo]` / `[cpui.bridge]` | CPUI 离线演示/只读与真实连接模式各自的完整偏好快照。 |

最小可用配置只需要一个启用的 Bridge：

```toml
lang = "zh-CN" # 可选：CPUI 界面与「跟随配置」的默认语言

[[bridges]]
name = "main"
url = "ws://127.0.0.1:3000"
private_key = "<替换为 64 位十六进制 Ed25519 私钥>"
enable = true # 省略时默认 true
```

- `[[bridges]]` 还可以设置 `allow_protocol_mismatch`（允许协议版本不一致）与 `[bridges.noticer]`（见下文进程内 Noticer）。
- `[screen]` 的 `width`、`height` 为逻辑像素，默认 `1180.0`、`780.0`；`centered` 默认 `true`。CPUI 启动时从原始 TOML 读取显式字段，字段缺失或宽高不是有限正数时分别回退默认值，只影响主窗初始几何，不保存运行中的窗口大小。
- 偏好保存经 `ConfigStore` 原子写回整份配置，只保留 `IcaCfg` 的上述当前结构；顶层未知字段会被 serde 忽略，并在下一次偏好保存时移除。`[cpui.<mode>]`、`display`、`reading` 使用严格字段校验，未知键会导致配置解析失败。启动页配置编辑器保存的是用户编辑的原始文本，不经过重新序列化。

### CPUI 偏好与语言

`[cpui.demo]` 用于离线演示和只读历史库，`[cpui.bridge]` 用于真实连接。两段结构相同，都是完整的 `Settings` 快照；省略的字段使用当前 CPUI 默认值。

```toml
[cpui.bridge]
send_key = "CtrlEnter"
hide_images = false

[cpui.bridge.display]
dark = true
zoom = "110"

[cpui.bridge.reading]
density = "Comfortable"
optimize_method = "scroll"
sticker_sort = "newest"

[cpui.bridge.relation_network]
max_labels = 350
```

当前 `[cpui.<mode>]` 字段：

- 顶层：`lang`（默认 `Config`；可选 `zh-CN`、`zh-TW`、`en-US`、`ja-JP`、`ko-KR`）、`display`、`send_key`（`Enter` 默认、`CtrlEnter`、`ShiftEnter`）、`reading`、`hide_previews=false`、`hide_images=false`、`hide_avatars=false`、`hide_rail=false`、`hide_badges=false`、`count_messages=false`、`alerts`（`Off` 默认、`Direct`、`All`）、`quiet_nights=false`、`download_dir=""`、`relation_network`。
- `display`：`dark`（省略即跟随系统，或 `true`/`false`）、`ica_black=false`、`ica_white=false`、`zoom`（默认 `"100"`，取值 `"80"`、`"90"`、`"100"`、`"110"`、`"125"`、`"150"`、`"175"`、`"200"`）、`font`（默认 `"System"`，也接受 `"Normal"`、`"Large"` 或子表 `[cpui.<mode>.display.font]` 下的 `Pixels = 15`）、`reduce_motion=false`、`high_contrast=false`。
- `reading`：`density`（`Comfortable` 默认、`Compact`、`Plain`、`Qq2008`）、`avatar_shape`（`Circle` 默认、`Rounded`）、`merge=true`、`compact_avatars=false`、`extra_gap=0`、`disable_links=false`、`pangu_spacing=false`、`quit_on_close=false`、`carry_draft=true`、`left_align_self=false`、`hide_speaker_avatar=false`、`manual_images=false`、`original_images=false`、`single_image=false`、`disable_gestures=false`、`notify_level=3`（1–5）、`mute_all=false`、`sort_priority=false`、`clean_group_names=false`、`pangu_send=false`、`sticker_sort`（`default` 默认、`newest`、`oldest`）、`sticker_panel`（`dialog` 默认、`bottom`）、`optimize_method`（`scroll` 默认、`none`，只有这两档）、`show_unread_badge=false`、`disable_type_detection=false`、`hide_videos=false`、`select_marks_read=false`、`image_quality`（`Original` 默认、`High`、`Standard`）、`disable_super_face=false`、`fetch_history_on_open=true`、`fetch_history_on_start=false`、`silent_fetch_history=false`、`system_image_viewer=false`、`system_video_player=false`。
- `relation_network`：`max_visible_nodes=2500`、`max_visible_nodes_focused=6000`、`max_drawn_links=2500`、`max_drawn_links_focused=6000`、`max_labels=350`、`auto_hide_labels_node_threshold=2000`、`auto_hide_acquaintance_node_threshold=10000`、`auto_hide_stranger_node_threshold=50000`、`force_repulsion_strength=0.32`、`force_friend_link_length=1.05`、`force_group_link_length=2.40`、`force_group_member_link_length=0.28`。

加载与保存按模式独立进行：

- 对应 `[cpui.<mode>]` 存在时直接应用其中字段，省略子项使用当前默认值；不存在时整段使用 `Settings` 默认值。首次通过「应用」「完成」或快捷开关保存时只写出当前模式段，不会预填或改写另一模式段。
- 配置缺失、损坏或校验失败时不创建或覆盖原文件，偏好仅本次运行生效并在偏好设置中提示；连接模式还会保守地暂停头像加载与聊天图片自动请求。
- 在偏好设置点「应用」或「完成」时，当前草稿应用到运行态并写入配置；取消、`Esc` 或直接关闭只丢弃尚未应用的草稿，不写盘，已经应用或由顶栏、侧栏快捷开关立即保存的更改不回滚。
- 保存前会确认磁盘配置仍是读取或上次写入的内容，发现外部修改则拒绝覆盖；保存失败只提示，不回滚运行态。
- 旧版 CPUI JSON 偏好文件（原 `%LOCALAPPDATA%\ica-cpui\preferences\demo.json` 或 `bridge.json`）不再读取、迁移或改写；磁盘上残留的文件会被忽略，偏好只来自当前 `[cpui.<mode>]` 段或默认值。

界面语言默认跟随配置顶层 `lang`（`zh-CN`、`zh-TW`、`en-US`、`ja-JP`、`ko-KR`）；在偏好中手动选择语言优先于 `lang`，选回「跟随配置」即取消覆盖。

## 进程内 Noticer（发送与提问上报）

CPUI 把 Noticer 挂在桌面进程内运行，不提供单独的无头入口。它利用托盘常驻时仍存活的事件循环与 Tokio runtime：主窗隐藏到托盘期间 `App::update`/waker 继续应用 Bridge 事件，Noticer 不依赖窗口绘制。Windows 上托盘图标可用且「关闭主窗口后驻留系统托盘」开启时，关闭主窗后仍可收发；非 Windows 或托盘不可用时关闭主窗即退出进程，Noticer 随之停止（没有独立守护进程）。配置错误、端口占用或任务异常只更新启动页/状态行提示并记日志，不会退出程序，也不会挡住正常聊天连接。

**令牌即账号，房间挂在账号下**。旧版全局 `[noticer]` 的 `auth_token`、`direct_token`、`default_bridge` 与全局 `rooms` 不再解析，也不会迁移到新结构；旧 TOML 里的这些字段会被 serde 忽略。需要按新结构在启用中的 `[[bridges]]` 条目下配置 `[bridges.noticer]`：

```toml
[noticer]
enabled = true
host = "127.0.0.1"          # 默认仅回环；所有端点始终要求 Bearer 令牌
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

[bridges.noticer.rooms.notice]
room_id = -123456
description = "提醒群"
```

校验规则：`enabled = false` 时忽略全部 Noticer 字段；启用时 `host` 不能为空白，至少一个启用账号配置非空令牌，令牌去首尾空白后非空、不含控制字符且长度不超过 1024，并在启用账号间唯一；配置了房间的账号必须有令牌；房间名非空且无首尾空白，`room_id` 非零；启用账号的稳定标识不得重复；`queue_capacity`、超时、重试、图片/队列/幂等限额须落在硬上限内，且单图上限 ≤ 单次多图总上限 ≤ 队列图片字节上限（`max_image_count` 1–32、`retry_attempts` 1–16、`queue_capacity` 1–4096 等）。令牌在 `Debug` 输出中脱敏，日志与响应均不输出令牌。`IcaCfg::validate_private_keys` 只校验 Bridge 私钥，不再因 Noticer 规则失败；Noticer 独立校验失败只更新 Noticer 状态。

HTTP 端点（错误体统一为 `{"status":"error","error":{"code","message"},"request_id"}`，401 带 `WWW-Authenticate: Bearer`）：

- `GET /`、`GET /health`、`GET /ready`：说明与免鉴权摘要；`/ready` 要求至少一个账号就绪且队列可用。
- `GET /status`、`GET /config`：需 Bearer，只返回该令牌账号自己的房间、队列、限额与连接状态，不含令牌或其它账号信息。
- `POST /v1/send`（`room` 房间名只在当前令牌账号的 `rooms` 查）、`POST /v1/send/direct`（`room_id` 必须在当前账号完整已加入房间目录内）。字段：`room`/`room_id`、`message`、`image`、`image_base64`、`images`、`image_type`、`as_sticker`；支持 PNG/JPEG/GIF/WebP 且按文件头校验 MIME。成功返回 `{"status":"ok","request_id","room"|"room_id"}`。
- 就绪条件为鉴权成功 + 在线 + 登录身份确认 + `setAllRooms` 同步完整目录；未就绪返回 503 `client_not_ready`，目标不在目录返回 404 `room_not_found`。目录与句柄来自 Bridge 原始事件旁路，不依赖界面房间快照。
- 每个账号有独立的有界队列与图片字节预算，单账号过载只让该账号的新请求返回 503 `queue_unavailable`（带 `Retry-After: 1`）；同一账号有序发送，其他账号并行不受影响。超时返回 504 `outcome_unknown` 且不重发；重试只覆盖明确失败。`Idempotency-Key` 同键同内容共享同一任务结果与 `request_id`，同键不同内容返回 409 `idempotency_conflict`，记录只在内存里按 TTL 过期。
- `POST /v1/ask`、`POST /v1/ask/direct`：目标/消息字段与发送相同，另可带 `responders`（QQ 白名单数组）与 `timeout_seconds`（默认 300，最大 86400）；成功返回 `ask_id`。同账号同房间同时只允许一个未决提问，第二个返回 409 `ask_pending`；不同房间/账号可并行。待答记录每账号最多 32 条、全局最多 256 条，超限返回 429 `too_many_asks`（旧终态会先被淘汰）。
- `GET /v1/asks/{id}`：即时完整快照 `{"ask_id","state","expires_at","answer"?}`；`state` 为 `pending`/`answered`/`expired`/`cancelled`，`answered` 的 `answer` 含 `text/sender_id/sender_name/room_id/message_id/answered_at`。
- `GET /v1/asks/{id}/events`：按提问的 SSE。连接先推当前完整快照，变化推完整快照（`event: state`，`data` 为完整状态 JSON），answered/expired/cancelled 终态发送后关闭流；已 answered 后重连立即收到终态再关闭。不支持 `?wait`、全局流或 `Last-Event-ID` 补发。
- `POST /v1/asks/{id}/cancel`：取消未决提问并唤醒 SSE；终态取消幂等返回当前快照。

回复匹配：Noticer 先通过机器人自发的 `addMessage` 回显绑定本次提问的远端 `msg_id`（发图/贴纸同样需要绑定，因为发送回执不含 `msg_id`）；群聊只认 `reply.msg_id` 等于被绑定提问消息 ID 的回复，私聊认待答期间对端（`sender_id` 不等于自身 UIN）的下一条消息；`responders` 只收名单内 QQ；系统、撤回、隐藏消息与自发回显不算回复；首个有效回复定案，后续忽略；过期或取消后的回复丢弃。回复原文只保存在内存快照里供查询，不写日志。队列、幂等记录、待答记录与答案全都不落盘，进程退出即清空。

限制：只保留确认契约中的严格发送/提问端点，不再提供旧版 `POST /send` 宽容解析与全局默认 Bridge；不提供无头常驻进程，非 Windows/托盘不可用环境无法在关闭主窗后继续服务；Noticer 与 CPUI 共用账号 runtime，连接断开、账号注销或进程退出会停止对应发送任务并清理在途回执，SSE 与待答记录随服务生命周期释放。

仓库内提供适配 CPUI 进程内 Noticer 的进度上报技能：[skills/noticer-progress/SKILL.md](skills/noticer-progress/SKILL.md)。脚本按 bridge 读取本地令牌并通过 `--bridge` 选择账号，支持进度/图片/渲染交付，以及 `--ask` 提问后用 SSE 等待 QQ 回复；本地配置格式、路由与错误处理见[配置参考](skills/noticer-progress/references/configuration.md)。令牌只保存在本机配置目录，不写入仓库。

## 数据目录与一次性迁移

运行数据统一落在平台本地数据根（默认目录）：

- Windows：`%LOCALAPPDATA%\ica-native`
- Linux：`$XDG_DATA_HOME/ica-native`，否则 `~/.local/share/ica-native`
- macOS：`~/Library/Application Support/ica-native`

目录布局：

- `groups/<account-key>.json`（演示为 `demo.json`）：CPUI 本地分组覆盖。
- `shortcuts.json`、`assistant.json`：快捷会话与群助手折叠状态。
- `lock.json`：本机口令锁记录（只保存加盐哈希）。
- `drafts/<account-key>/<room-id>.json` 与 `drafts/<account-key>/carry.json`：按账号与协议会话号保存的草稿，以及开启「切会话平移草稿」时使用的账号级携带文件。
- `stickers/`：本地贴图唯一根，可含一层分类目录。
- `data/databases/<uin>.db`：本地历史库（SQLite，运行时可能伴生 `-wal`/`-shm`/`-journal`）。
- `room_downloads.json`：按会话自动下载规则。
- `logs/ica-native.log.<日期>`：按日滚动的应用日志；用 `ICA_NATIVE_LOG` 或 `RUST_LOG` 设置过滤级别（默认 `info`，例如 `ICA_NATIVE_LOG=debug`），文件不可写时退回标准错误。
- `.migrations/<component>.done`：一次性迁移的类别完成标记。

路径与环境变量优先级：

- `ICA_NATIVE_DATA_DIR` 是显式总根，优先级最高；设置后所有类别落在该根下，且不自动从任何默认旧目录导入。
- 未设总根时，已弃用的旧模块变量仍可单独覆盖并保持原语义：`ICA_CPUI_GROUPS_DIR`（其上一级也承载 `shortcuts.json` / `assistant.json`）、`ICA_CPUI_LOCK_DIR`、`ICA_CPUI_DRAFTS_DIR`、`ICA_CPUI_PREFERENCES_DIR`（仅决定旧 `room_downloads.json` 的位置；旧偏好 JSON 已不再读取）、`ICA_CPUI_DATA_DIR`、`ICA_CPUI_STICKERS_DIR`。被显式覆盖的类别不参与自动迁移，也不写新根。
- 默认下载目录：Windows 为 `%USERPROFILE%\Downloads\ica-native`，非 Windows 为临时目录下的 `ica-native-downloads`。优先级为偏好 `download_dir` > `ICA_NATIVE_DOWNLOADS_DIR` > 旧 `ICA_CPUI_DOWNLOADS_DIR` > 默认目录。
- 系统图片查看器的临时副本写入临时目录 `ica-native-images`。

### 一次性迁移

以默认数据根启动时，会在读取任何状态（包括应用锁）之前执行迁移，从旧 CPUI 根（Windows `%LOCALAPPDATA%\ica-cpui`；其他平台 `$XDG_DATA_HOME` 或 `~/.local/share` 下的 `ica-cpui`）复制缺失数据到新根：

- 只复制、不移动、不删除、不改写旧源；目标已存在一律保留目标；不跟随符号链接；损坏内容（含 `lock.json`）原样复制，锁记录迁移后仍保持锁定或损坏恢复路径。
- 每个类别完成后写入 `<data-root>/.migrations/<component>.done`；失败类别不写标记并在下次启动重试；完成后用户在新根删除或修改的文件不会复活。
- SQLite 历史库连同 `-wal`/`-shm`/`-journal` 附属文件复制；目标已有同名主库时整个库让位给目标。
- 贴图最终根为 `<data-root>/stickers`，未完成时按候选顺序去重导入：旧 `ica-cpui/stickers` > TOML `sticker_path` > Icalingua++ stickers 目录 > 0.1.x 使用的数据目录（Windows `%APPDATA%\ica-native\stickers`；Linux 为 `$XDG_DATA_HOME` 或 `~/.local/share` 下的 `ica-native/stickers`；macOS 为 `~/Library/Application Support/ica-native/stickers`）。只复制合法文件名的一层根文件与一层分类文件，扩展名限 png/jpg/jpeg/gif/webp，单文件不超过 16 MiB；跳过隐藏项、临时文件、更深层级与符号链接。`sticker_path` 已不属于 `IcaCfg`、常规加载与偏好保存会忽略并移除它，但在这项一次性迁移尚未完成时，迁移器仍会从原始 TOML 局部读取该遗留字符串作为候选（配置文件取显式 `--config`/`--bridge`，否则默认配置路径）；迁移完成后再改它不会生效。

**分组语义**：Bridge 下发的 `setAllChatGroups` 是基线；在 CPUI 编辑并保存后生成本地覆盖并优先显示，不回写 Bridge；「恢复默认分组」删除本地覆盖并回到最新服务器/演示分组。只迁移 `ica-cpui/groups` 中的 CPUI 本地覆盖。

## 使用说明

### 会话、托盘与桌面

Windows 上，连接并取得会话后关闭主窗口默认隐藏到系统托盘，原进程继续接收消息。左键图标恢复，右键选择「退出」彻底退出；在任意 CPUI 窗口按 `Ctrl+Q`（macOS 为 `Cmd+Q`）也会保存草稿并完全退出，不受托盘驻留影响。可在「偏好设置 → 常用」关闭「关闭主窗口后驻留系统托盘」。离线演示、连接页或托盘不可用时关闭主窗正常退出。

会话列表直接使用 Bridge 下发的末条摘要，不逐群拉取聊天记录。群聊默认在群头像右下显示最后发言人，发言人名和正文分色；可在「偏好设置 → 外观」关闭叠头像。连接模式确认登录身份后按需向 QQ 官方头像服务请求视口附近头像（3 并发、192 内存槽、单张最多 96×96），关闭「加载可见头像」会取消请求并清空缓存，重启后保持关闭。离线演示使用内置插画。顶栏与成员资料支持群公告、群文件、群相册、群精华、通讯录、群管理与成员操作；群相册使用系统浏览器并依赖浏览器侧登录。

### 偏好、输入与媒体

偏好设置（`Ctrl+,`）可弹出为独立窗口，支持外观与高对比度、语言（简繁英日韩/跟随配置）、缩放八档、字号、密度（舒适/紧凑/纯文本/QQ 2008）、发送快捷键、通知范围与级别、夜间免打扰、历史加载策略（上滚自动加载或关闭）、启动/切换会话自动拉取历史、静默拉取、系统图片查看器与系统视频播放器、贴图排序与面板布局、发送图片质量、减少动效、禁用超级表情、托盘驻留等。点「应用」保存并继续编辑，点「完成」保存并关闭；取消、`Esc` 或关闭未应用的草稿不写盘。

输入区支持草稿落盘（按账号与协议会话号，重启恢复；切换、关闭、注销前 flush；单份损坏只忽略该份），默认开启切会话平移草稿。还支持多图发送与预览移除、引用/提及、语音录制发送、转发卡片、消息操作（防撤回显示原消息、编辑重发、多选等）、会话内与全局搜索、相册以及独立窗口的关系网。

### 本地历史库

本地历史库在真实连接时按账号把房间、分组快照和消息事件镜像进 SQLite（`<data-root>/data/databases/<uin>.db`）；`--offline <账号或 .db 路径>` / `--read-only <账号或 .db 路径>` 只读打开并支持翻页与墓碑。仅支持嵌入式 SQLite 只读，暂无偏好页开关，不自动定位 Electron 数据目录。

## 开发与测试

测试组织、命令与人工复查见 [测试指南](docs/testing/README.md)。在仓库根目录常用：

```powershell
# 默认测试 CPUI（package ica-native）；三个 crate 的全量测试见下一条
cargo test --offline --locked
cargo test --offline --locked --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --offline --locked -- -D warnings
```

默认 `cargo test --offline --locked` 只运行 CPUI；`--workspace` 同时运行 CPUI、`ica-core`、`ica-config`。离线参数要求依赖已缓存，去掉 `--offline --locked` 可在联网环境获取依赖。CPUI 当前依赖与历史补丁记录见 [CPUI fork 补丁记录](docs/cpui-fork.md)。

## 致谢

非常感谢以下 AI 在开发过程中的贡献（排名不分先后，想起来谁是谁）：

- Kimi K2 thinking
- Kimi K2.5
- Kimi K3
- GPT 5.2
- GPT 5.5
- GPT 5.6 Sol
- GPT 5.6 Luna
- GPT 6 Astra
- GPT 6.1 Sol
- GPT 6.2 Sol
- GPT 6.2 Astra
- GPT 6.3 Astra
- Step 5 Preview
- Step 5
- DeepSeek V4 Flash Preview
- DeepSeek V4 Flash 0731
- DeepSeek V4 Flash Vision Exp
- DeepSeek V4.1 Flash 1017
- DeepSeek V4.1 Flash 1214
- Claude Sonnet 5.5
- Cluade Opus 4.7
- Claude Opus 4.8
- Claude Opus 5.5
- Claude Fable 5 (只用了一次)
- Gemini 4 Hydrogen
- Gemini 4 Neon
- Gemini 4 Helium (其实官方命名方式把4去了，但我觉得就带着也挺好)
