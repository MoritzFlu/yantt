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
│ vault  index  ops  vcs  zotero  term  config  lint  runner  │
│        └──────────── core-types (ids, errors) ──────────┘   │
└─────────────────────────────────────────────────────────────┘
          disk (vault, XDG state)   Zotero:23119   PTYs
```

## Components
| Component | Responsibility | Owns state | Depends on |
|---|---|---|---|
| `core-types` | `VaultPath`, `DocId`, `ContentHash`, `Secret`, error kinds, protocol enums (`Cmd`, `Reply`, `CoreEvent`, `UiError`; source of `ui/src/gen`) | – | – |
| `vault` | read, exchange-based atomic save (CAS) with settle check, conflict state machine, pasted images (`vault::assets`; the clipboard is read natively in `app::clipboard`), first-run defaults, the `Fs` trait; capture, templates and rename + link fix-ups live in `ops`, the trash in `app::fs_cmds` | per-document disk state (`DiskState`) | core-types |
| `index` | frontmatter + headings + full text, facets (`type`, `topics`, folder, `created`), queries; **`Extractor` registry** (each feature registers `fn extract(&Note) -> Vec<Fact>`: tasks, links, wiki-links, citekeys) | in-memory index snapshot (`Arc`, swapped) | core-types |
| `ops` | agent operations as pure `Request` → `Response` over a vault and an index (search, outline, get, replace, append-section, set-meta, move, backlinks, capture, template, todo, git direct mode, strip metadata); the metadata policy (`policy`: level of a path from `.notes.toml`); the socket wire types (`wire`) | – | core-types, vault, index, config, vcs |
| `cli` | binary `yantt`: socket first, direct mode otherwise; TSV or `--json` output; exit codes | – | core-types, vault, index, ops |
| `vcs` | the `git` CLI runner (argv only, isolated environment, timeouts), porcelain v2 status parser, repository map from `.notes.toml`, managed `info/exclude` block, repository operations (commit, fetch, push, pull, merge with conflict state, abort), credentials (`cred`: keyring if a lookup through it works, else a 0600 store file), Overleaf clone and export, repository add (`repo_add`, `staging`), folder selection (`sparse`), `.notes.toml` edits (`notes_file`) | – (git holds the state) | – |
| `zotero` | BBT JSON-RPC client, CSL-JSON auto-export fallback, disk cache, fuzzy match (nucleo) | citation cache | core-types |
| `term` | PTY sessions (portable-pty), reader threads, resize | sessions | core-types |
| `config` | parse and merge `config.toml` (editor settings, `[[commands]]`), `keymap.toml`, user themes, `user.css`, `.notes.toml` (`[[repo]]` with `metadata`, `[todo]`); the settings schema and format-preserving writes; commented defaults; a bad file keeps its last good content plus a warning (no I/O threads, no watching) | – (the app holds the snapshot) | core-types, theme |
| `theme` | builtin and user themes → CSS variables and xterm colours | – | – |
| `lint` | lint of a saved note: regex rules, Vale, LanguageTool | – | core-types, config, zotero |
| `runner` | background jobs without a shell, own process group, lanes `Lint`/`General`, cancel, timeouts | queued and running jobs | core-types |
| `app` | Tauri wiring, protocol, index host, agent socket server (own listener, D22) | `AppState` | all |
| `ui/` | rendering and editing only | live editor text (CM6) | protocol |

`app` modules: `dispatch` (Cmd → Reply, runs under the state lock), `post_lock` (what a command leaves for after the lock: watcher restart, displaced jobs, journal/seen I/O, layouts), `journal` (journal and seen files), `watch` (vault watcher → `DocChanged`/`DocMissing`/`DocMoved`), `displaced` (displaced siblings and conflict copies), `config_watch` (config dir watcher → `ConfigChanged`), `usercmd` (user commands), `layouts` (named window layouts per vault), `assets` (runtime scope of the asset protocol, below), and from M3 `indexer` (`IndexHost`: background build at vault open, applies the watcher's batches, emits `IndexChanged`), `socket` (agent server, below), `context` (UI round trip for `yantt context`), `index_cmds` (UI commands backed by the index: search, note list, facets, backlinks, capture, templates, completion), and from M4 `git/` (the git host, below), `origin` (provenance of changes, below) and `reveal` ("Show in File Manager": the path is checked on the calling thread, the launcher runs on a thread of its own and reports failure as a toast; a path that is not UTF-8 is an error). Later additions: `fs_cmds` (new folder, folder rename, trash), `todo_cmds` (Tasks), `drop_cmds` (dropped files), `cite_cmds` (Zotero), `claude` (Send Selection), `terminal` (PTY registry), `runner_cmds` (jobs), `lint_host`, `settings_cmds` (Settings view), `changelog` (`yantt log`), `flush_gate` (flush handshake with the UI), `session` (flush on SIGTERM/SIGHUP), `tray`, `devhook` (debug builds only, GUI harness), `plot/`, `export_bib/`, `export_pandoc/`; in `git/` also `created` (creation dates from git), `repo_cmds` (repository dialog) and `repo_move` (folder move).

Rule for where code goes (extensibility boundary): **anything that touches
disk, processes, network or needs to be testable without a window → Rust.
Only presentation and in-editor behaviour → TypeScript.** A feature that needs
both adds one protocol command/event.

## Interfaces and data model
**Text ownership (resolved in cross-examination):** CodeMirror owns the live
text of an open document. Rust does *not* keep a replica. The UI sends
versioned **snapshots** to Rust on save/journal ticks; Rust owns the disk side.
This removes UTF-16↔UTF-8 offset sync bugs.

```rust
pub struct VaultPath(String);            // relative, normalised, no `..`
impl VaultPath { pub fn new(vault: &Vault, p: &Path) -> Result<Self, VaultError>; }

