# Design: lightweight Markdown notes editor YANTT — Yet Another (vibecoded) Note Taking Tool, 2026-11-27

Mode: design, size Standard. Agents: requirements analyst, context researcher,
2 planners (simplest-viable, evolvable) with cross-examination, verifier +
extensibility/usability review (see Verification log).
Inputs: `phase1-requirements.md`, `phase1-context.md` (same folder).

## Context and scope
One researcher (networking/systems; topics like TSN, satellites, eBPF) keeps
many Markdown notes. Typora renders nicely but has no structure, capture,
Zotero or terminal; Obsidian is too heavy and annoying to customise. Goal: a
small, elegant editor that does only what the user needs and is easy to
extend with Claude Code. Linux (Arch, Wayland + X11) first.

Non-goals (v1): sync/collaboration, mobile, rich table/math/diagram editing,
graph view, PDF export, plugin marketplace, Windows/macOS polish, built-in AI.

## Requirements
Functional (F1–F15, details in `phase1-requirements.md`):
F1 vault = plain `.md` in folders + `assets/`; index is a disposable cache ·
F2 Typora-like live rendering (headings, emphasis, lists, code, links,
`==highlight==`, colour), raw markup revealed at cursor · F3 `@` citekey
autocomplete from Zotero/Better BibTeX, search title/author, offline cache ·
F4 templates with variables · F5 quick note into `inbox/` (hotkey + CLI) ·
F6 explorer (create/rename/move/trash) · F7 search by full text + frontmatter
`type`/`topics` + folder · F8 integrated terminal sharing file/cursor/selection
with agents · F9 image paste → `assets/`, resize/align · F10 dockable panels,
layout persisted · F11 safe handling of external edits · F12 undo ·
F13 debounced atomic autosave, byte-exact except edits · F14 crash recovery ·
F15 commands + keybindings, extension seams.

Quality attributes, priority order:
1. **Data safety** – agent/git rewrites an open file → no loss, conflict shown
   < 1 s; power loss during save → old or new file, never torn.
2. **Format fidelity/portability** – save changes only edited bytes; notes
   render in GitHub/Typora/Obsidian.
3. **Responsiveness** – keystroke < 16 ms on 5k-line note; cold start < 500 ms (requirement; M0 measures, relaxing it needs user approval);
   search 10k notes < 100 ms.
4. **Modifiability** – new panel or inline syntax = one module + one
   registration line, ~1 day.
5. **Lightweight** – no Electron, single package; RAM measured, not gated (D2).

Constraints: Rust core; one maintainer working with Claude Code; Zotero 7/8 +
BBT on localhost:23119.

## Design overview
A Rust core owns everything that touches disk, processes or the network
(vault, saving, conflicts, index, Zotero, PTYs, assets, config). A thin web UI
in a Tauri v2 window draws and edits: CodeMirror 6 for live-preview Markdown,
xterm.js for terminals, dockview for panels. The core has no Tauri types and
talks to the UI through one versioned command/event protocol, so a native
GPUI front end could replace the UI later without touching the core.

```
┌──────────────── Tauri window (WebKitGTK) ───────────────────┐
│ ui/ (TypeScript, esbuild, no framework)                     │
│  shell: dockview layout · ViewRegistry · commands · keymap  │
│  views: editor(CM6+livePreview) explorer search outline     │
│         terminal(xterm.js) citations inbox                  │
└───────────── invoke(Cmd) ↓   ↑ emit(CoreEvent) ─────────────┘
┌──────────── app (Rust bin: protocol, AppState) ─────────────┐
│ vault   index   zotero   term   assets   config   agentctx  │
│        └──────────── core-types (ids, errors) ──────────┘   │
└─────────────────────────────────────────────────────────────┘
          disk (vault, XDG state)   Zotero:23119   PTYs
```

## Components
| Component | Responsibility | Owns state | Depends on |
|---|---|---|---|
| `core-types` | `VaultPath`, `DocId`, `Version`, error kinds, protocol enums | – | – |
| `vault` | read, atomic save, pasted images (`assets/`, read natively from clipboard via arboard/wl-clipboard-rs), swap journal, watcher, conflict state machine, rename + link fix-ups, trash, templates, capture | per-document disk state (`DiskState`) | core-types |
| `index` | frontmatter + headings + full text, facets (`type`, `topics`, folder, `created`), queries; **`Extractor` registry** (each feature registers `fn extract(&Note) -> Vec<Fact>`: tasks, links, citekeys) | in-memory index snapshot (`Arc`, swapped) | core-types |
| `zotero` | BBT JSON-RPC client, CSL-JSON auto-export fallback, disk cache, fuzzy match (nucleo) | citation cache | core-types |
| `term` | PTY sessions (portable-pty), reader threads, resize | sessions | core-types |
| `config` | TOML config, keymap, theme, hot reload | config snapshot | core-types |
| `agentctx` | answer `notes context` (current file/cursor/selection over the single-instance socket); later MCP | – | core-types |
| `app` | Tauri wiring, protocol, single-instance socket, `notes` CLI | `AppState` | all |
| `ui/` | rendering and editing only | live editor text (CM6) | protocol |

