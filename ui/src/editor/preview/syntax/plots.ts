import { type EditorState, type Extension, StateEffect, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate, WidgetType } from "@codemirror/view";
import type { PlotBlockInfo } from "../../../gen";
import { onCoreEvent } from "../../../ipc";
import type { PreviewFeature } from "../feature";
import { notePath } from "../note-path";

const LABEL: Record<PlotBlockInfo["state"], string> = {
  fresh: "Plot: up to date",
  stale: "Plot: stale (click to run)",
  neverRun: "Plot: not run yet (click to run)",
  invalid: "Plot: marker problem",
};

class PlotBadge extends WidgetType {
  constructor(
    readonly block: PlotBlockInfo,
    private readonly onRun: (index: number) => void,
  ) {
    super();
  }
  eq(o: PlotBadge): boolean {
    return o.block.state === this.block.state && o.block.index === this.block.index && o.block.message === this.block.message;
  }
  toDOM(): HTMLElement {
    const el = document.createElement("div");
    const b = document.createElement("span");
    b.className = "y-plot-badge";
    b.dataset.state = this.block.state === "neverRun" ? "stale" : this.block.state;
    b.textContent = LABEL[this.block.state];
    b.title = this.block.message ?? `${this.block.script} -> assets/${this.block.out}`;
    b.setAttribute("role", "button");
    if (this.block.state !== "invalid") b.addEventListener("click", () => this.onRun(this.block.index));
    el.append(b);
    return el;
  }
  ignoreEvent(): boolean {
    return false;
  }
}

/** Sets the plot states of the note (from the core). */
export const setPlotBlocks = StateEffect.define<PlotBlockInfo[]>();

/** Block widgets above the marker comments. Lines are 1-based. */
export function badgeDecorations(state: EditorState, blocks: PlotBlockInfo[], onRun: (i: number) => void): DecorationSet {
  const ranges = [];
  for (const b of blocks) {
    if (b.line < 1 || b.line > state.doc.lines) continue;
    ranges.push(Decoration.widget({ widget: new PlotBadge(b, onRun), block: true, side: -1 }).range(state.doc.line(b.line).from));
  }
  return Decoration.set(ranges, true);
}

let runner: (note: string, text: string, index: number) => void = () => undefined;

/** Installed by the commands module (avoids a cycle with the dialog code). */
export function setPlotRunner(f: (note: string, text: string, index: number) => void): void {
  runner = f;
}

const plotField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(deco, tr) {
    deco = deco.map(tr.changes);
    for (const e of tr.effects) {
      if (e.is(setPlotBlocks)) {
        deco = badgeDecorations(tr.state, e.value, (i) => runner(tr.state.facet(notePath), tr.state.doc.toString(), i));
      }
    }
    return deco;
  },
  provide: (f) => EditorView.decorations.from(f),
});

const MARKER = "<!-- plot:";
const DEBOUNCE_MS = 700;
const DIR_DEBOUNCE_MS = 250;

type Fetch = (note: string, text: string) => Promise<PlotBlockInfo[]>;
let fetchBlocks: Fetch = async () => [];

/** Installed by the commands module. */
export function setPlotFetcher(f: Fetch): void {
  fetchBlocks = f;
}

/** Asks the core for the state of the markers on open, after edits (debounced) and when plots changed. */
const plotPlugin = ViewPlugin.fromClass(
  class {
    private timer: ReturnType<typeof setTimeout> | undefined;
    private readonly off: () => void;
    private seq = 0;
    private shown = false;
    constructor(private readonly view: EditorView) {
      this.off = onCoreEvent((e) => {
        if (e.type === "plotsChanged" && e.data.note === this.view.state.facet(notePath)) this.schedule(0);
        // A script, an input or a result changed on disk (any folder): recompute the badges, no edit needed.
        if (e.type === "dirChanged" && this.shown) this.schedule(DIR_DEBOUNCE_MS);
      });
      this.schedule(0);
    }
    update(u: ViewUpdate): void {
      if (u.docChanged) this.schedule(DEBOUNCE_MS);
    }
    schedule(ms: number): void {
      clearTimeout(this.timer);
      this.timer = setTimeout(() => void this.refresh(), ms);
    }
    async refresh(): Promise<void> {
      const note = this.view.state.facet(notePath);
      const text = this.view.state.doc.toString();
      if (note === "" || (!text.includes(MARKER) && !this.shown)) return;
      const seq = ++this.seq;
      let blocks: PlotBlockInfo[];
      try {
        blocks = await fetchBlocks(note, text);
      } catch {
        return;
      }
      if (seq !== this.seq || this.view.state.doc.toString() !== text) return;
      this.shown = blocks.length > 0;
      this.view.dispatch({ effects: setPlotBlocks.of(blocks) });
    }
    destroy(): void {
      clearTimeout(this.timer);
      this.off();
    }
  },
);

const extensions: Extension[] = [plotField, plotPlugin];

/** Stale/fresh badges above `<!-- plot: ... -->` markers (decoration only; the text never changes). */
export const plotFeature: PreviewFeature = { extensions };
