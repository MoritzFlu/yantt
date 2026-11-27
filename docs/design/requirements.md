# Phase 1 — Requirements (markdown notes editor, Rust, Linux)

## Functional (refined; * = implied)
F1 Vault = folder of plain `.md` + `assets/`; no proprietary DB required (index is a disposable cache).
F2 Live inline rendering (Typora-like): headings, bold/italic, lists, inline/fenced code, links, `==highlight==`, text colour. Raw syntax revealed at cursor. Colour stored portably (`<span style="color:…">` or `{color=…}` — open Q).
F3 `@` autocomplete of BBT citekeys, fuzzy over title/authors/year; inserts `[@key]` (Pandoc). Works offline from cached export if Zotero is closed*.
F4 Templates: user `.md` files with variables (date, title, cursor, citekey); used by quick note and "new note".
F5 Quick capture: global hotkey/CLI → new timestamped note in `inbox/`; move/rename later with link fixups*.
F6 File explorer (tree, create/rename/move/delete-to-trash*).
F7 Find by topic and doc type without manual upkeep: full-text + YAML front-matter (`type:`, `tags:`) + folder; optional auto-suggested tags. Fast filter UI.
F8 Integrated terminal (PTY); exposes current file, cursor, selection to agents (e.g. env/file/socket or MCP).
F9 Paste image → `assets/<note>-<ts>.png`; resize/align stored as `<img src width align>` or `![](x){width=…}` (open Q); stays readable in other editors.
F10 Dockable panels (explorer, editor tabs/splits, terminal, search, outline); layout persisted.
F11* External change handling: file watcher; clean buffer → silent reload preserving cursor; dirty buffer → conflict prompt/diff, never silent overwrite.
F12* Undo/redo per buffer (grouped, survives reload as an undoable step).
F13* Autosave (debounced, on focus loss) via atomic write (temp+fsync+rename); preserve encoding/line endings, no reformatting of untouched text (round-trip fidelity).
F14* Crash safety: swap/journal of unsaved edits, recovery on start.
F15* Extensibility: commands + keybindings config; plugin/extension seam (later).

## Quality-attribute scenarios (ranked)
1 Data safety: agent/git rewrites an open file while user has unsaved edits → no data lost; conflict shown in ≤1 s. Power loss mid-save → file is old or new, never truncated.
2 Fidelity/portability: open+edit+save a note touches only edited lines; files render sanely in GitHub/Typora/Obsidian.
3 Responsiveness: keystroke-to-render ≤16 ms on 5k-line note; startup ≤500 ms; search over 10k notes ≤100 ms.
4 Modifiability: adding a new panel or inline syntax (e.g. math) = one new module against stable traits, no core edits; ≤1 day.
5 Lightweight: idle RAM ≤150 MB, single binary, no Electron.

## Constraints
Rust; Linux/Arch first (Wayland+X11); Zotero 7/8 + BBT (JSON-RPC/CAYW on localhost:23119, or auto-export file); single user, local only; solo maintainer.

## Non-goals v1
Sync/collaboration, mobile, WYSIWYG tables/math/diagrams, graph view, PDF export, plugin marketplace, Windows/macOS polish, embedded AI.

## Open questions
- GUI stack (egui/iced/Slint/GTK4 vs Tauri webview) — decides live-rendering effort.
- Colour/image-size syntax: HTML vs Pandoc attributes?
- Citation format: `[@key]` vs `@key`; also make a .bib?
- Topic/type: front-matter convention ok, or infer (folder, keywords, ML)?
- Agent context channel: file, env, or MCP server?
- Wiki-links `[[ ]]`/backlinks needed?
