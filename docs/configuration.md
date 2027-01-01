# 配置与排障

[返回项目首页](../README.md) · [启动与使用](usage.md) · [数据目录与迁移](data.md) · [Noticer 配置](noticer.md)

## 配置文件如何选定

有 `--config <路径>` / `--bridge <路径>` 或非空的 `ICA_NATIVE_CONFIG` 时，按指定路径打开。否则先找当前工作目录里的 `ica_native.toml`，没有再找程序旁边的同名文件。从 PowerShell、PowerToys Run、资源管理器或快捷方式启动时，工作目录可以不同；把配置放在程序旁边即可作为备用。`--config` 与 `--bridge` 只用于正常连接，不能和 `--offline`、`--read-only` 同时使用。

## 连接模式

无参数或双击启动会直接尝试连接配置中所有启用的 Bridge。CPUI 按完整 `ica_config::IcaCfg` 解析选定文件，并校验启用 Bridge 的地址与私钥：地址须包含主机，支持 `http://`、`https://`、`ws://` 和 `wss://`，CPUI 不改写协议、路径或查询参数。内部事件与会话按启用顺序生成的数字序号路由，重复的展示名称不影响路由；错误提示不回显地址或私钥片段。

找不到配置，或配置解析、校验失败时，启动页显示原因以及重试、重新选择入口，不会自动创建配置，也不会静默改连其他配置。启动页按 `Ctrl+O` 可手选 TOML 并确认连接；尚无可用账号和会话时可停止连接返回。启动页的「编辑配置」只编辑当前选中的 TOML，保存前校验语法、Bridge 私钥与端点，写入临时文件并校验通过后才原子替换，失败不改原文件；重新连接后生效。

### 从 0.1 迁移配置

看到「检测到 0.1 旧版配置」时，点「迁移旧版配置」，核对两条路径后点「备份并迁移」。以 `ica_native.toml` 为例，新配置沿用原文件名，原文件（含注释）原样保留为同目录的 `ica_native.toml.bak`。已有同名备份时请先移走旧备份；文件如果在确认前被外部修改，请重新选择、核对后再试。迁移完成后再点「确认连接」。

Bridge 条目、主窗几何及有明确对应的偏好会保留；已废弃的渲染器、缓存设置、全局 Noticer 令牌和房间只留在备份中。旧 `[custom_chat]` 以及 `[ui_setting]` 中可对应的偏好会迁入 `[cpui.bridge]`，不会覆盖已经有的新版偏好。旧 CPUI TOML 中已知的历史加载、贴图排序和缩放别名也可经此入口转换。备份含原有私钥，请勿分享。要回退旧客户端，可先保留新配置，再把 `.bak` 恢复为原文件名。

升级前用过以下集成的用户，请额外检查：

