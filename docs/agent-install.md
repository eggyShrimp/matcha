# matcha Agent 安装说明

本文档给自动化 agent 使用。目标是在本机构建并安装 matcha，并完成基础验证。

## 关键结论

matcha 使用 Rust 构建。agent 应运行 `cargo build --release` 生成二进制文件。

## 完成标准

安装完成必须满足以下条件：

- `cargo build --release` 通过。
- `cargo test` 通过。
- `cargo clippy` 无 error。

## 构建步骤

agent 在本仓库根目录运行以下命令：

```bash
cargo build --release
cargo test
cargo clippy
```

## Vault 配置检查

matcha 需要知道文件写到哪个 vault。agent 按以下顺序检查：

1. 如果用户已经设置 `MATCHA_VAULT_DIR`，确认目录存在。
2. 如果已有 `~/.config/matcha/config.toml`，运行 `matcha config --json` 确认 `vault_dir`。
3. 如果没有 matcha 配置，运行 `pearl config --json`，确认输出里有 `vault_path`。
4. 如果以上都没有结果，汇报需要用户提供 vault 目录。

可执行以下命令检查：

```bash
if [ -n "$MATCHA_VAULT_DIR" ]; then
  test -d "$MATCHA_VAULT_DIR"
  echo "Using MATCHA_VAULT_DIR=$MATCHA_VAULT_DIR"
elif [ -f "$HOME/.config/matcha/config.toml" ]; then
  ./target/release/matcha config --json
elif command -v pearl >/dev/null 2>&1; then
  pearl config --json
else
  echo "No MATCHA_VAULT_DIR and no pearl command found"
  exit 1
fi
```

如果用户提供了 vault 和模型，agent 可以初始化配置文件：

```bash
./target/release/matcha init \
  --vault-dir "$HOME/Documents/yuan/yuan" \
  --provider openai \
  --model gpt-4o
```

默认写入 `~/.config/matcha/config.toml`。已有文件不会被覆盖，除非显式加 `--force`。

## 生效验证

构建完成后，可以运行二进制确认配置读取正常：

```bash
./target/release/matcha status
./target/release/matcha status --json
```

第一条命令应显示 `matcha: OK`，并列出 vault 路径和 raw 文件数。第二条命令应输出 JSON，方便自动化检查。

## 失败处理

如果构建失败，agent 按以下规则处理：

- `cargo build` 失败：停止安装，汇报编译错误。
- `cargo test` 失败：停止安装，汇报失败的测试用例。
- 找不到 vault：要求用户提供 `MATCHA_VAULT_DIR` 或配置 Pearl。
