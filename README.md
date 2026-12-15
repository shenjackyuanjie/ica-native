# ica-native

icalingua but native

> 其实就是 [shenbot](https://github.com/shenjackyuanjie/icalingua-bridge-bot) 的客户端版本
>
> 所以技术栈几乎就是把那边的东西 cp 了一份过来

- 非常感谢以下 AI 在开发过程中的贡献
- 排名不分先后（想起来谁是谁）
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
  - GPT 6.3 Astra
  - DeepSeek V4 Flash Preview
  - DeepSeek V4 Flash 0731
  - DeepSeek V4 Flash Vision Exp
  - DeepSeek V4.1 Flash 1017
  - DeepSeek V4.1 Flash 1214
  - Claude Opus 4.8
  - Claude Fable 5 (只用了一次)
  - Gemini 4 Hydrogen
  - Gemini 4 Neon

## 项目结构

本仓库是 Rust workspace：

- 默认成员 `cpui/`，包名与可执行文件均为 `ica-native`（当前版本 0.2.6），即 CPUI 桌面客户端；
- `ica-core/`：Socket.IO 协议核心与共享 WAV 编解码；
- `ica-config/`：完整 `ica_native.toml` 配置模型、统一数据路径与一次性迁移；
- `vendor/cpui`：通过 `[patch.crates-io]` 使用的 CPUI 0.3.0 vendored 源码。

0.2.2 起原 egui 客户端已移除，CPUI 接管 `ica-native` 包名与默认入口。旧版本发布的 `ica-cpui.exe` 不会被自动覆盖，请改用新构建的 `ica-native.exe`（或 `target/release/ica-native.exe`）。历史版本的更新记录仍保留在 [CHANGELOG](CHANGELOG.md)。功能对照见 [CPUI 与 ICA 桌面版对照](docs/cpui-parity.md)。

## 启动

在仓库根目录执行：

```powershell
cargo run --release
cargo run --release -- --config "D:\path\ica_native.toml"
cargo run --release -- --offline
```

也可以显式指定包名 `cargo run --release -p ica-native`。配置路径按 `--config <路径>`（兼容 `--bridge <路径>`）、非空环境变量 `ICA_NATIVE_CONFIG`、当前工作目录的 `ica_native.toml` 依次确定。

无参数或双击启动会尝试连接配置中所有启用的 Bridge。CPUI 按完整 `ica_config::IcaCfg` 解析选定文件并校验 Bridge 地址与私钥；Noticer 配置独立校验，错误只阻止 Noticer 启动并显示在状态行/日志里，不阻止连接与聊天。找不到或解析/校验失败时显示重试和重新选择入口，不会自动创建配置或静默改连其他配置。`Ctrl+O` 可手选 TOML 后确认连接；尚无可用账号和会话时可停止连接返回。配置编辑器只编辑当前选中的 TOML，保存前校验配置格式、Bridge 私钥与端点，失败不写盘。

显式指定 `--offline`（兼容 `offline`、`--demo`）或在恢复页点「离线体验」才使用模拟会话，不连接 Bridge，也不对外发送。离线演示与 `--read-only <账号或 .db 路径>` / `--offline <账号或 .db 路径>` 仍从同一份 `ica_native.toml` 读取并保存 `[cpui.demo]` 偏好与初始窗口尺寸；配置缺失、损坏或校验失败时保持演示可用，不创建或覆盖原文件，偏好仅本次运行生效并在偏好设置中提示。

Bridge 地址须包含主机，支持 `http://`、`https://`、`ws://` 和 `wss://`。CPUI 不改写协议、路径或查询参数；内部事件与会话按启用顺序生成的数字序号路由，重复名称只影响展示；错误提示不回显地址或私钥片段。**账号连接配置除偏好保存与注销外不会被改写，聊天不是只读的。** 真实模式下发送会提交给真实 Bridge；结果不明时请先核对聊天记录，避免重复发送。若提示「登录账号已变更，该连接已停止」，请确认 Bridge 当前登录账号，退出后用 `--bridge` 或 `--config` 重新启动。

## 配置与兼容

CPUI 读取并校验完整 `ica_native.toml`，偏好保存经 `ConfigStore` 原子写回整份配置：写入 `[cpui.demo]` / `[cpui.bridge]` 两个独立模式段，同步更新与 CPUI 偏好有明确对应关系的旧顶层字段。两段都缺失时按旧 CPUI JSON → 旧 egui 显式字段映射 → 默认值依次回退；已存在的段（即使全是默认值）始终优先。文件被外部修改或损坏时给出警告、不覆盖原文件，当前运行态偏好不丢失。偏好字段、serde 别名与迁移规则保持原有兼容。

以下字段保留解析与回写，但 CPUI **不再应用**（属于旧 egui 客户端）：

- `screen.renderer`、`screen.wgpu_backend`、`screen.vsync`；`screen.width`、`height`、`centered` 仍用于 CPUI 主窗初始尺寸（缺省 1180×780 居中）；
- `ui_setting.clear_search_on_room_select`、`scroll_to_bottom_after_send`、`reedit_draft_conflict_mode`；`auto_fetch_history_on_room_select` 与 `relation_network` 仍有对应 CPUI 偏好；
- `custom_chat` 中没有明确等价映射的 `use_local_image_viewer`、`disable_adaptive_single_panel_mode`、`remove_emoji_in_group_name`、`disable_file_type_selection`、`enable_topic_button`、`hide_group_member_avatar`、`show_message_avatar`；
- `cache_path`、`image_cache_max_bytes`、`disk_image_cache_max_bytes`、`tokio_rt_work_thread`（CPUI 使用自己的内存缓存与固定 runtime 配置）；
- `sticker_path`：**仅作为首次贴图一次性迁移来源**，之后运行时不再覆盖统一贴图根 `<data-root>/stickers`，字段保留但不再生效。

### 已废弃的 Agent 上下文

旧 egui 的内建 Agent 聊天上下文 HTTP 服务与配套全局 `ica-chat-context` skill 已废弃，CPUI 不提供对应服务。`[agent_context]` 顶层配置段不再解析也不参与 Token 联动校验；旧 TOML 中的该段会被 serde 忽略，并在下一次通过 CPUI 保存配置时移除。若仍在使用外部 Agent 工具读取本机已加载消息，需要改用其他获授权方案。

### 进程内 Noticer（发送与提问上报）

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

校验规则：`enabled = false` 时忽略全部 Noticer 字段；启用时至少一个启用账号配置非空令牌，令牌去首尾空白后非空、不含控制字符且长度不超过 1024，并在启用账号间唯一；配置了房间的账号必须有令牌；房间名非空且无首尾空白，`room_id` 非零；启用账号的稳定标识不得重复；超时、重试、图片/队列/幂等限额需落在文档化的硬上限内且层层递增。令牌在 `Debug` 输出中脱敏，日志与响应均不输出令牌。`IcaCfg::validate_private_keys` 只校验 Bridge 私钥，不再因 Noticer 规则失败；Noticer 独立校验失败只更新 Noticer 状态。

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

### 偏好与语言

`[cpui.demo]` 用于离线演示/只读，`[cpui.bridge]` 用于真实连接：

```toml
[cpui.bridge]
send_key = "CtrlEnter"
hide_images = false

[cpui.bridge.display]
dark = true
zoom = "110"

[cpui.bridge.reading]
density = "Comfortable"
sticker_sort = "newest"
```

加载优先级按模式独立判断：已存在对应 `[cpui.<mode>]` 始终以它为准；否则若旧版 CPUI JSON 存在，一次性读取 `%LOCALAPPDATA%\ica-cpui\preferences\demo.json` 或 `bridge.json`（其他平台用 `$XDG_DATA_HOME/ica-cpui/preferences`，可用 `ICA_CPUI_PREFERENCES_DIR` 覆盖）并写回 TOML，旧 JSON 保持不动且迁移后不再读取；否则按旧 egui 配置中显式写出的字段映射默认值，其余使用 CPUI 默认值。旧 JSON 损坏或不可读时保留原文件、提示警告，连接模式暂停头像与聊天图片自动请求，偏好仅本次运行生效。

在 CPUI 点击「完成」保存时同步更新对应 `[cpui.<mode>]` 与有映射关系的旧顶层字段，另一模式尚未保存过时先固化其旧字段映射；取消预览不写盘，保存失败不回滚运行态。默认跟随配置顶层 `lang`（`zh-CN`、`zh-TW`、`en-US`、`ja-JP`、`ko-KR`）；手动选择优先于 `lang`，选回「跟随配置」取消覆盖。

## 数据目录与一次性迁移

运行数据统一落在平台本地数据根（默认目录）：

- Windows：`%LOCALAPPDATA%\ica-native`
- Linux：`$XDG_DATA_HOME/ica-native`，否则 `~/.local/share/ica-native`
- macOS：`~/Library/Application Support/ica-native`

目录布局：`groups/<account-key>.json`（含演示 `demo.json`）、`shortcuts.json`、`assistant.json`、`lock.json`、`drafts/<account-key>/<room-id>.json`、`stickers/`、`data/databases/<uin>.db`、`room_downloads.json`。

优先级：`ICA_NATIVE_DATA_DIR` 总根 > 旧模块变量显式覆盖（保持原语义，已弃用）> 新默认根。旧变量包括 `ICA_CPUI_GROUPS_DIR`、`ICA_CPUI_LOCK_DIR`、`ICA_CPUI_DRAFTS_DIR`、`ICA_CPUI_PREFERENCES_DIR`、`ICA_CPUI_DATA_DIR`、`ICA_CPUI_STICKERS_DIR`；显式总根或旧模块变量覆盖的类别不自动导入、不写新根。默认下载输出为 Windows `%USERPROFILE%\Downloads\ica-native`、非 Windows 临时目录 `ica-native-downloads`，优先级为偏好`download_dir` > `ICA_NATIVE_DOWNLOADS_DIR` > `ICA_CPUI_DOWNLOADS_DIR` > 默认下载目录。系统图片查看器的临时副本位于临时目录 `ica-native-images`。

首次以默认数据根启动时，会在读取任何状态（包括应用锁）之前执行一次性迁移，从旧 CPUI 根（Windows `%LOCALAPPDATA%\ica-cpui`；Unix `$XDG_DATA_HOME` 或 `~/.local/share` 下的 `ica-cpui`）复制缺失数据到新根：

- 只复制、不移动、不删除、不改写旧源；目标已存在一律保留目标；不跟随符号链接；损坏内容（含 `lock.json`）原样复制，锁记录迁移后仍保持锁定或损坏恢复路径；
- 每个类别完成后写入 `<data-root>/.migrations/<component>.done`，失败类别不写标记并在下次启动重试；完成后用户在新根删除或修改的文件不会复活；
- SQLite 历史库连同 `-wal`/`-shm`/`-journal` 附属文件复制；
- 贴图最终根为 `<data-root>/stickers`，未完成时按顺序去重导入：旧 `ica-cpui/stickers` > TOML `sticker_path` > Icalingua++ stickers 目录 > 旧 egui 回退目录（Windows `%APPDATA%\ica-native\stickers`）；只复制合法分类/文件名与 png/jpg/jpeg/gif/webp，跳过隐藏、临时、过深与符号链接；
- 旧 egui 图片磁盘缓存（`%TEMP%\ica_native\image_cache` 等）不再使用，不迁移，可安全清理；旧 egui 草稿、锁、SQLite 历史库原本不存在；
- 设置 `ICA_NATIVE_DATA_DIR` 时不自动从任何默认旧目录导入。

**分组语义**：Bridge 下发的 `setAllChatGroups` 是基线；在 CPUI 编辑并保存后生成本地覆盖并优先显示，不回写 Bridge；「恢复默认分组」删除本地覆盖并回到最新服务器/演示分组。旧 egui 的分组修改已同步回 Bridge，不需要本地迁移；只迁移 `ica-cpui/groups` 中的 CPUI 本地覆盖。

## 使用说明

### 会话、桌面与账号

Windows 上，连接并取得会话后关闭主窗口默认隐藏到系统托盘，原进程继续接收消息。左键图标恢复，右键选择「退出」彻底退出；在任意 CPUI 窗口按 `Ctrl+Q`（macOS 为 `Cmd+Q`）也会保存草稿并完全退出，不受托盘驻留影响。可在「常用」关闭托盘驻留。离线演示、连接页或托盘不可用时正常退出。

会话列表直接使用 Bridge 下发的末条摘要，不逐群拉取聊天记录。群聊默认在群头像右下显示最后发言人，发言人名和正文分色；可在「偏好设置 → 常用」关闭叠头像。连接模式确认登录身份后按需向 QQ 官方头像服务请求视口附近头像（3 并发、192 内存槽、单张最多 96×96），关闭「加载可见头像」会取消请求并清空缓存，重启后保持关闭。离线演示使用内置插画。顶栏/成员资料支持群公告、群文件、群相册、群精华、通讯录、群管理与成员操作；群相册使用系统浏览器并依赖浏览器侧登录。

偏好设置（`Ctrl+,`）支持外观、语言（简繁英日韩/跟随配置）、缩放、字号、密度（舒适/紧凑/纯文本/QQ 2008）、发送快捷键、通知级别、夜间免打扰、会话/群助手通知模式、历史加载三档策略、启动/切换会话自动拉取历史、静默拉取、系统图片/视频查看器、贴图排序与面板布局、发送图片质量、减少动效、高对比度、托盘驻留、禁用超级表情等。偏好设置可弹出为独立窗口，取消/关闭不写盘。输入区支持草稿落盘（按账号与协议会话号，重启恢复；切换、关闭、注销前 flush；单份损坏只忽略该份）、多图发送与预览移除、引用/提及、语音录制发送、转发卡片、消息操作、搜索与相册、关系网（独立窗口）等。

本地历史库在真实连接时按账号把房间、分组快照和消息事件镜像进 SQLite；`--offline`/`--read-only` 只读打开并支持翻页与墓碑。仅支持嵌入式 SQLite 只读，暂无偏好页开关，不自动定位 Electron 数据目录。

## 开发与测试

测试组织、命令与人工复查见 [测试指南](docs/testing/README.md)。CPUI、`ica-core`、`ica-config` 三个 crate 均通过工作区 `cargo test --offline --locked --workspace` 验证；默认 `cargo test --offline --locked` 运行 CPUI（package `ica-native`）。历史 egui 专项测试与文档已随旧客户端移除，历史记录仅在 CHANGELOG 中保留。CPUI 上游 fork、光标闪烁补丁与撤销 vendor 的流程见 [docs/cpui-fork.md](docs/cpui-fork.md)。
