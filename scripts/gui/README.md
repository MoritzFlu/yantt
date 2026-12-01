# Headless GUI harness

`start.sh` runs YANTT in a private headless sway; `drive.py` drives the webview through the devhook
socket, `shot.sh` takes screenshots, `stop.sh` stops only this instance. Use your own
`GUI_DIR` and `GUI_RUN_DIR` (for example `/tmp/yantt-mytest` and `/tmp/yantt-mytest-run`) so that
parallel runs do not disturb each other. Nothing opens on the real desktop.

## Rule H4: always stop, and purge when done

`/tmp` is often a RAM-backed tmpfs. Every instance copies the app binary (~400 MB) into `$GUI_DIR`,
and a forgotten instance keeps a headless sway and a webview running. Always end a run with
`stop.sh` (removes the binary copy); use `stop.sh --purge` when the logs and screenshots are no
longer needed (removes `$GUI_DIR` and the run directory).

## Rule H2: never start the real `claude`

A test once started `/usr/bin/claude` from "Send selection to Claude". Therefore:

- `start.sh` installs `fake-claude` as `$GUI_DIR/bin/claude` (read-only), puts `$GUI_DIR/bin` first
  on the app's `PATH` and exports `YANTT_CLAUDE_BIN=$GUI_DIR/bin/claude`. The fake echoes what it
  receives and logs it (bracketed-paste bytes visible) to `$GUI_DIR/fake-claude.log`.
- `start.sh` refuses to start when `claude` on the app's `PATH` resolves outside `$GUI_DIR` and
  `YANTT_CLAUDE_BIN` is not set.
- Testers and agents must not rename, delete or chmod the fake. To test "claude not installed", start
  with `YANTT_CLAUDE_BIN=/nonexistent` (no fake is installed then; the app honours the variable
  from item 2.14 on).
- Never launch the real `claude` from any script or tester brief.
- `fake-claude` is a Python script that sets its process name to `claude` (`prctl`): Send Selection pastes only while the foreground
  process is named `claude`, and a bash script started through `env` shows up as `bash`.
- The app asks once per resolved `claude` path (D103); `start.sh` resets `state.json`, so every start asks again.
