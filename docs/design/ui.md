# UI design (consensus of styles A/B/C after cross-critique, 2026-11-27)

Base: A's VS Code skeleton · navigation: C's lenses + context bar · surface: B's calm writing look.

```
┌──┬──────────────────┬─────────────────────────────────────────────┐
│▣ │ EXPLORER  ▾Folders│ meeting-tsn-sync.md   related-work-ebpf.md │  text-only tabs
│⌕ │ Folders Topics    │                                             │
│⎇ │ Types Inbox(3)    │        # TSN sync with Siemens              │
│  │ Recent            │        ‹meeting› ‹tsn› ‹time-sync›   chips  │
│  │ ▸ inbox        3  │                                             │
│  │ ▾ projects        │        Discussed gPTP drift over 802.1AS…   │
│  │   ▸ tsn           │        see [@kurose2021] ‹pill›             │
│  │   ▸ satellites    │        - [ ] send trace to Max              │
│  │ ▸ related-work    │                                             │
│  │ ▸ docs (shared ⎇) │          (centred 72ch column)              │
│⚙ │                   │                                             │
├──┴──────────────────┴─────────────────────────────────────────────┤
│ ⎇ main ↑1 · docs ↓2   inbox 3   412 words   ◌ lint 0      Ln 12   │  quiet status bar
└───────────────────────────────────────────────────────────────────┘
Hidden by default: right Context bar (Ctrl+Alt+B: type/topic chips, outline,
backlinks, citations, tasks) and bottom panel (Ctrl+J: terminal, problems).
```

## Layout
- Activity bar (40 px): Explorer, Search, Git; settings at bottom. Tasks/Citations live in the Context bar or palette.
- Explorer has lens switcher: Folders (default) / Topics / Types / Inbox / Recent (Alt+1..5). Topics/Types built from frontmatter values in use; "untagged" bucket.
- Lenses read the index: Topics and Types group notes by frontmatter value (with counts and an "untagged" bucket), Inbox lists `inbox/` newest first (badge = count), Recent the 50 latest by modification time. Notes appear lazily under each group.
- Inbox lens keyboard triage on the selected note: T set type, # add topic, M move to folder (also as buttons above the list). T and # write frontmatter, M renames with link fix-ups; all by CAS on the file hash, so a changed file is reported, not overwritten.
- Notes commands: "Notes: Capture…" (Ctrl+Alt+N), "New Daily Note" (`daily/YYYY-MM-DD.md`), "New from Template…" (asks for a path).
- Right Context bar and bottom panel hidden by default; every panel is a dockview panel, draggable or "View: Move panel to…"; floating groups; layout saved per vault; "Reset layout".
- Presets: **Write** (all chrome hidden, focus mode available) and **Research** (Explorer + Context + terminal).
- No hover-reveal drawers.

## Interactions
- One quick-input box: Ctrl+P quick-open (paths, titles, facets `type:meeting topic:tsn`, `#heading`: `name#intro` opens the note at that heading), Ctrl+Shift+P / `>` commands, Ctrl+Alt+N capture card (title, type dropdown, topic chips; Enter save to inbox, Ctrl+Enter save+open, Esc cancel). Same syntax in Search view. Ctrl+P lists notes by title and path from the index; a query with a facet or date token (`type:`, `topic:`, `folder:`, `created:>=`, `before:`, …) goes to the full-text search with line snippets. The capture card has title, a type dropdown (built-in types plus those in use) and topic chips with suggestions from the index.
- Frontmatter is its own block: hidden behind dim chips (`type`, `topics`, `created`, `+N` for other keys) while the caret is outside it, raw YAML when the caret enters it (click a chip). Chips are neutral; unsupported YAML shows a single "frontmatter" chip.
- Wiki-links `[[name#heading|alias]]` render as a pill (alias or target, brackets revealed with the selection); unresolved ones are marked; hover shows the target path (and "ambiguous"); Ctrl+click opens the note at the heading. `[[` opens an autocomplete of notes (space, hyphen and underscore match alike).
- Backlinks view (right Context bar): notes linking to the active note, path and line; click opens at that line. Shows "indexing…" until the first index build is done.
- Chips under the title (dim); clicking filters the Explorer lens; editable in Context bar.
- External change: thin in-editor banner (Show changes / Reload / Keep mine), keyboard-driven, autosave paused; agent-changed text gets a fading mark until seen. Git conflict banner: Next, Take mine/theirs, Mark resolved.
- Git: per-repo sections (backup vs shared) in Git view, dots in Explorer, repo badges, status-bar summary per repo.
- `@` citation popup → pill; hover card: Open PDF / Create literature note.
- Image: click → corner handle (snap 25/50/75/100 %, Alt free) + align buttons; writes `<img src width align>`.
- Focus mode Ctrl+K Z (a chord: Ctrl+K arms for 1.5 s; Escape or a timeout disarms; a second stroke that matches no chord is passed on to the editor): other paragraphs dimmed, the cursor paragraph normal; typewriter scrolling is a separate toggle, off by default.
- Outline: "View: Show Outline" opens the heading tree of the active note in the right Context bar; click or Enter jumps to the heading.
- Edit commands: "Edit: Reflow to Sentence per Line" (explicit, never on save; only whitespace and blockquote/list continuation prefixes change; code, math, tables, HTML, headings and list markers are untouched). "Format: Text Colour…" wraps the selection in `<span style="color:NAME">` (red, orange, yellow, green, blue, purple, gray); "Format: Highlight" wraps in `==…==`.
- Live preview: markup of the lines touched by the selection is shown raw, elsewhere hidden. `- [ ]` / `- [x]` render as a checkbox that toggles on click (one-character edit). Images (`![]()` or `<img src width align alt>`) render in place; `width` (px or %) and `align` (left/center/right) come from the `<img>` tag; remote images show a placeholder.
- Status bar items open their panels on click.

## Visual language
- Fonts: UI Inter 13 px; editor iA Writer Quattro (fallback IBM Plex Sans) 16–17 px, line-height 1.6; code/terminal JetBrains Mono 13 px.
- 4 px grid, rows 24–28 px, tabs 35 px; regions separated by background shade (Catppuccin crust/mantle/base), no borders.
- Icons: Lucide 16 px.
- One accent (focus, active tab, cursor); other colours only via roles `mark.external`, `diag.*`, `syn.*` (editor syntax and code highlighting), `text.*` (the seven text colours `text.red` … `text.gray`, used by colour spans), git dots; neutral chips (no per-topic hues). No colour literals in `ui/`.
- Motion ≤ 120 ms; mark fade 600 ms; none while typing; respects reduced-motion.

## Cost notes
dockview gives groups/tabs/split/floating/layout JSON; hand-built: activity bar + side bars + status bar (~3 d), quick-input (~2 d), lens navigator (~2–3 d), context bar (~2 d), chips (~1 d).
