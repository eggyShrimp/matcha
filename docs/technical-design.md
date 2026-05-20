# matcha 技术方案

matcha 是 vault 的统一写入网关和知识编译器。它接收来自任意来源的内容，格式化后写入 Obsidian vault，后期通过编译把碎片知识聚合为结构化页面。

## 系统定位

```text
supervisor ──┐
飞书消息 ────┤
网页剪藏 ────┤──→ matcha write ──→ vault/raw/
手动输入 ────┘                         │
                                       │ (M2: compile)
                              matcha compile
                                       │
                                       v
                               vault/wiki/
                                       │
                              pearl search ──→ supervisor
```

| 角色 | 职责 |
|------|------|
| supervisor | 工作、复盘、总结经验，发送给 matcha |
| matcha | 接收写入、格式化、去重、原子存储；后期编译碎片为结构化知识 |
| pearl | 检索 vault 内容，返回上下文给 supervisor |

## 核心原则

- **写入网关**：matcha 不判断内容价值，调用方负责判断。matcha 负责格式、路由、去重、原子性。
- **来源无关**：无论内容来自 supervisor session、飞书、网页还是手动输入，matcha 统一处理。
- **隐私优先**：所有写入前自动过滤敏感信息。
- **本地优先**：默认只写本地 Markdown 文件。
- **可回滚**：所有写入能用 git diff 审查。

## 写入流程

```text
1. 调用方通过 stdin 传入内容，通过 `--meta` JSON 传入元数据
2. matcha 读取 stdin 内容
3. matcha 应用隐私过滤（redact）
4. matcha 计算 fingerprint（source + title + content hash）
5. matcha 根据 project 参数决定写入路径
6. matcha 渲染 frontmatter + 正文
7. matcha 原子写入（tmp → rename）
8. matcha 输出 JSON 结果到 stdout
```

## 路由规则

```text
有 project  → raw/<project>/YYYY-MM-DD-<title>-<hash>.md
无 project  → raw/inbox/YYYY-MM-DD-<title>-<hash>.md
```

matcha 不做复杂分类路由。type 和 tags 只体现在 frontmatter 里，不影响文件位置。分类是 compile 阶段的事。

## 文件格式

```markdown
---
title: <title>
type: <note_type>
date: YYYY-MM-DD
created: RFC3339 timestamp
source: <source identifier>
project: <project name>
tags:
  - tag1
  - tag2
---

<content body>
```

## 去重

基于 `sha256(source | title | redacted_content)` 前 8 位作为文件名后缀。同一 fingerprint 的文件不会重复写入。

## 隐私过滤

写入前自动过滤：

- `<private>...</private>` 块
- Authorization / Cookie / Set-Cookie header
- 含 API_KEY / TOKEN / SECRET / PASSWORD 的环境变量行
- Bearer token
- sk- 前缀的 key

## 配置

优先级：

1. `MATCHA_VAULT_DIR` 环境变量
2. `~/.config/matcha/config.toml` 中的 `vault_dir`
3. `pearl config --json` 输出的 `vault_path`
4. `~/.config/pearl/config.toml` 中的 `vault_path`
5. `~/.config/pearl/state.json` 中的 `default`

模型配置优先读取环境变量，再读取 `~/.config/matcha/config.toml` 的 `[model]` 和 `[compile]`。
`matcha init` 负责生成这个配置文件。

## 里程碑

### M1：写入网关（当前）

- `matcha write` 接收任意来源内容，写入 vault
- 隐私过滤、去重、原子写入
- JSON 结构化输出

### M2：知识编译（当前）

- `matcha compile` 扫描 raw/ 碎片
- 按 project 聚合，通过 Pi agent 工具循环生成结构化 wiki 页面
- compile 只沉淀长期可复用知识；临时状态、短确认和一次性过程记录不会强行写入 wiki
- 编译产出写入 `compiled_at` 和 `source_fingerprint`，用于展示编译时间和判断后续是否需要重编译

### M3：增量编译（计划）

- 只编译新增碎片，不重复处理
- 支持手动触发和定时触发
