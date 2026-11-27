# UI style A: "VS Code faithful"

## 1. Mockups
Default layout:
```
┌─┬─────────────────┬──────────────────────────────────────────────┐
│≡│ EXPLORER     ⋯  │ tsn-meeting.md ● × │ ideas.md × │      ⫽ ⋯     │
│▣│ ▾ inbox (3)     │ notes › meetings › tsn-meeting.md › ## Agenda│
│⌕│ ▾ meetings   ✓  │  # TSN sync 2026-11-27                       │
│⑂│   tsn-meeting ● │  ## Agenda                                   │
│☑│ ▸ related-work  │  - [ ] check 802.1Qbv results [@smith2024]   │
│@│ ▸ docs (shared↓2)│  Gate control lists **cannot** be …         │
│ │ ▸ assets        │                                              │
│ │ ─────────────── │                                              │
│ │ OUTLINE         │                                              │
│ │  Agenda · Notes │                                              │
│⚙│                 ├──────────────────────────────────────────────┤
│ │                 │ TERMINAL  BACKLINKS  TASKS  PROBLEMS    ˄ ×  │
│ │                 │ $ claude                                     │
├─┴─────────────────┴──────────────────────────────────────────────┤
│ ⑂ main ↑1  ⟳ backup 2m │ Saved      Ln 7, Col 12 │ meeting·tsn │ ⚡│
└──────────────────────────────────────────────────────────────────┘
```
Activity bar: Explorer, Search, Git, Tasks, Citations; settings at the bottom.

Secondary state, search side bar plus quick-open overlay (Ctrl+P):
```
┌─┬─────────────────┬─────────┌─────────────────────────────┐──────┐
│ │ SEARCH          │ tsn-mee │ type:meeting topic:tsn gcl▏ │      │
│⌕│ [type:meeting ] │         │ ● tsn-meeting.md  meetings/ │      │
│ │ [topic:tsn    ] │         │   tsn-2026-10.md  meetings/ │      │
│ │ [.* Aa  gcl   ] │         │ > commands   # headings     │      │
│ │ ▾ tsn-meeting 2 │         └─────────────────────────────┘      │
│ │   L5 …gate *gcl*│                                              │
```

## 2. Layout regions
- **Activity bar** (48 px, icons only) switches the **primary side bar** views:
  Explorer (+ Outline section), Search, Git, Tasks, Citations.
- **Editor area**: dockview groups with tabs, split right/down (Ctrl+\\),
  drag a tab to an edge to split. Breadcrumbs: folder › file › heading.
- **Bottom panel** (hidden by default, Ctrl+J / Ctrl+`): Terminal, Backlinks,
  Tasks, Problems (lint), Output (runner).
- **Secondary side bar** (right, hidden by default, Ctrl+Alt+B): users drop
  Outline/Backlinks here; this is the expected researcher setup.
- **Status bar**: git branch/ahead/behind, backup state, save state,
  cursor, frontmatter type·topics, Zotero connection.
- Moving panels: drag any view title between side bar, bottom panel,
  secondary bar or editor area (as a tab); commands "View: Move to …",
  "Reset layout". Layout persisted per vault in dockview JSON.
- Hidden by default: bottom panel, secondary side bar, minimap (none),
  Git/Tasks views until clicked.

## 3. Key interactions
- **Open**: Ctrl+P fuzzy files (title + path); `>` commands (Ctrl+Shift+P),
  `#` headings across vault, `@` heading in file (Ctrl+Shift+O).
- **Quick note**: Ctrl+Alt+N (and global hotkey / `notes capture`) opens a
  small centred input box like VS Code's quick input: first line title,
  Shift+Enter multi-line, Tab picks template; Enter writes to `inbox/`,
  stays in the current file. Inbox shows a count badge in Explorer.
- **Topic/type search**: Search view with three fields (type, topics, text)
  plus regex/case toggles; same syntax works in quick-open
  (`type:meeting topic:tsn`). Autocomplete for facets from the index.
- **Conflict/external change**: yellow info bar above the editor, VS Code
  "file changed on disk" style: "Changed by another program. [Compare] [Keep
  mine] [Take disk]". Autosave paused (status bar shows ⚠). Agent edits are
  highlighted with fading `mark.external` background; "Mark seen" clears.
- **Git**: Source Control view per repo root (backup vs shared), outgoing
  commits, Pull/Commit/Push buttons; explorer decorations (M/U, ↓2).
