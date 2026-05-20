# matcha 使用手册

本文档说明如何在本地使用 matcha。当前版本提供一个通用写入入口：调用方通过标准输入传入正文，通过 JSON 元信息传入标题、来源、项目和标签；同时提供 `compile` 命令，把 `raw/` 中的碎片整理成项目 wiki 页面。

## 当前能力

当前版本适合把任意来源的内容写入 Obsidian vault 的 `raw/` 目录。matcha 只负责写入过程，不判断内容是否值得记录。

当前版本已经支持以下能力：

- 从标准输入读取正文。
- 写入 `raw/<project>/` 或 `raw/inbox/`。
- 生成 Markdown frontmatter。
- 写入前过滤常见敏感内容。
- 基于来源、标题和正文去重。
- 使用 Pi agent 编译 raw 笔记，生成项目 wiki 页面。
- 返回结构化 JSON 结果。

## 安装

如果要让 agent 自动安装，请让 agent 阅读 [matcha Agent 安装说明](agent-install.md)。

matcha 使用 Rust 构建。先确认本机能运行 Cargo：

```bash
cargo --version
```

构建项目：

```bash
cargo build --release
```

构建产物位于 `target/release/matcha`。

## 配置

matcha 需要知道目标 vault 目录。推荐先运行 `init` 生成本地配置文件：

```bash
matcha init --vault-dir "$HOME/Documents/yuan/yuan" --provider openai --model gpt-4o
```

默认配置文件位置是：

```text
~/.config/matcha/config.toml
```

也可以指定配置文件路径：

```bash
matcha init --config ./matcha.toml --vault-dir "$HOME/Documents/yuan/yuan" --model gpt-4o
```

生成的配置大致如下：

```toml
vault_dir = "/Users/yuan/Documents/yuan/yuan"

[model]
provider = "openai"
name = "gpt-4o"
# api_key = ""
# base_url = "https://api.openai.com/v1"
context_window = 128000
max_tokens = 8192
thinking = "medium"

[compile]
max_turns = 12
```

如果配置已经存在，`init` 不会直接覆盖。确认要覆盖时加 `--force`：

```bash
matcha init --force --vault-dir "$HOME/Documents/yuan/yuan" --model gpt-4o
```

配置文件路径也可以通过环境变量覆盖：

```bash
export MATCHA_CONFIG="./matcha.toml"
```

环境变量仍然可用，并且优先级高于配置文件：

```bash
export MATCHA_VAULT_DIR="$HOME/Documents/yuan/yuan"
export MATCHA_MODEL_NAME="gpt-4o"
export MATCHA_MODEL_API_KEY="..."
```

如果没有设置 `MATCHA_VAULT_DIR`，matcha 会按以下顺序读取 vault：

1. 读取 `~/.config/matcha/config.toml` 中的 `vault_dir`。
2. 执行 `pearl config --json`，读取 `vault_path`。
3. 读取 `~/.config/pearl/config.toml` 中的 `vault_path`。
4. 读取 `~/.config/pearl/state.json` 中的 `default`。

查看当前解析结果：

```bash
matcha config
```

查看 matcha 现在能不能写入：

```bash
matcha status
```

`config` 和 `status` 默认输出给人看的文本。脚本读取时加 `--json`：

```bash
matcha config --json
matcha status --json
```

## 写入内容

使用 `matcha write` 写入内容。正文从标准输入传入，元信息通过 `--meta` 传入：

```bash
echo "选择 Rust 重写 matcha" | matcha write \
  --meta '{"type":"decision","title":"use Rust for matcha","project":"matcha","source":"session:abc","tags":["architecture","rust"]}'
```

`--meta` 接收一个 JSON 对象。当前支持以下字段：

| 字段 | 作用 |
| --- | --- |
| `type` | 内容类型，例如 `note`、`fact`、`decision`、`clip`、`raw`。默认值是 `note`。 |
| `title` | 笔记标题。如果不传，matcha 使用正文第一行作为标题。 |
| `source` | 来源标识，例如 `session:abc`、`url:https://example.com`、`feishu:msg_xxx`。 |
| `project` | 项目名。传入后写入 `raw/<project>/`。 |
| `tags` | 标签数组，例如 `["architecture","rust"]`。 |

如果只想快速写入一条 inbox 笔记，可以省略大部分元信息：

```bash
echo "明天检查 CI" | matcha write --meta '{"tags":["todo"]}'
```

写入成功后，matcha 输出 JSON：

```json
{
  "status": "written",
  "output_path": "/vault/raw/matcha/2026-05-19-use-Rust-for-matcha-beaa5864.md",
  "fingerprint": "beaa5864..."
}
```

## 写入位置

matcha 使用简单路由规则：

```text
有 project  -> raw/<project>/YYYY-MM-DD-<title>-<hash>.md
无 project  -> raw/inbox/YYYY-MM-DD-<title>-<hash>.md
```

`type` 和 `tags` 只写入 frontmatter，不改变文件位置。

## 文件格式

matcha 生成的文件使用 Markdown 和 YAML frontmatter：

```markdown
---
title: use Rust for matcha
type: decision
date: 2026-05-19
created: 2026-05-19T09:23:22.905540+00:00
source: "session:abc"
project: matcha
tags:
  - architecture
  - rust
---

选择 Rust 重写 matcha
```

## 去重

matcha 根据来源、标题和过滤后的正文计算指纹。同一指纹对应同一个文件名。再次写入相同内容时，matcha 返回同一路径，不再创建第二个文件。

## 安全过滤

matcha 会在写入前过滤常见敏感内容。当前过滤范围包括：

- `Authorization:`、`Cookie:`、`Set-Cookie:` 行。
- 包含 `API_KEY`、`TOKEN`、`SECRET`、`PASSWORD`、`PASSWD` 的环境变量行。
- `Bearer ...` token。
- `sk-...` 形式的 key。
- `<private>...</private>` 块。

