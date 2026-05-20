---
title: Wiki Format Schema
tags:
  - meta
summary: Defines vault note format, frontmatter fields, compile rules, and writing style
---

This file defines the vault's format conventions. AI agents follow these rules when creating or editing notes.

## Frontmatter

### Required fields

```yaml
---
tags: [tag1, tag2]
date: YYYY-MM-DD
---
```

### Optional fields

| Field       | Purpose              | When to use                              |
| ----------- | -------------------- | ---------------------------------------- |
| title       | Display title        | When title differs from filename         |
| aliases     | Alternate names      | Multiple names for the same concept      |
| source      | Source URL            | When there is an external source         |
| summary     | One-line summary     | Required for `wiki/` notes (30-80 chars) |
| type        | concept/entity/topic | Required for `wiki/` notes               |
| compiled    | Compile date         | Marked after `raw/` is compiled          |
| compiled_to | Output path          | Points raw note to wiki output           |

### Wiki note frontmatter

```yaml
---
title: Note Title
type: concept | entity | topic
tags: [tag1, tag2]
date: YYYY-MM-DD
source: https://...
summary: One-line summary (30-80 chars)
---
```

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
