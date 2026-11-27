# Review: extensibility + usability (design-notes-editor-2026-11-27.md)

## Feature walk-throughs on paper
| Feature | Changes | Seams suffice? |
|---|---|---|
| #2 action-item rollup | `index` (extract `- [ ]` + note facets), new `Cmd::Tasks`, `ui/views/tasks`, toggle = edit in source note | Partly: index has no extractor seam, so every new extracted entity (tasks, links, citekeys) edits `index` core. Toggling a task in a *closed* note needs a vault "patch line" command not in the API. |
| #5 citekey hover card | `zotero` (fields: venue, PDF/`zotero://` link), `Cmd::CiteDetails`, CM6 hover extension in `syntaxes` | Yes, but "hover" is not a seam: syntaxes are decoration-only. Already in M5, fine. |
| #12 inline diff on agent edit | `vault` (keep base text on Clean→FileChanged), `CoreEvent::FileChanged{old,new}`, CM6 merge extension, accept/revert per hunk | Mostly; D3 is good for this. But Flow 2 applies clean changes silently; per-hunk revert needs base text retained in UI. |
| #3 backlinks | `index` (link graph), `vault` rename fix-ups already, `Cmd::Backlinks`, `ui/views/backlinks`, `[[` syntax + autocomplete | Same index gap as #2; autocomplete is a second non-seam (citations and `[[` both need it). |

## Findings
**Major 1 – no index extractor seam.** Three of four features edit `index` internals. Fix: `trait Extractor { fn extract(&Doc) -> Vec<Fact> }` registered in a list; queries over `Fact{kind,..}`. Makes "new rollup = one module + one line" true for Rust too.

**Major 2 – UI seams incomplete.** `syntaxes` covers decorations only; hover, autocomplete sources, status-bar items, context-menu entries are needed by #3/#5/#11/#18. Fix: name `completionSources[]`, `hoverProviders[]`, `statusItems[]` in the seam list, each a one-line registration.

**Major 3 – customization without recompiling is thin in v1.** Themes/keymap/templates are TOML/files (good), but user commands are v2 (D6) and there is no CSS override. The user's stated pain is customization. Fix: pull `[[commands]] run = "script {file} {selection}"` into M1 with output → toast/new note/replace-selection; load `~/.config/notes/user.css` after the theme. Defer JS scripting as planned.

**Major 4 – quick-note topic/type assignment undefined.** Capture from a meeting writes `inbox/…` with template frontmatter, but `topics` stays empty unless typed; "find TSN notes from last month" then fails. Fix: capture prompt with `type` (template) + topic autocomplete from index facets (`notes capture -t meeting --topic tsn`); inbox view shows untagged notes with a "set topics" action; search supports `created:2026-10` / `after:` ranges (not in the query grammar now).

**Major 5 – conflict UX underspecified for the agent-reorganizes-inbox flow.** Renames/moves of an *open* file by Claude Code are not covered (watcher sees delete+create → note looks deleted, edits orphaned). Fix: watcher pairs delete+create by hash within debounce → `CoreEvent::Moved` re-targets the tab; banner states who changed what, offers diff by default, keyboard keys (`m`/`d`/`v`); autosave suspended indicator in tab title.

**Minor 6 – protocol versioning is mostly ceremony.** UI and core ship in one binary; `PROTOCOL_VERSION` only matters for the CLI/socket and a future GPUI UI. Fix: version the socket/CLI JSON (agents depend on it) and the layout/config files; drop handshake on the in-process path.

**Minor 7 – config discoverability.** One TOML with no GUI is fine for this user, but defaults are invisible. Fix: `Open settings` / `Open keymap` commands that open a commented default file side-by-side; palette shows the bound key next to each command; `notes doctor` reports Zotero/BBT, config errors.

**Minor 8 – first run.** No vault-pick, no default templates, Zotero absence. Fix: first launch asks for folder, writes `templates/{meeting,doc,related-work,idea}.md` and a vault `CLAUDE.md` (#10, S effort, high value for the user's Claude Code workflow), default layout explorer|editor|terminal.

**Minor 9 – image resize affordance.** "resize/align" has no interaction spec. Fix: drag handle on rendered image writing `width`, alignment via palette/context menu; paste names `assets/<note-slug>-<n>.png`.

**Minor 10 – panel rearranging and keyboard-first.** dockview gives drag; add commands `focus/move panel left/right/bottom`, `toggle terminal`, and named layouts ("writing", "agent") — cheap and matches VS Code habit.

**Minor 11 – over-engineering.** `agentctx` crate + `context.json` + env + CLI + later MCP is three channels for one need; a `notes context` CLI subcommand reading live state over the socket suffices (drop the file). Generated TS types: keep. Separate `assets` crate: fold into `vault`. Typed UI event bus with no listed consumers: start with commands only.

## Daily flows, summary
Morning capture: OK once Major 4 fixed. Related-work with citations: good (`@`, hover); #6 lit-note-from-citekey would be the natural next step. Find TSN notes last month: needs date filter (Major 4). Claude reorganizes inbox: needs move detection (Major 5). Screenshot: Minor 9. Panels: Minor 10.
