# 测试指南

ica-native 的自动化测试统一通过 `cargo test` 执行，包括业务规则、协议兼容、错误处理和无窗口 GUI 回归。回归是测试目的，不是另一套执行机制；项目没有运行时自测开关，也不会为测试启动真实客户端或连接真实 Bridge。

## CPUI 离线测试

在仓库根目录运行 `cargo test` 默认只测原版 `ica-native`。依赖已缓存时，以下命令分别离线测试 CPUI 和整个工作区：

```powershell
cargo test --offline --release --locked -p ica-cpui
cargo test --offline --release --locked --workspace
```

多账号切换、同号会话隔离及服务器分组更新用模拟数据验证。`cargo test --locked --offline -p ica-cpui a_large_group_list` 用千群离屏列表检查首屏及滚动只申请视口附近的群和发言人头像。无参数会尝试连接日常配置。检查恢复页应使用 `--config` 指向临时空 TOML，检查错误、重试、重选与离线入口。离线聊天复查请给应用传 `--offline`（仅给 Cargo 传 `--offline` 并不会阻止客户端联网）。以下 PowerShell 示例用同一独立目录启动两次，避免读写日常分组：

```powershell
$previousGroups = $env:ICA_CPUI_GROUPS_DIR
try {
    $env:ICA_CPUI_GROUPS_DIR = Join-Path (Get-Location) ("target/demo-groups-" + [guid]::NewGuid())
    foreach ($run in 1..2) {
        cargo run --offline --release --locked -p ica-cpui -- --offline
        if ($LASTEXITCODE -ne 0) { throw "第 $run 次启动失败" }
    }
} finally {
    $env:ICA_CPUI_GROUPS_DIR = $previousGroups
}
```

- 首次启动后，用底部 「编辑」 新建分组，勾选部分会话并保存。点新组，检查会话范围和未读徽标；切换浅深主题、缩短窗口并滚动，确认头像和 「编辑」 固定。关闭主窗口。
- 再次启动后，确认分组及成员仍在。用偏好设置隐藏再显示分组栏，然后点 「编辑」 →「恢复默认分组」→「确认恢复」，检查回到内置演示分组。
- 用「独立窗口打开」一个会话并留草稿，在主窗口切到另一会话发送模拟消息。收回独立窗口后，确认草稿还在、消息只出现在目标会话。
- 按 `Ctrl+F` 搜索已加载消息，缩窄窗口后切换匹配项。右键多选，检查「复制所选」的文本顺序，取消多选不应丢失草稿。
- 在「街巷观察站」按 `Ctrl+Shift+H`，缩放独立聊天记录窗口，主窗口切换会话后继续检索。试用「日期」「发言人」和全局检索，点击记录应唤起目标聊天并保留结果；目标聊天已有独立窗口时应唤起该窗口。
- 在该会话搜索「傍晚的北堤」，选中最早的一条记录，确认每五页暂停。「继续定位」只查下一批，「一直定位」跨批查找；检查命中高亮或提前「取消定位」后不再翻页。
- 检查「全部」「群聊」「私聊」和自定义分组：同一会话多条未读只计 1，改为「未读消息数」后累计符合规则的未读消息；各会话自己的数字不变。
- 检查左上角本人头像、群头像和私聊头像。会话列表与标题中的群图应一致，同一发言人在群消息和私聊中应使用同一头像；关闭「加载可见头像」再重启，应显示文字占位。
- 在主窗口偏好设置中启用「隐藏会话预览」，确认列表隐藏正文，打开会话仍能继续编辑草稿。
- 在长会话顶部点「加载更早消息」，检查原来阅读的消息是否仍在原位；回到底部后用「离线演示 → 模拟一条来信」检查是否跟随新消息。
- 用回车确认中文输入法候选词，检查是否误发。模拟输入和 Bridge 事件不能替代实机 IME 或真实服务验证。

### 外观与消息排版（仅演示模式）

