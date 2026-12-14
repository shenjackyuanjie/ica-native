# CPUI fork 与光标闪烁补丁留档

> 留档日期：2026-12-14。本文件只记录 `vendor/cpui` 补丁的来龙去脉、上游修复进度和同步/撤销步骤，不改变 ica-native 的依赖解析。

## 为什么 fork / vendor cpui 0.3.0

- ica-native 通过根 `Cargo.toml` 的 `[patch.crates-io] cpui = { path = "vendor/cpui" }` 使用仓库内的 cpui 0.3.0，`cpui`、`cpui-test` 等依赖都解析到这份源码。
- crates.io 的 cpui 0.3.0 在 `crates/cpui/src/paint.rs`（发布包为 `src/paint.rs`）的 `Content::Input` 分支里只在 `if *focused` 时画光标，`TextInput` 也没有维护光标时间或为闪烁安排重绘：焦点输入框的 caret 一旦出现就恒亮，直到失焦。上游 `dev`（修复基于 `e575cd0`）仍然如此。
- ica 侧在 `ica-native` 提交 `a4fcc37`（`feat(cpui): 修复光标闪烁图片自适应与设置细节`）把这项最小补丁放进了 `vendor/cpui`。为让上游维护者也可获得该行为，本次在 GitHub fork 了 `DEEIX-AI/cpui`，提交 issue 与 PR，目标是从上游合并后移除本地 vendor。

## 上游协作信息

| 项目 | 值 |
| --- | --- |
| 上游仓库 | <https://github.com/DEEIX-AI/cpui>（默认分支 `dev`；`main` 只放已发布版本，PR 目标为 `dev`） |
| Fork | <https://github.com/shenjackyuanjie/cpui>（账号 `shenjackyuanjie`） |
| Fork 分支 | `fix/blink-focused-caret`（基于上游 `dev` `e575cd0`） |
| Fork 提交 | `e15a207` `fix: blink the focused input caret`（实现 + 测试）；`d912b2d` `docs(changelog): note blinking input caret`（`CHANGELOG.md` `[Unreleased]` → Fixed，带 `(#475)`） |
| Issue | <https://github.com/DEEIX-AI/cpui/issues/474> — TextInput caret stays solid while focused instead of blinking（OPEN） |
| Pull Request | <https://github.com/DEEIX-AI/cpui/pull/475> — `fix: blink the focused input caret` → `DEEIX-AI/cpui:dev`（OPEN，未标记 draft，GitHub 显示 MERGEABLE；`mergeStateStatus` 为 BLOCKED，尚未合并） |
| 署名 | 两个提交的作者为 `shenjack <3695888@qq.com>`，末尾带 `Co-authored-by: deepseek-flash-1214 <deepseek-flash-1214@deepseek.com>` |
| 上游贡献规则 | 标题/提交主题须匹配 `type(scope): subject`，scope 只允许 `[a-z0-9-]+`（下划线不合格），所以用的是无 scope 的 `fix: ...` / `docs(changelog): ...`；需更新 `CHANGELOG.md`，并需每个提交作者签署 CLA |
| 当前状态（2026-12-15） | `@shenjackyuanjie` 已在 PR #475 评论签署 CLA，CLA 机器人确认所有提交作者均已签署。PR 仍为 OPEN，等待上游维护者审阅与合并；crates.io 最新发布仍为 `v0.3.0`（2026-12-12），未包含光标闪烁修复，因此继续保留 `vendor/cpui`。未配置 GPG 签名密钥，提交为未签名（未改任何全局 git 配置）。 |

## vendor 路径与补丁文件范围

- Vendor 路径：`vendor/cpui`（cpui 0.3.0 crates.io 发布包内容 + 光标闪烁补丁）。
- 对照基线：本机 registry `D:\apps\rust\cargo\registry\src\rsproxy.cn-e3de039b2554c837\cpui-0.3.0`（其他机器的 registry hash 可能不同）。
- 相对 registry 0.3.0 删除了 `android/java/dev/cpui/` 下三个仅用于 Android 集成的 Java 源文件（`CpuiActivity.java`、`CpuiInputConnection.java`、`CpuiInputView.java`）；CPUI 在桌面构建中不会编译这些文件，Rust 侧带 `cfg(target_os = "android")` 的平台代码原样保留。
- 除上述删除外，相对 registry 0.3.0 另有 13 个文件有差异，其中真正改变运行行为的只有光标闪烁；其余差异是 rustfmt 换行/格式重排（`context/focus.rs`、`context/images.rs`、`context/pointer.rs`、`context/snap.rs`、`context/text.rs`、`context/touch/tests.rs` 等整文件只是重排，未带到上游）。

