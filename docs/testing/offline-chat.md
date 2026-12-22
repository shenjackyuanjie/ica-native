# CPUI 普通聊天离线复查

从仓库根启动演示。`--offline` 要传给 CPUI，不能只给 Cargo 传 `--offline`；不要启动无参客户端或指定账号/数据库。用独立目标目录，避免覆盖正在运行的 Release；同时隔离数据根与配置路径，不读取日常账号、偏好或聊天记录。

```powershell
$demoRoot = Join-Path (Get-Location) ("target/offline-chat-" + [guid]::NewGuid())
$previousData = $env:ICA_NATIVE_DATA_DIR
$previousConfig = $env:ICA_NATIVE_CONFIG
$previousTarget = $env:CARGO_TARGET_DIR
try {
    $env:ICA_NATIVE_DATA_DIR = Join-Path $demoRoot "data"
    $env:ICA_NATIVE_CONFIG = Join-Path $demoRoot "unused-config.toml"
    $env:CARGO_TARGET_DIR = Join-Path $demoRoot "build"
    cargo run --offline --locked --release -p ica-native -- --offline
} finally {
    $env:ICA_NATIVE_DATA_DIR = $previousData
    $env:ICA_NATIVE_CONFIG = $previousConfig
    $env:CARGO_TARGET_DIR = $previousTarget
}
```

默认仍打开「周末散步社」。从会话列表的「全部」点置顶的 **「普通消息演练场」**；底部是链接和引用，上滚看 Markdown、消息状态与长正文。以下操作只改本次演示中的消息；重启可恢复样本。

| 检查项 | 操作和预期 |
| --- | --- |
| 正文 @、QQ 表情、链接 | 找「请 @许帆 看取景图」，点 @ 打开许帆的演示资料；同条有内置「微笑」，下一条为单独的「点赞」。点末尾的 `https://example.invalid/offline-chat`，确认弹窗列出目标主机及完整地址，然后点「取消」。**不要点「浏览器打开」。** |
| Markdown、消息按钮、回应 | 「取景清单」显示标题、列表和代码行；点「标记已阅」只显示本地提示。点 👍 可加一、再点恢复；🎉 初始已由自己选中，再点可取消。 |
| 长昵称、长正文、系统与日期 | 上滚到「长正文」，缩窄窗口或切换聊天布局，观察昵称省略、中文换行和连续英文编号。更上方有居中的系统行；定位到上一页后，对照跨日的时间格式。 |
| 多图引用与话题 | 找「图组回复」；点引用缩略图应打开独立看图并从桥图开始，不应同时跳转聊天。关闭看图窗后，点引用作者或正文应定位高亮原消息。桥图位于 `桥图前😀` 与 `桥图后` 之间，湖图位于对应的后两段之间。「话题 1」可查看聚到同一原消息的两条回复。 |
| 较早页与不可定位 | 点「旧页引用对照」的引用卡可前插旧页并定位「上一页的取景记录」；点「缺失引用对照」的引用卡应提示「已到最早记录，未找到目标」，不会跳到别的消息。 |
| 隐藏、撤回与多选 | 预置的「消息已隐藏」先不显示正文；「恢复显示」可恢复内容。右键「消息已撤回」→「显示」可看本地保留原文。右键普通正文→「多选」，点引用或缩略图，只切换这条的选中状态，不定位、不打开大图。左键拖过几条可见消息，松开确认批量加入选区；再点其中一条应只取消该条。检查选中底色和工具栏，再点「取消多选」，普通点击应恢复。最后可右键多图原消息→「隐藏消息」，回到引用检查缩略图消失；「恢复显示」后缩略图回来。 |

自动化命令（应用内存 Demo，不启动桌面窗口，也不读取真实用户配置）：

```powershell
cargo test --offline --locked --release -p ica-native app::demo::chat::tests::
```

Harness 从主会话列表进入演练场，检查引用图片和引用正文触发不同动作、定位后两张图仍按正文偏移摆放。已存在的合并转发、多图发送及档案复查仍见[测试指南](README.md)。真实 Bridge、远图和外部链接打开不在此流程内。

## 纯图加一

在「普通消息演练场」聊天底部，右键「纯图加一对照」说明后的两张缩略图，点「+1」。应先补齐两张原图，再在同一会话出现一条纯图本地消息；缩略图不用于发送，也不会提交到 Bridge。
