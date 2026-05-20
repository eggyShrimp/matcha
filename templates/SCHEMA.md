---
title: Wiki Format Schema
tags:
  - meta
summary: Defines vault note format, frontmatter fields, compile rules, and writing style
---

This file defines the vault's format conventions. AI agents follow these rules when creating or editing notes.

## Frontmatter

### Raw note frontmatter (raw/)

Raw notes are user-captured content before compilation.

```yaml
---
tags: [tag1, tag2]
date: YYYY-MM-DD
title: Optional Title
source: https://...
project: my-project
type: note
---

# Fields after compilation (auto-added by matcha)
compiled: true
compiled_hash: "abc123"
compiled_version: "pi-wiki-v2"
```

| Field | Required | Description |
|-------|----------|-------------|
| tags | Yes | User-assigned tags |
| date | Yes | Capture date |
| title | No | Display title (defaults to filename) |
| source | No | Source URL |
| project | No | Project name |
| type | No | Note type |
| compiled | Auto | Set after compilation |
| compiled_hash | Auto | Content hash for dedup |
| compiled_version | Auto | Compiler version |

### Wiki note frontmatter (wiki/)

Wiki pages are compiled, structured knowledge entries.

```yaml
---
title: Note Title
type: concept | entity | topic
tags: [tag1, tag2]
date: YYYY-MM-DD
source: https://...
summary: One-line summary (30-80 chars)
compiled_at: 2025-01-15T10:30:00Z
compiler: pi-wiki-v2
source_count: 2
---
```

| Field | Required | Description |
|-------|----------|-------------|
| title | Yes | Page title |
| type | Yes | concept / entity / topic |
| tags | Yes | Generalized tags (agent-generated) |
| date | Yes | Original note date |
| source | No | Source URL if applicable |
| summary | No | One-line summary (30-80 chars) |
| compiled_at | Auto | Compilation timestamp |
| compiler | Auto | Compiler version |
| source_count | Auto | Number of source notes |

### Key differences

| Aspect | Raw | Wiki |
|--------|-----|------|
| tags | User-assigned, project-specific | Agent-generalized, glossary-based |
| type | Optional | Required (concept/entity/topic) |
| summary | Optional | Optional (30-80 chars) |
| project | Optional | Not used |
| compiled fields | Yes (auto) | No (has compiled_at instead) |

## Type routing (wiki/ notes)

| Value     | Meaning            | Directory         |
| --------- | ------------------ | ----------------- |
| `concept` | Abstract concept   | `wiki/concepts/`  |
| `entity`  | Entity or person   | `wiki/entities/`  |
| `topic`   | Subject area       | `wiki/topics/`    |

## Compile rules

When converting `raw/` material into `wiki/` entries, follow these rules.

### Entry criteria

Ask: **Would this article be useful across projects?**

- Yes → `wiki/` (general knowledge)
- No → `projects/` (project documentation)

The following should NOT enter wiki:

- Single bug investigation logs (unless generalized into a reusable pattern)
- Designs tightly coupled to a specific project
- Time-sensitive tool snapshots (likely outdated in months)
- Fragments under 35 lines (should be merged into a larger entry)

### Granularity

A single raw note may contain multiple independent concepts. Decide based on:

- **Can each part be cited independently?** If A and B are often referenced separately → split
- **Are they different angles of the same problem?** → merge into one
- **Multiple raw notes on the same topic?** Merge into one wiki page, synthesizing conclusions

### What compile does

| Operation           | Description                                                              |
| ------------------- | ------------------------------------------------------------------------ |
| Extract             | Remove narrative process, keep conclusions and reasoning                 |
| Remove project bind | Rewrite project-specific language into general terms                     |
| Standardize terms   | Replace variants per `GLOSSARY.md`                                       |
| Add wikilinks       | Link to existing wiki pages on first mention                             |
| Annotate sources    | `source` field in frontmatter points to original URL or raw file path    |
| Cross-references    | Add "See also" links at the bottom of related existing wiki pages        |

### What compile does NOT do

- **No verbatim copying** — wiki is not a copy of raw, it is refined structured knowledge
- **No subjective evaluation** — wiki is factual, not opinionated
- **No empty stub pages** — do not create pages without substantial content; use `#stub` for pages pending expansion

## Writing style

- Use Chinese for prose, keep technical terms in English (Agent, token, prompt, etc.)
- No emoji in body text (except priority markers in task lists)
- Concise paragraphs, 3-5 sentences each
- Technical notes: lead with conclusion/summary
