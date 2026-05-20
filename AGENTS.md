# AGENTS.md

This repository contains matcha, the vault write gateway and knowledge compiler for an Obsidian-based knowledge system.

## Working Rules

- matcha is a write gateway — it accepts content from any source and writes to the vault.
- matcha does not make content judgments; the caller (supervisor, user, etc.) decides what is worth recording.
- Keep the tool local-first by default.
- Never let write failures crash the caller; return structured JSON errors.
- Apply privacy redaction before all writes.
- Deduplication is based on source + title + content hash.

## Architecture

- **supervisor** decides what to write (facts, decisions, clips, notes).
- **matcha** handles how to write (format, route, deduplicate, atomicity).
- **pearl** handles how to read back (search, retrieve).

## Implementation Rules

- The project is implemented in Rust.
- CLI output is always structured JSON (for `write` and `config`) or human-readable (for `status`).
- Routing is simple: `raw/<project>/` or `raw/inbox/`.
- Do not introduce cloud services unless the user explicitly asks.
- Keep `compile` as a Pi agent workflow: matcha scans `raw/`, provides constrained tools for reading raw and existing wiki content, validates the agent output, and writes structured `wiki/<project>.md` pages.

## Verification

- Run `cargo build` after code changes.
- Run `cargo test` when write logic or note rendering changes.
- Run `cargo clippy` to check for lint issues.

## Commit Discipline

- Use `.agents/skills/ai-commit-discipline` when preparing commits.
- Commit messages must include why the change exists, user-visible impact, a summary, verification, AI attribution, and a convention version.
- The repository includes `.githooks/commit-msg`; set `git config core.hooksPath .githooks` to enforce the check locally.