这个过滤只是第一层保护。不要把完整 `.env`、私钥、账号密码或不该长期保存的内容发给 matcha。

## 编译 raw 笔记

`matcha compile` 会扫描 `raw/`，先根据 vault 里已有的 project、wiki 页面和稳定 tag 做通用分组，再把候选组交给 Pi agent 生成或更新 wiki 页面。这个流程不是按单篇文章总结，而是按知识结构判断是否值得晋升。

compile 不是把 raw 逐条摘要进 wiki。raw 是保真素材，wiki 是长期知识层。只有稳定、可复用、并且能落到 vault 现有知识结构里的信息会进入 wiki，例如概念、定义、稳定事实、长期决策、可复用模式和后续值得追踪的问题。没有 project、没有命中已有 wiki、也没有稳定 tag 的孤立 raw 会先保留在 raw，不启动 agent。

当前内置分组策略是通用的，不按内容题材硬编码排除：

- 优先按明确 project 分组。
- 没有 project 时，尝试命中已有 wiki 页面的 project、title 或 tag。
- 没有 wiki 命中时，使用已有 wiki tag 或本次多次出现的稳定 tag 分组。
- 找不到结构关系的 raw 会跳过本轮编译，后续补充 project/tag 或出现同类 raw 后再进入候选。

模型可以写在 `~/.config/matcha/config.toml` 的 `[model]` 里，也可以用环境变量覆盖。推荐先用 `init` 生成：

```bash
matcha init --provider openai --model gpt-4o
```

如果使用 OpenAI 兼容服务，可以设置自定义地址：

```bash
matcha init --provider openai --model llama3.1 --base-url "http://localhost:11434/v1"
```

可选配置如下：

| 变量 | 作用 |
| --- | --- |
| `MATCHA_CONFIG` | 指定 matcha 配置文件路径。默认是 `~/.config/matcha/config.toml`。 |
| `MATCHA_MODEL_PROVIDER` | 模型提供方。支持 `openai`、`anthropic`、`google`，也可填 OpenAI 兼容服务名。默认值是 `openai`。 |
| `MATCHA_MODEL_NAME` | 模型名。必须设置。 |
| `MATCHA_MODEL_API_KEY` | API key。也可以使用对应 provider 的默认环境变量，例如 `OPENAI_API_KEY` 或 `ANTHROPIC_API_KEY`。 |
| `MATCHA_MODEL_BASE_URL` | 自定义模型服务地址。 |
| `MATCHA_MODEL_CONTEXT_WINDOW` | 模型上下文窗口。默认值是 `128000`。 |
| `MATCHA_MODEL_MAX_TOKENS` | 单次输出 token 上限。默认值是 `8192`。 |
| `MATCHA_COMPILE_MAX_TURNS` | agent 最多运行轮数。默认值是 `12`。 |
| `MATCHA_MODEL_THINKING` | 推理强度。可选 `off`、`minimal`、`low`、`medium`、`high`、`xhigh`。默认值是 `medium`。 |

编译所有项目：

```bash
matcha compile
```

默认模式会边执行边显示状态：先提示正在扫描 raw 笔记，再显示找到多少项目，随后按项目展示当前处理、读取 raw、检查已有 wiki、跳过或写入结果。这样长时间运行时不会像卡住一样沉默。

只预览结果，不写入文件：

```bash
matcha compile --dry-run
```

只编译一个项目：

```bash
matcha compile --project matcha
```

给脚本读取时加 `--json`：

```bash
matcha compile --project matcha --json
```

`--json` 只输出最终 JSON，方便脚本解析；如果需要人看过程，不要加 `--json`。

需要排查 agent 过程时加 `--debug`：

```bash
matcha compile --project matcha --debug
```

`--debug` 会把 agent 回合、工具调用参数和工具返回摘要打印到 stderr。它也可以和 `--json` 一起用，此时 stdout 仍只保留最终 JSON。

编译成功后，matcha 会输出每个项目的 raw 数量、写入动作和目标路径。生成的 wiki 页面包含以下部分：

- `Summary`
- `Decisions`
- `Facts`
- `Tasks`
- `Notes`
- `Source Notes`

JSON 输出示例：

```json
{
  "status": "compiled",
  "projects": [
    {
      "project": "matcha",
      "raw_notes": 3,
      "output_path": "/vault/wiki/matcha.md",
      "fingerprint": "beaa5864...",
      "action": "written"
    }
  ],
  "raw_notes": 3,
  "written": 1,
  "skipped": 0
}
```

## 验证安装

运行仓库内的检查：

```bash
cargo build
cargo test
cargo clippy
```

如果三个命令都通过，说明当前写入入口和基础库逻辑正常。

## 排查

如果没有生成文件，按以下顺序检查：

1. 执行 `matcha status`，确认 vault 已配置并且目录存在。
2. 如果不想使用 Pearl 配置，确认 `MATCHA_VAULT_DIR` 已在同一个 shell 环境中设置。
3. 确认标准输入里有正文；空正文会跳过写入。
4. 检查 `matcha write` 输出的 JSON，查看 `status` 和 `error` 字段。

## 当前限制

当前版本还没有实现以下能力：

- 不会自动判断哪些内容值得记录。
- 不会调用 vault lint。
- 不会把 raw 内容提升到 `daily/` 或 `projects/`。
- 不会在新 session 启动时注入上下文。
- 不会维护持久索引。

这些限制是有意保留的。当前阶段先保证通用写入和 Pi agent 编译可靠，再继续设计上下文注入和增量编译。

## 卸载

停止使用 matcha 即可。已经写入 vault 的文件不会被自动删除。