- **Noticer**：旧全局令牌、直发权限和房间白名单不会自动归属某个账号。连接后可打开[Noticer 设置](usage.md#在界面中管理-noticer)，也可按[账号级配置示例](noticer.md#配置与校验)为各个启用的 Bridge 设置 `[bridges.noticer]`，再核对 `[noticer].enabled`。迁移检测到旧授权但找不到已启用且配置了新令牌的 Bridge 时，会关闭全局开关。
- **Agent 聊天上下文**：CPUI 版已移除旧 `[agent_context]` 服务、授权界面和 HTTP API。保留旧配置段不会重新启用该接口。

Noticer 配置独立校验：Noticer 出错只阻止 Noticer 启动，并在状态行/日志提示，不影响 Bridge 连接与聊天。

**账号连接配置除偏好保存、手动编辑、确认迁移和注销外不会被改写；聊天不是只读的。** 真实模式下发送会提交给真实 Bridge；结果不明时请先核对聊天记录，避免重复发送。若提示「登录账号已变更，该连接已停止，请重新启动连接」，请确认 Bridge 当前登录账号，退出后用 `--config` 或 `--bridge` 重新启动。

## 配置与兼容

`ica_native.toml` 由 `ica-config` 中的 `IcaCfg` 定义，包含以下顶层结构（完整定义见 [`IcaCfg`](../ica-config/src/lib.rs)）：

| 顶层键 | 作用 |
| --- | --- |
| `lang` | 可选界面语言，供 CPUI「跟随配置」使用。 |
| `keep_chat_list_search_on_open` | 连接与演示共用；默认关闭，打开搜索结果后会清除关键字。 |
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

- `[[bridges]]` 还可以设置 `allow_protocol_mismatch`（允许协议版本不一致）与 `[bridges.noticer]`（见[进程内 Noticer](noticer.md)）。
- `[screen]` 的 `width`、`height` 为逻辑像素，默认 `1180.0`、`780.0`；`centered` 默认 `true`。CPUI 启动时从原始 TOML 读取显式字段，字段缺失或宽高不是有限正数时分别回退默认值，只影响主窗初始几何，不保存运行中的窗口大小。
- 偏好保存经 `ConfigStore` 原子写回整份配置，只保留 `IcaCfg` 的上述当前结构；顶层未知字段会被 serde 忽略，并在下一次偏好保存时移除。`[cpui.<mode>]` 与其 `display`、`reading`、`image_filename` 使用严格字段校验，未知键会导致配置解析失败。启动页配置编辑器保存的是用户编辑的原始文本，不经过重新序列化。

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

常用 `[cpui.<mode>]` 字段如下；完整定义和默认值见 [`Settings`](../ica-config/src/cpui/mod.rs)。建议优先用应用内偏好设置修改。

- 顶层：`lang`（默认 `Config`；可选 `zh-CN`、`zh-TW`、`en-US`、`ja-JP`、`ko-KR`）、`display`、`send_key`（`Enter` 默认、`CtrlEnter`、`ShiftEnter`）、`reading`、`hide_previews=false`、`hide_images=false`、`hide_avatars=false`、`hide_rail=false`、`hide_badges=false`、`count_messages=false`、`alerts`（`Off` 默认、`Direct`、`All`）、`quiet_nights=false`、`update_check=false`（启动时检查更新）、`disable_quit_shortcut=false`（禁用完全退出快捷键）、`download_dir=""`、`image_filename`、`relation_network`。
- `display`：`dark`（省略即跟随系统，或 `true`/`false`）、`light_palette`（默认 `"default"`，或 `"ica"`、`"winc-day"`、`"winc-paper"`）、`dark_palette`（默认 `"default"`，或 `"ica"`、`"winc-night"`、`"winc-slate"`）、`zoom`（默认 `"100"`，取值 `"80"`、`"90"`、`"100"`、`"110"`、`"125"`、`"150"`、`"175"`、`"200"`）、`font`（默认 `"System"`，也接受 `"Normal"`、`"Large"` 或子表 `[cpui.<mode>.display.font]` 下的 `Pixels = 15`）、`reduce_motion=false`、`high_contrast=false`。旧配置中的 `ica_black`、`ica_white` 会在读取时自动迁移为对应的命名配色并写回。
  - 字体渲染：`font_antialias`（默认 `system`，另有 `grayscale`、`rgb`、`bgr`、`vertical_rgb`、`vertical_bgr`）、`room_title_weight`（`regular`、`semibold`、默认 `bold`）、`room_time_size`（省略默认 11，生效范围 10–14）。
- `reading`：`density`（`Comfortable` 默认、`Compact`、`Plain`、`Qq2008`）、`avatar_shape`（`Circle` 默认、`Rounded`）、`merge=true`、`compact_avatars=false`、`extra_gap=0`、`disable_links=false`、`pangu_spacing=false`、`quit_on_close=false`、`carry_draft=true`、`left_align_self=false`、`hide_speaker_avatar=false`、`manual_images=false`、`original_images=false`、`single_image=false`、`disable_gestures=false`、`notify_level=3`（1–5）、`mute_all=false`、`sort_priority=false`、`clean_group_names=false`、`pangu_send=false`、`sticker_sort`（`default` 默认、`newest`、`oldest`）、`sticker_panel`（`dialog` 默认、`bottom`）、`optimize_method`（`scroll` 默认、`none`，只有这两档）、`show_unread_badge=false`、`disable_type_detection=false`、`hide_videos=false`、`select_marks_read=false`、`image_quality`（`Original` 默认、`High`、`Standard`）、`disable_super_face=false`、`fetch_history_on_open=true`、`fetch_history_on_start=false`、`silent_fetch_history=false`、`system_image_viewer=false`、`system_video_player=false`。
  - 另有 `room_list_density`（`Comfortable` / `Compact`，未设置时沿用消息密度对应的列表观感）、`mention_admins_first=true`、`chat_image_limit_mib=32`（8–1024 MiB）、`chat_image_cache_days=7`（1–30 天）、`archive_large_chat_images=false`、`allow_multiple_image_windows=true`、`loop_images=false`。
  - `chat_image_concurrency=5`（图片加载并发数，1–20）、`chat_file_upload_limit_mib=4096`（普通聊天文件上传，64–4096 MiB）。`chat_image_limit_mib` 限制图片下载，不控制原图发送或预览解码。
  - `auto_sticker_sync=false`（按账号自动双向同步贴图）、`local_database_mirror=false`（将收到的事件写入[本地历史库](usage.md#保存和查看本地历史)）。
- `image_filename`：`timestamp=true`、`format="%Y%m%d-%H%M%S"`。适用于聊天图片存图的时间戳，不更改下载目录。
- `relation_network`：`max_visible_nodes=2500`、`max_visible_nodes_focused=6000`、`max_drawn_links=2500`、`max_drawn_links_focused=6000`、`max_labels=350`、`auto_hide_labels_node_threshold=2000`、`auto_hide_acquaintance_node_threshold=10000`、`auto_hide_stranger_node_threshold=50000`、`force_repulsion_strength=0.32`、`force_friend_link_length=1.05`、`force_group_link_length=2.40`、`force_group_member_link_length=0.28`。

加载与保存按模式独立进行：

- 对应 `[cpui.<mode>]` 存在时直接应用其中字段，省略子项使用当前默认值；不存在时整段使用 `Settings` 默认值。首次通过「应用」「完成」或快捷开关保存时只写出当前模式段，不会预填或改写另一模式段。
- 配置缺失、损坏或校验失败时不创建或覆盖原文件，偏好仅本次运行生效并在偏好设置中提示；连接模式还会保守地暂停头像加载与聊天图片自动请求。
- 在偏好设置点「应用」或「完成」时，当前草稿应用到运行态并写入配置；显式「取消」丢弃尚未应用的草稿，不写盘。主窗内的偏好弹窗点遮罩或按 `Esc` 关闭时，如果有未应用改动，可选择保存、不保存或继续编辑。已应用或由快捷开关立即保存的更改不回滚。
- 保存前会确认磁盘配置仍是读取或上次写入的内容，发现外部修改则拒绝覆盖；保存失败只提示，不回滚运行态。
- 旧版 CPUI JSON 偏好文件（原 `%LOCALAPPDATA%\ica-cpui\preferences\demo.json` 或 `bridge.json`）不再读取、迁移或改写；磁盘上残留的文件会被忽略，偏好只来自当前 `[cpui.<mode>]` 段或默认值。

界面语言默认跟随配置顶层 `lang`（`zh-CN`、`zh-TW`、`en-US`、`ja-JP`、`ko-KR`）；在偏好中手动选择语言优先于 `lang`，选回「跟随配置」即取消覆盖。

## 常见问题

- **双击与命令行打开了不同账号**：核对工作目录、`ICA_NATIVE_CONFIG` 和程序旁的配置；排查时用 `--config` 显式指定。
- **启动页报错或不进入聊天**：核对所选 TOML 的语法、启用账号和 Bridge 地址；修改后用「重试」或重新选配置。只想体验界面可点「离线体验」。
- **偏好没有保留**：确认编辑后点了「应用」或「完成」，配置可写而且没有被外部修改，并区分 `[cpui.demo]` 与 `[cpui.bridge]`。
- **历史库打不开**：检查账号号或 `.db` 路径；用 [数据目录](data.md#目录布局) 找库。打不开时不会新建空库或用真实连接顶替。
- **Noticer 不可用但聊天正常**：检查状态行与[日志目录](data.md#目录布局)，按 [Noticer 校验规则](noticer.md#配置与校验)检查令牌、端口和账号；不要贴出私钥或令牌。
