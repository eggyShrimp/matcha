# Vault Agent Operating Manual

This file defines AI agent workflows for the vault. Agents read this file before performing vault operations.

## Directory structure

The vault uses a two-layer architecture:

| Layer     | Directory    | Purpose                            | Operations      |
| --------- | ------------ | ---------------------------------- | --------------- |
| Raw       | `raw/`       | Append-only capture from any source| write, scan     |
| Wiki      | `wiki/`      | Structured long-term knowledge     | read, write     |
| Projects  | `projects/`  | Project-specific documentation     | read, write     |

- `raw/` is append-only. Never modify or delete existing raw notes.
- `wiki/` must conform to `SCHEMA.md`.

## Task A: Compile new knowledge

Triggered by: `matcha compile`

1. Read `raw/` notes
2. Substitute terminology per `GLOSSARY.md`
3. Determine type (concept / entity / topic)
4. Compile per `SCHEMA.md` rules
5. Add cross-references to related wiki pages
6. Update `wiki/INDEX.md` if it exists

## Compile marking rules

To avoid full scans on every compile, completed notes are marked in frontmatter:

```yaml
compiled: 2026-05-19                    # Compile date
compiled_to: wiki/topics/XXX.md         # Output path (optional, list if multiple)
```

Scanning behavior:

- `compiled` exists and non-empty → **skip**, do not read body
- `compiled: skip` — evaluated as not suitable for compilation, permanently skip
- `compiled` does not exist → pending, needs evaluation
- Scan reads only frontmatter (first 20 lines) to determine status

## Task B: Update existing wiki

Triggered by: new information that updates an existing wiki page

1. Read the existing wiki page
2. Merge new information without losing existing knowledge
3. Update `source` and `date` fields
4. Add cross-references if new related pages exist

## Task C: Process session records

Triggered by: processing development session logs

1. Group by session ID
2. Read only the last record's summary to determine if it contains extractable decisions
3. Route by content:
   - Project-specific decisions → `projects/<name>/decisions/`
   - Reusable general knowledge → `wiki/topics/` or `wiki/concepts/`
   - Pure execution logs (no new knowledge) → mark `compiled: skip`
4. Output processing report
