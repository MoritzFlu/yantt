# YANTT

**Yet Another (vibecoded) Note Taking Tool.**

> There are many note-taking tools like it, but this one is mine.

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Rust](https://img.shields.io/badge/Rust-1.100-orange?logo=rust)
![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?logo=tauri)
![Status](https://img.shields.io/badge/status-early%20(M6)-lightgrey)

There are a ton of note-taking tools. This one is mine: plain Markdown files in
plain folders, an editor that stays out of the way, and exactly the features I
want, nothing else.

- Notes are plain `.md` files; saving never touches bytes you did not edit.
- A look of its own, "desk & sheets": rounded sheets on a warm desk, a top bar with a segmented control instead of an icon rail, Paper and Ink themes (Inter, Literata, JetBrains Mono), movable panels; Catppuccin themes too.
- Built with agents (Claude Code) in mind: plain files and a `CLAUDE.md` in the notes folder.
- Agents can edit open notes: changes show up live and highlighted; a save never
  overwrites an edit it has not seen, and unsaved text survives crashes.
- Typora-like live preview: markup renders inline and reappears where you edit;
  math (KaTeX), code highlighting, task boxes, images, text colours, outline,
  focus mode, sentence-per-line reflow.
- Finds notes by topic and type without a hand-kept system: frontmatter facets,
  full-text and regex search, quick-capture inbox with triage, templates, daily
  notes, `[[wiki-links]]` with backlinks.
- `yantt` CLI for agents (Claude Code): compact search, section reads and
  hash-checked edits, through the running app or directly.
- Git, built in: your notes folder can back itself up (commit after five idle
  minutes, pull and push, one switch); shared repositories (a thesis with
  co-authors) are never committed or pushed behind your back; Overleaf projects
  clone into the notes folder through git, with the token kept in the keyring (if no
  working keyring is found, in `~/.local/state/yantt/git-credentials`, mode 0600, with a warning).
  A conflicting pull leaves markers in the note and a banner (next conflict, take
  mine or theirs, mark resolved); unsaved text and the text you wrote while
  resolving survive an abort. Explorer badges and dots, a Git view, and `yantt git`
  / `yantt overleaf` for agents.
  "Git: Add Repository…" clones any git repository into the notes folder and lets
  you check out only some of its top-level folders; "Git: Edit Folder Selection…"
  changes that later and never drops a folder that holds local files.
  Each repository has a metadata level: full (frontmatter, task ids and task
  fields), minimal (only what you write yourself) or off (none); the default is
  full for the backup, minimal for shared repositories and off for Overleaf.
  "Git: Edit Repository…" changes the mode, the level and the folder (the folder
  moves with its open notes); an Overleaf project can get a name for its folder
  `overleaf/<name>`; "Git: Strip YANTT Metadata…" previews and then removes the
  app's own keys from a repository's notes, keeping task ids a link points at.
  Creation dates estimated from git history show with `~`. The Git tab shows the
  repository of the note you are in; the backup's status, conflicts and actions are
  in Settings → Git. A `[[repo]]` entry whose folder has no `.git` is skipped with a warning.
- Every change says who made it: a note an agent, git or another program changed
  is marked in the editor and listed in the Changes panel with the first changed
  line, so you see what happened while you were away.
- Citations from Zotero: type `@` to search your library (Better BibTeX; the last
  result is cached and an auto-export file works when Zotero is closed), `[@key]`
  pills with a hover card (open the PDF, create a literature note in `lit/`).
  "Citations: Insert Citation…" (`Ctrl+Alt+C`, or "Search Zotero…" at the end of the `@`
  list) searches with several words in any order. A Zotero started late is found again:
  pick the "Zotero offline" row or run "Citations: Refresh Library".
- Runs things for you, but only when you say so: user commands and a small job
  runner (spinner in the status pill, a Jobs list with cancel); plots from a
  Python script named in a `<!-- plot: ... -->` comment (a stale badge, the exact
  script confirmed first, no code runs at startup); a `.bib` of the keys a note
  or folder cites (Better BibTeX); Pandoc export to `.tex`, `.pdf` or `.docx`
  into a folder or an Overleaf repository (files only, never a commit or push).
- Integrated terminal (bottom panel, a shell in the notes folder; xterm.js). Pastes
  are sanitised. "Claude: Send Selection" (`Ctrl+Alt+L`) pastes `@file#Lx-y` and the
  selection into a terminal running `claude` (or starts one); it only pastes, you
  press Enter. Zotero is only contacted on this machine unless `zotero.allow_remote`.
- Tasks, kept apart from notes: a Tasks tab (Today / Open / All, groups, statuses with names and
  colours you define in `.notes.toml`), `Ctrl+Alt+K` quick add (`@group #status !today ^fri`),
  "3 today" in the status pill, `[status:: …]` chips in the todo files, `yantt todo` for agents.
- Tray icon (StatusNotifier trays such as KDE): closing the window saves your notes and hides it
  to the tray; left click shows it again, the right-click menu runs palette commands listed as
  `[[tray.items]]` in `config.toml`. Without a tray, or with `tray.close_to_tray = false`,
  closing quits; a second launch shows the window.
- Text colour: "Format: Text Colour…" wraps the selection in `<span style="color:red">…</span>`
  (red, orange, yellow, green, blue, purple, gray; plain HTML, readable in any Markdown tool);
  "Format: Highlight" wraps in `==…==`.
- Command palette (`Ctrl+Shift+P`), quick-open (`Ctrl+P`), named layouts.
- Find and replace in the note (`Ctrl+F`), full-text search over the vault
  (`Ctrl+Shift+F`, prefilled with the selection).
- Configurable in `~/.config/yantt/`: settings, keymap, `user.css`, own themes,
  own commands (run without a shell).

See [`docs/design/`](docs/design/).

## Run

```sh
npm --prefix ui install
cd crates/app && npx --prefix ../../ui tauri dev
```

Needs Rust and Node on Linux with WebKitGTK 4.1.

Install for the current user (`~/.local/bin`, desktop entry): `make install`; remove with `make uninstall`.