- `Ctrl+,` →「外观」选「系统」，切换操作系统深浅主题，检查主窗与独立聊天窗是否同步。固定为深色或浅色再切换系统，应保持所选颜色。点击深色项内的箭头预览「ICA 黑」并取消，确认恢复蓝灰；选择「系统」，通过系统项箭头分别设置「ICA 黑」和「ICA 白」。重启并切换系统明暗，检查菜单和已选配色同步变化且保留系统模式。
- 在「外观」检查默认合并开启、小头像关闭。切换紧凑、纯文本、QQ 2008 后启用小头像并调整字号和间距，对照示例与聊天；同人连续发言只在组首显示头像，关闭合并后每条都有头像。取消应还原，完成后重启应记住选择。
- 输入字号，检查 `Ctrl++`、`Ctrl+-` 调整基准字号而不改变整体缩放，`Ctrl+0` 恢复跟随系统。窄窗、大字下也应能操作两侧按钮；取消偏好应撤销本次预览。
- 选择「QQ 2008」，检查默认自己靠右、对方靠左、昵称与时间同排、正文在下一行缩进，切换到深色检查文字可读性。头像默认圆形，切换圆角矩形后会话列表与标题应同步更新。
- 检查纯文本与 QQ 2008 自己靠右、关闭后恢复左对齐；右键头像只出现成员菜单，右键正文仍能回复。检查群快捷操作在窄窗收进菜单。
- 连发两条消息，在舒适、紧凑和纯文本中切换「合并连续消息」，检查连续发言只显示一次身份，第二条仍可单独回复。纯文本用图片数量代替缩略图。
- 在「消息」页切换网页链接高亮和中英文间距。检查链接点击入口和 `测试CPUI排版` 的显示，右键复制文本仍应得到原文。

### 多图复查（仅演示模式）

1. 引用一条模拟消息并输入正文，用「添加图片」选中 `cpui/src/demo/` 下的三张演示 PNG。预览中间一张并点「移除此图」，切换会话再返回，检查正文、引用和剩余图片的顺序。
2. 继续添加演示图片，草稿已有 8 张时一次再选 3 张。确认提示超过 9 张上限，草稿仍为原来的 8 张。发送后应只有一条图文消息，图片顺序与预览一致。
3. 点第二张缩略图，检查大图对应所点图片，左右方向键在同一会话已加载的普通图片间切换，跳过表情、隐藏和未加载的图片，再检查缩放和「适应窗口」。
4. `Ctrl+Shift+G` 进入相册，在「图片」「表情」「动图」与月份之间切换，检查大图翻页与批量保存遵循筛选。相同图片重复出现时应能分别定位到原消息。

「消息」中关闭同会话切图，确认左右键和横滑不再翻页。恢复后同一次横滑的惯性事件不应连翻。预览升级失败时仍能查看、重试，原图返回后才提供保存和复制。

内存复查：`cargo test --locked --offline -p ica-cpui media::thumbnails` 检查大图优先淘汰冷项、热图复用及源失效释放。长相册应只为视口附近的行解码；聊天和相册共享静态缩略图的 16 MiB 预算，GIF 帧另计。测量时区分缓存像素、进程私有提交和峰值工作集，关闭图窗不等于清空会话缓存。

Windows 托盘需另用已授权的测试配置复查。建立会话后关闭主窗，确认进程和连接仍在，后台不清未读；点托盘恢复、右键退出，确认进程和图标一同消失。关闭驻留偏好后，主窗关闭应直接退出。离线体验不注册系统托盘。

远图默认可见时加载，关闭自动加载后需点击，隐藏图片或只读文字布局不应主动请求。加载、失败和重试用离线夹具模拟，无需真实图片链接或账号。检查单图失败不影响其他图片或正文位置，NT 地址疑似过期时只刷新原图一次。经典图片应保留合法查询参数的原始编码，拒绝额外路径段、未知或重复参数，加载失败不请求刷新。

下文以原版 `ica-native` 为例。

## 窗口拖拽缩放诊断

出现窗口放大后右侧或底部黑屏时，可启用只记录几何数据的本地日志。该开关默认关闭，不改变重绘调度，不记录账号、聊天或输入内容；不要用它代替真实窗口复现。

在仓库根目录执行（正常退出旧客户端后再启动新构建）：

```powershell
cargo build --release --locked
$env:ICA_NATIVE_WINDOW_LOG = "$env:TEMP\ica-native-window-geometry.log"
.\target\release\ica-native.exe
# 复现结束后取消开关；日志保留在上述路径。
Remove-Item Env:ICA_NATIVE_WINDOW_LOG
```

先停留正常尺寸，再拖动边缘放大／缩小；出现问题时等两秒并移动鼠标，补充记录松开拖拽后的状态。另试一次最大化／还原。如果涉及跨显示器拖动，请说明两侧缩放比例。回传日志并说明黑屏是仅拖动期间出现还是松开后仍存在。

日志中的 `native_pixels` 为客户区物理像素；其除以 `pixels_per_point` 后应与 `viewport_rect` 大小相符。`root_rect`、`root_clip` 与 `used_rect` 用来定位布局或裁剪是否停在旧尺寸；`input_inner_rect` 含桌面坐标，比较大小即可。每次启动追加一个进程分隔头，`frame` 是布局调用序号（可能含 egui 的多轮布局），不是 GPU 提交帧数。日志没有 GPU framebuffer 尺寸，不能仅凭这些数值认定渲染后端已正常。

无窗口布局回归只验证应用面板跟随输入尺寸，不能覆盖原生窗口事件、GPU surface 或 Windows 合成器：

