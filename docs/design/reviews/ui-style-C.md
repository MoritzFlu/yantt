# UI style C — "Notes workbench" hybrid

## 1. Mockups
Default layout:
```
┌ notes — vault ▸ projects/tsn ─────────────────────────────── ⌘K ─┐
│▣│ NAVIGATOR  [Fold|Topic|Type|Inbox•3|Recent] │ tas.md × │ inbox… │ CONTEXT        │
│⌕│ ▾ tsn (42)                       │ # TAS gate scheduling          │ type: meeting  │
│⎇│   ▸ meeting (9)                  │ ┌meeting┐┌tsn┐┌ebpf┐ +         │ topics: tsn ebpf│
│☰│   ▸ related-work (14)            │ Gate control list is ==cyclic==│ ── OUTLINE ──  │
│✓│ ▾ satellites (18)                │ ## Open questions              │  Open questions│
│ │ ▾ ebpf (11)                      │ - [ ] check @nasrallah2019     │  Results       │
│ │ ── untagged (5) ──               │                                │ ── BACKLINKS 3 │
│ │                                  ├─ TERMINAL  PROBLEMS ──────────┤  tsn-index.md  │
│ │                                  │ $ claude                       │ ── CITATIONS 1 │
├─┴──────────────────────────────────┴────────────────────────────────┴────────────────┤
│ ⎇ main ↑1 ●2 │ projects/tsn/tas.md │ saved │ Zotero ✓ │ Ln 7 │ 412 w │ ◐ Mocha  │
└──────────────────────────────────────────────────────────────────────────────────────┘
```
Secondary — quick capture (`Ctrl+Alt+N`, also global via `notes capture`):
```
        ┌ Capture to inbox ────────────────────────────┐
        │ idea: eBPF qdisc for TAS offload check_       │
        │ type ▾ [idea]  topics: [ebpf ×][tsn ×] +      │
        │ Enter save · Ctrl+Enter save+open · Esc       │
        └───────────────────────────────────────────────┘
```

## 2. Regions
- **Activity bar** (40 px, left): Navigator, Search, Git, Tasks, Citations. Click toggles sidebar view.
- **Left sidebar = Navigator** with lens tabs (`Alt+1..5`): Folders (file tree + git dots), Topics (`topics` facet → nested type), Types (inverse), Inbox (unfiled, oldest first, triage actions), Recent. Counts are derived from the index; an "untagged" bucket is the only nag.
- **Centre**: dockview editor groups, tabs, splits (`Ctrl+\`).
- **Right sidebar = Context** for the active note: facet chips (editable), outline, backlinks, citations, tasks-in-note. Collapsible sections.
- **Bottom panel**: terminal, search results (full list), problems/conflicts. Hidden by default except terminal tab strip collapsed (`Ctrl+\``).
- **Status bar**: git branch/ahead/dirty, path, save state, Zotero reachability, cursor, words, theme.
- **Moving**: every panel is a dockview panel — drag its header to any edge/group or pop into a floating group; commands `View: Move panel to Left/Right/Bottom/Editor`. Layout persisted per vault; `View: Reset layout`.
- **Hidden by default**: right sidebar on narrow windows (<1200 px), git panel, tasks, minimap (none).

## 3. Key interactions
- **Quick open** `Ctrl+P`: fuzzy over titles/paths; type `#tsn` or `:meeting` to filter facets inline. `Ctrl+Shift+P` commands, `Ctrl+Shift+O` heading jump.
- **Capture**: modal above; saves into `inbox/` with frontmatter. Inbox lens shows badge; `T` sets type, `#` adds topic, `M` moves to folder, all without mouse.
- **Find by topic/type**: click a chip anywhere (editor header, context, navigator) → Navigator switches to that lens filtered; `Ctrl+Shift+F` search with facet chips row (`type:` `topic:` `in:`) combining with full text. Topics suggested from existing values only (no taxonomy to maintain).
- **External change / conflict**: thin banner on top of the editor (warning colour): "Changed on disk by git — [Reload] [Diff] [Keep mine]". Clean buffers reload silently with a 1 s toast. Conflict also listed in Problems.
- **Git**: status dots in Folders lens per nested repo; status-bar click opens Git panel (per-repo sections, stage/commit/pull/push).
- **Zotero `@`**: inline completion popup (title, authors, year); rendered as pill; hover shows full reference; Citations section lists all.
- **Image resize**: click image → selection outline with corner handle + small toolbar (25/50/100 %, align); writes `width=` attribute.
- **Focus mode** `Ctrl+K Z`: hides all chrome except editor, centres 72ch column, optional typewriter scrolling; `Esc` exits.

## 4. Visual language
- **Fonts**: UI = Inter (system fallback) 13 px; editor = iA Writer Quattro / IBM Plex Sans 16 px, line-height 1.6, measure max 80ch; code/terminal = JetBrains Mono 13 px.
- **Spacing**: 4 px grid; rows 24 px (compact) / 28 px (comfortable) toggle; 1 px separators, no shadows except overlays.
- **Icons**: Lucide (outline, 16 px, 1.5 stroke), monochrome `--fg-muted`.
- **Colour roles** (map to Catppuccin): `--bg-base` editor, `--bg-mantle` sidebars, `--bg-crust` activity/status, `--accent` (mauve/blue) focus ring & active tab underline only, `--warn` banners, `--err` conflicts, `--ok` git clean. Chips: type = neutral surface with tinted left dot; topic colour deterministically hashed to 1 of 8 Catppuccin accents at low alpha — colour is a hint, label always present.
- **Motion**: ≤120 ms ease-out for panel collapse and popups; none for typing or tab switch; respects `prefers-reduced-motion`.

## 5. Dependencies and cost
- **dockview**: groups, drag/drop docking, floating groups, `toJSON/fromJSON` persistence, custom tab/header renderers. Sidebars as dockview "paneview" (collapsible sections) — the Context sidebar is one paneview.
- **CM6**: decorations/widgets for live preview, chips in a header widget (not in text), `@codemirror/autocomplete` for `@` and `#`, `ViewPlugin` for image handles, StateField for conflict banner (or DOM above editor, cheaper).
- **Cost**: VS Code skeleton ≈ M1 baseline. Extra over plain tree: lens navigator (~2–3 days, one virtualised tree fed by index queries), context sidebar (~2 days, mostly existing views), chip editor (~1 day). Activity bar + paneview add mild complexity vs. pure dockview. Index must expose facet counts cheaply (already planned).

## 6. For this user
Strengths: familiar VS Code muscle memory; topic/type discovery is ambient (lenses, chips) without curating folders; inbox triage is first-class and keyboard-driven; context sidebar puts backlinks/citations next to research writing; everything movable.
Weaknesses: three sidebars + bottom panel can feel busy — conflicts with "light-weight feel" unless defaults stay collapsed; more UI surface to build and test than style A/B; lenses duplicate some search capability; chips rely on consistent frontmatter (mitigated by suggestions and the "untagged" bucket); right sidebar wastes width on a laptop screen.
