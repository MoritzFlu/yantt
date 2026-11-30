import { Decoration, type EditorView, WidgetType } from "@codemirror/view";
import type { Range } from "@codemirror/state";
import type { Syntax } from "../../../registry";
import type { PreviewFeature } from "../feature";
import { hide } from "../helpers";

class BulletWidget extends WidgetType {
  eq(): boolean {
    return true;
  }
  toDOM(): HTMLElement {
    const s = document.createElement("span");
    s.className = "y-bullet";
    s.textContent = "•";
    return s;
  }
}
const bullet = Decoration.replace({ widget: new BulletWidget() });
const orderedMark = Decoration.mark({ class: "y-list-num" });

export const listMarkSyntax: Syntax = {
  id: "list-mark",
  nodes: ["ListMark"],
  decorate(n, ctx) {
    if (n.to <= n.from) return [];
    const list = n.node.parent?.parent; // ListMark < ListItem < (Bullet|Ordered)List
    if (list?.name === "OrderedList") return [orderedMark.range(n.from, n.to)];
    if (list?.name !== "BulletList" || ctx.revealed(n.from, n.to)) return [];
    return [bullet.range(n.from, n.to)];
  },
};

/** Toggles the task marker whose `[` is at the widget's position by one character. */
export function toggleTask(view: EditorView, markerFrom: number): boolean {
  const c = view.state.sliceDoc(markerFrom + 1, markerFrom + 2);
  if (view.state.sliceDoc(markerFrom, markerFrom + 1) !== "[" || (c !== " " && c !== "x" && c !== "X")) return false;
  view.dispatch({
    changes: { from: markerFrom + 1, to: markerFrom + 2, insert: c === " " ? "x" : " " },
    userEvent: "input",
  });
  return true;
}

class CheckboxWidget extends WidgetType {
  constructor(readonly checked: boolean) {
    super();
  }
  eq(o: CheckboxWidget): boolean {
    return o.checked === this.checked;
  }
  toDOM(view: EditorView): HTMLElement {
    const s = document.createElement("span");
    s.className = "y-task";
    s.setAttribute("role", "checkbox");
    s.setAttribute("aria-checked", String(this.checked));
    s.addEventListener("mousedown", (e) => {
      if (e.button !== 0) return;
      e.preventDefault();
      e.stopPropagation();
      toggleTask(view, view.posAtDOM(s));
    });
    return s;
  }
  /** The widget handles its own mousedown; everything else goes to the editor. */
  ignoreEvent(e: Event): boolean {
    return e.type === "mousedown";
  }
}
const checkboxes = [new CheckboxWidget(false), new CheckboxWidget(true)];
const taskDone = Decoration.mark({ class: "y-task-done" });

export const taskSyntax: Syntax = {
  id: "task-marker",
  nodes: ["TaskMarker"],
  decorate(n, ctx) {
    const out: Range<Decoration>[] = [];
    const checked = /^\[[xX]\]$/.test(ctx.state.sliceDoc(n.from, n.to));
    const task = n.node.parent;
    if (checked && task && task.to > n.to) out.push(taskDone.range(n.to, task.to));
    if (!ctx.revealed(n.from, n.to)) out.push(Decoration.replace({ widget: checkboxes[checked ? 1 : 0] }).range(n.from, n.to));
    return out;
  },
};

const quoteLine = Decoration.line({ class: "y-quote" });

export const blockquoteSyntax: Syntax = {
  id: "blockquote",
  nodes: ["Blockquote"],
  decorate(n, ctx) {
    const out: Range<Decoration>[] = [];
    const doc = ctx.state.doc;
    for (let l = doc.lineAt(n.from); ; l = doc.line(l.number + 1)) {
      out.push(quoteLine.range(l.from));
      if (l.to >= n.to || l.number >= doc.lines) break;
    }
    return out;
  },
};

export const quoteMarkSyntax: Syntax = {
  id: "quote-mark",
  nodes: ["QuoteMark"],
  decorate(n, ctx) {
    if (ctx.revealed(n.from, n.to)) return [];
    const line = ctx.state.doc.lineAt(n.from);
    const space = ctx.state.sliceDoc(n.to, n.to + 1) === " " && n.to < line.to ? 1 : 0;
    return [hide.range(n.from, n.to + space)];
  },
};

const hrLine = Decoration.line({ class: "y-hr" });

export const hrSyntax: Syntax = {
  id: "hr",
  nodes: ["HorizontalRule"],
  decorate(n, ctx) {
    if (ctx.revealed(n.from, n.to)) return [];
    return [hrLine.range(ctx.state.doc.lineAt(n.from).from)];
  },
};

class FenceLangWidget extends WidgetType {
  constructor(readonly lang: string) {
    super();
  }
  eq(o: FenceLangWidget): boolean {
    return o.lang === this.lang;
  }
  toDOM(): HTMLElement {
    const s = document.createElement("span");
    s.className = "y-fence-lang";
    s.textContent = this.lang;
    return s;
  }
}

const fenceLine = Decoration.line({ class: "y-fence-line" });

/**
 * A fenced code block shows no backticks while the selection is away: the opening fence line
 * becomes a subtle language label (or an empty small line), the closing fence an empty small
 * line. The raw fences come back with the cursor inside the block (D9). Decoration only.
 */
export const fencedCodeSyntax: Syntax = {
  id: "code-fence",
  nodes: ["FencedCode"],
  decorate(n, ctx) {
    if (ctx.revealed(n.from, n.to)) return [];
    const out: Range<Decoration>[] = [];
    const marks = n.node.getChildren("CodeMark");
    const info = n.node.getChild("CodeInfo");
    const open = marks[0];
    if (open && open.to > open.from) {
      out.push(fenceLine.range(ctx.state.doc.lineAt(open.from).from));
      const lang = info ? ctx.state.sliceDoc(info.from, info.to).trim() : "";
      if (info && lang) out.push(Decoration.replace({ widget: new FenceLangWidget(lang) }).range(open.from, info.to));
      else out.push(hide.range(open.from, open.to));
    }
    const close = marks.length > 1 ? marks[marks.length - 1] : undefined;
    if (close && close.to > close.from && close.from > (open?.to ?? 0)) {
      out.push(fenceLine.range(ctx.state.doc.lineAt(close.from).from));
      out.push(hide.range(close.from, close.to));
    }
    return out;
  },
};

/** Lists, task checkboxes, blockquotes, horizontal rules and code fences. */
export const structureFeature: PreviewFeature = {
  syntaxes: [listMarkSyntax, taskSyntax, blockquoteSyntax, quoteMarkSyntax, hrSyntax, fencedCodeSyntax],
};
