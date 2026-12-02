---
name: yantt
description: Read, search, write, or reorganise the user's notes and tasks in the YANTT notes folder (vault) with the `yantt` CLI, safely and token-cheaply. Not for developing YANTT's own code (the Rust/Tauri repo), and not for LaTeX paper prose.
---

# Working in the YANTT notes folder

YANTT is the user's Markdown notes editor. The notes are plain `.md` files in one folder (the vault).
`yantt` reads and edits them through the running app (socket), or directly on the files when the app is closed.
Full reference: `docs/agents.md` in the yantt repo (`/home/harry/Git/yantt`).

## Calling `yantt`

- `yantt` is on PATH (installed with `make install` from `/home/harry/Git/yantt` into `~/.local/bin`).
- If `command -v yantt` finds nothing, stop and ask the user to run `make install`; do not build it yourself.
- Always name yourself: `yantt --as claude-code ...` or `export YANTT_CLIENT=claude-code`.
- Add `--json` to any command for raw JSON; default output is TSV, one record per line.
- Paths are relative to the vault. Text for `replace`, `append-section`, `capture` comes on stdin.

## Where things are

- Vault: `--vault DIR`, else `$YANTT_VAULT`, else the `vault` field of `${XDG_STATE_HOME:-~/.local/state}/yantt/state.json` (the folder the app opened last).
- Read the vault's `CLAUDE.md` first if it has one; its rules win.
- `inbox/`: new captures (`yantt capture`). Sort them out with `set-meta` + `move`.
- `todos/`: tasks, one Markdown file per group; `todos/inbox.md` is the default group (`[todo] dir`/`default_group` can change this).
- `templates/`: `note.md`, `daily.md`, others (`yantt template NAME`).
- `lit/`: literature notes created from Zotero citations.
- `daily/YYYY-MM-DD.md`: daily notes (the app's New Daily Note creates them from the `daily` template).
- `.notes.toml` (vault root): `[todo]` settings, `[[todo.status]]`, and `[[repo]]` entries.
- `.trash/`: trashed notes (restorable). Conflict copies: `~/.local/state/yantt/conflicts/`.

## Nested git repositories

- `[[repo]]` in `.notes.toml` has `path`, `mode = "backup" | "shared"`, `kind = "plain" | "overleaf"`.
- `backup`: the app commits and pushes by itself. Do not commit or push it yourself unless asked.
- `shared` (co-authors, Overleaf under `overleaf/<name>`): never commit, push or `yantt overleaf push` without the user asking. Pushes reach co-authors.
- `[[repo]]` also has `metadata = "full" | "minimal" | "off"`; default: `full` for backup, `minimal` for shared, `off` for Overleaf. The innermost repo containing a note decides; outside all repos it is `full`. A broken `.notes.toml` makes everything `off`.
  - `full`: `yantt` adds frontmatter (`created`, `type`, `topics`), `^t-` ids and `[done:: ...]` by itself.
  - `minimal`: nothing automatic (no frontmatter on `capture`, no `^t-` ids, no `done::`); only what you pass explicitly is written.
  - `off`: writes that add frontmatter or task fields (`set-meta`, `replace` adding frontmatter, `capture --type/--topic`, task fields via `todo`) fail with exit 6 "YANTT metadata is off in this repository". Do not work around it by writing the text yourself.
- Removing existing YANTT metadata is the app's "Git: Strip YANTT Metadata…" (no CLI command); ask the user.
- A `[[repo]]` entry whose folder has no `.git` is skipped by `yantt git`.
- `yantt git status` (always all repos) is read-only and safe; `git commit|pull|push` and `overleaf push` are writes: ask first.

## Reading cheaply

- Never `cat` or `Read` a whole vault or grep across it when `yantt` can answer.
- Find: `yantt search type:meeting topic:tsn gPTP` (max 20 hits, `--limit N`).
  Query terms: words, `"phrase"`, `type:` `topic:` `folder:` `created:>=2026-01-01` `before:` `after:` `has:tasks` `links:path` `re:/regex/` `-negation`.
- Structure: `yantt outline note.md` prints `from-to level heading` per section.
- Then read only what you need: `yantt get note.md#Decisions` or `yantt get note.md:10-20`; `-n` numbers lines.
- Links into a note: `yantt backlinks note.md`.
- "This note" / "the selection": `yantt context` (app must run) gives path, selection, cursor line.
- Tasks: `yantt todo list --today`, `--open`, `--group G`, `--status S`; `yantt todo groups`.
- Exit 1 means no match, not an error.

## Editing safely

- Edit only through `yantt`, never with Write/Edit/sed on vault files, so the edit is hash-checked and attributed to you.
- Every write needs the file hash: `get` prints `hash<TAB><hash><TAB>lines<TAB>a-b` on its first line.
- The hash covers the whole file even if you read one section. Use the `ok<TAB><new hash>` of each write for the next one.
- `yantt replace note.md --expect H --lines 10-12 < new.txt` (no `--lines`: whole note).
- `yantt append-section note.md --expect H --heading "## Next steps" < text.txt`.
- `yantt set-meta note.md --expect H topics tsn ebpf` (several values make a list; `--null` deletes the key).
- Exit 3 (`stale: current=<hash>`): the note changed. `get` again, redo the edit on the new text. Never just reuse the new hash.
- Exit 4: app unreachable or no socket. Exit 6: not found or invalid request.
- App running: writes go through its socket; the user sees your change marked ("Changed by claude-code via yantt replace").
- App closed: `yantt` writes the files directly (still hash-checked) but nobody records who you are; say in your report which notes you changed.
- If the user has unsaved edits in the note, your write shows a conflict banner. Do not write that note again until the user resolved it; ask.
- After a series of writes and before reporting done: `yantt log --since 10m`.
  An `overwritten` line means the user kept their version; your text is in the named conflict copy. Read it, `get` the note, re-apply what is missing.
- `yantt log` and `yantt context` need the running app; with it closed, there is no log.
- Rename/move with `yantt move old.md new.md` (fixes links); fix the `skipped` lines by hand.
- Never delete notes. The CLI has no delete; the app's trash (`.trash/`) is the only removal. Ask the user to trash a note, or move it to a folder they choose.
- Mass edits (many notes, retagging, moving the inbox): first list the planned changes (paths, old -> new) and get approval, then apply one note at a time with `--expect`, then check `yantt log`.

## Note format

- Frontmatter YAML: `type` (note, meeting, daily, todos, ...), `topics` (list), `created` (YYYY-MM-DD). Change it with `set-meta`, not by hand.
- New notes: `yantt capture "Title" --type meeting --topic tsn < body.txt` (goes to `inbox/`), or `yantt template meeting --title "Sync"` to stdout.
- Links: `[[wiki-links]]` or Markdown links; citations `[@zoterokey]`.
- One sentence per line is fine; keep existing formatting, do not reflow.

## Tasks

- Syntax: top-level `- [ ] text [key:: value] ^t-xxxxxx`; inline fields and the block id come last.
  Indented lines below a task belong to it. `[x]` = a `done`-category status.
- Fields: `[status:: in-progress]`, `[scheduled:: 2026-11-29]`, `[due:: 2026-12-03]`, `[done:: 2026-11-27]`.
- Do not invent `^t-` ids; the app adds one on the first edit.
- Statuses come from `[[todo.status]]` in `.notes.toml` (default: open, in-progress, done). Use only those names.
- Add: `yantt todo add "Ask Max" --group paper --due fri --scheduled today` (no `--expect`).
- Change: `yantt todo status|done|schedule|edit|rm|move <task> ... --expect <filehash>`; `<task>` is `t-k3x7ab` or `todos/paper.md:3`; filehash from `todo list`.
- Dates: `today tomorrow fri +3d +2w 12-03 2026-12-03`, `none` clears.
- `todo move` exit 7: the task is in both groups; remove the old copy.
- `todo rm` deletes the task line: only when the user asked.

## Do not

- Do not start, build or restart the app or open GUI windows.
- Do not edit `.notes.toml`, `state.json`, `.trash/`, `.yantt-displaced-*` files or conflict copies unless asked.
- Do not commit or push any vault repo unless asked.
