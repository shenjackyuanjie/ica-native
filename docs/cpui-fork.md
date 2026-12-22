# CPUI fork 补丁记录

## 当前状态：使用官方发布的 CPUI 0.4.3

应用和测试统一使用 crates.io 的 `cpui`、`cpui-render`、`cpui-icons` 与 `cpui-test`，现行版本为 [CPUI 0.4.3](https://crates.io/crates/cpui/0.4.3)（见[应用包清单](../ica-native/Cargo.toml)及[锁文件](../Cargo.lock)）。不再使用 Git 补丁或 vendor；普通鼠标滚轮距离沿用上游的系统设置换算，应用不改系统设置。

## 已停止使用的滚轮补丁（历史）

此前基于 CPUI 0.4.0 的 [滚轮补丁](https://github.com/shenjackyuanjie/cpui/commit/786fb184c54c1937c8de32bed27d12abf3b2b002) 给 Windows 普通滚动区使用 1.6 倍，其他平台 1.25 倍，精确像素输入与看图缩放不走额外倍率。切回官方 CPUI 0.4.3 后已移除这段补丁。旧 fork 与提交链接只作历史参考，不是现行依赖或构建前置。

> 光标补丁归档状态（2026-12-18）：**上游已发布，vendor 已移除**。ica-native 在 0.2.10-rc.1 切回 crates.io 的 `cpui` / `cpui-test` 0.4.0，当时移除了根 `Cargo.toml` 的旧补丁和 `vendor/cpui`。这与后来短期使用的滚轮补丁相互独立。
> 本文件保留 2026-12-14 至 2026-12-18 期间 `vendor/cpui` 补丁的来龙去脉、上游协作结果与撤销记录，仅供回溯。下方提到的依赖版本、源码路径与验证结果都是当时的快照。

## 光标闪烁补丁归档与上游落地结果

- `cpui/Cargo.toml` 声明 `cpui = { version = "0.4", features = ["jpeg", "png", "webp"] }` 与开发依赖 `cpui-test = "0.4"`；`Cargo.lock` 将两者及传递依赖 `cpui-icons`、`cpui-render` 锁定到 crates.io registry 的 0.4.0。
- 上游 `DEEIX-AI/cpui` 在 PR #483（`fix: blink the input caret and reset input state on window blur`，2026-12-15 合并到 `dev`，合并提交 `15797232621660a7df7f40ac8a2287119a607fb8`）实现了光标闪烁与窗口失焦时隐藏光标、清理按下/拖拽状态；PR #475 已关闭未合并（关闭于 2026-12-15），由 #483 覆盖并扩展。
- CPUI 0.4.0 于 2026-12-17 发布（crates.io 与 GitHub Release `v0.4.0` 同日发布）。发布说明包含 #474「焦点输入框光标以 530ms 亮 / 530ms 灭闪烁，输入、移动、选区、按下与 IME 组合立即点亮并重置」，以及 #465「窗口失焦不显示光标并丢弃按下中/拖拽状态」，并一并包含 #449、#462、#463 的 Windows IME 候选窗定位与组合态修复。
- 结论：原先为光标闪烁而保留的 vendor 补丁已进入上游正式发布，可以安全回退到 crates.io；实际撤销步骤与 API 适配见下文「撤销 vendor 的实际执行」。

## 为什么 fork / vendor cpui 0.3.0（历史）

- ica-native 曾通过根 `Cargo.toml` 的 `[patch.crates-io] cpui = { path = "vendor/cpui" }` 使用仓库内的 cpui 0.3.0，`cpui`、`cpui-test` 等依赖都解析到这份源码。
- crates.io 的 cpui 0.3.0 在 `crates/cpui/src/paint.rs`（发布包为 `src/paint.rs`）的 `Content::Input` 分支里只在 `if *focused` 时画光标，`TextInput` 也没有维护光标时间或为闪烁安排重绘：焦点输入框的 caret 一旦出现就恒亮，直到失焦。上游 `dev`（修复基于 `e575cd0`）当时同样如此。
- ica 侧在 `ica-native` 提交 `a4fcc37`（`feat(cpui): 修复光标闪烁图片自适应与设置细节`）把光标闪烁补丁放进了 `vendor/cpui`。为让上游维护者也可获得该行为，在 GitHub fork 了 `DEEIX-AI/cpui`，提交 issue 与 PR，目标是从上游合并后移除本地 vendor。

## 上游协作信息（历史）

| 项目 | 值 |
| --- | --- |
| 上游仓库 | <https://github.com/DEEIX-AI/cpui>（默认分支 `dev`；`main` 只放已发布版本，PR 目标为 `dev`） |
| Fork | <https://github.com/shenjackyuanjie/cpui>（账号 `shenjackyuanjie`） |
| Fork 分支 | `fix/blink-focused-caret`（基于上游 `dev` `e575cd0`） |
| Fork 提交 | `e15a207` `fix: blink the focused input caret`（实现 + 测试）；`d912b2d` `docs(changelog): note blinking input caret`（`CHANGELOG.md` `[Unreleased]` → Fixed，带 `(#475)`） |
| Issue | <https://github.com/DEEIX-AI/cpui/issues/474> — TextInput caret stays solid while focused instead of blinking（已由 #483 在 0.4.0 解决） |
| Pull Request #475 | <https://github.com/DEEIX-AI/cpui/pull/475> — `fix: blink the focused input caret` → `DEEIX-AI/cpui:dev`（CLOSED，未合并；2026-12-15 关闭） |
| Pull Request #483 | <https://github.com/DEEIX-AI/cpui/pull/483> — `fix: blink the input caret and reset input state on window blur` → `DEEIX-AI/cpui:dev`（2026-12-15 合并，随 0.4.0 发布） |
| 署名 | 两个 fork 提交的作者为 `shenjack <3695888@qq.com>`，末尾带 `Co-authored-by: deepseek-flash-1214 <deepseek-flash-1214@deepseek.com>` |
| 上游贡献规则 | 标题/提交主题须匹配 `type(scope): subject`，scope 只允许 `[a-z0-9-]+`（下划线不合格），所以用的是无 scope 的 `fix: ...` / `docs(changelog): ...`；需更新 `CHANGELOG.md`，并需每个提交作者签署 CLA |
| 最终状态（2026-12-18） | `@shenjackyuanjie` 已签署 CLA；PR #475 关闭未合并，#483 由上游合并并随 0.4.0 发布。未配置 GPG 签名密钥，提交为未签名（未改任何全局 git 配置）。 |

## vendor 路径与补丁文件范围（历史）

- Vendor 路径：`vendor/cpui`（cpui 0.3.0 crates.io 发布包内容 + 本地补丁），已在 0.2.10-rc.1 删除。
- 对照基线：本机 registry `D:\apps\rust\cargo\registry\src\rsproxy.cn-e3de039b2554c837\cpui-0.3.0`（其他机器的 registry hash 可能不同）。
- 相对 registry 0.3.0 删除了 `android/java/dev/cpui/` 下三个仅用于 Android 集成的 Java 源文件（`CpuiActivity.java`、`CpuiInputConnection.java`、`CpuiInputView.java`）；CPUI 在桌面构建中不会编译这些文件，Rust 侧带 `cfg(target_os = "android")` 的平台代码原样保留。
- 除上述删除外，相对 registry 0.3.0 另有 13 个文件有差异。真正改变运行行为的有两项：`a4fcc37` 的光标闪烁补丁，以及 `0463f62` 之后给 `Dialog` 增加的本地宽度配置 `.w(...)`（未进上游）。其余差异是 rustfmt 换行/格式重排（`context/focus.rs`、`context/images.rs`、`context/pointer.rs`、`context/snap.rs`、`context/text.rs`、`context/touch/tests.rs` 等整文件只是重排，未带到上游）。

### 光标闪烁功能改动（vendor 与上游 PR 同源，已由 0.4.0 取代）

| 文件（vendor 路径） | 改动 |
| --- | --- |
| `src/context.rs` | 新增 `caret_blinks: IdMap<Id, (Instant, u64)>`，记录每个输入框光标最近一次重置/点亮的时刻与最近使用的帧；初始化；每轮按 `frame` 淘汰不再出现的条目。 |
| `src/element.rs` | `Content::Input` 增加 `caret: bool`（本帧是否绘制闪烁 caret），与 `focused` 分开。 |
| `src/context/damage.rs` | 计算 `Content::Input` 绘制指纹时把 `caret` 一起 hash，闪烁相位翻转能触发局部重绘，不必整窗重画。 |
| `src/paint.rs` | 只有 `*caret` 为真时才画 accent 光标条；文本选区高亮仍按 `*focused` 绘制。 |
| `src/ui/text_input/editor.rs` | `Editor::element` 增加 `caret_visible: bool` 参数，写入 `caret: focused && caret_visible`。 |
| `src/ui/text_input.rs` | 新增 `CARET_BLINK = 530ms`；按当前时间与最近重置时间计算相位，决定 `caret_on` 和下一次唤醒延迟；失焦移除条目；调用 `ui.request_repaint_after(wait)`；把 `caret_on` 传给 `editor.element`。 |

### 本地 Dialog 宽度补丁（未进上游，已随 vendor 移除）

- `0463f62`（`feat(auto-sign): 间隔改为单轨双端范围滑块并让待签队列自动跟随`）曾给 `vendor/cpui/src/ui/popup.rs` 的 `Dialog` 增加 `width: Option<f32>` 与 `.w(width: impl Length)`，让自动签到弹窗使用 560 逻辑像素面板（默认仍为 512，随字号放大并限制在窗口边距内）。
- `04a4a0d`（`feat(mentions): 对齐 Electron @ 群成员弹窗与头像`）随后在 `@ 群成员` 弹窗上使用 `.w(360)`。这两个调用都只依赖本地 vendor 的私有扩展，上游 0.3.0 与 0.4.0 的 `Dialog` 均没有宽度配置 API（只有 `Drawer::w` 等其它弹层支持）。
- 撤销 vendor 时未继续通过 fork 或 vendoring 保留这 48 像素的视觉增强：`cpui/src/features/auto_sign/view.rs` 移除 `.w(560)` 与 `DIALOG_WIDTH`，`cpui/src/chat/composer/mentions.rs` 移除 `.w(360)`，两处弹窗改由 CPUI 0.4.0 的对话框默认面板宽度（512 逻辑像素，随字号放大并在窗口边距内自适应）排版；自动签到测试改为断言面板使用默认宽度且完整落在窗口内，仍验证 782 群虚拟队列、范围滑块与最小窗口布局。
- 影响：`@ 群成员` 弹窗比 0.2.9 更宽，全群自动签到弹窗比 0.2.9 略窄（约 48 逻辑像素）；控件、键盘操作、队列滚动与无障碍角色均未改变。若后续需要还原特定宽度，应先向上游提交公开的 `Dialog` 宽度 API，而不是恢复本地 vendor。

### 行为约定（vendor 补丁历史）

- 焦点输入框（单行 `text_input` 与多行 `textarea` 共用 `TextInput`）光标以 530ms 为半周期闪烁：亮 530ms、灭 530ms，完整周期 1060ms，只要焦点还在就持续；只读但聚焦的输入同样闪烁。
- 以下动作立即把光标重置为亮，并把半周期起点设为当前帧：输入/删除/粘贴/撤销等文本或选区变化（`response.changed`）、光标移动键（`steered`）、焦点到达或 IME 组合态变化（`followed`，含 preedit 或正在转换段变化）、指针按下/按住/抬起（`pressing`，含拖拽选择与点击定位）、右键（`secondary`）、任意按键或文本输入。失焦时条目不保留，再次聚焦从亮开始；禁用输入不聚焦、不绘制。
- 失焦（或该输入不再绘制）时删除闪烁状态，不画 caret，也不再安排唤醒；IME 使用的 caret 矩形仍照常上报，不随闪烁隐藏。
- 不空转：安静但聚焦时 `FrameOutput::repaint` 为 `false`，只通过 `request_repaint_after` 把唤醒时间设在下一个半周期边界（`FrameOutput::wake`）；每次边界（亮→灭或灭→亮）才重绘一次。
- 上游 0.4.0 的最终实现进一步在窗口失焦时隐藏光标并清理按下/拖拽状态（#465），并覆盖 IME 组合态下点击、撤销、回车等输入边界（#462、#463）；当时 ica-native 不再维护自己的闪烁算法，聚焦输入框光标行为以 CPUI 0.4.0 为准，由 `preferences::dialog::tests::cursor::focused_input_caret_blinks_on_boundaries_without_continuous_repaint` 等测试看护。

### 移植到上游 `dev` 的适配（历史）

- 上游 0.3.0 之后已有焦点输入回收、IME 候选窗定位（#456）等改动：`crates/cpui/src/element.rs` 的变体名是 `Content::Input`，源码根从 `src/` 移到 `crates/cpui/src/`；只按功能逐点移植，没有整份覆盖旧 vendor。
- 重置条件在上游用 `ctx.input.widget_keys()` / `ctx.input.widget_text()` 替代 vendor 的原始 `ctx.input.keys` / `ctx.input.text`，这样上游为程序化聚焦暂存/重放的键盘输入也会重置闪烁。除此之外算法与 vendor 一致。
- 上游 PR 额外新增两条 `cpui-test` 行为测试（`crates/cpui/tests/integration/editing.rs`）：`a_focused_caret_blinks_at_a_steady_cadence_without_spinning` 与 `user_actions_reset_the_caret_blink_and_losing_focus_hides_it`。
- 上游 PR 同时按仓库规范在 `CHANGELOG.md` 的 `[Unreleased]` → Fixed 加了一行用户可见变化说明。没有新增公共 API，未改文档指南。

### 上游验证记录（历史：2026-12-15，Windows，rustc 1.100.1，fork 工作副本）

- `cargo fmt --all --check`：通过。
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`：通过。
- `cargo test -p cpui --all-features`：通过（172 单元 + 4 i18n + 538 集成 + 6 zero-alloc + 1458 doctest，8 个 doctest ignored）。
- `cargo test --workspace --all-features --exclude cpui-render`：通过的其余 crate 测试。
- `cargo test --workspace --all-features`：在未改动的 `cpui-render` 单元测试 `text::glyphs::tests::emoji_sequences_are_composed_by_the_emoji_font` 失败（本机 emoji 字体字形数量 `2` vs `1`），与本补丁无关，已在 PR 说明。
- 未运行会打开真实窗口的 `cargo run --release -p cpui-bench`；GPG 未签名，未改任何全局 git 配置。

## 撤销 vendor 的实际执行（2026-12-18，0.2.10-rc.1）

1. 核对上游发布：crates.io `cpui` 0.4.0（2026-12-17 发布，checksum `84d00bfa1dcbe909d6ae939596cb83786968f9e6edbf2a396a1adf7562f338da`）与 GitHub Release `v0.4.0` 的发布说明；下载发布包确认包含光标闪烁实现（`src/context.rs`、`src/ui/text_input.rs` 等）及窗口失焦修复。
2. 更新 `cpui/Cargo.toml`：`cpui = { version = "0.4", features = ["jpeg", "png", "webp"] }`、`cpui-test = "0.4"`；删除根 `Cargo.toml` 的 `[patch.crates-io] cpui = { path = "vendor/cpui" }` 及说明注释。
3. 删除 `vendor/cpui` 目录与空的 `vendor/`；仓库不再有只为本补丁存在的脚本或忽略规则。
4. 刷新 `Cargo.lock`：`cpui` 由路径依赖改为 crates.io registry 0.4.0，并同步 `cpui-icons`、`cpui-render`、`cpui-test` 到 0.4.0；`cargo tree -i cpui` 显示 `cpui v0.4.0` 仅由 `ica-native` 与 `cpui-test v0.4.0` 依赖，不再出现 `vendor/cpui`。
5. 适配两处 `Dialog::w` 调用并调整自动签到测试断言；其余 CPUI API 在 0.4.0 下无需源码改动。同步更新 `README.md`、`docs/testing/README.md` 与 `CHANGELOG.md`。
6. 按 ica-native 验证规范运行格式检查、严格 Clippy、全工作区离线锁定测试、发布构建与隔离数据目录离线冒烟；结果记录在 `CHANGELOG.md` 0.2.10-rc.1 与对应提交说明中。

## 后续跟随上游

- 直接修改 `ica-native/Cargo.toml` 的 `cpui` / `cpui-test` 版本要求并运行 `cargo update` / `cargo metadata`，保持 crates.io 来源；不要再为单点视觉增强恢复 `vendor/cpui`。
- 若未来发现必须由本地携带的缺陷修复，先向上游提交 issue/PR；在修复进入正式发布前，只能使用指向不可变 revision 的临时 Git 依赖或明确说明理由的隔离补丁方案，并继续同步回上游。
