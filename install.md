# Install

## Homebrew (macOS)

```bash
brew tap eggyShrimp/tap
brew install matcha
```

## Build from Source

### Prerequisites

- Rust toolchain (rustup / cargo)

### Build & Install

```bash
# Build release binary
cargo build --release

# Copy to ~/.local/bin (ensure this directory is in your PATH)
cp target/release/matcha ~/.local/bin/matcha
```

## Verify

```bash
matcha --help
```

## PATH Setup

If `~/.local/bin` is not in your PATH, add this to your shell profile (`~/.zshrc` or `~/.bashrc`):

```bash
export PATH="$HOME/.local/bin:$PATH"
```

## Uninstall

```bash
rm ~/.local/bin/matcha
```
