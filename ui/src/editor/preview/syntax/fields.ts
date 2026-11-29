import { Decoration, EditorView, ViewPlugin, WidgetType } from "@codemirror/view";
import type { Range } from "@codemirror/state";
import type { SyntaxNode } from "@lezer/common";
import type { Syntax } from "../../../registry";
import { onTodoSettings, statusColourName } from "../../../todo/settings";
import { colourVar } from "../../../todo/model";
import type { PreviewFeature } from "../feature";
import { hide } from "../helpers";
import { refreshPreview } from "../refresh";

/** `[key:: value]` split into its parts (the parser guarantees the shape). */
const FIELD = /^\[([A-Za-z][\w-]*):: ?([^\]]*)\]$/;

class FieldWidget extends WidgetType {
  constructor(
    private readonly key: string,
    private readonly value: string,
    private readonly colour: string | null,
  ) {
    super();
  }
  eq(o: FieldWidget): boolean {
    return o.key === this.key && o.value === this.value && o.colour === this.colour;
  }
  toDOM(): HTMLElement {
    const s = document.createElement("span");
    s.className = this.colour ? "y-field y-field-status" : "y-field";
    if (this.colour) s.style.setProperty("--chip", colourVar(this.colour));
    s.textContent = this.key === "status" ? this.value : `${this.key} ${this.value}`;
    s.title = `${this.key}: ${this.value}`;
    return s;
  }
  ignoreEvent(): boolean {
    return false;
  }
}

const inTask = (n: SyntaxNode): boolean => {
  for (let p = n.parent; p; p = p.parent) if (p.name === "Task") return true;
  return false;
};

/**
 * `[key:: value]` on a task line (`- [ ] text [status:: in-progress] [due:: 2026-12-03]`) as a
 * small dim chip: a status chip shows only its value, in the colour of its status. The raw
 * text comes back while the selection touches the line (D9), then as a chip mark. Decoration
 * only: the text never changes. Outside task lines a field stays plain text (and no link).
 */
export const fieldSyntax: Syntax = {
  id: "inline-field",
  nodes: ["InlineField"],
  decorate(n, ctx) {
    if (!inTask(n.node)) return [];
    const m = FIELD.exec(ctx.state.sliceDoc(n.from, n.to));
    if (!m) return [];
    const key = m[1]!;
    const value = m[2]!.trim();
    const colour = key === "status" ? statusColourName(value) : null;
    const out: Range<Decoration>[] = [];
    if (ctx.revealed(n.from, n.to)) {
      out.push(Decoration.mark({ class: colour ? "y-field y-field-raw y-field-status" : "y-field y-field-raw", ...(colour ? { attributes: { style: `--chip: ${colourVar(colour)}` } } : {}) }).range(n.from, n.to));
    } else out.push(Decoration.replace({ widget: new FieldWidget(key, value, colour) }).range(n.from, n.to));
    return out;
  },
};

/** The block id the tracker appends to a task's first line: ` ^t-k3x7ab`. */
const BLOCK_ID = /\s\^t-[a-z2-7]{6}\s*$/;

/**
 * Hides the task's block id (` ^t-k3x7ab`, D64) in live preview: a plain `Decoration.replace`, so
 * the text stays in the document and comes back with the rest of the line when the selection
 * touches it (D9).
 */
export const taskIdSyntax: Syntax = {
  id: "task-id",
  nodes: ["Task"],
  decorate(n, ctx) {
    const line = ctx.state.doc.lineAt(n.from);
    const m = BLOCK_ID.exec(line.text);
    if (!m || ctx.revealed(line.from, line.to)) return [];
    return [hide.range(line.from + m.index, line.to)];
  },
};

/** Redraws the chips when the statuses (their colours) change. */
const refresher = ViewPlugin.fromClass(
  class {
    private readonly off: () => void;
    private dead = false;
    constructor(private readonly view: EditorView) {
      this.off = onTodoSettings(() => queueMicrotask(() => !this.dead && this.view.dispatch({ effects: refreshPreview.of(null) })));
    }
    destroy(): void {
      this.dead = true;
      this.off();
    }
  },
);

export const fieldFeature: PreviewFeature = { syntaxes: [fieldSyntax, taskIdSyntax], extensions: [refresher] };
