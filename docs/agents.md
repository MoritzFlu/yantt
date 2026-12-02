# Using `yantt` from an agent

`yantt` reads and edits a notes folder through the index of the running app, or directly on the files when the app is closed.
Prefer it to raw file access: searches are fast, and every write is checked against the file hash, so an edit never overwrites a change you did not see.

The folder comes from `--vault DIR`, else `$YANTT_VAULT`, else the folder the app opened last.
Add `--json` to any command for the raw JSON response.

## Saying who you are

The app marks text that changed under the user and explains it on hover ("Changed by claude-code via yantt replace, 2 minutes ago", with the previous text).
Give your tool a name with `--as NAME` or `$YANTT_CLIENT`, for example `yantt --as claude-code replace ...`.
Without either, `yantt` uses the name of its parent process (read from `/proc/<ppid>/comm`, best effort).
The name is sent when the CLI connects to the running app; direct mode (app closed) has nobody to tell.
Writes by other programs are shown as made by "an external process": the app never guesses a name for them.

## Commands

```sh
yantt search type:meeting topic:tsn gPTP      # query: words, "phrase", type: topic: folder: created:>=2026-01-01 before: after: has:tasks links:path re:/regex/ -negation
yantt outline projects/tsn.md                 # headings: from-to lines (the section), level, text
yantt get projects/tsn.md#Decisions           # also path or path:10-20; first line is the hash header; -n numbers the lines
yantt replace projects/tsn.md --expect <hash> --lines 10-12 < new.txt   # without --lines: whole note
yantt append-section projects/tsn.md --expect <hash> --heading "## Next steps" < text.txt
yantt set-meta projects/tsn.md --expect <hash> topics tsn ebpf   # several values make a list; --null deletes the key
yantt move inbox/idea.md ideas/idea.md        # renames and fixes links; --expect <hash> optional
yantt backlinks projects/tsn.md               # notes linking here: path, line, wiki|link
yantt capture "Call with Max" --type meeting --topic tsn < body.txt   # new inbox note
yantt template meeting --title "Sync"         # render a template to stdout
yantt context                                 # active note, selection, cursor line (JSON, app must run)
yantt log [--since 10m]                       # recent change events of the vault (app must run)
```

Paths are relative to the notes folder.
Text for `replace`, `append-section` and `capture` comes from stdin.

## Tasks

Tasks are Markdown notes: one file per group in `todos/` (`todos/inbox.md` is the default group).
Any `- [ ]` item at the top level is a task; indented lines below it belong to it.
Inline fields `[key:: value]` and a block id `^t-xxxxxx` come last on the line; the id is added on the first edit (only where the metadata level is `full`).

```markdown
---
type: todos
---
# Paper: TSN scheduling

- [ ] Re-run gPTP experiment [status:: in-progress] [scheduled:: 2026-11-29] ^t-k3x7ab
- [ ] Ask Max about testbed access [due:: 2026-12-03]
  Details on an indented continuation line move with the task.
- [x] Order switches [done:: 2026-11-27]
```

Statuses (name, category `open|active|done`, colour, key) are defined in the vault's `.notes.toml` under `[[todo.status]]`; the default is open, in-progress, done.
`[x]` means a status of category `done`; a bare `- [ ]` has the first `open` status.

```sh
yantt todo add "Ask Max" --group paper --due fri --scheduled today   # no --expect; appends (inbox by default)
yantt todo list [--today] [--open] [--group G] [--status S] [--notes]  # path line id group status scheduled due filehash text
yantt todo groups                                                    # id name open done colour path
yantt todo status|done|schedule|edit|rm|move <task> ... --expect <filehash>
yantt todo group add "Name" | rename ID "New name" | rm ID
```

`<task>` is `t-k3x7ab` or `todos/paper.md:3`; `--expect` is the file hash from `todo list` or `get`.
Dates: `today tomorrow fri +3d +2w 12-03 2026-12-03` (`none` clears); `done` on a done task changes nothing (exit 0).
`todo move` inserts into the target and then removes from the source; exit 7 means the task is now in both groups.
`todo list` exits 1 when nothing matches.

## Repositories and metadata

Nested git repositories are `[[repo]]` entries in the vault's `.notes.toml` with `path`, `mode = "backup" | "shared"`, `kind = "plain" | "overleaf"` and `metadata = "full" | "minimal" | "off"`.
A `backup` repository is committed and pushed by the app; a `shared` one (co-authors, Overleaf projects under `overleaf/<name>`) only when the user asks.
An entry whose folder has no `.git` is skipped.

```sh
yantt git status                              # every repository: branch, ahead/behind, changed files; read-only
yantt git commit|pull|push [--repo PATH] ...  # commit needs -m MSG; --repo is relative to the vault (default: the only one)
yantt overleaf add <url> [--name NAME]        # clone into overleaf/<name>; token from stdin, or asked without echo
yantt overleaf push [ROOT] -m MSG             # pull, commit all and push (default: the only Overleaf repository)
```

`commit`, `pull`, `push` and `overleaf push` reach the remote or co-authors: run them only when the user asks.

