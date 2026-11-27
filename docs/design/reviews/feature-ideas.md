# Feature ideas: lightweight Rust markdown notes editor

Format: description | benefit | effort | fit (core/ext). ★ = top 5.

## Capture & organization
1. ★ **Daily/meeting note with auto-header**: one key creates a dated meeting note (attendees, project, action items) | fast capture at meeting start | S | core
2. **Action-item rollup**: collect `- [ ]` across notes into one view, filterable by project/person | meeting todos stop getting lost | M | core
3. **Plain-text backlinks**: `[[note]]` links plus a "linked from" footer, no graph view | cross-reference topics (TSN ↔ eBPF) without Obsidian weight | M | core
4. **Git autosnapshot**: periodic commit of the notes dir, history/diff view per note | safe edits, sync across machines, fits existing git workflow | M | ext

## Research / Zotero
5. ★ **Citekey hover card + open PDF**: hover `@key` shows title/authors/venue; click opens PDF in Zotero (BBT JSON-RPC / `zotero://`) | read source without context switch | M | core
6. **Literature note from citekey**: create `lit/@key.md` prefilled with metadata, abstract, Zotero annotations | related-work summaries start from structured data | M | core
7. **Per-note bibliography export**: collect cited keys in a note/folder, write a `.bib` subset via BBT | notes become paper-ready related-work sections | S | ext
8. **Pandoc/LaTeX export**: export note to LaTeX snippet (`\cite{}`, one sentence per line) | move prose into papers with minimal reformatting | M | ext
9. **Math + code rendering**: KaTeX inline/display, syntax highlight for C/eBPF, P4, Rust, YAML | formulas (delay bounds) and code in notes | M | core

## AI-agent integration
10. ★ **Agent-friendly vault**: plain files, documented frontmatter schema, generated `CLAUDE.md` in vault root, CLI (`notes new/search/append`) | Claude Code can read/write notes reliably without editor-specific APIs | S | core
11. **"Send selection to Claude"**: pipe selection/note path into the integrated terminal's `claude` session with a prompt template | summarise, extract todos, draft related work in place | S | core
12. **External-change awareness**: live reload with inline diff when an agent edits the open file; accept/revert hunks | safe co-editing with Claude Code | M | core
13. **Local MCP server (optional)**: expose search/frontmatter/citekeys as MCP tools | richer agent queries across notes | M | ext

## Writing
14. **Focus/typewriter mode**: dim all but current paragraph/sentence (iA Writer) | distraction-free drafting | S | core
15. **Sentence-per-line soft view**: store one sentence per line, render as paragraphs | git-friendly diffs matching LaTeX habit | M | ext
16. **Style lint hooks**: run Vale/LanguageTool/custom regex, show underlines | consistent paper-style prose early | M | ext
17. **Mermaid/diagram blocks**: render mermaid/graphviz | quick topology and timing sketches | M | ext

## Navigation
18. ★ **Command palette + fuzzy quick-open**: one palette for files, headings, commands, citekeys (Zed/Sublime style) | keyboard-only speed, few menus | M | core
19. **Outline + heading jump**: collapsible outline panel, `#heading` links | navigate long docs/meeting logs | S | core
20. **Full-text search with ripgrep semantics**: regex, scoped by frontmatter, results with context | fast lookup across years of notes | S | core
21. **Tabs + split view with linked scrolling** | compare notes / write while reading | M | core

## Polish
22. ★ **Instant startup, low RAM budget**: target <100 ms launch, <80 MB; lazy indexing | the reason they left Obsidian; make it a tested invariant | M | core
23. **Single TOML config + themes**: dotfile-friendly, hot-reload, light/dark | reproducible setup, no settings GUI sprawl | S | core
24. **Vim/emacs keymap toggle** | terminal-heavy user habits | M | ext
25. **Wayland-native, HiDPI, GTK/portal file dialogs** | works well on Linux desktop | S | core

## Top 5 rationale
1 (capture), 5 (Zotero in context), 10 (agent-ready vault), 18 (palette), 22 (speed as invariant): highest daily value per effort, all keep the core small.
