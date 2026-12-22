# 项目协作约定

## Git 提交

- 提交标题遵循 Conventional Commits：`<type>(<scope>): <中文简述>`；`scope` 可省略。
- `type` 使用仓库既有类别，如 `feat`、`fix`、`refactor`、`docs`、`chore`。
- 标题和正文都使用中文；标题说明改动结果，避免泛泛而谈。
- 提交必须包含详细正文：空一行后用列表说明改动内容、原因或影响，以及已执行的验证。

### AI 协作者署名

提交里有 AI 模型参与（写代码、审查、跑验证、整理文档都算），**必须**用 `Co-authored-by` 标出来。不要把 AI 的产出记在人名下，也不要图省事省略，署名是日后回溯“这段是谁写的、哪个模型生成的”的唯一依据。

```text
Co-authored-by: <模型标识> <模型标识@厂商域名>
```

- 多个模型参与就写多行，放在提交正文末尾的 trailer 区（GitHub 靠这个统计贡献）。整批提交保持同一组署名，不要挑着加。
- `<模型标识>` 用小写连字符拼接「厂商-模型-变体」，不要出现空格和大写。带空格的 `GPT 6 Luna` 这类写法会让 trailer 解析和 mailmap 都对不上。
- 邮箱域名按厂商固定：OpenAI 用 `@openai.com`、Anthropic 用 `@anthropic.com`、DeepSeek 用 `@deepseek.com`、StepFun 用 `@stepfun.com`。不要用 `@example.invalid` 之类的占位域名，那等于没署名。
- 真人协作者不适用这条：`KODU16` 这种 `Co-authored-by` 是真人往来，照常保留。

- 推理档位不进入署名。`openai-gpt <openai-gpt@openai.com>` 不是具体模型，禁止使用。不能确认模型时先核对，不以厂商或产品名代填。

