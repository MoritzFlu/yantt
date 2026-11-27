import { dispatch } from "./ipc";
import { commands } from "./registry";
import { createEditor } from "./editor/editor-view";
import { toast } from "./shell/toast";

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

function markdownTable(entries: [string, number][]): string {
  const rows = entries.map(([k, v]) => `| ${k} | ${v.toFixed(1)} |`);
  return ["| metric | value |", "|---|---|", ...rows].join("\n");
}

function showModal(entries: [string, number][]): void {
  const panel = document.createElement("div");
  panel.style.cssText =
    "position:fixed;top:15%;left:50%;transform:translateX(-50%);z-index:1000;min-width:320px;" +
    "background:var(--y-ui-bg-inset);color:var(--y-ui-fg);border:1px solid var(--y-ui-border);" +
    "border-radius:6px;padding:12px 16px";
  const h = document.createElement("div");
  h.textContent = "Metrics";
  h.style.fontWeight = "bold";
  const table = document.createElement("table");
  for (const [k, v] of entries) {
    const tr = table.insertRow();
    tr.insertCell().textContent = k;
    const c = tr.insertCell();
    c.textContent = v.toFixed(1);
    c.style.textAlign = "right";
    c.style.paddingLeft = "16px";
  }
  const copy = document.createElement("button");
  copy.textContent = "Copy";
  copy.onclick = () => {
    navigator.clipboard.writeText(markdownTable(entries)).then(
      () => toast("Copied"),
      () => toast("Copy failed"),
    );
  };
  const close = document.createElement("button");
  close.textContent = "Close";
  close.onclick = () => panel.remove();
  const bar = document.createElement("div");
  bar.style.cssText = "margin-top:8px;display:flex;gap:8px;justify-content:flex-end";
  bar.append(copy, close);
  panel.append(h, table, bar);
  document.body.appendChild(panel);
}

export function registerMetricsCommands(): void {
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
      if (r.type === "metrics") showModal(r.data.entries as [string, number][]);
    },
  });
}
