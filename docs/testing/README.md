# 测试指南

ica-native 的自动化测试统一通过 `cargo test` 执行，包括业务规则、协议兼容、错误处理、配置/路径迁移与无窗口 CPUI 回归。回归是测试目的，不是另一套执行机制；项目没有运行时自测开关，也不会为测试启动真实客户端或连接真实 Bridge。

## 工作区与默认入口

workspace 默认成员是 `ica-native/`，包名 `ica-native`。在仓库根目录运行 `cargo test` 默认测试 CPUI；依赖已缓存时可离线测试各包或整个工作区：

```powershell
# 默认运行 CPUI（package ica-native）
cargo test --offline --locked

# 单独测试三个 crate
cargo test --offline --locked -p ica-native
cargo test --offline --locked -p ica-config
cargo test --offline --locked -p ica-core

# 整个工作区
cargo test --offline --locked --workspace
```

生产代码位于 `ica-native/src/`、`ica-core/src/`、`ica-config/src/`；CPUI 的内置资源位于 `ica-native/assets/`。

## CPUI 离线测试与人工复查

从[离线演示覆盖清单](offline-demo.md)按功能找样例和预期结果；它也列出需要合成回执或另行实机验证的边界。应用内可点「离线演示 → 演示导览」；未打开会话时可从顶栏「选项 → 演示导览」进入。

- [普通聊天离线复查](offline-chat.md)：从「普通消息演练场」检查正文排版、图文引用、多选和框选。
- [偏好与窗口复查](offline-shell.md)：字体草稿与已保存设置对照、关闭确认、QQ 工具的离线边界。
- [离线媒体复查](offline-media.md)：相册、画面保存、缓存和合成附件。

多账号切换、同号会话隔离及服务器分组更新用模拟数据验证。`cargo test --offline --locked -p ica-native a_large_group_list` 用千群离屏列表检查首屏及滚动只申请视口附近的群和发言人头像。无参数启动会尝试连接日常配置；检查恢复页应使用 `--config` 指向临时空 TOML，检查错误、重试、重选与离线入口。离线聊天复查请给应用传 `--offline`（仅给 Cargo 传 `--offline` 并不会阻止客户端联网）。以下 PowerShell 示例在同一独立数据根和无账号配置下启动两次，供复查本地持久化：

```powershell
$previousData = $env:ICA_NATIVE_DATA_DIR
$previousConfig = $env:ICA_NATIVE_CONFIG
try {
    $demoRoot = Join-Path (Get-Location) ("target/offline-demo-" + [guid]::NewGuid())
    New-Item -ItemType Directory -Path $demoRoot -ErrorAction Stop | Out-Null
    $env:ICA_NATIVE_DATA_DIR = Join-Path $demoRoot "data"
    $env:ICA_NATIVE_CONFIG = Join-Path $demoRoot "ica_native.toml"
    'lang = "zh-CN"' | Set-Content -LiteralPath $env:ICA_NATIVE_CONFIG -Encoding utf8 -ErrorAction Stop
    foreach ($run in 1..2) {
        cargo run --offline --release --locked -- --offline
        if ($LASTEXITCODE -ne 0) { throw "第 $run 次启动失败" }
    }
} finally {
    $env:ICA_NATIVE_DATA_DIR = $previousData
    $env:ICA_NATIVE_CONFIG = $previousConfig
}
```

`ICA_NATIVE_DATA_DIR` 是总根显式覆盖，设置后不会自动导入真实旧目录；`ICA_NATIVE_CONFIG` 独立指定演示偏好使用的 TOML。不隔离时，`--offline` 仍会沿用本机的锁定、分组和偏好等路径。只覆盖某个旧模块时仍兼容 `ICA_CPUI_GROUPS_DIR`、`ICA_CPUI_LOCK_DIR`、`ICA_CPUI_DRAFTS_DIR`、`ICA_CPUI_PREFERENCES_DIR`、`ICA_CPUI_DATA_DIR`、`ICA_CPUI_STICKERS_DIR`（已弃用，新测试优先使用总根变量或注入目录）。迁移与路径的自动化用例通过 `ica_config::paths::MapEnv` 与临时目录注入，不读取真实用户目录。