- **Zotero @**: typing `@` in the editor opens CM6 completion list (key,
  author-year, title); hover card on citekey with "Open PDF", "Create
  literature note".
- **Image resize**: click image → widget with corner handles and a mini
  toolbar (left/centre/right, 25/50/100 %); writes `width`/`align`.
- **Focus mode**: Ctrl+K Z ("Zen mode"): hide all chrome, centred 72 ch
  column, optional typewriter scroll; Esc Esc exits.

## 4. Visual language
- UI font: system sans (Inter fallback) 13 px; editor: serif-free reading
  font, e.g. "IBM Plex Sans"/Inter 15 px, line height 1.6, max width 80 ch
  centred; code/terminal: JetBrains Mono 13 px. Headings scaled 1.6/1.3/1.15.
- Density: VS Code compact: 22 px list rows, 35 px tabs, 22 px status bar,
  8 px grid. HiDPI: everything in CSS px, icons SVG.
- Icons: **Codicons** (VS Code's set, MIT) for exact familiarity.
- Colour: theme roles only: `panel.background` (side bars, a shade off
  `editor.background`), `panel.border` 1 px, `accent` for focus ring, active
  tab top border and status bar; `mark.external`, `diag.*`, `syntax.*`.
  Catppuccin: mantle = side bars, base = editor, crust = activity/status.
- Motion: minimal; 120 ms fade for overlays, no slide animations;
  external-change marks fade over 10 s.

## 5. Dependencies and cost
- dockview: groups, tabs, drag-to-split, `toJSON/fromJSON`, paneview for
  side-bar sections, floating groups not needed. Activity bar, side bars,
  status bar are custom shell (dockview does not provide them) ~2–3 days;
  moving views between side bar and editor area needs a small view-host
  adapter (~2 days).
- CM6: decorations/widgets (live preview, image widget), autocompletion
  (`@`, `[[`, `topics:`), hoverTooltip, lint (diagnostics), search panel,
  StateField marks for external changes, `scrollPastEnd`/typewriter.
- Quick input/palette: custom, ~2 days; reused by capture and quick-open.
- Overall cheapest style: conventions are fully specified, few design debates.

## 6. Strengths / weaknesses for this user
Strengths: zero learning curve if he uses VS Code; keyboard paths and
shortcuts transfer; panel model scales to terminal/git/tasks; dense, fast,
light; easy for Claude Code to implement because the target is well known.

Weaknesses: looks like an IDE, not a writing tool; five activity icons and a
status bar of developer data can feel busy for prose; notes features
(inbox, topics, backlinks) become "just another view" rather than
first-class; risk of users expecting VS Code extensions/settings UI; reading
comfort depends on careful editor typography and Zen mode. Mitigation: ship
with Git/Tasks hidden from the activity bar until a repo/task exists, and a
"Writing" layout preset (Explorer + Outline right, no bottom panel).

## 7. Discussion round: A vs B vs C
**B is better** at the writing surface: 72 ch measure, 17 px reading font, no
region borders, text-only tabs, frontmatter as dim chips, citekey pills,
paragraph dimming in focus mode, and a status line you can click to open each
panel. **B is wrong** about image size: the format is
`<img src width align>`, not `{width=50%}`, which Typora and GitHub would not
render. Hover-edge drawers with no activity bar are also wrong for this user:
the drawers alone cost 1–2 weeks of custom work, they hide features, and they
are fragile on Wayland.
**C is better** at notes-first navigation: a Navigator that groups by
Folder/Topic/Type/Inbox/Recent, and one Context bar on the right
(frontmatter + Outline + Backlinks + Citations). That directly serves
"find by topic/type". **C is wrong** to show both side bars by default (too
dense, IDE-like) and to make the Navigator replace the plain explorer
(use a mode switch on the explorer instead).
**A's weakness** is its IDE look and its developer-centred status bar.

**Recommended combination:** A's frame (activity bar, a dockview layout using
VS Code keys, a hidden bottom panel for Terminal/Problems, Codicons, one
quick-input component for palette, quick-open and capture) + C's Navigator
modes as the Explorer view and C's Context bar as the right secondary side
bar (hidden by default, one key) + B's editor typography, chips/pills,
borderless chrome, quieter status line and focus dimming. Keep only
Explorer, Search and Git in the activity bar by default. Image resize writes
`<img width align>`.
