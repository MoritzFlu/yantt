# Instructions for AI agents

This folder holds personal notes managed by YANTT.
Notes are plain Markdown files.
Folders are free-form; there is no required structure beyond `inbox/`, `assets/` and `templates/`.

## Frontmatter

Notes start with YAML frontmatter (except in repositories whose metadata level is not `full`, see below):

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

## Nested repositories

`[[repo]]` entries in `.notes.toml` set `metadata = "full" | "minimal" | "off"` (default: `full` for backup, `minimal` for shared, `off` for Overleaf).
- `minimal`: add no frontmatter, `^t-` ids or `[done:: ...]` on your own; write only what the user asks for.
- `off`: add no YANTT metadata at all; `yantt` refuses such writes with an error.
- Never commit or push a shared or Overleaf repository unless asked; pushes reach co-authors.

## Rules

- Do not touch `.git`, binaries in `assets/`, or files outside this folder.
- Keep edits minimal and preserve existing line endings.
- Do not rewrite text you were not asked to change.

## Tools

The `yantt` command line tool searches and edits notes safely; prefer it to raw file access.

- `yantt search type:meeting topic:tsn words`, `yantt outline <note>`, `yantt backlinks <note>`.
- `yantt get <note>[#heading]` prints a hash on its first line.
- `yantt replace|append-section|set-meta <note> --expect <hash> ...` writes (text on stdin) only if the file still has that hash.
  Exit code 3 means the note changed: run `get` again, redo the edit, never reuse the old hash.
- `yantt move <from> <to>` renames a note and fixes links to it.
- `yantt capture "title" --type meeting --topic tsn` creates an inbox note.
- `yantt todo add "text"` adds a task to `todos/inbox.md`; `yantt todo list --today` shows today's tasks (the last column of `--json` and the list hold the file hash for `--expect` in `todo status|done|schedule|move`).
  Task files in `todos/` are normal Markdown: `- [ ] text [due:: 2026-12-03]`; do not reformat them.
- `yantt context` gives the note and selection the user has open in the app.

Add `--json` for JSON output.