- 首次启动后，用底部 「编辑」 新建分组，勾选部分会话并保存。点新组，检查会话范围和未读徽标；切换浅深主题、缩短窗口并滚动，确认头像和 「编辑」 固定。关闭主窗口。
- 再次启动后，确认分组及成员仍在。用偏好设置隐藏再显示分组栏，然后点 「编辑」 →「恢复默认分组」→「确认恢复」，检查回到内置演示分组。
- 用「独立窗口打开」一个会话并留草稿，在主窗口切到另一会话发送模拟消息。收回独立窗口后，确认草稿还在、消息只出现在目标会话。
- 按 `Ctrl+F` 搜索已加载消息，缩窄窗口后切换匹配项。右键多选，检查「复制所选」的文本顺序，取消多选不应丢失草稿。
- 在「街巷观察站」按 `Ctrl+Shift+H`，缩放独立聊天记录窗口，主窗口切换会话后继续检索。试用「日期」「发言人」和全局检索，点击记录应唤起目标聊天并保留结果；目标聊天已有独立窗口时应唤起该窗口。
- 在该会话搜索「傍晚的北堤」，选中最早的一条记录，确认每五页暂停。「继续定位」只查下一批，「一直定位」跨批查找；检查命中高亮或提前「取消定位」后不再翻页。
- 检查「全部」「群聊」「私聊」和自定义分组：同一会话多条未读只计 1，改为「未读消息数」后累计符合规则的未读消息；各会话自己的数字不变。
- 检查左上角本人头像、群头像和私聊头像。点击本人头像可打开演示账号自己的私聊；再次点击应打开同一个会话。会话列表与标题中的群图应一致，同一发言人在群消息和私聊中应使用同一头像；关闭「加载可见头像」再重启，应显示文字占位。
- 在主窗口偏好设置中启用「隐藏会话预览」，确认列表隐藏正文，打开会话仍能继续编辑草稿。
- 在长会话顶部点「加载更早消息」，检查原来阅读的消息是否仍在原位；回到底部后用「离线演示 → 模拟一条来信」检查是否跟随新消息。
- 用回车确认中文输入法候选词，检查是否误发。模拟输入和 Bridge 事件不能替代实机 IME 或真实服务验证。

### 外观与消息排版（仅演示模式）

- `Ctrl+,` →「外观」选「系统」，切换操作系统深浅主题，检查主窗与独立聊天窗是否同步。固定为深色或浅色再切换系统，应保持所选颜色。点击深色项内的箭头预览「ICA 黑」并取消，确认恢复蓝灰；选择「系统」，通过系统项箭头分别设置「ICA 黑」和「ICA 白」。重启并切换系统明暗，检查菜单和已选配色同步变化且保留系统模式。
- 在「外观」检查默认合并开启、小头像关闭。切换紧凑、纯文本、QQ 2008 后启用小头像并调整间距；字号在「字体渲染」单独调整，对照示例与聊天；同人连续发言只在组首显示头像，关闭合并后每条都有头像。取消应还原，完成后重启应记住选择。
- 在「字体渲染」输入字号，检查 `Ctrl++`、`Ctrl+-` 调整基准字号而不改变整体缩放，`Ctrl+0` 恢复跟随系统。窄窗、大字下也应能操作两侧按钮；取消偏好应撤销本次预览。
- 选择「QQ 2008」，检查默认自己靠右、对方靠左、昵称与时间同排、正文在下一行缩进，切换到深色检查文字可读性。头像默认圆形，切换圆角矩形后会话列表与标题应同步更新。
- 检查纯文本与 QQ 2008 自己靠右、关闭后恢复左对齐；右键头像只出现成员菜单，右键正文仍能回复。检查群快捷操作在窄窗收进菜单。
- 打开长名称群，在独立聊天窗中逐步缩窄窗口，或在主窗中把会话栏拖宽：主窗进入窄布局，或聊天栏空间不足（标题栏约 620px）时，群工具应整组收进「会话选项」，标题只稳定省略，不应在完整名称与省略名称之间闪烁；恢复宽度后四个快捷入口重新出现。
- 选择一个超过 64 MiB 的普通文件发送：应弹出 Bridge 分片上传进度条，上传期间聊天连接保持可用，完成后进度条自动收起并只发送一次文件引用；文件读取失败或连接断开时应提示失败且保留原附件，不自动重发。群文件管理仍按其内存读取限制处理。
- 连发两条消息，在舒适、紧凑和纯文本中切换「合并连续消息」，检查连续发言只显示一次身份，第二条仍可单独回复。纯文本也按媒体设置正常显示图片；单击回复引用应定位原消息。
- 在「消息」页切换网页链接高亮和中英文间距。检查链接点击入口和 `测试CPUI排版` 的显示，右键复制文本仍应得到原文。

