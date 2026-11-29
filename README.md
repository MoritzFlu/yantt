# YANTT

**Yet Another (vibecoded) Note Taking Tool.**

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Rust](https://img.shields.io/badge/Rust-1.100-orange?logo=rust)
![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?logo=tauri)
![Status](https://img.shields.io/badge/status-early%20(M3)-lightgrey)

There are a ton of note-taking tools. This one is mine: plain Markdown files in
plain folders, an editor that stays out of the way, and exactly the features I
want, nothing else.

- Notes are plain `.md` files; saving never touches bytes you did not edit.
- "Desk & sheets" look (Paper and Ink themes, Inter, Literata, JetBrains Mono) with movable panels; Catppuccin themes too.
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
- Command palette (`Ctrl+Shift+P`), quick-open (`Ctrl+P`), named layouts.
- Configurable in `~/.config/yantt/`: settings, keymap, `user.css`, own themes,
  own commands (run without a shell).

Planned: Zotero `@` citations,
integrated terminal, git backup. See [`docs/design/`](docs/design/).

## Run

```sh
npm --prefix ui install
cd crates/app && npx --prefix ../../ui tauri dev
```

Needs Rust and Node on Linux with WebKitGTK 4.1.
