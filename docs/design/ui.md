# UI design (consensus of styles A/B/C after cross-critique, 2026-11-27)

Base: C's lenses + context bar · surface: B's calm writing look · visual identity: "Desk & sheets" (D37, see "Visual identity").

```
 ⌂ notes ▾   [ Files | Links | Context | Terminal ]     ⌕ Search notes and commands  Ctrl+P      ☾  ⚙
┌─────────────────┐ ┌────────────────────────────────────────┐ ┌────────────────┐
│ EXPLORER        │ │ ( meeting-tsn-sync ) related-work   [+]│ │ OUTLINE  LINKS │
│ Folders Topics  │ │                                        │ │                │
│ ▸ inbox       3 │ │      # TSN sync with Siemens           │ │                │
│ ▾ projects      │ │      ‹meeting› ‹tsn›  chips            │ │                │
│   ▸ tsn         │ │      Discussed gPTP drift over 802.1AS │ │                │
│ ▸ related-work  │ │      see [@kurose2021] ‹pill›          │ │                │
│                 │ │                         ( 412 words )  │ │                │
└─────────────────┘ └────────────────────────────────────────┘ └────────────────┘
 sheets float on the desk (6-8 px gutters); status items sit in a pill, bottom right of the editor
Context bar (Links/Context) and terminal are hidden by default (Ctrl+Alt+B, Ctrl+J).
```

## Layout
- Top bar (40 px, on the desk): vault switcher (opens "Notes: Open Folder…"), segmented control Files | Links | Context | Git | Terminal, a search field (button styled as input; shows the quick-open key, opens quick-open), theme toggle and settings on the right. The segments toggle the Explorer, the Backlinks, Outline or Git tab of the Context bar, and the terminal; they follow panel presence (also when a panel is closed from its tab), are buttons with `aria-pressed`, and re-add a closed panel. There is no activity bar and no full-width status bar. Tasks and Citations live in the Context bar or palette.
- Explorer has lens switcher: Folders (default) / Topics / Types / Inbox / Recent (Alt+1..5). Topics/Types built from frontmatter values in use; "untagged" bucket.
- Lenses read the index: Topics and Types group notes by frontmatter value (with counts and an "untagged" bucket), Inbox lists `inbox/` newest first (badge = count), Recent the 50 latest by modification time. Notes appear lazily under each group.
- Inbox lens keyboard triage on the selected note: T set type, # add topic, M move to folder (also as buttons above the list). T and # write frontmatter, M renames with link fix-ups; all by CAS on the file hash, so a changed file is reported, not overwritten.
- Notes commands: "Notes: Capture…" (Ctrl+Alt+N), "New Daily Note" (`daily/YYYY-MM-DD.md`), "New from Template…" (asks for a path).
- Right Context bar and bottom panel hidden by default; every panel is a dockview panel, draggable or "View: Move panel to…"; floating groups; layout saved per vault; "Reset layout".
- Presets: **Write** (all chrome hidden, focus mode available) and **Research** (Explorer + Context + terminal).
- No hover-reveal drawers.