Rule for where code goes (extensibility boundary): **anything that touches
disk, processes, network or needs to be testable without a window → Rust.
Only presentation and in-editor behaviour → TypeScript.** A feature that needs
both adds one protocol command/event.

## Interfaces and data model
**Text ownership (resolved in cross-examination):** CodeMirror owns the live
text of an open document. Rust does *not* keep a replica. The UI sends
versioned **snapshots** to Rust on save/swap ticks; Rust owns the disk side.
This removes UTF-16↔UTF-8 offset sync bugs.

```rust
pub struct VaultPath(String);            // relative, normalised, no `..`
impl VaultPath { pub fn new(vault: &Vault, p: &Path) -> Result<Self, VaultError>; }

pub enum DiskState {                     // per open document
    Clean   { disk_hash: u64 },
    Dirty   { base_hash: u64 },          // UI has edits not yet saved
    Conflict{ base_hash: u64, disk: String }, // autosave suspended
}

impl Vault {
    pub fn open(&mut self, p: &VaultPath) -> Result<(DocId, String), VaultError>;
    pub fn save(&mut self, d: DocId, v: Version, text: &str) -> Result<SaveOutcome, VaultError>; // Saved | Conflict
    pub fn swap(&mut self, d: DocId, v: Version, text: &str) -> Result<(), VaultError>;
    pub fn resolve(&mut self, d: DocId, r: Resolution) -> Result<(), VaultError>; // KeepMine | TakeDisk
    pub fn capture(&mut self, template: Option<&str>, body: &str) -> Result<VaultPath, VaultError>;
}
pub fn search(idx: &Index, q: &Query) -> Vec<Hit>;          // `type:meeting topic:tsn words`
pub fn cite_search(z: &Zotero, q: &str, n: usize) -> Vec<CiteEntry>;
pub fn spawn(t: &mut Terms, cwd: &Path, env: &[(String, String)]) -> Result<TermId, TermError>;
```

Protocol: `enum Cmd` (invoke) and `enum CoreEvent` (emit) in `core-types`,
serde-tagged; TS types generated with ts-rs. UI ships with the core, so no
protocol version; versioning applies only to the CLI/socket, config and layout
files (`version` field, migrate or fall back to defaults).

Note format conventions (portable):
- frontmatter: `type: meeting|doc|related-work|idea|…`, `topics: [tsn, ebpf]`,
  `created:`; templates fill these, so search needs no hand-kept system.
- citations `[@citekey]` (Pandoc), highlight `==x==`, colour
  `<span style="color:#c00">x</span>`, images
  `<img src="assets/x.png" width="320" align="right">` (plain `![]()` until resized).

UI seams (named lists, one registration line each): `views`
(`View {mount, dispose, state()}`), `commands` (palette + keymap, palette
shows bindings), `syntaxes` (CM6 decorations), `completions` (`@` cite, `[[`
links, `topics:`), `hovers` (citekey card), `statusItems`. Views talk only via
commands and core events; no separate event bus until a consumer needs one.
Core seams: `Extractor` (index facts), vault command `patch_line(path, line,
expected, new)` for editing unopened notes (task toggles).

Customisation without recompiling (v1, M1): `~/.config/notes/config.toml`
with `[[commands]] name/key/run = "script {file} {selection}"` (output to
terminal, buffer or notify), `keymap.toml`, `user.css` loaded after the theme,
`templates/*.md`. Commands "Open config"/"Open keymap" write a commented default.
`notes doctor` checks Zotero, inotify limit, WebKit flags.

## Main flows
1. **Typing + autosave:** CM6 edits locally (live preview decorations, cursor
   reveal). 1 s idle or blur → `Cmd::Save{doc, version, text}` → Rust re-hashes
   disk; equals `base_hash` → atomic write (temp, fsync, rename, fsync dir) →
   `Saved`; else → `Conflict`.