The metadata level defaults to `full` for backup, `minimal` for shared and `off` for Overleaf repositories.
The innermost repository containing a note decides; outside all repositories it is `full`; a broken `.notes.toml` makes everything `off`.

- `full`: `yantt` adds frontmatter (`created`, `type`, `topics`), `^t-` ids and `[done:: ...]` by itself.
- `minimal`: nothing automatic (no frontmatter on `capture`, no `^t-` ids, no `done::`); only what you pass explicitly is written.
- `off`: writes that add frontmatter or task fields (`set-meta`, `replace` adding frontmatter, `capture --type/--topic`, task fields via `todo`) fail with exit 6, "YANTT metadata is off in this repository". Do not write the text by hand instead.

Removing existing YANTT metadata is the app's "Git: Strip YANTT Metadata…"; there is no CLI command.

## Output

Plain TSV, one record per line, tabs and newlines inside fields replaced by spaces.
`search`: `path line title type topics snippet`, at most 20 hits (`--limit N`), then `+N more`.
`get`: first line `hash<TAB><hash><TAB>lines<TAB>a-b`, then the text (with `-n` each line is `N<TAB>text`).
`outline`: `from-to<TAB>level<TAB>text`, the line range of each section (usable as `get note.md:from-to`).
Writes print `ok<TAB><new hash>`; `git` prints a message line, then per repository `repo<TAB>path<TAB>mode<TAB>kind<TAB>branch<TAB>+ahead<TAB>-behind` and its changed files and `conflict` lines; `move` prints `ok<TAB><new path>` plus `updated` and `skipped` lines for the notes whose links were fixed or could not be.
`context` prints JSON `{path, selection, cursor_line}`, plus `events` (the latest `overwritten` entries of `yantt log`) when there are any.
A partial regex search (2 s cap) prints a `partial:` note on stderr.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | ok |
| 1 | no match (search, backlinks, todo list) |
| 2 | usage error |
| 3 | stale hash: stderr `stale: current=<hash>`, nothing written |
| 4 | app unreachable, protocol mismatch, or app running without a socket |
| 5 | I/O error |
| 6 | not found or invalid request (also a metadata write where metadata is `off`) |
| 7 | `todo move`: the task is in both groups, remove the old copy |

## Workflow: get, edit with `--expect`

1. `yantt get note.md#Section` (or `note.md`) and note the hash from the header line.
2. Edit with `replace`, `append-section` or `set-meta`, passing `--expect <hash>`.
3. The hash is that of the whole file, even if you read only a section.
   Use the new hash printed by the write for the next edit.

If the note changed in between (you or the user typed, git pulled), the write exits with 3 and prints the current hash.
Do not retry with that hash blindly: run `get` again, re-apply your edit to the new text, then write.
A write to a note open in the app shows up there as an external change: marks if the user has no unsaved edits, the conflict banner otherwise.
Nothing is lost on either side.

`move` fixes links in other notes per file; check the `skipped` lines and fix those by hand.

## After writing: check `yantt log`

The app never sends you events, and a write that returned `ok` can still lose a race with the user:
when the user types in the same note, the app tries to merge both texts, and if it cannot, the user may choose "Keep mine".
Then your text is not on disk any more; it is saved as a conflict copy.
After a series of writes (and before you report a note as done), run `yantt log --since 10m` and read the lines:

```
<unix ms><TAB><origin><TAB><path><TAB><kind><TAB><detail>
```

`kind` is `wrote`, `moved`, `removed` (your own operations) or `overwritten`.
`overwritten` means the user's save replaced your text, for example `user kept their version; your text saved as conflict copy /…/conflicts/a-20261130-101500-1a2b3c4d.md`.
Read the copy, then `get` the note again and re-apply what is still missing.
`--since` takes a span (`30s`, `10m`, `2h`, `1d`) or unix milliseconds; `yantt log` exits 1 when there are no events.
The log lives in the app (last 200 events of this run); `yantt context` also returns the latest `overwritten` events under `events`.

## Context

`yantt context` returns what the user sees: the active note, the selected text and the cursor line.
Use it for "this note" or "the selection".
It needs the running app and answers within 2 s; with no window open it fails (exit 4 or 6).

## Snippet for your vault `CLAUDE.md`

```markdown
## yantt CLI

Use `yantt` instead of raw file access for searching and editing notes (see docs/agents.md of yantt).

- Find: `yantt search type:meeting topic:tsn words`, `yantt outline <note>`, `yantt backlinks <note>`.
- Name yourself: `yantt --as <your-tool> ...` (or `YANTT_CLIENT`), so the user sees who changed what.
- Read: `yantt get <note>[#heading]`; the first line holds the file hash.
- Edit: `yantt replace|append-section|set-meta <note> --expect <hash> ...` (text on stdin).
  Exit code 3 means the note changed: run `get` again, redo the edit, never reuse the old hash.
- Sort the inbox: `set-meta` for type and topics, then `yantt move` (links are fixed).
- "This note" or "the selection": `yantt context`.
- After writes run `yantt log --since 10m`: an `overwritten` line means the user kept their version and your text is in a conflict copy; read it and redo what is missing.
- Tasks: `yantt todo add "text"` (inbox), `yantt todo list --today`; changes need `--expect <filehash>` from the list.
```