### 合并转发复查（仅演示模式）

用上面的 `--offline` 示例启动后，点会话列表中置顶的「白描开发组」，滚到最近消息的「转发 Demo」提示处。四张卡片都使用随包或合成数据，可点整张卡，也可用 Tab 聚焦后按 Enter。

1. **白描 · 图文与 Markdown**：卡片摘要应显示「陈安：请 @许帆 看桥图和排版」，不露出 `IcaAt` 标签。点开是可缩放的独立只读窗口，显示发言人、头像与秒级时间。首条应有 Markdown 标题「排版检查」、项目清单和 `Shift + Enter` 代码块；下一条的桥图应位于「桥图前😀」和「桥图后」之间，而不是贴在整段文字末尾。
2. **隐藏图片对照**：保持详情打开，回到主窗，按 `Ctrl+,` →「媒体」→开启「隐藏聊天图片」→「完成」。回到详情，确认图片变为「已隐藏 1 张图片」，两段文字接成「桥图前😀桥图后」且 emoji 完整。关闭该设置后，图片应回到原位。
3. **白描 · 输入体验验收**：点阿遥第一条回复里的引用，窗口应回到本层「中文和换行都通过了。」并高亮；下一条显示「引用内容不在本层或不可见」，不能跳转。点末尾的「聊天记录」卡，确认另开一窗并显示附件名「键盘验收.txt」。点「返回上层」，应关闭子窗并聚焦原父窗，保留原列表位置和引用高亮；父窗打开时也可以切换主窗会话。
4. **空记录与失效记录**：分别点「白描 · 空记录」和「白描 · 失效记录」，确认独立详情显示「没有可显示的聊天记录」和「转发记录已失效或暂不可用」，没有离线重试入口。按 Esc 或关窗回到聊天。
5. **来源撤回**（最后做）：保留「输入体验验收」父、子窗，在主窗回到「白描开发组」，右键原卡下方同一气泡的「来源撤回对照」→「撤回消息」→「确认撤回」。这是离线本地操作。原卡应显示撤回占位，父、子详情应一起关闭；重启离线演示可恢复样本。

自动化入口：`cargo test --offline --release --locked -p ica-native chat::forward::tests::`。错账号回执、原卡换代和嵌套资源请求继续由合成协议测试覆盖，不通过 Demo 模拟后台流程。

### 多图复查（仅演示模式）

「离线媒体样片」已经配有跨月份、重复图、普通动图和表情；见[离线媒体复查](offline-media.md)。

1. 引用一条模拟消息并输入正文，用「添加图片」选中 `ica-native/src/app/demo/` 下的三张演示 PNG。预览中间一张并点「移除此图」，切换会话再返回，检查正文、引用和剩余图片的顺序。
2. 继续添加演示图片，草稿已有 8 张时一次再选 3 张。确认提示超过 9 张上限，草稿仍为原来的 8 张。发送后应只有一条图文消息，图片顺序与预览一致。
3. 点第二张缩略图，检查大图对应所点图片，左右方向键在同一会话已加载的普通图片间切换，跳过表情、隐藏和未加载的图片，再检查缩放和「适应窗口」。
4. `Ctrl+Shift+G` 进入相册，在「图片」「表情」「动图」与月份之间切换，检查大图翻页与批量保存遵循筛选。相同图片重复出现时应能分别定位到原消息。

