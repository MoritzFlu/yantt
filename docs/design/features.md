# User-selected features (2026-11-27), numbers refer to feature-ideas.md

Accepted as proposed:
- 1 meeting/daily note with auto-header
- 2 action-item rollup
- 3 wiki-links + backlinks, **with autocomplete on `[[`** (overrides earlier "later" decision: now in plan)
- 5 citekey hover card + open PDF
- 6 literature note from citekey
- 7 per-note/folder .bib export (export feature)
- 8 Pandoc/LaTeX export (export feature)
- 9 math (KaTeX) + code highlighting
- 10 agent-friendly vault (schema, vault CLAUDE.md, `notes` CLI)
- 11 send selection to Claude (integrated terminal)
- 14 focus/typewriter mode
- 15 sentence-per-line "like Overleaf" (user's words; clarify: store one sentence per line, display soft-wrapped like Overleaf's source editor)
- 16 style lint hooks (Vale/LanguageTool/regex) — user is enthusiastic
- 18 command palette + fuzzy quick-open
- 19 outline + heading jump
- 20 full-text regex search scoped by frontmatter
- 21 tabs + split view
- 23 single TOML config + themes; **colour schemes must support full palettes like Catppuccin** (theme = palette tokens file, user-addable)
- 25 Wayland-native, HiDPI, portal file dialogs

Changed / new:
- 4 git backup **with sub-folder sync**: back up the whole vault to git, AND some sub-folders are separate git repos shared with others (e.g. documentation). Need per-folder repo mapping (nested repos / submodules / independent repos excluded from the parent), status in explorer, pull/commit/push commands, conflict handling with the editor's conflict model.
- 12 replaced: no diff view; instead **highlight text changed by external (agent) edits** since the user last looked (fading/clearable marks).
- 13 MCP: main agent use = searching and refining notes; needs an **efficient, context-saving interface** (compact search results: path + title + type/topics + matched snippet; fetch sections by heading; targeted edits) — CLI first, MCP optional with the same operations.
- 17 replaced: **plot scripts** — embed/link Python (matplotlib) scripts whose output image is shown in the note; "re-run" command regenerates; last output cached on disk so nothing reruns at startup.
- New: **Overleaf integration** (nice-to-have; main writing happens in Overleaf): e.g. Overleaf projects via their git bridge as linked folders, push related-work notes/exports into a project.
- 22 performance: speed and responsiveness are goals; low memory is a goal, not a hard limit ("anything reasonable").

Not wanted: 24 (vim/emacs keymaps; user edits with nano-style plain keys).
