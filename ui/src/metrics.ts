import { dispatch } from "./ipc";
import { commands } from "./registry";
import { DEV } from "./devperf";
import { createEditor } from "./editor/editor-view";
import { showModal } from "./shell/overlay";
import { toast, toastError } from "./shell/toast";
import type { Reply } from "./gen";

type MetricEntries = Extract<Reply, { type: "metrics" }>["data"]["entries"];

export function percentiles(xs: number[]): { p50: number; p95: number; max: number } {
  if (xs.length === 0) return { p50: 0, p95: 0, max: 0 };
  const s = [...xs].sort((a, b) => a - b);
  const at = (q: number): number => s[Math.min(s.length - 1, Math.ceil(q * s.length) - 1)] ?? 0;
  return { p50: at(0.5), p95: at(0.95), max: s[s.length - 1] ?? 0 };
}

async function report(name: string, valueMs: number): Promise<void> {
  try {
    await dispatch({ type: "reportMetric", data: { name, valueMs } });
  } catch {
    // Metrics are best effort.
  }
}

/** Reports first paint and UI readiness (ms since webview navigation start). */
export function reportStartupMetrics(): void {
  requestAnimationFrame(() =>
    requestAnimationFrame(() => {
      const t = performance.now();
      void report("first_paint_ms", t);
      void report("ui_ready_ms", t);
    }),
  );
}

function syntheticNote(lines: number): string {
  const out: string[] = [];
  for (let i = 0; i < lines; i++) {
    if (i % 50 === 0) out.push(`## Heading ${i / 50}`);
    else if (i % 7 === 0) out.push(`- list item ${i} with some words`);
    else out.push(`Paragraph line ${i}: `.padEnd(80, "lorem ipsum dolor sit amet "));
  }
  return out.join("\n") + "\n";
}

export async function keystrokeBenchmark(
  container: HTMLElement,
): Promise<{ p50: number; p95: number; max: number }> {
  const host = document.createElement("div");
  host.style.cssText = "position:fixed;left:-10000px;top:0;width:800px;height:600px;overflow:auto";
  container.appendChild(host);
  const text = syntheticNote(5000);
  const view = createEditor(host, text, { eol: "lf", bom: false, finalNewline: true }, () => {});
  try {
    let pos = view.state.doc.line(2500).from;
    view.dispatch({ selection: { anchor: pos }, scrollIntoView: true });
    await new Promise((r) => requestAnimationFrame(() => r(null)));
    const lat: number[] = [];
    for (let i = 0; i < 200; i++) {
      const t0 = performance.now();
      view.dispatch({ changes: { from: pos, insert: "x" }, selection: { anchor: pos + 1 } });
      await new Promise((r) => requestAnimationFrame(() => r(null)));
      lat.push(performance.now() - t0);
      pos++;
    }
    return percentiles(lat);
  } finally {
    view.destroy();
    host.remove();
  }
}

/** One row per metric name (the last value wins), in first-seen order. */
export function uniqueEntries(entries: MetricEntries): MetricEntries {
  const m = new Map<string, number>();
  for (const [k, v] of entries) m.set(k, v);
  return [...m.entries()] as MetricEntries;
}

function markdownTable(entries: MetricEntries): string {
  const rows = entries.map(([k, v]) => `| ${k} | ${v.toFixed(1)} |`);
  return ["| metric | value |", "|---|---|", ...rows].join("\n");
}

let closeMetrics: (() => void) | null = null;

function showMetrics(all: MetricEntries): void {
  closeMetrics?.();
  const entries = uniqueEntries(all);
  const table = document.createElement("table");
  table.className = "y-metrics-table";
  for (const [k, v] of entries) {
    const tr = table.insertRow();
    tr.insertCell().textContent = k;
    const c = tr.insertCell();
    c.className = "y-metrics-value";
    c.textContent = v.toFixed(1);
  }
  closeMetrics = showModal({
    dismissable: true,
    title: "Metrics",
    body: table,
    actions: [
      {
        label: "Copy",
        run: () =>
          navigator.clipboard.writeText(markdownTable(entries)).then(
            () => toast("Copied"),
            () => toastError("Could not copy to the clipboard"),
          ),
      },
      { label: "Close", primary: true, run: (close) => close() },
    ],
  });
}

/** Dev-only (YANTT_DEV=1): the benchmark command does not exist in release builds. */
export function registerMetricsCommands(): void {
  if (!DEV) return;
  commands.register("metrics.show", {
    id: "metrics.show",
    title: "Metrics: Run Benchmark and Show",
    run: async () => {
      toast("Running keystroke benchmark...");
      const p = await keystrokeBenchmark(document.body);
      await report("keystroke_p50_ms", p.p50);
      await report("keystroke_p95_ms", p.p95);
      await report("keystroke_max_ms", p.max);
      const r = await dispatch({ type: "getMetrics" });
      if (r.type === "metrics") showMetrics(r.data.entries);
    },
  });
}