```powershell
cargo test --locked root_panels_follow_viewport_growth_and_shrink_without_unpainted_edges
```

## 文件组织

- 生产文件只声明测试模块，测试实现放在所属业务目录的 `tests/` 下。文件级 `mod`、`use` 和 `pub use` 都放在文件开头，测试声明与条件编译属性也不例外。
- 根模块使用 `tests/mod.rs`；叶子模块通过 `#[path]` 引入同目录 `tests/` 下的对应文件，保持原有子模块边界和私有项访问，不为了搬测试而扩大生产代码可见性。
- `src/app/test_support.rs` 提供应用级夹具，其他用例不依赖具体测试模块中的通用构造器。场景专属消息、假纹理、输入帧和断言辅助函数留在各自测试文件。
- 当前为二进制 crate，这些测试由 `src/main.rs` 的测试目标统一编译；业务目录下的 `tests/` 不是 Cargo 顶层集成测试目录，不需要新增 `lib.rs`。

例如，`src/app/chat/message_card.rs` 在文件开头声明：

```rust
#[cfg(test)]
#[path = "tests/message_card.rs"]
mod tests;
```

对应文件为 `src/app/chat/tests/message_card.rs`，测试名仍位于 `app::chat::message_card::tests::` 下。定向执行应使用实际模块路径，不通过添加无关的函数名前缀来凑筛选条件。

输入框作为一个完整功能放在 `src/app/chat/composer/`：`input.rs` 负责键盘事件，`reply.rs` 负责回复预览和导航，`draft.rs` 负责编辑恢复，`mentions.rs` 与 `drop.rs` 负责提及和拖放。对应回归位于 `composer/tests/`，共用消息数据位于其中的 `support.rs`，不再依赖一个混合职责的 `composer_helpers` 模块。

## 执行要求

| 类别 | 执行方式与边界 |
| --- | --- |
| 常规自动化测试 | 默认 `cargo test`；不需要真实账号、Bridge、麦克风或 GPU 窗口。HTTP 用例只使用随机回环端口，磁盘和贴纸用例需要可写临时目录。 |
| 系统字体环境测试 | 默认忽略；需要本机安装中文字体和具备相应轮廓的 emoji 字体，字体方案变更时显式运行。 |
| 人工复查 | 在桌面上检查真实显示与操作手感，不计入自动化测试通过数，也不替代自动化断言。 |

应用级夹具使用内存配置、假 Bridge 命令通道和不加载贴纸的存储，构造时关闭真实连接及 Noticer、Agent 上下文监听。测试 GUI 权限状态可单独启用；端到端 HTTP 用例需要自行显式启动服务并选择随机回环端口。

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
    cargo test --release --locked -- --test-threads=1
    if ($LASTEXITCODE -ne 0) { throw '串行全量测试失败' }
    cargo test --release --locked
    if ($LASTEXITCODE -ne 0) { throw '默认并行全量测试失败' }
} finally {
    $env:TEMP = $previousTemp
    $env:TMP = $previousTmp
}
```

其他平台可直接执行相同的 Cargo 命令，并确保系统临时目录可写。

## 定向测试

```powershell
# 枚举当前实际注册的测试
cargo test --release --locked -- --list

# 所有聊天测试，包括消息卡片、输入、操作与无窗口场景
cargo test --release --locked app::chat::

# 输入框的键盘、回复、草稿恢复和提及规则
cargo test --release --locked app::chat::composer::

# 滚动、图片预览、通知栏和图片加载器分别执行
cargo test --release --locked app::chat::tests::scroll:: -- --test-threads=1
# 首次加载占位与无障碍标记、就绪过渡、格式回落与错误槽
cargo test --release --locked app::chat::tests::image_preview:: -- --test-threads=1
cargo test --release --locked app::chat::tests::notices:: -- --test-threads=1
# GIF 连续显示、纹理与像素缓存联动
cargo test --release --locked image_loader::texture::tests:: -- --test-threads=1
cargo test --release --locked image_loader::gif::tests:: -- --test-threads=1

# 完整图片加载器测试
cargo test --release --locked image_loader:: -- --test-threads=1

# 关系网模型与布局
cargo test --release --locked app::relation_network::

# 字体方案变更时，在具备所需字体的桌面环境显式执行
cargo test --release --locked app::tests::system_fonts_render_chinese_and_thinking_face -- --ignored --exact
```

## 格式检查和构建

```powershell
cargo fmt --all --check
cargo clippy --release --all-targets --locked -- -D warnings
cargo build --release --locked
```

执行结果记录在对应改动的交付说明或提交正文中，不在长期指南中维护容易过期的“本次通过数”。滚动与图片加载的具体覆盖范围、重复验证及人工复查见 [专项说明](scroll-and-images.md)。