### 光标闪烁功能改动（vendor 与上游 PR 同源）

| 文件（vendor 路径） | 改动 |
| --- | --- |
| `src/context.rs` | 新增 `caret_blinks: IdMap<Id, (Instant, u64)>`，记录每个输入框光标最近一次重置/点亮的时刻与最近使用的帧；初始化；每轮按 `frame` 淘汰不再出现的条目。 |
| `src/element.rs` | `Content::Input` 增加 `caret: bool`（本帧是否绘制闪烁 caret），与 `focused` 分开。 |
| `src/context/damage.rs` | 计算 `Content::Input` 绘制指纹时把 `caret` 一起 hash，闪烁相位翻转能触发局部重绘，不必整窗重画。 |
| `src/paint.rs` | 只有 `*caret` 为真时才画 accent 光标条；文本选区高亮仍按 `*focused` 绘制。 |
| `src/ui/text_input/editor.rs` | `Editor::element` 增加 `caret_visible: bool` 参数，写入 `caret: focused && caret_visible`。 |
| `src/ui/text_input.rs` | 新增 `CARET_BLINK = 530ms`；按当前时间与最近重置时间计算相位，决定 `caret_on` 和下一次唤醒延迟；失焦移除条目；调用 `ui.request_repaint_after(wait)`；把 `caret_on` 传给 `editor.element`。 |

### 行为约定

- 焦点输入框（单行 `text_input` 与多行 `textarea` 共用 `TextInput`）光标以 530ms 为半周期闪烁：亮 530ms、灭 530ms，完整周期 1060ms，只要焦点还在就持续；只读但聚焦的输入同样闪烁。
- 以下动作立即把光标重置为亮，并把半周期起点设为当前帧：输入/删除/粘贴/撤销等文本或选区变化（`response.changed`）、光标移动键（`steered`）、焦点到达或 IME 组合态变化（`followed`，含 preedit 或正在转换段变化）、指针按下/按住/抬起（`pressing`，含拖拽选择与点击定位）、右键（`secondary`）、任意按键或文本输入。失焦时条目不保留，再次聚焦从亮开始；禁用输入不聚焦、不绘制。
- 失焦（或该输入不再绘制）时删除闪烁状态，不画 caret，也不再安排唤醒；IME 使用的 caret 矩形仍照常上报，不随闪烁隐藏。
- 不空转：安静但聚焦时 `FrameOutput::repaint` 为 `false`，只通过 `request_repaint_after` 把唤醒时间设在下一个半周期边界（`FrameOutput::wake`）；每次边界（亮→灭或灭→亮）才重绘一次。

### 移植到上游 `dev` 的适配

- 上游 0.3.0 之后已有焦点输入回收、IME 候选窗定位（#456）等改动：`crates/cpui/src/element.rs` 的变体名是 `Content::Input`，源码根从 `src/` 移到 `crates/cpui/src/`；只按功能逐点移植，没有整份覆盖旧 vendor。
- 重置条件在上游用 `ctx.input.widget_keys()` / `ctx.input.widget_text()` 替代 vendor 的原始 `ctx.input.keys` / `ctx.input.text`，这样上游为程序化聚焦暂存/重放的键盘输入也会重置闪烁。除此之外算法与 vendor 一致。
- 上游 PR 额外新增两条 `cpui-test` 行为测试（`crates/cpui/tests/integration/editing.rs`）：`a_focused_caret_blinks_at_a_steady_cadence_without_spinning` 验证 530ms 灭/1060ms 亮、`repaint == false` 与只安排下一次 `wake`；`user_actions_reset_the_caret_blink_and_losing_focus_hides_it` 验证失焦立即隐藏且无唤醒，以及输入、方向键移动、鼠标拖拽选择、IME 组合、点击输入框各自重置完整半周期。
- 上游 PR 同时按仓库规范在 `CHANGELOG.md` 的 `[Unreleased]` → Fixed 加了一行用户可见变化说明。没有新增公共 API，未改文档指南。