「媒体」中关闭同会话切图，确认左右键和横滑不再翻页。恢复后同一次横滑的惯性事件不应连翻。预览升级失败时仍能查看、重试，原图返回后才提供保存和复制。

内存复查：`cargo test --offline --locked -p ica-native media::thumbnails` 检查大图优先淘汰冷项、热图复用及源失效释放。长相册应只为视口附近的行解码；聊天和相册共享静态缩略图的 16 MiB 预算，GIF 帧另计。测量时区分缓存像素、进程私有提交和峰值工作集，关闭图窗不等于清空会话缓存。

Windows 托盘需另用已授权的测试配置复查。建立会话后关闭主窗，确认进程和连接仍在，后台不清未读；点托盘恢复、右键退出，确认进程和图标一同消失。关闭驻留偏好后，主窗关闭应直接退出。离线体验不注册系统托盘。任意窗口按 `Ctrl+Q` 应保存草稿并彻底退出。

远图默认可见时加载，关闭自动加载后需点击，隐藏图片或只读文字布局不应主动请求。加载、失败和重试用离线夹具模拟，无需真实图片链接或账号。检查单图失败不影响其他图片或正文位置，NT 地址疑似过期时只刷新原图一次。经典图片应保留合法查询参数的原始编码，拒绝额外路径段、未知或重复参数，加载失败不请求刷新。

### QQ 工具与 Windows 原图目录选择器

离线演示只核对三个 QQ 工具窗口的入口、空态和操作限制，不应期待收藏或验证请求的真实响应，也不应去访问 QQ 分享。自动刷新、账号绑定、缩略图与下载进度等用合成事件或本地夹具测试；真实分享和服务回执须另用已授权的测试账号。