pub enum DiskState {                     // per open document (crates/vault/src/doc.rs)
    Present { disk: ContentHash },       // last bytes written or observed
    Missing { last: ContentHash },       // the watcher saw the file go
    Markers { base_hash: ContentHash },  // git conflict markers, saves allowed
}
// Dirty/conflict are UI states: the UI keeps the base hash of its text; a save
// against a different disk hash is undone and returns Conflict.

pub struct SaveRequest<'a> { version: u64, base: ContentHash, text: &'a str, force: bool, .. }
impl Vault {
    pub fn open(&mut self, p: &VaultPath) -> Result<Opened, VaultError>;
    pub fn save(&mut self, d: DocId, r: SaveRequest<'_>) -> Result<SaveOutcome, VaultError>; // Saved | Conflict | Missing
    pub fn write_path(..) -> ..;         // CAS write of a closed path (ops, exports)
}
// Capture, templates, set-meta, move: `ops::handle(&OpsCtx, Request)` (M3).
pub fn search(idx: &Index, q: &Query) -> Vec<Hit>;          // `type:meeting topic:tsn words`
pub fn cite_search(z: &Zotero, q: &str, n: usize) -> Vec<CiteEntry>;
pub fn spawn(t: &mut Terms, cwd: &Path, env: &[(String, String)]) -> Result<TermId, TermError>;
```

Protocol: `enum Cmd` (invoke) and `enum CoreEvent` (emit) in `core-types`,
serde-tagged; TS types generated with ts-rs. UI ships with the core, so no
protocol version; versioning applies only to the CLI/socket, config and layout
files (`version` field, migrate or fall back to defaults).

M1 protocol (besides open/save/close/list/theme/metrics/paste/vault):
- `Cmd::Journal`, `Cmd::DiscardRecovery`: crash-recovery journal (above).
- `Cmd::GetConfig` → `Reply::Config`; `CoreEvent::ConfigChanged{config}` after
  `config.toml`, `keymap.toml`, `user.css` or `themes/` change (plus one toast
  with the parse warnings); `Cmd::ListThemes`; `Cmd::OpenConfigFile` writes the
  commented default if missing and returns its path.
- `Cmd::RunUserCommand{name, file, selection}` → `Reply::Ok` at once;
  `CoreEvent::CommandFinished{name, status, output, output_mode}` later.
- `Cmd::GetLayouts`, `SaveLayout`, `LoadLayout`, `DeleteLayout`: window layouts
  per vault in `$STATE/yantt/layouts.json` (1 MiB cap per layout, serialised by
  one mutex, answered after the state lock is released).
- Events for open documents: `DocChanged{id, hash, text}` (`text` is `None` if not
  UTF-8), `DocMissing{id}`, `DocMoved{id, path}`.

User commands (`[[commands]]` in `config.toml`) never use a shell. The `run` line
is split into argv (shell-words syntax); `{file}`, `{selection}`, `{vault}` are
substituted inside each argument in one pass (substituted text is not re-split
or re-scanned; the program, argv[0], is never substituted). The process starts
via `std::process::Command` in the vault directory, no stdin, output piped (1 MiB
per stream), in its own process group; on timeout (`timeout_s`, default 30) the
whole group is killed. A selection starting with `-` is refused unless an
earlier argument is exactly `--` (it would be read as an option).

Note format conventions (portable):
- frontmatter: `type: meeting|doc|related-work|idea|…`, `topics: [tsn, ebpf]`,
  `created:`; templates fill these, so search needs no hand-kept system.
- citations `[@citekey]` (Pandoc), highlight `==x==`, colour
  `<span style="color:#c00">x</span>`, images
  `<img src="assets/x.png" width="320" align="right">` (plain `![]()` until resized).

UI seams (named lists, one registration line each): `views`
(`View {mount, dispose, state()}`), `commands` (palette + keymap, palette
shows bindings), `syntaxes` (inline decorations per syntax-tree node name),
`blocks` (`{id, node, build}`: block widgets replacing a node's lines),
`hovers` (tooltip per node name; link URL now, citekey card in M5),
`statusItems`; `completions` (`@` cite, `[[` links, `topics:`) is added in M3,
when it has a consumer. A preview feature module exports a `PreviewFeature
{syntaxes?, hovers?, blocks?, extensions?}`; `editor/preview/index.ts` holds
the list and registers it once per page load (module-level guard, duplicate ids
throw). Parser extensions (`==mark==`, `$` math) live in `preview/parser/`,
decorators in `preview/syntax/`. Views talk only via commands and core events;
no separate event bus until a consumer needs one.
Core seams: `Extractor` (index facts), vault command `patch_line(path, line,
expected, new)` for editing unopened notes (task toggles).

Customisation without recompiling (v1, M1): `~/.config/yantt/config.toml`
with `[[commands]] name/key/run = "script {file} {selection}"` (output to
terminal, buffer or notify), `keymap.toml`, `user.css` loaded after the theme,
`templates/*.md`. Commands "Open config"/"Open keymap" write a commented default.
`yantt doctor` checks Zotero, inotify limit, WebKit flags.

## Live preview (M2)
Rendering never changes the document text (decorations only; save stays
byte-exact; a task checkbox toggle is an ordinary one-character user edit).
Markdown is parsed by `@codemirror/lang-markdown` (GFM) plus two lezer
extensions (`==mark==`, `$…$`/`$$…$$` with the Pandoc rule); fenced code
languages load lazily (esbuild splitting).

Two CM6 mechanisms, because CM6 forbids block-level decorations from a plugin:
- **ViewPlugin (`engine.ts`)** walks the syntax tree over `view.visibleRanges`
  and applies the `syntaxes` registry per node name: marks, replace-with-widget
  (bullets, checkboxes, inline math and images) and hidden markup. A node that
  spans several visible ranges (folded region) is decorated once. While the IME
  composes, decorations are only mapped; the rebuild runs after `compositionend`
  (skipped if the view was destroyed meanwhile).
- **StateField (`block.ts`)** covers the whole document (not the viewport) and
  builds block widgets (display math, standalone images, `<img>` blocks) from
  the `blocks` registry; updated incrementally around edits, parse progress and
  selection moves, with `estimatedHeight` to limit scroll jumps.

**Reveal rule (D9):** markup of a node is shown raw when any selection range
touches one of the node's lines; otherwise it is hidden or replaced. Hidden
markup (replace decorations without widget) is exposed as `atomicRanges`, so
the cursor skips it; widgets handle their own clicks or let the editor place the
caret at the source.

**Asset protocol scope:** note images load through Tauri's asset protocol,
enabled with an empty static scope. Each notes folder opened in the session is
allowed at runtime (`assets::switch_root`); nothing is ever forbidden, because
Tauri cannot un-allow and a forbidden path stays forbidden (D14'): folders
opened earlier stay allowed until restart. Tauri resolves symlinks before
matching, so a link inside the vault pointing outside is denied (test in
`assets.rs`); the UI needs no canonical-path check. Remote (http) images are
never loaded (CSP); a placeholder is shown.

Other M2 pieces: outline view (headings from the syntax tree), focus mode and
typewriter scrolling (compartments), sentence-per-line reflow (pure function,
explicit command, whitespace and blockquote/list continuation prefixes only,
D15). Status: M2 implemented on branch `m2-live-preview`; the 16 ms keystroke
gate (invariant 10) could not be judged in the headless harness and must be
measured on the real desktop.

## Index, ops and agent socket (M3)
**Index model.** `.md` files stay the source of truth; the index is a disposable
cache (invariant 12), not persisted (D17). `Index::build` scans the vault with rayon
into an immutable snapshot (`Arc`, swapped via arc-swap); readers never block. Each
entry (`NoteMeta`: path, title, type, topics, created, mtime, hash, headings, links,
wiki-links, tasks, citekeys, frontmatter error) records the hash it was built from,
so an update with an unchanged hash is skipped; a generation counter stops an old
scan from overwriting newer updates. Words are lowercase NFC postings, facets are
postings per `type`/`topic`/folder, text is kept in memory (lowercased copy, D24).
Query syntax: words, `"phrase"`, `type:` `topic:` `folder:` `has:tasks` `links:`,
`created:>=DATE`/`before:`/`after:`, `re:/regex/`, `-clause`; regex is Rust `regex`,
case-insensitive (D21), capped at 2 s with a `partial` flag and excluded from the
100 ms gate. Frontmatter must start at byte 0 (BOM/CRLF ok), is parsed with a YAML
1.2 core-schema crate under size and depth budgets; invalid → `type` none, warning,
note kept; `topics` is a scalar or a list.
**Incremental derive.** An event updates the changed note's postings, facets and
link resolution only (edit ~2 ms, rewrite ~6 ms); adding, removing or renaming a
note re-derives everything (~90 ms, D25). Cold build of 10k notes ~0.7 s in the
background with "indexing…" in the UI (D17'). Invariant: an index built by
incremental updates equals a full rebuild (proptest over random event orders, incl.
directory renames, rescans, unchanged-content events).
**Link resolution (D19, D27).** A wiki-link target `[[name#heading|alias]]` matches
a note by filename stem or `title:` frontmatter, case-insensitive, with space,
hyphen and underscore equal (`[[Ebpf Notes]]` → `ebpf-notes.md`); ambiguity picks
the shortest path and is flagged. Resolution and backlinks are computed per
snapshot, not stored per entry; Markdown links resolve by relative path.

**Ops write path.** Every write is a compare-and-swap on the hash of the whole file
(`Vault::write_path(path, expect, text)`, the exchange save of M1 on a path, with
symlink resolution, not tied to an open document). A stale hash is refused with the
current hash and nothing is written (invariant 13). Because the editor's document
is not involved, the watcher sees the write as external: clean → `DocChanged` and
marks, dirty → conflict banner (invariant 14, D16). The watcher drops
`RENAME_EXCHANGE`, so (D26) `app` calls its watcher handler with `Changed(path)` for
every path an in-app op wrote and applies the resulting index events before the
reply; the displaced-removal hint stays as fallback. External exchange writers are
caught by `Cmd::CheckOpenDocs`, which the UI sends on window focus (hash check of
open documents). `set-meta` edits only the affected YAML lines. `move` renames and
rewrites links in closed and open notes via CAS (D20): per-file failures are
reported (`skipped`), no rollback, the index is updated before the reply; check and
rename are not atomic. Capture writes `inbox/YYYY-MM-DD-<slug>.md` from a template
with `{{date}} {{time}} {{title}} {{weekday}}` (D23, local time).

**Socket protocol** (`ops::wire`, `app::socket`, `cli::transport`). Path
`$XDG_RUNTIME_DIR/yantt/<hash of canonical vault root>.sock`, directory 0700 and
owned by us (else refused), socket 0600, `SO_PEERCRED` uid must equal ours
(invariant 16); `XDG_RUNTIME_DIR` unset → no socket, no lock. Newline-delimited JSON:
the client sends `Hello{proto_min, proto_max, app_version}`, the server answers with
its own; no overlap → client stops (exit 4). Then each line is a request envelope
`{v, id, ...Request}` answered by one reply envelope with the same `id`; `{"op":
"context"}` asks the UI. The server holds an exclusive `flock` on `<hash>.lock` while
it runs and unlinks a stale socket under it; the index build starts after the lock.
Mode choice in the CLI: connect; ENOENT/ECONNREFUSED → try the lock, and if the app
holds it exit 4 (never direct while the app runs), else run directly holding the lock
for the whole run; connected but hello/version fails → exit 4. Limits: request line
4 MiB, hello 4 KiB, 32 connections, hello within 5 s, 60 s idle, write timeout 5 s,
first index build waited for up to 60 s, `context` times out after 2 s (error if no
window). Connection threads are detached; stopping sets a flag.
CLI output: TSV (search `path line title type topics snippet`, limit 20 then
`+N more`), `--json` raw response. Exit codes: 0 ok, 1 no match, 2 usage, 3 stale
(`stale: current=<hash>`), 4 socket/version/app lock, 5 io, 6 not found/invalid. See
`docs/agents.md`.

M3 protocol additions: `Cmd::Search`, `ListNotes`, `Facets`, `Backlinks`, `Capture`,
`SetMeta`, `Move`, `CreateNote`, `RenderTemplate`, `Complete{kind: wiki-link|…}`,
`ContextReply`, `CheckOpenDocs`; replies `SearchResults`, `Notes`, `Facets`,
`Backlinks`, `Template`, `Written`, `Moved`, `Created`, `Candidates`; events
`IndexChanged` (debounced 200 ms) and `ContextRequest{id}`. While the first build
runs, read commands answer empty with `indexing: true`; capture and templates fail
with `Busy`.
Status: M3 implemented on branch `m3-index-ops`; M4 (git, Overleaf, provenance) on `fb1-feedback`. Open: add/remove/rename updates
~90 ms (D25), cold build 0.7 s (D17').

## Terminal and Send to Claude (M5)
**Invariants.** 20: YANTT never builds shell command lines and never synthesises
Enter or other control input into a user's shell; the terminal is an interactive
shell the user drives, and pastes are sanitised (ESC, C0 except tab and newline,
C1, the paste-end marker). 21: a paste to Claude only goes to a terminal whose
foreground process is `claude`. A user command with `output = "terminal"` shows its
captured output in a read-only xterm tab without a PTY; it still runs without a
shell (see `usercmd.rs`).

**`term` crate.** `Pty` trait (write, resize, ack, `foreground_process_name`,
close) over `portable-pty` 0.9. A program runs as the PTY's own argv (no shell),
or the login shell (`$SHELL`, else `/bin/sh`, `-l`) in the vault with
`NOTES_VAULT`, `TERM=xterm-256color`, `COLORTERM=truecolor`. A reader thread feeds
a bounded queue (8 chunks); the emitter coalesces up to 8 ms or 64 KiB. Output is
acknowledged by the UI (xterm write callback); above 1 MiB unacknowledged the
emitter pauses, the queue fills and the child blocks in the kernel. Close: SIGHUP
(+SIGCONT) to the process group, SIGKILL after 2 s, reap; also for every terminal
on `RunEvent::Exit`. The foreground process is `tcgetpgrp` of the master and
`/proc/<pid>/comm`.

**App and UI.** `terminal.rs` keeps the registry. Output goes on a Tauri `Channel`
(raw bytes, ordered) given to `term_open`, which is a command of its own because
`Cmd` cannot carry a channel; `term_write`, `term_resize`, `term_ack`,
`term_close` and `term_foreground` are synchronous commands (invocation order is
keystroke order); the end of a process is `CoreEvent::TermExited`. The UI uses
xterm.js 6 (DOM renderer; no WebGL on WebKitGTK) with fit, unicode11 and web-links
addons, one xterm per tab in the bottom panel, the palette from the theme's
terminal roles (live on `themeChanged`), a debounced resize, and terminals are not
restored after a restart (D44). Key policy (D49): a focused terminal receives every
key except Ctrl+Shift+* and keys of commands flagged `global` (palette, quick
open). "Claude: Send Selection" (Ctrl+Alt+L) builds `@path#La-b` plus the fenced
selection, sanitises it and pastes it as a bracketed paste (newlines stay LF) through `term_paste` into
the most recently focused terminal running `claude`; otherwise it starts `claude`
in a new terminal and pastes once the program has enabled bracketed paste (5 s
limit, then a toast and nothing is sent). Without bracketed paste a multi-line
send is refused. Enter is never sent.

Review fixes (M5). `term_paste{id, text, bracketed}` re-checks, under the
terminal's write lock, that the foreground process is `claude` and refuses
otherwise, so a process change after the UI looked cannot receive the paste; it
sanitises again in Rust (`yantt_term::sanitise_paste`, same table as the TS
sanitiser, `crates/term/testdata/sanitise.json`) and sends LF, so a stale-mode
paste into a shell that does not bracket cannot press Enter. Ordinary pastes
(Ctrl+Shift+V, middle click) are intercepted in the capture phase and sanitised
before `term.paste`. `term_attach` swaps the output channel and resets the
unacknowledged count (lost acks cannot stall a terminal); acks for closed
terminals are ignored. `zotero.url` must be loopback unless
`zotero.allow_remote = true` (else a config warning and Zotero is off); the cache
file is 0600 in a 0700 directory. `kill_sequence` documents the PID-reuse window.
Status: M5 implemented on branch `m5-terminal-zotero`; review fixes applied.

## Git, Overleaf and provenance (M4)
**Invariants.** Shared repositories are never committed or pushed automatically
(17). A pull never loses user text (18): dirty documents are flushed first, a
conflicting merge leaves markers in the work tree, an abort first keeps the text
the user wrote. git never runs through a shell, never prompts and never sees a
token in argv, environment, config or logs (19).

**`vcs` crate.** `Git` runs `git -C <dir> --no-pager ...` with an isolated
environment (`GIT_TERMINAL_PROMPT=0`, `GIT_ASKPASS=`, `LC_ALL=C`, `GIT_OPTIONAL_LOCKS=0`,
`GIT_SSH_COMMAND="ssh -oBatchMode=yes"`), timeouts of 30 s (local) and 120 s
(network), bounded output; git >= 2.38 is required. The repository map comes from
`.notes.toml` (`[[repo]] path, mode = backup|shared, kind = plain|overleaf`); the vault
root is an implicit backup repository once the user enabled backup. `RepoMap::pick`
is the one place that resolves a repository by name or kind (`""`/`.` is the vault);
nested repositories are excluded from the parent through a managed block in
`.git/info/exclude`; the block always lists `/.yantt/` and `/.trash/` too, with or
without nested repositories (D147), and is written through a unique temp name because
updates run without the operation lock. Operations: auto commits skip hooks and signing, user commits run
them; `pull` is fetch, then fast-forward, else `merge --no-ff --no-commit` with
`merge.conflictStyle=diff3` (D36: a merge, not a rebase, so the base of a conflict is
the real merge base). `MERGE_HEAD` plus markers in the work tree are the persistent
conflict state. A shared repository with tracked local changes that the incoming
change touches refuses with "commit first"; there is never an autostash. Missing
`user.name`/`user.email` is reported with how to set them, never invented.

**App git host (`app::git/`).** `state` (per-repository runtime state and status cache,
the repository map), `queue` (the save gate), `conflict` (markers, the sides kept for
the user), `ops` (operation runner, commands, scheduler), `mod` (entry points for the UI
and the socket, error classification).
- *Operation sequence.* An operation takes the single operation lock (a busy host
  refuses), asks the UI to flush the dirty documents under the repository (`GitFlushRequest`,
  answered with `GitFlushDone`, 5 s; only answers to pending ids count, late ones are
  dropped), runs git with saves queued and watcher events deferred (`Run`), then
  `release`: queued saves are replayed (`SaveReplayed` tells the UI), conflicted
  documents get `DiskState::Markers`, deferred watcher events are handled, open documents
  are re-checked with origin `git`, the status is refreshed and `GitStatus` emitted.
  Fetch and push do not touch the work tree and are not gated.
- *Save gate.* A `Save` that arrives in phase `Run` is journaled by the dispatcher and
  queued (`SaveQueued`); autosave and journaling are never blocked. The replay runs the
  normal save; a journal entry of a queued save that did not land is kept.
- *Conflicts.* When a merge stops at conflicts the local text of each open conflicted
  note goes to the journal and the remote text to `$STATE/conflicts/`; the UI shows the
  banner (Next conflict, Take mine, Take theirs, Mark resolved, Alt letters in `ui.md`).
  Mark resolved refuses while a conflict block (`<<<<<<<` followed by `=======` or `>>>>>>>`,
  exactly seven characters then a space or the end of the line) remains; a lone `=======`
  is a setext heading and fine. Complete merge commits (a message for shared
  repositories, automatic for backup). Abort first copies the work-tree text of every
  file that conflicted in the merge and differs from both HEAD and the markers the merge
  wrote to the conflicts directory and the journal, and reports the copy in a toast.
- *Scheduler.* A tick every 15 s: a backup repository idle for 5 minutes is committed
  (`yantt: backup <local time>`), pulled and pushed (no push after a failed pull, D32);
  shared repositories are only fetched every 10 minutes. A manual pull of a backup
  repository commits local edits first with the same message (D41).
- *Direct vs app mode.* The CLI (`yantt git status|commit|pull|push`, `yantt overleaf
  add|push`) goes through the socket to the running app, which uses the host above.
  Without the app, `ops::git::direct` runs the same `vcs` operations: no scheduler, no
  editor to flush, nothing to show markers, so a conflicting pull is aborted and the
  files listed (D40). Both use the same repository picker, state conversion and
  error classification (`ops::git::ops_error`).

**Overleaf.** A project is a shared repository `overleaf/<name>` (`kind = overleaf`),
cloned from `https://git.overleaf.com/<id>` (the only accepted URL form) with user
`git` and the account token as password. The token is read by hidden input or stdin and
handed to `git credential approve` on stdin for a helper scoped to
`credential.https://git.overleaf.com.helper`: libsecret only if a lookup through
`git credential-libsecret` works (a missing entry is fine, a missing helper or Secret
Service is not), else a `store` file of mode 0600 at `$XDG_STATE_HOME/yantt/git-credentials`
(`~/.local/state/yantt/git-credentials`; plaintext, a warning says so). It never reaches argv, config, events or logs. "Push export here" pulls,
commits with the user's message and pushes; a 403 explains that git integration is a
premium feature of the project owner's plan. Messages of `overleaf add` and the push
are assembled in `vcs::overleaf`.

**Adding a repository (repo dialog).** `vcs::repo_add` (staging folders in `vcs::staging`,
`.notes.toml` edits in `vcs::notes_file`) generalises the Overleaf add
(which is now a wrapper): `prepare` clones into a marked staging folder
`<vault>/.yantt/staging/repo-<id>/` (the managed exclude block always lists `/.yantt/`, the
watcher ignores `.yantt`), `Prepared::select` applies the folder selection and checks
out (the long download, no lock), `finish` excludes the destination from the vault's
backup, renames the clone there with `RENAME_NOREPLACE` (an existing destination is
never touched) and appends the `[[repo]]` entry; any failure undoes exactly that and
removes only the staging folder (marker checked again before `remove_dir_all`; a sweep
at start removes leftovers). Folder selection: `clone --filter=blob:none --no-checkout
--sparse`, top-level folders from `ls-tree -d HEAD` (trees only), `sparse-checkout set
--cone`, `checkout`; no selection is `sparse-checkout disable`. `sparse::set_sparse` changes
it later and refuses to drop folders that hold modified, untracked or ignored files
(`VcsError::Blocked`, paths listed). In a sparse repository the backup commit uses
`add -A --sparse`: plain `add -A` fails on an untracked file outside the cone, and
`--sparse` stages no deletion of the files that are not in the work tree (D124). `.notes.toml` is edited
with `toml_edit` (`config::notes::append_repo`, `set_repo_folders`): comments and other
tables stay as they were; `folders = [...]` records the selection. Tokens: an https
address plus a token goes to a credential helper scoped to that repository URL
(`cred::Target`, `credential.<url>.helper` and `useHttpPath`), on stdin only; ssh uses the
user's agent (BatchMode: no passphrase prompts; failures say `ssh-add` or "connect once").
Only https, http, ssh, git, file, `user@host:path` and absolute paths are accepted as
addresses (never `ext::`), and a `user:password@` in an address is refused (use the token
field). A folder change that is cancelled or fails half-way is undone: the killed git's
lock files are removed, the old selection is applied again (`sparse-checkout reapply`)
without the cancel flag, and `.notes.toml` is brought in line with what git has. In the app the two steps are cancellable runner tasks
(`Runner::submit_task`, kill of the git process group via `Git::cancel_on`); results
arrive as the events `repoPrepared` and `repoAdded`; only the placement holds the git
operation lock; `repoSetFolders` runs gated like a pull.

**Repository metadata, editing and stripping.** Each `[[repo]]` has a `metadata` level
(`config::notes::Metadata`): `full` (frontmatter, task ids and task fields), `minimal`
(only what the user writes) or `off` (none). Without the key the level is
`Metadata::default_for(mode, kind)`: Overleaf `off`, backup `full`, shared `minimal`;
paths outside every repository are `full`. `ops::policy::Policy::for_path` gives the level
of the innermost repository; an unreadable `.notes.toml` makes every path `off`. Every
writer of frontmatter, task ids or task fields asks it, with key names from
`ops::policy::keys`; where metadata is not `full`, new notes get no frontmatter and task
edits change only the edited line. A `[[repo]]` whose folder is missing or has no `.git`
is skipped by the repository map with a warning toast but stays excluded from the backup.
"Git: Edit Repository…" (`Cmd` handled in `git/repo_cmds.rs`) changes mode and level, and
the folder: `git/repo_move.rs` checks everything first, excludes the destination from the
backup, then under the operation and vault locks renames the folder, writes `.notes.toml`
by compare and swap (rolled back only if it still holds this edit) and retargets the open
notes; a failure after the rename moves the folder back, nothing is deleted, and other
operations wait while it moves. An Overleaf project can be given a name for its folder
`overleaf/<name>` when added. "Git: Strip YANTT Metadata…" (`ops::strip`) previews and then
removes the app's keys (`created`, `type`, `topics`, task ids `^t-…` and the fields
`status`, `scheduled`, `due`, `done`) from a repository's notes, each file by compare and
swap against its previewed hash, keeping task ids a link points at and everything else byte
for byte. Notes without a `created:` get a creation date from git (`git/created.rs`: the
author date of the commit that added the file, one background `git log` per repository
cached per HEAD, none for shallow or sparse repositories), marked as estimated
(`created_estimated`, shown with `~`). The Git tab shows only the nested repository of the
Context note (all of them while no note is open or after "Show all repositories (N)"; a
note outside every repository shows none) and never the vault's backup; the backup's
switch, status, conflicts and actions are in Settings → Git.

**Provenance.** Every `DocChanged` carries a `ChangeOrigin` (`local`, `socket` with
client and operation, `git` with the operation, or `external`; an unknown writer is
never named). The writer records its origin just before the watcher's handler looks at
the file, keyed by the path and the content it produced: the handler takes the entry for
exactly the content it reports, and entries expire after 5 s. For git the files it
changed are found from the commits before and after (`diff --name-only` between old and
new HEAD or the commit being merged, minus files that had local state; for an abort the
files of the merge), so unchanged files are not named. The origin is also stored in the
seen snapshot of each note (kept per note while it is closed) so that "Changes"
(`ChangedNotes`) can say who changed a closed note since the user last saw it; a change
the user made through the app is not listed. The editor marks agent and git changes in
open notes; the Changes panel lists open and closed notes with the first changed line.

## Runner, plots and exports (M6)
**Invariants.** 23: nothing external runs at startup; a plot script runs only on an explicit command and only after the user confirmed its exact content. 25: exports write files and never run git (no add, commit, pull or push).
- **Runner** (`crates/runner`). A `JobSpec` (argv, cwd, added/removed environment, stdin, timeout, output cap, lane, coalescing key) is queued and run without a shell in its own process group. Lanes: `Lint` (one slot; a newer queued job with the same key, i.e. the same document, replaces the older one) and `General` (two slots). A queue holds at most 16 jobs per lane, then `submit` fails (`busy`). Cancel removes a queued job or kills the whole group of a running one (timeouts do the same). Every state change is a `CoreEvent::Job`; `JobList` / `JobCancel` serve the "Jobs" list. User commands (`usercmd.rs`) run through it; an unknown program is still refused synchronously.
- **Plots** (`plot/`). Marker `<!-- plot: script=plots/fig.py out=fig.png args="--n 3" inputs=data.csv -->` (comma-separated inputs, no spaces) followed by a normal image line. The script writes `$NOTES_OUT/<out>`; `NOTES_OUT` is a fresh temp folder chosen by YANTT. The result must canonicalise to a plain file inside it, be a PNG of at most 50 MiB, and is written atomically to `assets/<out>` through the vault path guard (a symlinked `assets/` is refused); the origin of the image is recorded as `plot run`. Python is `[plot] python`, else `<[plot] venv>/bin/python`, else `python3`, run as `python -I -B script args...` with cwd the script folder, `MPLBACKEND=Agg`, no `DISPLAY`/`WAYLAND_DISPLAY`, 60 s default timeout (`[plot] timeout_s`).
- **Plot trust (D89).** The first run of a script, and every run after a change, asks the user; the dialog shows the script, the hash of every covered file and states what is not covered. Covered: the script and every `*.py` below its folder (symlinked `.py` files, hidden folders, `__pycache__` and virtual environments are skipped or refused). Not covered: data files, the virtual environment, installed packages. There is no sandbox (D83). Decisions are per machine in `$STATE/plot-trust.json`, keyed by vault, script path and tree hash, so a pulled change asks again.
- **Staleness.** The sidecar `assets/<out>.plot.json` stores the hash of (script tree, interpreter, arguments, declared input contents) taken before the run. A marker is fresh, stale (hash differs), never run (no image or sidecar) or invalid; modification times are never used. The editor shows a badge above the marker (a block decoration of the preview feature `plots`) and refreshes it after edits (debounced) and on `plotsChanged`.
- **`.bib` export** (`export_bib/`). The keys come from the index (note or folder). Entries come from Better BibTeX `item.export(citekeys, "f895aa0d-f28e-47fe-b247-2ea77c6ed583")`, the GUID of "Better BibLaTeX" (`translators/Better BibLaTeX.json` in retorquere/zotero-better-bibtex; "Better BibTeX" is `ca65189f-8815-4afe-8c8b-8c7c15f0edca`). BBT fails the whole call for unknown keys (`not found: a, b`), so the unknown keys are read from the error, reported to the user and the call is repeated without them. Without Zotero the BibTeX auto-export file (`[zotero] export_path`) is filtered by key. The file is written with a compare-and-swap on its previous content.
- **Pandoc export** (`export_pandoc/`). Dialog: format (tex, pdf, docx), then a target folder (the export subfolder `[export] subfolder`, default `yantt/`, of an Overleaf repository from `.notes.toml`, or any vault folder). Argument vector: `--from=markdown --standalone --output=<temp>/<name> --data-dir=<vault>/templates/export --resource-path=.:<vault>`, `--to=latex|docx`, and `--biblatex` (tex; `references.bib` and the linked images are copied next to the `.tex`) or `--citeproc --bibliography=<temp>/references.bib` (pdf, docx). Never `--shell-escape`, `--pdf-engine-opt` or `--extract-media`; `-L` / `-d` only for `[export] lua_filters` / `defaults`, in the joined `--lua-filter=PATH` form. `templates/export/` is trusted code. Pandoc writes into a temp folder; only after success are files copied into the target, and the files of a note are listed in `<target>/.yantt-export.json` so that a later export removes what it no longer produces (never files outside the manifest, never ones another note lists). Targets inside `.git` are refused. Tests run fake pandoc and python programs (shell scripts on a temp path) and compare the repository's `.git` directory before and after.
Status: runner, plots, `.bib` and Pandoc export implemented on branch `m6-runner` (lint and images are separate commits of the same milestone).

## Main flows
1. **Typing + autosave:** CM6 edits locally (live preview decorations, cursor
   reveal). 1 s idle or blur → `Cmd::Save{id, version, base, force, text}`.
   Save algorithm: the new bytes go to a temp file next to the note (fsync);
   the temp file and the note are swapped atomically (`RENAME_EXCHANGE`, dir
   fsync); the displaced bytes (what was on disk at that instant) are hashed
   against `base`. Equal (or `force`) → `Saved`. Different → the exchange is
   undone and `Conflict{disk, disk_text}` is returned; a newer external write
   during the undo is kept, never overwritten. If the displaced bytes cannot
   be removed they stay as a `.yantt-displaced-*` sibling; the `displaced`
   module settles it and deletes it if it equals the expected content, else
   copies it to `$STATE/yantt/conflicts/` (toast; leftovers of a crash are
   handled by a scan at vault open). Fallback window: on a filesystem without
   `RENAME_EXCHANGE` the save is read-compare-rename, and an external write
   between read and rename is overwritten undetected (documented, rare).
   `version` must grow per document (`StaleVersion` otherwise).
2. **External edit (Claude Code/git):** watcher (notify-debouncer-full, 100 ms,
   file-ID cache via `add_root`; settle check: re-read until two equal hashes
   so half-written files are not loaded) → hash equals our last write → ignore.
   Delete+create with equal hash, or rename events → `Moved{from,to}` → tab,
   journal file, seen snapshot and DiskState re-targeted (Claude Code reorganising the inbox). Clean → `FileChanged{text}` → UI
   applies minimal diff as one undoable transaction (cursor kept). Dirty →
   `Conflict` → keyboard-driven banner (diff shown by default): keep mine /
   take disk / merge in split. Optional (feature #12): clean reloads keep the
   previous text for per-hunk revert.
3. **Citation:** `@` in editor → `Cmd::CiteSearch` → cache + nucleo → popup
   (key, title, authors, year) → insert `[@key]`. Cache refreshes from BBT in
   background; Zotero closed → cache/CSL-JSON only, status shown.
4. **Quick note:** `yantt capture [-t meeting] [text]` (CLI, bindable to a
   compositor hotkey) or in-app key → single-instance socket → `inbox/
   2026-11-27-1532-<slug>.md` from template; optional `--type/--topic`, and
   topics autocomplete from the index. If the app is not running, the CLI
   writes the file itself (no socket needed); stale socket is removed. Inbox view sorts them; "move to…"
   command with folder fuzzy-pick; "untyped notes" filter lists notes without
   `type`/`topics`; agents can sort via CLI. Search supports `after:`/`before:`
   on `created`.

## State, consistency, and failure handling
- Live text: CM6 (UI). Disk truth: files. Rust: `DiskState`, journal files, seen snapshots,
  index snapshot, citation cache, PTYs.
- Save race (verifier V1): after the hash check, write temp, then rename;
  afterwards compare the watcher's next event / re-hash against the bytes
  read before rename; mismatch → restore the agent's version as `disk` in
  `Conflict` (kept in memory; a swapped-out copy that cannot be removed stays as a
  `.yantt-displaced-*` sibling and is moved to the conflicts directory
  `AppState::conflicts_dir` unless it equals the expected content), never silently lost.
- CRLF (V2): set CM6 `EditorState.lineSeparator` to the file's detected EOL.
- Webview liveness (V5): UI heartbeat; missing for 5 s → Rust keeps last journal,
  shows reload offer. The journal continues during Conflict, is re-keyed on Moved.
- Journal: while dirty (and no recovery pending), every 2 s `Cmd::Journal{id,
  base, text, version}` → `$XDG_STATE_HOME/yantt/journal/<key>.json`, key =
  blake3(vault root, note path); fields: format version, vault, path, `base`
  (hash of the disk text it derives from), text, `ts`, and a stamp (app
  session, doc id, editor version). All journal and seen I/O runs under one
  mutex (`journal_io`), after the state lock is released. A write whose stamp
  is an older version of the same document than the stored one is ignored; a
  save of version v deletes the journal only if its text equals the saved text
  and the stored version is ≤ v, so a late journal tick can neither undo a
  newer entry nor lose text. Opening a note reads the journal: equal to the disk
  text → deleted; else `Reply::Opened.recovery` carries text, base and
  `base_matches_disk`; the UI shows Restore / Show changes / Discard (Restore with
  a mismatching base continues in the conflict banner; Discard sends
  `DiscardRecovery`). A panic hook flushes nothing UI-side, so the journal
  cadence bounds loss to ~2 s (webview crash) and 0 for Rust crashes after save.
- Seen snapshots: `$STATE/yantt/seen/<key>.json` holds the text the user last had
  in sync with the disk, written on save and on close (only if the file still
  has the hash the core knows, and is UTF-8), re-keyed on Moved, pruned after 30
  days. Opening a note whose disk text differs returns `seen_text`; the UI marks
  the changed lines (an agent edited the note while it was closed).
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
| Data safety | DiskState machine, hash check before write, exchange-based atomic write, journal | property tests on vault state machine with a fake FS; kill-during-save test |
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
No logging framework: the core writes `yantt: …` lines to stderr (`eprintln!`); user-facing
failures become toasts, and agent and app writes are kept for `yantt log` (`app::changelog`).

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
- **D5 Agent context:** one channel: `yantt` CLI (`context`, `search`, `new`,
  `append`, `move`) over its own Unix socket (D22; the plugin cannot check peer credentials); PTYs get `NOTES_VAULT`. Vault `CLAUDE.md` documents the
  frontmatter schema. MCP server later, only if needed.
- **D6 Extensions:** v1 = compiled-in modules behind registries **and** user
  commands in config running external scripts + `user.css` (M1);
  scripting (user JS modules loaded into the same registries) only on demand.
- **D7 Wiki-links (user decision):** implemented in M3 via the `Extractor` + `completions` seams (D19, D27).
- **D16–D27 (M3):** D16 agent ops write to disk by CAS and reach open notes as external changes; D17/D17' no index cache, background cold build; D18 no tantivy/trigrams; D19/D27 wiki-link resolution; D20 move fix-ups per file, no rollback; D21 regex dialect; D22 own socket; D23 capture template; D24 text kept in the index; D25 full derive on add/remove/rename; D26 in-app ops notify the watcher handler, focus check for external exchange writers.
- **D147:** the managed exclude block always lists `/.yantt/` and `/.trash/` (and the app's
  displaced and temporary files), in every kind of repository, with or without nested ones.
- **Repository metadata (branch `repo-metadata`):** metadata is a per-repository level
  (`full`/`minimal`/`off`) rather than one switch, so shared and Overleaf repositories get no
  YANTT keys by default; an unreadable `.notes.toml` means `off` (write nothing rather than
  pollute a shared repository); creation dates for such notes are estimated from git, never
  written; stripping is explicit, previewed and CAS per file; tokens go to the keyring only
  if a lookup through it works.
- **Open O2:** feature ideas the user selects (feature-ideas.md).


## Risks and open questions
1. WebKitGTK RAM and GPU glitches on Wayland (D2); Tauri's Linux memory
   claims are disputed (tauri#5889); prefer `__NV_DISABLE_EXPLICIT_SYNC=1` on
   NVIDIA over disabling DMABUF.
1a. Image paste via `clipboardData` broken in WebKitGTK (bugs 218519, 325114)
   → native clipboard read in Rust, spiked in M0.
1b. inotify watch limit on large vaults → `yantt doctor` + polling fallback.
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
- **M1 (M):** watcher + DiskState conflicts + Moved + settle check + journal
  recovery, layout persistence (+ named layouts, focus/move-panel commands),
  command palette + TOML keymap, user commands + `user.css`.
- **M2 (M):** live preview (headings, emphasis, lists, code, links,
  highlight, colour, math, images), outline panel, focus mode, reflow command.
- **M3 (M) done:** index + search (frontmatter facets, dates), `ops` + `yantt`
  CLI + agent socket, templates, capture/inbox, quick-open, lenses, wiki-links,
  backlinks, rename fix-ups (move).
- **M4 (M):** context.json, `yantt` CLI for agents, git/Overleaf.
- **M5 (M):** terminal (portable-pty + xterm.js), send selection to Claude,
  Zotero `@` autocomplete + cache + hover card.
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
