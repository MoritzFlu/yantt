# UI style B: "Minimal, writer-first"

## 1. Mockups
Default (sidebars collapsed, one tab group):
```
┌ notes ─ inbox/2026-11-27-idea.md ●──────────────── ⎇ main ↑1 ─┐  28px title/tab strip
│ idea.md ●   meeting-11-26.md   lit/smith24.md                │  tabs: text only, active underlined
│                                                              │
│          # Queue sizing for TSN                              │
│          type: idea · topics: tsn, queueing                  │  frontmatter as dim chips
│                                                              │
│          Smith et al. show that @smith24 ┄┐                  │  citekey pill + hover card
│          bounds hold only for ...        │                  │
│          - [ ] check ATS model            │                  │  measure ≈ 72ch, centred
│                                                              │
│▏                                                             │  1px hover edge = reveal sidebar
├──────────────────────────────────────────────────────────────┤
│ inbox 3 · 412 words · ⎇ ↑1 · lint 2 · Ln 7                   │  22px status line, dim
└──────────────────────────────────────────────────────────────┘
```
Secondary: palette in "find by topic/type" mode (Ctrl+P, then `#`/`type:`):
```
          ┌──────────────────────────────────────────┐
          │ › type:lit #tsn  bound                   │
          ├──────────────────────────────────────────┤
          │ ▸ lit/smith24.md   Smith 2024  lit · tsn │
          │     L42: …delay **bound** under ATS…     │
          │   lit/lee23.md     Lee 2023    lit · tsn │
          │ Tab: filter chips · Enter open · ⌥Enter split │
          └──────────────────────────────────────────┘
```

## 2. Layout regions
- **Centre**: dockview editor groups (tabs + split). Only region visible by default.
- **Left drawer** (hidden): Explorer / Inbox / Search; overlays on hover-edge or Ctrl+B, pins on second press (then docks, 260px).
- **Right drawer** (hidden): Outline / Backlinks / Tasks / Citations, Ctrl+Alt+B.
- **Bottom** (hidden): Terminal, Git, Problems; Ctrl+` toggles.
- **Status line**: inbox count, words, git, lint, position. Click = open that panel.
- No activity bar. Panel switching via `Ctrl+Shift+E/F/O/G` (VS Code keys) and palette "Show X".
- Moving: drag panel tabs (dockview drop targets appear only during drag), or commands "Move panel to left/right/bottom/new window". Layout saved per vault; "Reset layout" command.

## 3. Key interactions
- **Quick-open** Ctrl+P fuzzy over path+title; Ctrl+Shift+P commands (`>` prefix, VS Code style).
- **Quick capture** Ctrl+Alt+N (also global shortcut via portal): a centred 3-line floating card; Enter saves to `inbox/` with timestamp, Esc discards; Ctrl+Enter opens in tab. Inbox drawer lists with "file to…" (fuzzy folder pick).
- **Topic/type**: palette prefixes `#topic`, `type:x`, `/regex/`; chips toggle with Tab. Full search panel (Ctrl+Shift+F) uses the same query syntax.
- **External change/conflict**: thin 28px banner inside the editor top, accent-coloured left rule: "Changed on disk by agent · Show changes · Reload · Keep mine". Changed ranges get a fading `mark.external` background until dwell/"mark seen". Git conflict: banner "Conflict markers (3) · Next · Take mine/theirs · Mark resolved".
- **Git**: status line `⎇ main ↑1 ↓0`; explorer dots per file; per-repo badge on repo roots; Git panel only when opened.
- **Zotero @**: typing `@` opens CM6 autocomplete (author year title); renders as pill in live preview; hover = card with "Open PDF / Lit note".
- **Image resize**: hover shows corner handle + width % chip; drag snaps 25/50/75/100%, rewrites the image as HTML `<img src=… width="50%">`; Alt+drag free.
- **Focus mode** F11/Ctrl+K Z: hides tabs+status, dims non-active paragraphs, optional typewriter scroll; Esc exits.

## 4. Visual language
- **Fonts**: editor iA Writer Quattro / fallback IBM Plex Sans, 17px/1.65 (mono option: JetBrains Mono 15px). UI Inter 13px; code + terminal JetBrains Mono 13px. Headings same family, weight not size heavy (H1 1.5em).
- **Spacing**: 4px grid; editor padding 48px top, measure max 72ch; panels 8px gutters, rows 24px (compact) / 28px.
- **Density**: low in editor, medium in panels; no borders between regions, only `panel.bg` vs `editor.bg` 2-3% luminance step.
- **Icons**: Lucide, 16px, 1.5 stroke, only in panel headers and context menus; tabs are text-only.
- **Colour roles**: `editor.bg/fg`, `ui.muted` for all chrome text, a single `accent` (Catppuccin mauve/blue) for cursor, active tab underline, focus ring; `mark.external` (peach, 20% alpha), `diag.*` underlines, `git.added/modified` dots only. No colour literals.
- **Motion**: 120ms ease-out drawer slide/fade, 600ms fade-out of external marks, none on typing; respects `prefers-reduced-motion`.

## 5. Dependencies & cost
- dockview: groups, drag/drop, floating groups (capture card could be plain overlay instead), `toJSON/fromJSON` layout; drawers = custom overlay wrapping a dockview `paneview` or edge groups with `setVisible`. **Cost: auto-hide overlay is not native** → ~1-2 weeks custom (hover-edge, pin state, focus return).
- CM6: decorations/widgets for live preview, autocomplete (`[[`, `@`), `StateField` marks, hover tooltips, `ViewPlugin` for focus dimming, `scrollPastEnd`/typewriter. Measure via `.cm-content { max-width }`.
- Palette: own component (~1 week) over the `ops` search index.
- Moderate overall; cheaper than B-heavy chrome variants, but drawer UX needs polish passes.

## 6. Fit for this user
Strengths
- Typora-like calm writing surface; nothing like Obsidian's chrome load.
- VS Code keybindings and palette preserve muscle memory; layout fully dockable when doing git/terminal/agent work.
- Topic/type search inline in the palette matches "keyboard-first".
- Quick capture is one shortcut, no context switch.

Weaknesses
- Discoverability: no activity bar means features (tasks, citations, git) are invisible until learned; mitigate with first-run hints and status-line affordances.
- Hover-reveal drawers can annoy on trackpads/Wayland edge cases; must be disableable ("pin all").
- Research sessions (backlinks + outline + PDF + terminal) push it toward a VS Code layout anyway; style B then just becomes "VS Code with thin chrome".
- Custom drawer logic is extra code and testing compared with stock dockview.
