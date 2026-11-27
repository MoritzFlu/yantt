# M0 metrics

## How to collect

1. Run the app (`cd crates/app && npx --prefix ../../ui tauri dev`).
2. Open the command palette and run "Metrics: Run Benchmark and Show".
   The benchmark builds its own 5000-line note offscreen, so no note needs to be opened.
3. Click "Copy" and paste the Markdown table below.

Startup values (`first_paint_ms`, `ui_ready_ms`) are reported by the UI shortly after launch.
`rss_total_mib` includes the WebKit child processes.

## Targets

| Metric | Target |
|---|---|
| Startup (`first_paint_ms`) | < 500 ms |
| Keystroke latency (`keystroke_p95_ms`) | < 16 ms |
| RAM | measured, no limit |

## Results

To be filled on a real desktop (agents have no display).

| metric | value |
|---|---|
| first_paint_ms | |
| ui_ready_ms | |
| keystroke_p50_ms | |
| keystroke_p95_ms | |
| keystroke_max_ms | |
| rss_self_mib | |
| rss_total_mib | |
