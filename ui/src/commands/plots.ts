import "../styles/plots.css";
import type { PlotBlockInfo, PlotConfirm } from "../gen";
import { dispatch } from "../ipc";
import { activeEditor } from "../editor/controllers";
import { setPlotFetcher, setPlotRunner } from "../editor/preview/syntax/plots";
import { commands } from "../registry";
import { showModal } from "../shell/overlay";
import { toast, toastError } from "../shell/toast";

const msg = (e: unknown): string => (e as { message?: string } | null)?.message ?? String(e);

/** The confirmation dialog: the script, every hashed file and what the decision does not cover. */
export function confirmBody(c: PlotConfirm): HTMLElement {
  const body = document.createElement("div");
  body.className = "y-plot-confirm";
  const intro = document.createElement("p");
  intro.textContent = `Run ${c.script} with ${c.python}? It runs with your own rights; there is no sandbox. The decision applies to exactly this content.`;
  const pre = document.createElement("pre");
  pre.textContent = c.scriptText;
  const list = document.createElement("ul");
  for (const f of c.files) {
    const li = document.createElement("li");
    li.textContent = `${f.hash}  ${f.path}`;
    list.append(li);
  }
  const files = document.createElement("p");
  files.textContent = "Files covered (hash of each):";
  const note = document.createElement("p");
  note.textContent = c.notCovered;
  body.append(intro, pre, files, list, note);
  return body;
}

/** Asks whether to trust the script; resolves true after "Trust and run". */
export function askTrust(c: PlotConfirm): Promise<boolean> {
  return new Promise((resolve) => {
    showModal({
      title: "Run plot script?",
      body: confirmBody(c),
      actions: [
        {
          label: "Cancel",
          run: (close) => {
            close();
            resolve(false);
          },
        },
        {
          label: "Trust and run",
          primary: true,
          run: (close) => {
            close();
            resolve(true);
          },
        },
      ],
    });
  });
}

/** Runs plot marker `index` of `text`; asks first when the script is new or changed. */
export async function runPlot(note: string, text: string, index: number): Promise<boolean> {
  try {
    let r = await dispatch({ type: "plotRun", data: { note, text, index, confirm: null } });
    if (r.type === "plotNeedsConfirm") {
      if (!(await askTrust(r.data.confirm))) return false;
      r = await dispatch({ type: "plotRun", data: { note, text, index, confirm: r.data.confirm.hash } });
      if (r.type === "plotNeedsConfirm") {
        toastError("The script changed while you were deciding; nothing ran.", "Run the plot again.");
        return false;
      }
    }
    return r.type === "jobStarted";
  } catch (e) {
    toastError(`The plot could not be started: ${msg(e)}`);
    return false;
  }
}

export async function plotBlocks(note: string, text: string): Promise<PlotBlockInfo[]> {
  const r = await dispatch({ type: "plotStatus", data: { note, text } });
  return r.type === "plotStatus" ? r.data.blocks : [];
}

/** The marker at or above `line` (1-based), else the first one. */
export function blockAt(blocks: PlotBlockInfo[], line: number): PlotBlockInfo | undefined {
  const above = blocks.filter((b) => b.line <= line);
  return above.length > 0 ? above[above.length - 1] : blocks[0];
}

export async function runPlotAtCursor(): Promise<void> {
  const ctl = activeEditor();
  if (!ctl) return toast("Open a note first");
  const text = ctl.view.state.doc.toString();
  const blocks = await plotBlocks(ctl.path, text);
  const b = blockAt(blocks, ctl.view.state.doc.lineAt(ctl.view.state.selection.main.head).number);
  if (!b) return toast("This note has no plot marker");
  if (await runPlot(ctl.path, text, b.index)) toast(`Plot ${b.out} started`);
}

export async function runAllPlots(): Promise<void> {
  const ctl = activeEditor();
  if (!ctl) return toast("Open a note first");
  const text = ctl.view.state.doc.toString();
  const blocks = (await plotBlocks(ctl.path, text)).filter((b) => b.state !== "invalid");
  if (blocks.length === 0) return toast("This note has no usable plot marker");
  let started = 0;
  for (const b of blocks) if (await runPlot(ctl.path, text, b.index)) started++;
  toast(`${started} of ${blocks.length} plots started`);
}

export function registerPlotCommands(): void {
  setPlotFetcher(plotBlocks);
  setPlotRunner((note, text, index) => void runPlot(note, text, index));
  if (!commands.has("plot.run")) commands.register("plot.run", { id: "plot.run", title: "Plot: Run", run: runPlotAtCursor });
  if (!commands.has("plot.runAll"))
    commands.register("plot.runAll", { id: "plot.runAll", title: "Plot: Run All in Note", run: runAllPlots });
}