### 上游验证记录（Windows，rustc 1.100.1，fork 工作副本）

- `cargo fmt --all --check`：通过。
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`：通过。
- `cargo test -p cpui --all-features`：通过（172 单元 + 4 i18n + 538 集成 + 6 zero-alloc + 1458 doctest，8 个 doctest ignored）。
- `cargo test --workspace --all-features --exclude cpui-render`：通过的其余 crate 测试。
- `cargo test --workspace --all-features`：在未改动的 `cpui-render` 单元测试 `text::glyphs::tests::emoji_sequences_are_composed_by_the_emoji_font` 失败（本机 emoji 字体字形数量 `2` vs `1`），与本补丁无关，已在 PR 说明。
- 未运行会打开真实窗口的 `cargo run --release -p cpui-bench`；GPG 未签名，未改任何全局 git 配置。

## 与上游同步 / 升级步骤

1. 先看 PR #475 / issue #474 与上游 `CHANGELOG.md`：确认目标 cpui 版本是否已包含光标闪烁。已包含就走下一节撤销 vendor；未包含才需要继续维护补丁。
2. 从 crates.io 取目标版本的发布源码（保持发布包规范化后的 `Cargo.toml`，不要把上游 git 工作区里引用 workspace 的原始 `Cargo.toml` 直接塞进 `vendor/cpui`），先整体替换 `vendor/cpui`。
3. 若目标版本仍缺闪烁，按上表六个文件的最小改动在 `vendor/cpui` 重放（或从 fork 的 `fix/blink-focused-caret` 取对应提交；注意上游 crate 路径是 `crates/cpui/src/...`，vendor 是 `src/...`，且上游变体/输入字段名可能继续演进）。只移植功能，不搬运 vendor 里 rustfmt 重排噪音。
4. 更新 `Cargo.lock` 并确认依赖仍指向 vendor：在 `ica-native` 运行 `cargo tree -i cpui`（应看到指向 `vendor/cpui` 的路径依赖），跑 `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo test --workspace`，重点手动回归：聚焦单行/多行输入框亮灭、键入/点击/选择/方向键/IME 立即变亮、失焦隐藏、静置时不持续占 CPU。
5. 同步上游 fork 分支时，`git fetch upstream dev` 后把功能提交变基到最新 `upstream/dev`，解决冲突并重跑上游 `scripts/check.sh`；只推 `shenjackyuanjie/cpui` 的 PR 分支，必要时对自己的 fork 用 `--force-with-lease`，不 force push 上游、不改上游分支保护或全局 git 配置。

## 上游合并后撤销 vendor、改回 crates.io

只有修复进入 crates.io 的正式发布版本后才把依赖切回 registry；仅合并到上游 `dev` 时 crates.io 还没有该版本，继续保留 vendor，或临时用固定 `rev` 的 git 依赖，不要指向移动分支。

1. 查 crates.io / 上游 `CHANGELOG.md`，记下包含该修复的版本（例如假设为 `0.3.x`；以实际发布为准）。
2. 更新 `cpui/Cargo.toml`：`cpui = { version = "0.3", features = ["jpeg", "png", "webp"] }` 与 `cpui-test = "0.3"` 的版本要求要能解析到该发布版；若发布跨越到不兼容的次版本，同步改成对应 `0.x` 并处理 API 变化。
3. 删除 ica-native 根 `Cargo.toml` 里的 `[patch.crates-io] cpui = { path = "vendor/cpui" }` 及其上方说明注释。
4. 删除 `vendor/cpui` 目录（以及任何只为本补丁存在的脚本/忽略规则）。
5. 在 `ica-native` 运行 `cargo update -p cpui -p cpui-test`，再运行 `cargo tree -i cpui` 确认解析到 crates.io registry 版本而不是 `vendor/cpui`；检查 `Cargo.lock` 中 cpui 条目来自 registry。
6. 跑 `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`，手工回归光标闪烁与 IME/选区/失焦行为；按 ica-native 提交规范（中文提交、更新 `CHANGELOG.md`）提交这次依赖与 vendor 清理。
7. 在本文件或后续变更说明中把状态标记为“上游已发布，vendor 已移除”，保留 issue/PR 链接用于回溯。
