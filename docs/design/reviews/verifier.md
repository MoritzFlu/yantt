# Verifier: notes editor design (2026-11-27)

## Findings
**V1 major (confirmed): save TOCTOU.** Flow 1 re-hashes disk, then temp+rename. An agent write that lands between the hash check and the rename is silently overwritten, which breaks QA1 ("no loss"). Fix: before the rename, copy the current disk bytes to `swap/<doc>.prev`. After the rename, compare the watcher's next event or the inode/mtime with what we wrote. On a mismatch, raise Conflict with the `.prev` content.

**V2 major (confirmed): CM6 normalises line endings.** CM6 splits on `\r\n|\r|\n` and `doc.toString()` joins with `\n` unless the `EditorState.lineSeparator` facet is set (https://codemirror.net/docs/ref/#state.EditorState^lineSeparator). The QA table says "EOL/BOM preserved", but nothing implements it. CRLF and mixed-EOL files would be rewritten whole, which breaks QA2 and the byte-exact round-trip test. Fix: Rust detects EOL and BOM on open, sends them with the text, and the UI sets `lineSeparator`. Mixed-EOL files open read-only or with a warning.

**V3 major (confirmed): pasting images in WebKitGTK is broken.** `clipboardData.files/items` do not deliver image data on GTK (https://bugs.webkit.org/show_bug.cgi?id=218519). The AUR carries a patched `webkit2gtk-imgpaste` for Tauri apps (https://aur.archlinux.org/packages/webkit2gtk-4.1-imgpaste). A 2026 regression is also open (https://bugs.webkit.org/show_bug.cgi?id=325114). F9 is not covered by the design. Fix: in the paste handler, call a Rust command that reads the clipboard natively (e.g. `arboard` with Wayland support, or `wl-paste`/`xclip`) and writes to `assets/`. Spike this in M0.

**V4 major (confirmed): requirements were relaxed without being flagged.** The requirements ask for startup ≤ 500 ms and idle RAM ≤ 150 MB. The design uses < 1 s and 200 MB. O3 covers only RAM; the startup change is never mentioned. Tauri's own issue tracker doubts the Linux memory claims (https://github.com/tauri-apps/tauri/issues/5889). No published idle-RSS figure exists, so the M0 measurement gate is right. Fix: list both deviations as open decisions for the user and measure under both Wayland and X11.

**V5 major (suspected): webview crash or hang and swap gaps.** Swap depends on the UI pushing `Cmd::Swap`, so a hung renderer loses data back to the last tick and nothing detects the hang. Three cases are unspecified:
- Is swap written while in Conflict (autosave is suspended)?
- A file renamed or moved while dirty leaves a swap keyed by the old path hash.
- Recovery behaviour when the swap and the disk both changed.

Fix: key swap by DocId and update it on rename. Keep swapping during Conflict. Make recovery a three-way choice that shows a diff. Add a webview-crash test to the QA table (Tauri/WebKit process crash → reload window → offer swap).

**V6 major (suspected): reading partial files from non-atomic writers.** `git checkout` and many tools write in place, not by rename. A 100 ms debounce can read a half-written file. In the Clean state that partial text is applied to the buffer, and an autosave could then persist it. Fix: after an event, re-read until two hashes match, and never autosave text that came from a `FileChanged` without a user edit. notify-debouncer-full stitches renames only through its file-ID cache (`cache().add_root`; https://docs.rs/notify-debouncer-full). The design must call it and test rename-over (agent) and in-place (git) writes separately.

**V7 minor (suspected): save holds the AppState lock across fsync.** If Tauri commands are synchronous they run on the main thread, so fsync stalls freeze the UI. Use `async` commands and a per-document lock rather than an AppState-wide `Mutex`.

**V8 minor (confirmed): single instance and capture when the app is closed.** A hand-rolled socket duplicates `tauri-plugin-single-instance` (https://v2.tauri.app/plugin/single-instance/). `notes capture` while the app is not running is unspecified; it should write the file directly and not launch the GUI. The design also does not say what happens to a stale socket after a crash.

**V9 minor: inotify limits.** A recursive watch over a 10k-note vault plus folders can hit `max_user_watches` on older kernels. Fix: surface the error as a toast and fall back to polling.

**V10 minor: parts no requirement needs.** `PROTOCOL_VERSION` is unnecessary because the UI is bundled with the core. Choosing between ts-rs and specta is left open: `tauri-specta` for v2 is still RC, while ts-rs is stable. Pick ts-rs.

**V11 minor: Wayland DMABUF.** The workaround is real (https://v2.tauri.app/develop/debug/linux-graphics/), but it costs rendering speed. On NVIDIA under Wayland, `__NV_DISABLE_EXPLICIT_SYNC=1` is preferred. The WebKit DMABUF path also leaks fds in some versions. D2 should name both flags.

## Checked, OK
- The CM6 live-preview approach is proven by Obsidian and other open-source plugins.
- dockview has `toJSON`/`fromJSON` for layout persistence.
- xterm.js + portable-pty in Tauri has precedents: marc2332/tauri-terminal and tauri-plugin-pty (https://docs.rs/crate/tauri-plugin-pty/0.2.1).
- BBT's JSON-RPC `item.search` exists. The return shape should be checked live, as the design already plans.
- The core/UI split and the registries do meet the modifiability scenario.

## Strengths to keep
1. A UI-agnostic Rust core with an explicit exit rule (D2).
2. The snapshot text-ownership model, which avoids offset-sync bugs.
3. Portable HTML syntax for colour and image size.
