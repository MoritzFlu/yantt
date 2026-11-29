# Milestone plan + design amendments (Opus planner, 2026-11-27)

## New components
vcs (git CLI subprocess, repo map), ops (shared operations for CLI/socket/MCP), runner (subprocesses: plots, export, lint), theme.

## Key designs
- Git (#4): independent nested repos (no submodules), excluded via vault `.git/info/exclude`; `.notes.toml` `[[repo]] path mode="backup"|"shared"`; backup = auto-commit on idle 5 min + push; shared = explicit commit/push (show outgoing commits), fetch every 10 min, "behind N". git CLI not libgit2. Before pull flush dirty docs; changed files flow through watcher/DiskState. Pull: --ff-only, then rebase --autostash; conflicting rebase aborted → files GitConflict; new DiskState `Markers{base_hash}` with banner resolution + `git add`. Badges per repo root.
- Overleaf: shared repo with remote https://git.overleaf.com/<id>; token auth (user `git`) via credential helper; premium owner required; `overleaf add <url>` clones to `overleaf/<name>`; "push export here"; pull before push; never auto-push.
- External-change marks (#12'): Rust seen snapshot per file in $XDG_STATE_HOME/yantt/seen; diff → ChangedRanges → CM6 `marks` seam; cleared by "mark seen"/dwell/close; explorer filter "changed since seen".
- Sentence-per-line (#15): file stored as is; CM6 lineWrapping; command "reflow paragraph to sentence-per-line" (newline-only edits, abbreviation-aware splitter).
- Agent ops (#10/#13): `yantt search|outline|get path#heading or :a-b|replace --expect-hash|append-section|set-meta|move|context`; TSV one line per hit `path\ttitle\ttype\ttopics\tL42: snippet`, `--json`, limit 20 "+N more"; stale hash rejected with current hash; via socket when app runs, else direct. MCP wraps same ops later.
- Theme (#23): themes/<name>.toml = palette (Catppuccin 26 colours) + semantic roles (editor.*, syntax.*, mark.external, diag.*, term.ansi0..15, panel.*); → CSS variables (CM6, dockview --dv-*) + xterm ITheme event; ship catppuccin latte/mocha + default; hot reload; user.css after; lint: no colour literals in ui/.
- Lint (#16): `diagnostics` seam; runner runs Vale/LanguageTool/regex after save → Diagnostics{doc,version,ranges}.
- Plot scripts (#17'): `<!-- plot: plots/foo.py -->` + `![](assets/plots/foo.svg)`; sidecar hash json; run only on command; stale badge; subprocess, cwd script dir, NOTES_OUT, 60 s timeout, python from config/venv; optional bwrap; confirm first run of new/changed script.

## Milestones (user decisions 2026-11-27: live preview moved to M2; git conflicts resolved in editor after aborting rebase; plots use configured Python/venv, no sandbox, confirm first run of new/changed script; Overleaf projects are premium → keep in git milestone)
- M0 (M) editor + safe saving: Tauri, dockview, CM6 soft wrap, explorer, atomic save, theme pipeline, protocol skeleton, spikes (clipboard image, RSS, startup, latency), first run. Exit: byte-exact round-trip corpus; kill-during-save; Catppuccin on CM6/dockview/xterm stub; metrics recorded.
- M1 (L) external edits: watcher, DiskState incl. Markers, Moved, settle check, journal, seen marks, palette, keymap, user commands, user.css, tabs/split, named layouts. Exit: state-machine property tests; agent edit highlighted < 1 s; race tests no loss.
- M2 (M) live preview, outline, KaTeX/code highlighting, focus mode, reflow command. Exit: < 16 ms keystroke on 5k lines; reflow corpus.
- M3 (L) index + agent ops: Extractors (links, tasks, citekeys), faceted + date search, ops + CLI, socket, capture/inbox, templates (#1), quick-open, wiki-links + [[ autocomplete + backlinks + rename fix-ups. Exit: 10k search < 100 ms; CLI golden tests; stale-hash refusal.
- Planned: user feedback round 1 (fb1, branch fb1-feedback on m3-index-ops, before/alongside M4): F1 reopen closed side panels, F4 Explorer context menu incl. show in file manager, F2 new-note field in the editor, F3 distinct visual identity (not 1:1 VS Code).
- M4 (L) git + Overleaf. Exit: nested-repo integration tests; conflicting pull → Markers, nothing lost; shared never auto-pushed; Overleaf round-trip.
- M5 (M) terminal, send selection to Claude, Zotero @ + hover + literature note.
- Planned: M5.5 TODO tracker (after M5, before M6): right-sheet Tasks tab, groups as todos/<group>.md with inline [status:: …] fields, user-defined statuses/colours in .notes.toml, Inbox, Today view, quick add (Ctrl+Alt+T), `yantt todo` CLI with CAS; M6 task rollup reuses it (plan todo-tracker.md, D50–D63).
- M6 (M) runner; plots, lint, exports (.bib, Pandoc/LaTeX → Overleaf folder), task rollup, image paste/resize.
- Planned: optional M7 device sync + phone (after M6; plan sync-mobile.md, D70–D82): S1 proven sync (Syncthing/Möbius Sync or Nextcloud) documented + sync-conflict copies surfaced in the Changes view; S2 optional desktop WebDAV client sync (outbound only, keyring, ETag CAS); S3 optional static PWA behind Tailscale/audited auth proxy (read, capture, TODO add). No custom sync server, no custom auth, no public listeners.