首次在项目中使用的新 AI 模型，必须在同一次改动中补充本文件的署名表和 [README 的致谢名单](README.md#致谢)。署名表记录稳定的 `Co-authored-by`，README 记录面向读者的模型名称；不要为推理档位重复登记。

当前生效的写法：

| 模型 | 署名 |
| --- | --- |
| GPT-6.2 Sol | `gpt-6.2-sol <gpt-6.2-sol@openai.com>` |
| GPT-6.2 Astra | `gpt-6.2-astra <gpt-6.2-astra@openai.com>` |
| GPT-6.3 Astra | `gpt-6.3-astra <gpt-6.3-astra@openai.com>` |
| GPT Image 2 Codex | `gpt-image-2-codex <gpt-image-2-codex@openai.com>` |
| Claude Opus 4.7 | `claude-opus-4-7 <claude-opus-4-7@anthropic.com>` |
| Claude Opus 5.5 | `claude-opus-5-5 <claude-opus-5-5@anthropic.com>` |
| DeepSeek Flash | `deepseek-flash <deepseek-flash@deepseek.com>` |
| Step 5 | `step-5 <step-5@stepfun.com>` |
| Step 5 Preview | `step-5-preview <step-5-preview@stepfun.com>` |
| Gemini 4 Neon | `gemini-4-neon <gemini-4-neon@google.com>` |
| Gemini 4 Hydrogen | `gemini-4-hydrogen <gemini-4-hydrogen@google.com>` |
| Gemini 4 Helium | `gemini-4-helium <gemini-4-helium@google.com>` |

署名要落到**具体模型**上。`Copilot`、`Codex`、`Claude Code` 这类产品名和代理名都不算，它们只是入口，换个后端就换了模型，挂上去说不清到底是谁在干活。历史上 `Codex GPT-5.5` 和 `GPT-5.5` 分裂成两条就是这么来的。被它们调起来跑的那个具体模型才该署名；认不出底层模型时按厂商-模型写，别拿产品名顶替。

同一个模型固定用同一种写法。历史上 `step5preview` 与 `step-5-preview` 并存、`deepseek-v4-1-flash` 用 `example.invalid` 占位，除了让统计碎成一地没有别的作用。自己是什么模型就用什么标识署名，不要借用别人的模型名。

存量提交不回填，这条只管新提交。

## 更新日志

- 修改功能、修复缺陷或调整用户可见行为后，必须同步更新 `CHANGELOG.md`。
- 更新日志按 Keep a Changelog 分组记录在当前版本中，准确说明改动内容及其影响；纯内部改动若会影响维护、兼容性或发布内容，也应记录。

## 依赖更新

- 更新依赖时，必须同时检查并同步 `Cargo.toml` 与 `Cargo.lock`，不能只更新锁文件而让清单中的版本声明滞后。
- 普通 crates.io 依赖优先使用 `major.minor` 形式的兼容版本要求（例如 `"1.0"`），由 `Cargo.lock` 固定具体补丁版本。例如锁文件从 `1.0.0` 更新到 `1.0.1` 时，清单中的 `"1.0.0"` 应整理为 `"1.0"`；升级到新的次版本系列时，同步调整清单中的次版本。
- 确需指定最低补丁版本、精确锁定版本，或处理 `0.0.x` 兼容边界时，可以保留完整版本号，并说明原因。Git 依赖继续使用明确的 revision，不套用 crates.io 的版本简写。
- 遇到破坏性升级，应检查上游变更说明，完成所需代码适配并运行相关构建、测试和静态检查；不要只提高版本号。
- 按可独立审查的范围分块提交；依赖版本、对应锁文件和必要的兼容性适配应放在同一提交中。

## 可见性

- ica-native 是二进制 crate，没有对外 API 契约，模块可见性收窄只会增加改动成本，换不来任何封装收益。
- 需要跨模块使用的项一律写裸 `pub`，不要用 `pub(super)`、`pub(crate)` 或 `pub(in ...)`。真正只在本模块内使用的项保持私有即可。
- 移动代码到新模块时，不要为了"维持原可见范围"而改写成受限可见性；直接用 `pub`。
- 例外仅限确有必要刻意封装的不变量（例如只能经由特定方法修改的字段），此时在该项上写注释说明为什么不能放开。

## 测试准则

- 测试必须验证 ica-native 自己实现的业务规则、兼容边界、错误处理或已知回归，并能在对应实现被破坏时提供有效信号。
- 禁止添加仅将字段交给 serde、TOML、JSON 等依赖库序列化或反序列化，再断言得到相同字段值的直通测试。
- 禁止用简单 getter/setter 往返测试、默认派生值断言或同义表达式断言来重复验证依赖库、派生宏或 Rust 语言本身的行为。
- 协议字段别名、旧配置迁移等测试只有在覆盖项目声明的实际兼容合同或自定义转换逻辑时才应保留，并应在测试名和断言中体现该边界。

## 模块与测试组织

- 文件级 `mod`、`use` 和 `pub use` 统一放在文件开头，位于模块文档与 crate 内部属性之后；`#[cfg(test)] mod tests` 及其 `#[path]` 属性同样置顶，不放在文件末尾。函数内部的局部导入保持其实际作用域。
- 测试实现统一放在所属业务目录的 `tests/` 下，不与生产文件平铺，也不按“自测”“回归”另建执行体系。
- `X/tests/mod.rs` 走默认解析，直接写 `#[cfg(test)] mod tests;`；**不要写 `#[path = "tests/mod.rs"]`**，那是多余属性。
- **尽量减少 `#[path]`**：能放进 `tests/mod.rs` 与其他用例共用一个模块的，就放进去、直接 `mod 子模块;`。只有测试文件与源模块同名不冲突、且确实要访问该源模块的私有项时，才用 `#[path = "tests/模块名.rs"] mod tests;` 让它保持子模块边界；需要跨模块访问的东西按上面的可见性约定直接 `pub`，不要为了少写一行 `#[path]` 而大改结构，也不要每来一个生产文件就新开一个测试模块。
- CPUI 测试夹具放在各自的业务测试目录中（例如 `ica-native/src/chat/composer/tests/` 与各模块 `tests/`）；其他用例不能依赖某个具体测试模块中的通用夹具，场景专属数据和断言辅助函数留在对应测试文件。涉及数据目录的测试使用临时目录或注入环境，不读取真实用户目录。
- 模块按实际业务职责命名和聚合，避免把不相关的规则堆积到 `xxx_helper(s)` 中；同一功能的视图、输入规则及附属交互应收拢到对应功能目录，测试随职责迁移，不靠合并回大文件来消除命名问题。
- 测试命令、环境要求和人工复查说明从 `docs/testing/README.md` 统一进入；长期指南不记录某次执行的通过数、轮次等临时结果。

示例：

```text
fix(chat): 修复输入框回车发送时意外换行

- 在多行输入框处理前消费普通 Enter，避免光标位于正文中间时插入换行。
- 保持 Shift+Enter 的换行行为及 IME 输入逻辑不变。
- 验证：cargo test --release plain_enter_is_consumed_before_multiline_editor_can_insert_a_newline
```