2. **External edit (Claude Code/git):** watcher (notify-debouncer-full, 100 ms,
   file-ID cache via `add_root`; settle check: re-read until two equal hashes
   so half-written files are not loaded) → hash equals our last write → ignore.
   Delete+create with equal hash, or rename events → `Moved{from,to}` → tab,
   swap file and DiskState re-targeted (Claude Code reorganising the inbox). Clean → `FileChanged{text}` → UI
   applies minimal diff as one undoable transaction (cursor kept). Dirty →
   `Conflict` → keyboard-driven banner (diff shown by default): keep mine /
   take disk / merge in split. Optional (feature #12): clean reloads keep the
   previous text for per-hunk revert.
3. **Citation:** `@` in editor → `Cmd::CiteSearch` → cache + nucleo → popup
   (key, title, authors, year) → insert `[@key]`. Cache refreshes from BBT in
   background; Zotero closed → cache/CSL-JSON only, status shown.
4. **Quick note:** `notes capture [-t meeting] [text]` (CLI, bindable to a
   compositor hotkey) or in-app key → single-instance socket → `inbox/
   2026-11-27-1532-<slug>.md` from template; optional `--type/--topic`, and
   topics autocomplete from the index. If the app is not running, the CLI
   writes the file itself (no socket needed); stale socket is removed. Inbox view sorts them; "move to…"
   command with folder fuzzy-pick; "untyped notes" filter lists notes without
   `type`/`topics`; agents can sort via CLI. Search supports `after:`/`before:`
   on `created`.

## State, consistency, and failure handling
- Live text: CM6 (UI). Disk truth: files. Rust: `DiskState`, swap files,
  index snapshot, citation cache, PTYs.
- Save race (verifier V1): after the hash check, write temp, then rename;
  afterwards compare the watcher's next event / re-hash against the bytes
  read before rename; mismatch → restore the agent's version as `disk` in
  `Conflict` (kept in memory + `.notes-conflict` copy), never silently lost.
- CRLF (V2): set CM6 `EditorState.lineSeparator` to the file's detected EOL.
- Webview liveness (V5): UI heartbeat; missing for 5 s → Rust keeps last swap,
  shows reload offer. Swap continues during Conflict, is re-keyed on Moved;
  recovery shows a 3-way diff when both swap and disk changed.
- Swap: while dirty, every 2 s `Cmd::Swap` → `$XDG_STATE_HOME/notes/swap/<hash>.md`.
  Startup offers recovery. A panic hook flushes nothing UI-side, so swap
  cadence bounds loss to ~2 s (webview crash) and 0 for Rust crashes after save.
- Zotero slow/closed: timeouts (1 s), cache used, never blocks typing.
- Invalid frontmatter: note indexed with `type: None` + warning, never dropped.
- Layout file corrupt/unknown view: default layout, warning.
- Errors: `thiserror` enum per crate, mapped to serialisable `UiError{kind,msg}`
  → toast. No `unwrap` on user-data paths; `panic = "unwind"`.
- Concurrency (V7): save/fsync in async Tauri commands, lock per document,
  never the whole `AppState` across fsync. No own async runtime. Threads: watcher, indexer (rayon at
  start), Zotero worker, one reader per PTY; crossbeam channels; `AppState`
  fields behind short `Mutex`/`RwLock`, never held across I/O except one save.

## Quality attributes
| QA | How | Verified by |
|---|---|---|
| Data safety | DiskState machine, hash check before write, atomic write, swap | property tests on vault state machine with a fake FS; kill-during-save test |
| Fidelity | no AST re-serialisation; EOL/BOM preserved | round-trip test over a corpus of real notes (byte-equal) |
| Responsiveness | CM6 incremental Lezer parse; in-memory index | bench: 10k synthetic notes search; startup timer in CI |
| Modifiability | registries + one-line registration; core/UI rule | review checklist; "add a syntax" exercise in M2 |
| Lightweight | Tauri, no framework, lazy views | RSS measured in M0 and each milestone (exit rule D2) |

## Security and operations
Local only. Trust boundaries: files written by agents (treated as data;
Markdown HTML rendered sanitised, no script), Zotero localhost API, PTY runs
user's shell with user rights. Tauri capabilities restricted to the app's own
commands; no remote content loaded; CSP strict. Config/state in XDG dirs; the
vault contains only notes, `assets/`, `templates/` and optional `.notes.toml`.
Logs via `tracing` to `$XDG_STATE_HOME/notes/log`.

## Alternatives considered
- **GPUI + gpui-component (native).** Better RAM, one language, dock with
  layout persistence exists (0.5.1). Lost: live-Markdown editor (layout, IME,
  selection, wrapping, hit-testing through hidden ranges) and terminal element
  would be built from scratch — months before F2; gpui still churns. Kept as
  exit (D2) because the Rust core is UI-agnostic.
- **egui (+egui_dock, egui_term).** Custom rich text edit, weak Wayland IME,
  egui_term early. **iced / Slint.** No mature docking or rich text.
- **Rust replica of buffer (simplest planner's first draft).** Rejected for
  snapshot model (offset-sync bugs).
- **Obsidian / Zettlr / MarkText.** See conversation: too heavy or missing
  capture/terminal/Zotero autocomplete.

## Decisions
- **D1 Stack: Tauri v2 + CodeMirror 6 + xterm.js + dockview, Rust core.**
  Consequence: two languages, mitigated by the core/UI rule and thin TS.
- **D2 Memory (user decision 2026-11-27):** no RAM limit; Tauri is kept
  regardless. M0 still measures RSS, startup and keystroke latency for
  information. GPUI exit only if WebKitGTK glitches prove unfixable.
- **D3 Text ownership:** CM6 owns live text, Rust owns disk via snapshots.
- **D4 Portable syntax:** HTML `<img width align>` and `<span style>` over
  Pandoc attributes (render on GitHub/Typora/Obsidian).
- **D5 Agent context:** one channel: `notes` CLI (`context`, `search`, `new`,
  `append`, `move`) over the single-instance socket (tauri-plugin-single-instance
  for focusing); PTYs get `NOTES_VAULT`. Vault `CLAUDE.md` documents the
  frontmatter schema. MCP server later, only if needed.
- **D6 Extensions:** v1 = compiled-in modules behind registries **and** user
  commands in config running external scripts + `user.css` (M1);
  scripting (user JS modules loaded into the same registries) only on demand.
- **D7 Wiki-links (user decision):** later, via the `Extractor` + `completions` seams.
- **Open O2:** feature ideas the user selects (feature-ideas.md).


## Risks and open questions
1. WebKitGTK RAM and GPU glitches on Wayland (D2); Tauri's Linux memory
   claims are disputed (tauri#5889); prefer `__NV_DISABLE_EXPLICIT_SYNC=1` on
   NVIDIA over disabling DMABUF.
1a. Image paste via `clipboardData` broken in WebKitGTK (bugs 218519, 325114)
   → native clipboard read in Rust, spiked in M0.
1b. inotify watch limit on large vaults → `notes doctor` + polling fallback.
2. BBT `item.search` return shape undocumented → tolerant parsing, inspect live
   response in M5; CSL-JSON auto-export fallback.
3. CM6 live preview edge cases (nested emphasis, lists) — Obsidian/many
   open-source CM6 live-preview plugins prove the approach.
4. Global hotkey on Wayland needs compositor binding → CLI is the hook.
5. Two languages for one maintainer → strict boundary rule, generated types.

## Implementation outline
- **M0 (S):** workspace, Tauri shell, dockview, CM6 plain editor, explorer,
  open/atomic save; spikes: native clipboard image, RSS, startup, keystroke
  latency (D2 gate); first-run: pick vault, write default templates + vault
  `CLAUDE.md`, default layout.
- **M1 (M):** watcher + DiskState conflicts + Moved + settle check + swap
  recovery, layout persistence (+ named layouts, focus/move-panel commands),
  command palette + TOML keymap, user commands + `user.css`.
- **M2 (M):** live preview (headings, emphasis, lists, code, links,
  highlight, colour), outline panel.
- **M3 (M):** index + search panel (frontmatter facets), templates, inbox +
  `notes capture` CLI + single-instance socket.
- **M4 (M):** terminal (portable-pty + xterm.js), context.json, `notes` CLI
  for agents.
- **M5 (M):** Zotero `@` autocomplete + cache + hover card.
- **M6 (M):** image paste/resize (drag handle on the right edge writes
  `width`; align via context menu/command; Shift keeps aspect), rename with
  link fix-ups, polish.

## Verification log
Verifier (`verifier.md`): V1 save race, V2 CRLF, V3 image paste, V4 relaxed
targets, V5 webview crash/swap, V6 half-written files, V7 lock across fsync,
V8 single-instance/CLI, V9 inotify, V10 protocol version, V11 GPU flag — all
accepted and folded in above. RAM figures for Tauri on Linux not found online;
M0 measures.

Extensibility/usability (`review-ext-usability.md`): E1 Extractor seam, E2 UI
seams (completions/hovers/status), E3 no-recompile customisation in v1, E4
capture topic/type + date search, E5 Moved handling + keyboard conflict
banner, E6–E11 (protocol versioning, settings discoverability, first run,
image resize spec, panel keyboard commands, cuts: one agent channel, `assets`
folded into `vault`, no event bus) — all accepted and folded in.
Rejected: none.