## Interactions
- One quick-input box: Ctrl+P quick-open (paths, titles, facets `type:meeting topic:tsn`, `#heading`: `name#intro` opens the note at that heading), Ctrl+Shift+P / `>` commands, Ctrl+Alt+N capture card (title, type dropdown, topic chips; Enter save to inbox, Ctrl+Enter save+open, Esc cancel). Same syntax in Search view. Ctrl+Shift+F opens the same box as a vault search: every query (2+ characters) goes to the full-text search with line snippets, prefilled with the editor selection. Ctrl+F opens CodeMirror's find/replace panel in the active note or text file (Enter/Shift+Enter step, Escape closes); it is not global, so in a terminal Ctrl+F stays readline's forward-char. Ctrl+P lists notes by title and path from the index; a query with a facet or date token (`type:`, `topic:`, `folder:`, `created:>=`, `before:`, …) goes to the full-text search with line snippets. The capture card has title, a type dropdown (built-in types plus those in use) and topic chips with suggestions from the index.
- Frontmatter is its own block: hidden behind dim chips (`type`, `topics`, `created`, `+N` for other keys) while the caret is outside it, raw YAML when the caret enters it (click a chip). Chips are neutral; unsupported YAML shows a single "frontmatter" chip.
- Wiki-links `[[name#heading|alias]]` render as a pill (alias or target, brackets revealed with the selection); unresolved ones are marked; hover shows the target path (and "ambiguous"); Ctrl+click opens the note at the heading. `[[` opens an autocomplete of notes (space, hyphen and underscore match alike).
- Backlinks view (right Context bar): notes linking to the active note, path and line; click opens at that line. Shows "indexing…" until the first index build is done.
- Chips under the title (dim); clicking filters the Explorer lens; editable in Context bar.
- External change: thin in-editor banner (Show changes / Reload / Keep mine), keyboard-driven, autosave paused; agent-changed text gets a fading mark until seen. Git conflict banner: Next, Take mine/theirs, Mark resolved.
- Git (M4): the Git view is a tab of the Context bar (D37: information about the vault lives in the right sheet; the top-bar segment "Git" and the status-pill item open it). It shows the nested repository of the Context note only ("Show all repositories (N)" lists all; with no note open all are listed); the notes folder's own backup (switch, status, conflicts, actions) is in Settings → Git instead. One section per repository: mode icon (backup, shared, Overleaf), branch and state line, changed files (click opens), commit box (Ctrl+Enter), Fetch / Pull / Push (Push is off, with the reason, while the remote is ahead), merge actions while a merge runs, the last error, and for the vault the backup switch with its explanation. The Explorer shows a badge line per repository (icon, name, branch, ↑N ↓N, ⚠) and dots on files (M, A, ?, U; muted dot on folders that hold changes); colours only through the roles `git.modified`, `git.added`, `git.conflict`; every dot and badge has the same explaining text as tooltip and as `aria-label`/`aria-description`. The pill item reads "✓", "N changed", "↑2 ↓1", "⚠ conflict" or "⚠ git error" and opens the Git view.
- Repository dialog: "Git: Add Repository…" asks for kind (git repository or Overleaf project), address, optional token and the destination (default `repos/<name>`); "Choose folders…" clones without file contents (a Cancel button stays on screen) and shows the top-level folders as checkboxes with a field for deeper paths and the commit mode; "Clone everything" skips the list. Nothing appears in the notes folder until the folders are confirmed; closing the list drops the download. An Overleaf project has a Name field; its folder becomes `overleaf/<name>`. "Git: Edit Repository…" (a nested repository exists; also in the Explorer menu of its root folder) changes the commit mode, the metadata level (full, minimal, off; the default for the mode is named) and the folder (the folder moves with its open notes). "Git: Strip YANTT Metadata…" asks what to remove, previews every change and then writes each note only if it is unchanged. Notes whose creation date comes from git show it with `~`. "Git: Edit Folder Selection…" (a nested plain repository exists; also in the Explorer menu of its root folder and in Settings > Git) shows the same list with the checked-out folders ticked; a refusal names the files that hold a folder back.
- Git conflicts: a note that git lists as conflicted gets a banner "Merge conflict from git pull (origin/main) — N conflicts" with Next conflict (Alt+N), Take mine (Alt+M), Take theirs (Alt+T), Mark resolved (Alt+V; refused with a message while markers remain). The conflict blocks are raw text in the preview: the `=======` line is never a setext underline. The blocks are highlighted (`git.added` mine, `diag.info` theirs, muted base, `git.conflict` marker lines); the hover card (also "Git: Explain Conflict at Cursor") says what mine, theirs and base are. Take mine/theirs are ordinary undoable edits; autosave stays on. Palette: "Git: Complete Merge…" (asks for a message in shared repos; enabled when no conflict is left), "Git: Abort Merge", "Git: Enable Backup", "Git: Fetch/Pull/Push", "View: Show Git".
- Saves during a git operation: the status reads "Queued — git is running" (no error); the core replays the save and the note turns "Saved". On `gitFlushRequest` the editors under the repository root save and answer `gitFlushDone`.
- Changes panel (a view of the right Context bar, "Changes since you looked"): one block per note with a row per hunk (who, when, first changed line), newest first; Enter or a click opens the note at that line; "Keep all" marks the note's changes as seen. Open notes list the hunks marked in the editor, closed notes the first changed line. The source is named: an agent by its client name and operation, git with its operation ("pull", "merge", "abort"), or "changed outside YANTT"; changes you made through the app are not listed. In the editor a hover card on a marked hunk offers Keep, Revert hunk and Show all changes.
- Tasks (M5.5, plan `todo-tracker`): the Tasks tab of the Context bar (between Backlinks and Changes; no top-bar segment) and the status-pill item "N today" (D65: open tasks scheduled or due today or earlier, plus tasks in an active status such as in-progress unless they are scheduled for a later day; click opens the tab on Today; hidden at 0). Header: segmented filter Today | Open | All, a group button (menu of groups, "All groups"), a "Notes" toggle (also shows the tasks of ordinary notes, read-only, under one section per note with an `L12` link to the line) and "+" (quick add). The list has one section per group (default group first, group colour dot, open count); a row is checkbox, text, status chip (name from `.notes.toml`, colour from `--y-task-<colour>`, never hex), scheduled and due badges (`today`, `tomorrow`, weekday, `3 Dec`; overdue ones in `diag.error`, also in the tooltip and `aria-label`) and a sub-task count. The tab refreshes on `indexChanged` and at local midnight. All writes are CAS on the file hash; a stale hash is re-read and retried once, a second failure is a toast. Empty states say what to do: no tasks ("Ctrl+Alt+K adds a task from anywhere", button "Add your first task"), nothing Today ("press D", button "Show open"), Inbox zero, empty group. The last line of the tab lists the keys (D38: also reachable by keyboard); the same actions are in the context menu (right-click, Menu key, Shift+F10).

  | Key (list focused) | Action |
  |---|---|
  | ↑ ↓, j k, Home End | move the selection |
  | Space | toggle done (first `done` status ⇄ first `open` status) |
  | S | pick a status (quick-input over the statuses, with key letter and category); `[` / `]` cycle |
  | D / Shift+D | schedule / due: quick-input accepting `today`, `tomorrow`, `mon`…, `+3d`, `12-03`, `2026-12-03`; the row shows the date the core resolved it to; "Clear" removes the date |
  | M | move to another group (quick-input) |
  | E, F2 | edit the text in place (Enter saves, Esc cancels) |
  | Delete | delete; toast with Undo (adds the task again at the end of its group) |
  | N, + | new task in the current group (the selected task's group, else the group filter) |
  | Enter | open the group file (or the note) at the line |
  | 1 2 3 | Today, Open, All |
  | Ctrl+Alt+K | quick add from anywhere (also while a terminal has focus; palette "Tasks: Add…") |

- Quick add (Ctrl+Alt+K, "Tasks: Add…", the tab's "+", N): a small popover in the quick-input style with one text field. Plain text goes to the inbox. Words with a prefix are fields: `@group` (id or name; unknown names stay text), `#status` (a status name; unknown stays text), `!date` scheduled, `^date` due (dates as in D; a date word that is not a date is flagged and blocks Enter). A line of chips under the field shows how the text was understood, with resolved dates. Enter adds and says "Added to inbox" (or the group); Esc cancels; on an error the text stays.
- Inline fields: `[key:: value]` on a task line renders as a small dim chip in live preview (a `status` field shows only its value, in the colour of its status, so a todo file reads like the tab); the raw text returns while the selection touches the line (D9). They are their own `InlineField` syntax node, never links, and only decoration: the document text is unchanged. Outside task lines they stay plain text.
- Duplicate after a move: a move inserts into the target before it deletes from the source, so a failure leaves a copy. The error toast says "duplicate in <group>" and has the action "Remove duplicate" (deletes the copy outside the target group, found by the task's block id).
- "Tasks: Edit Statuses…" opens `.notes.toml`. The core only creates `.md` notes, so a missing file is not created: the commented `[todo]` example goes to the clipboard and the toast says where to paste it.
- Banner keys (D42), one letter per action, the same in every banner and unique within one; the buttons show them as "Label (Alt+X)":

  | Key | Action | Banners |
  |---|---|---|
  | Alt+R | Reload | external change |
  | Alt+K | Keep mine | external change, binary |
  | Alt+D | Show changes | external change, recovery |
  | Alt+E | Restore | recovery |
  | Alt+X | Discard | recovery |
  | Alt+V | Mark resolved | merge conflict |
  | Alt+N | Next conflict | merge conflict |
  | Alt+M | Take mine | merge conflict |
  | Alt+T | Take theirs | merge conflict |
  | Alt+S | Save again | deleted on disk |
  | Alt+C | Close | deleted on disk, changes since you looked |

  Banner layout is compact: the text takes the space the buttons leave (it wraps inside its own box), so the buttons stay on one row at the default width; a hint line appears only where it says something the buttons do not (what mine and theirs are; what Reload and Keep mine overwrite). Alt letters while the terminal has focus are checked in M5.
- Citations (M5, D45–D47, invariant 22): Pandoc `[@key]`, `[@a; @b, p. 3]`, `[see @a, ch. 2; -@b]` and bare `@key` in prose render as pills (`[` `]` hide unless the selection touches the line, D9); keys Zotero does not know are dimmed (not while Zotero is unreachable: then nothing can be told). Emails (`me@x.org`), `/@user` in URLs, link text, code, fences and frontmatter are never citations. Typing `@` opens a fuzzy popup over author, year, title and key, each row "Author Year — Title" with the key as detail; Enter inserts `[@key]` outside brackets and `@key` inside an open `[ ]` (an additional completion source: `[[` keeps working). While Zotero is unreachable the popup ends with a row naming the source ("Zotero offline — using the cache (pick to reconnect)" / "the export file"); picking it ends the wait and tries again. The last row, "Search Zotero…", opens "Citations: Insert Citation…" (Ctrl+Alt+C) with the typed text: a search box over the bibliography with several words in any order; picking a key inserts it like the popup. Hovering a key (or "Citation: Show Details", Ctrl+K C, at the cursor) shows a card with title, authors, year and the actions "Open PDF" (Zotero's reader via `xdg-open zotero://open-pdf/...`) and "Create literature note" / "Open literature note" (`lit/<key>.md`, `type: literature`, frontmatter `citekey`, `title`, `authors`, `year`; an existing note is opened, never overwritten).
- Zotero access: the Rust core talks to the Better BibTeX JSON-RPC of the running Zotero (`http://localhost:23119/better-bibtex/json-rpc`, no API key; `item.search`, `item.attachments`) with 1 s timeouts (10 s for the one full fetch, always in the background). The last full result set is cached in `$XDG_CACHE_HOME/yantt/zotero.json`, so the popup answers at once and refreshes behind the scenes. With Zotero not running, `[zotero] export_path` in `config.toml` (a Better BibTeX auto-export, CSL JSON preferred, BibTeX read for key, title, author and year) answers instead. Settings: `[zotero] url`, `export_path`, `literature_dir` (default `lit`). The UI never connects to Zotero (CSP unchanged); `YANTT_OPENER=none` disables launching `xdg-open`.
- Image: click → corner handle (snap 25/50/75/100 %, Alt free) + align buttons; writes `<img src width align>`.
- Focus mode Ctrl+K Z (a chord: Ctrl+K arms for 1.5 s; Escape or a timeout disarms; a second stroke that matches no chord is passed on to the editor): other paragraphs dimmed, the cursor paragraph normal; typewriter scrolling is a separate toggle, off by default.
- Outline: "View: Show Outline" opens the heading tree of the active note in the right Context bar; click or Enter jumps to the heading.
- Edit commands: "Edit: Reflow to Sentence per Line" (explicit, never on save; only whitespace and blockquote/list continuation prefixes change; code, math, tables, HTML, headings and list markers are untouched). "Format: Text Colour…" wraps the selection in `<span style="color:NAME">` (red, orange, yellow, green, blue, purple, gray); "Format: Highlight" wraps in `==…==`.
- Live preview: markup of the lines touched by the selection is shown raw, elsewhere hidden. `- [ ]` / `- [x]` render as a checkbox that toggles on click (one-character edit). Images (`![]()` or `<img src width align alt>`) render in place; `width` (px or %) and `align` (left/center/right) come from the `<img>` tag; remote images show a placeholder.
- Status items (registered through `statusItems`) render in a translucent pill at the bottom right of the active editor group and open their panels on click; the pill is hidden while all items are empty.
- Jobs (M6): while background jobs (plots, exports, user commands) are queued or running the status pill shows a small spinner and "N jobs"; a click or "Jobs: Show…" lists them, and picking an unfinished one cancels it (its whole process group is killed).
- Plots (M6): a `<!-- plot: ... -->` marker gets a badge above it ("up to date", "stale (click to run)", "not run yet", "marker problem"). "Plot: Run" runs the marker at or above the cursor, "Plot: Run All in Note" all of them one after the other. A new or changed script first opens a dialog with the script, the hash of each covered file, and the note that data files, the virtual environment and packages are not covered; "Trust and run" stores the decision.
- Exports (M6): "Export: Pandoc…" asks for the format and the target folder (an Overleaf repository's export subfolder is offered first); "Export: Bib for Note…" / "Export: Bib for Folder…" ask for the `.bib` path and report unknown keys. Exports never run git; pushing to Overleaf stays a separate action. "Tasks: Show Note Tasks" opens the Tasks tab with the tasks of ordinary notes included.

## Visual identity
"Desk & sheets": the app is a warm desk; the Explorer, editor groups, Context bar and terminal are rounded sheets lying on it.
- Surfaces: roles `ui.desk` (app background, top bar) and `ui.sheet` (every dockview group); sheets have radius 10, a 1 px hairline (`ui.border`) and 6-8 px gutters (3 px padding on each side of a group's view, 5 px at the window edge). Shadows only on overlays (quick-input, menus, popovers, toasts, modals, floating groups) through `ui.shadow`; sheets are flat.
- Top bar: 40 px, no border; segmented control with `segment.bg` track and `segment.activeBg` thumb; icon buttons 28 px, radius 8.
- Tabs: 30 px strip inside a 38 px header, pill tabs (radius 8), the active tab filled with `tab.activeBg`, hover `tab.hoverBg`, no accent line, close button only on hover or focus, a "+" pill at the end of the strip (the new-note field). Side groups (no editor) use a 28 px header with 11 px small caps, tracking .06em, instead of pills.
- Status: a 20 px pill (`pill.bg`, blurred) in the bottom-right corner of the active editor group; no status bar.
- Typography (bundled, SIL OFL 1.1, variable woff2, Latin subset, `ui/src/fonts/`; CSP `font-src 'self'`): UI Inter 13 px; editor prose Literata 17 px / 1.6 in a centred 72ch column; code and terminal JetBrains Mono.
- Palettes: default light **Paper** (desk #ece6da, sheet #faf7f0, text #2b2722, accent terracotta #b4532a, link #2f6f73) and dark **Ink** (desk #14130f, sheet #1f1d18, text #e6e0d3, accent #e08a5c, link #7fb8b0). The default pair follows `prefers-color-scheme` until the user picks a theme (Theme: ... command or the top-bar toggle, which switches within the pair: Paper/Ink, Latte/Mocha). Catppuccin Latte/Mocha stay (desk = crust, sheet = base, tabs and segments from surface0/mantle).
- Icons: Lucide (ISC), 24 px grid drawn at stroke 1.5, 14-16 px; no codicons.
- One accent (focus ring, cursor, list markers); other colours only via roles `mark.external`, `diag.*`, `syn.*`, `text.*` (the seven text colours used by colour spans), git dots; neutral chips (no per-topic hues). No colour literals in `ui/` (lint). Panel look comes from `--y-*` roles; dockview only through `--dv-*` variables set in `styles/shell.css`.
- Motion 120 ms (hover, segment, tab); mark fade 600 ms; none while typing; none under `prefers-reduced-motion`.

### Must not resemble VS Code
- No activity bar of stacked icons on the left, no full-width coloured status bar, no breadcrumb row, no sidebar-title bar with `...` actions.
- No square, border-separated panes with a 1 px divider grid; no edge-to-edge tab strip with a top or bottom accent line on the active tab and no `x` on every tab.
- No VS Code blue (`#007acc`) status bar or accent, no Dark+/Light+ greys and no Codicons; no 35 px tabs, 22 px status bar or 48 px activity bar metrics.
- No monospace editor font for prose and no Segoe UI / system-ui look: Inter for chrome, Literata for text.
- The command surface is a top-bar search field plus the quick-input box, not a centred title-bar command centre; panels are toggled from a labelled segmented control, not from icon-only rails.

## Visual language (rules kept from the first design)
- 4 px grid, rows 24-28 px.
- Code/terminal font JetBrains Mono 13 px; editor line-height 1.6.

## Cost notes
dockview gives groups/tabs/split/floating/layout JSON; hand-built: top bar + status pill (~2 d), quick-input (~2 d), lens navigator (~2–3 d), context bar (~2 d), chips (~1 d).
