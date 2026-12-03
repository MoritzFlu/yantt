# YANTT

YANTT (Yet Another Note Taking Tool) is a lightweight Markdown notes editor for
Linux: a Rust core (Cargo workspace in `crates/`) behind a Tauri v2 app
(`crates/app`) with a thin TypeScript UI (`ui/`, CodeMirror 6, xterm.js,
dockview, vitest), plus the `yantt` CLI (`crates/cli`) that agents use to read
and edit a notes folder.

## Gate

`./scripts/check.sh` must pass before every commit (fmt, clippy `-D warnings`,
workspace tests, fault-injection test, `ui/src/gen` up to date, `tsc` + colour
lint, vitest). After changing protocol types in `crates/core-types`, run
`cargo test -p yantt-core-types` and commit `ui/src/gen`.

## Read first

- `docs/development.md`: crate map, data flow, how to add commands, protocol
  types, preview features, settings, CLI subcommands and tests; invariants and
  conventions.
- `docs/design/architecture.md` (design and decisions D1…), `docs/design/ui.md`
  (UI design rules).
- `docs/agents.md` is the end-user reference for agents using the `yantt` CLI;
  keep it in step with CLI changes but put no developer notes there.
- `scripts/gui/README.md` before driving the GUI headlessly.

Core rule: disk, processes, network and anything testable without a window go
in Rust; the UI only presents and edits.
