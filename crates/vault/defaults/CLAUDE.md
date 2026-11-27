# Instructions for AI agents

This folder holds personal notes managed by YANTT.
Notes are plain Markdown files.
Folders are free-form; there is no required structure beyond `inbox/`, `assets/` and `templates/`.

## Frontmatter

Every note starts with YAML frontmatter:

```yaml
---
type: meeting
topics: [tsn, satellites]
created: 2026-01-31
---
```

- `type`: one of `meeting`, `doc`, `related-work`, `idea`, `daily`, `note`. Other values are allowed.
- `topics`: list of lowercase kebab-case tags, e.g. `tsn`, `satellites`, `ebpf`. Reuse existing topics; check which ones exist before inventing a new one.
- `created`: ISO date `YYYY-MM-DD`.
- Optional: `people` (list), `project` (string), `citekeys` (list).

## Conventions

- Citations: `[@citekey]` (Better BibTeX keys).
- Wiki links: `[[note name]]`.
- Highlight: `==text==`.
- Colour: `<span style="color:red">text</span>`.
- Images live in `assets/`: `<img src="assets/x.png" width="400">`.
- One sentence per line is welcome in prose.

## Inbox

`inbox/` holds unsorted quick notes.
When sorting a note:

1. Set `type` and `topics` in the frontmatter.
2. Move it into a fitting folder.
3. Never delete content.

## Rules

- Do not touch `.git`, binaries in `assets/`, or files outside this folder.
- Keep edits minimal and preserve existing line endings.
- Do not rewrite text you were not asked to change.

## Tools

A `yantt` command line tool with search, outline, get and replace operations is planned.
It does not exist yet; use ordinary file access for now.