在 Windows 人工检查目录选择器时，可用隔离目录和[大图离线样片](offline-media.md#大图和缓存对照)。分别检查取消时不写文件、确认目录后才写出原图，以及单张／批量的命名与重名处理。离屏测试验证保存流程，不等同于验证 Windows 原生窗口外观。

## 测试组织

- 生产文件只声明测试模块，测试实现放在所属业务模块的 `tests/` 下；文件级 `mod`、`use`、`pub use` 与 `#[cfg(test)]` 声明统一放在文件开头。
- 根模块使用 `tests/mod.rs`（如 `ica-native/src/app/tests/mod.rs`、`ica-config/src/paths/tests/mod.rs`）；叶子模块通常在源文件顶部用 `#[path = "tests/模块名.rs"] mod tests;` 引入同目录下 `tests/` 的对应文件，保持子模块边界与私有项访问，不为搬测试扩大生产代码可见性。禁止用 `#[path]` 指向已删除的旧根 `src/`。
- 测试实现必须放在各 crate 的源码目录中（`ica-native/src/`、`ica-core/src/`、`ica-config/src/`），不是顶层 Cargo 集成测试目录；CPUI 是二进制 crate，由 `ica-native/src/main.rs` 的测试目标统一编译，不需要新增 `lib.rs`。
- 常用业务夹具放在各自测试模块内或同测试目录的辅助模块中，例如 `ica-native/src/chat/composer/tests/` 共享场景数据；测试用临时目录、注入的 `MapEnv` 或显式路径，不读写真实用户数据目录。路径与迁移用例应覆盖优先级、源不变、目标冲突与失败重试等业务合同。

例如，`ica-native/src/chat/groups/storage.rs` 开头声明：

```rust
#[cfg(test)]
#[path = "tests/storage.rs"]
mod tests;
```

对应文件为 `ica-native/src/chat/groups/tests/storage.rs`，测试名位于 `chat::groups::storage::tests::` 下。定向执行应使用实际模块路径，不通过添加无关的函数名前缀来凑筛选条件。

## 执行要求

| 类别 | 执行方式与边界 |
| --- | --- |
| 常规自动化测试 | 默认 `cargo test`；不需要真实账号、Bridge、麦克风或 GPU 窗口。测试使用临时目录、注入的路径环境和模拟 Bridge 事件。 |
| 人工复查 | 在桌面上检查真实显示与操作手感，不计入自动化测试通过数，也不替代自动化断言。 |
| 真实协议/系统功能 | 托盘、系统通知、IME、真实 Bridge/图片服务与系统图片/视频查看器需要另用获授权的测试配置人工验证，不写入自动化测试依赖。 |

CPUI 测试夹具使用内存模拟 Bridge/事件与独立临时目录；需要锁定记录的用例通过 `Lock::bind` 注入目录，路径迁移用例通过 `MapEnv` 与临时旧/新根注入。进程内 Noticer 的协议、提问匹配与网关旁路测试位于 `ica-native/src/bridge/noticer/tests.rs` 与 `ica-native/src/bridge/tests/mod.rs`。

## 全量测试

以下命令均在仓库根目录执行。Windows 下如需固定可写临时目录，只覆盖当前 PowerShell 的环境并在结束后恢复，不修改系统配置或权限：

```powershell
$previousTemp = $env:TEMP
$previousTmp = $env:TMP
$testTemp = Join-Path (Get-Location) 'target/test-temp'
New-Item -ItemType Directory -Force -Path $testTemp | Out-Null
try {
    $env:TEMP = (Resolve-Path -LiteralPath $testTemp).Path
    $env:TMP = $env:TEMP
    cargo test --offline --release --locked --workspace -- --test-threads=1
    if ($LASTEXITCODE -ne 0) { throw '串行全量测试失败' }
    cargo test --offline --release --locked --workspace
    if ($LASTEXITCODE -ne 0) { throw '默认并行全量测试失败' }
} finally {
    $env:TEMP = $previousTemp
    $env:TMP = $previousTmp
}
```

其他平台可直接执行相同的 Cargo 命令，并确保系统临时目录可写。默认不带 `--workspace` 的 `cargo test --offline --release --locked` 只运行默认成员 `ica-native`（CPUI）。

## 定向测试

```powershell
# 枚举 CPUI 当前实际注册的测试
cargo test --offline --locked -p ica-native -- --list

# 配置模型、CPUI 偏好段与旧字段移除行为
cargo test --offline --locked -p ica-config cpui::tests::

# 统一数据根、旧模块覆盖与下载目录优先级
cargo test --offline --locked -p ica-config paths::tests::

# 一次性数据迁移：源不变、冲突、重试、锁/数据库与贴图候选
cargo test --offline --locked -p ica-config migration::tests::

# CPUI 锁记录迁移、历史库 sidecar 与下载优先级回归
cargo test --offline --locked -p ica-native lock::tests::migrated
cargo test --offline --locked -p ica-native storage::tests::migrated
cargo test --offline --locked -p ica-native transfers::tests::download_folder_preference

# 缩略图、相册与媒体
cargo test --offline --locked -p ica-native media::thumbnails

# 多选点选与框选、字体对照、QQ 工具自动刷新和闪传下载进度
cargo test --offline --locked -p ica-native chat::history::tests::multiselect_
cargo test --offline --locked -p ica-native font_rendering_compares_real_glyphs
cargo test --offline --locked -p ica-native features::resources::tests::opening_
cargo test --offline --locked -p ica-native flash_batch_progress_remains

# Windows 另存原图流程的离屏回归（不调用系统对话框）
cargo test --offline --locked -p ica-native offline_large_image_saves_bundled_original

# 协议核心
cargo test --offline --locked -p ica-core
```

## 格式检查和构建

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --offline --locked -- -D warnings
cargo build --release --locked
```

构建默认产物为 `target/release/ica-native.exe`（Windows）或 `target/release/ica-native`。执行结果记录在对应改动的交付说明或提交正文中，不在长期指南中维护容易过期的“本次通过数”。
