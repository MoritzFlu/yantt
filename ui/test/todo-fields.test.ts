// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { createEditor } from "../src/editor/editor-view";
import { buildDecorations } from "../src/editor/preview/engine";
import { livePreview } from "../src/editor/preview";
import { setTodoSettings } from "../src/todo/settings";
import type { DocMeta } from "../src/gen";
import { SETTINGS } from "./support/todo-fake";

const meta = { eol: "lf", bom: false } as unknown as DocMeta;
const views: EditorView[] = [];
function mk(text: string, sel?: number): EditorView {
  livePreview();
  const v = createEditor(document.body.appendChild(document.createElement("div")), text, meta, () => {});
  views.push(v);
  ensureSyntaxTree(v.state, v.state.doc.length, 5000);
  v.dispatch({ selection: EditorSelection.cursor(Math.min(sel ?? Infinity, v.state.doc.length)) });
  return v;
}
afterEach(() => {
  while (views.length) views.pop()!.destroy();
});

interface R {
  from: number;
  to: number;
  cls: string;
  style: string;
  replace: boolean;
  widget: { key: string; value: string; colour: string | null } | null;
}
function ranges(v: EditorView): R[] {
  const b = buildDecorations(v.state, [{ from: 0, to: v.state.doc.length }]);
  const out: R[] = [];
  for (const it = b.decorations.iter(); it.value; it.next()) {
    const spec = it.value.spec as { class?: string; attributes?: { style?: string }; widget?: { key: string; value: string; colour: string | null } };
    out.push({ from: it.from, to: it.to, cls: spec.class ?? "", style: spec.attributes?.style ?? "", replace: !!it.value.point && it.to > it.from, widget: spec.widget ?? null });
  }
  return out;
}

const DOC = "# Paper\n\n- [ ] Re-run gPTP [status:: in-progress] [scheduled:: 2026-11-29]\n- [ ] Ask Max [due:: 2026-12-03]\n\nlast";
const at = (needle: string): number => DOC.indexOf(needle);

function nodes(v: EditorView, name: string): string[] {
  const out: string[] = [];
  syntaxTree(v.state).iterate({ enter: (n) => void (n.name === name && out.push(v.state.sliceDoc(n.from, n.to))) });
  return out;
}

describe("task block ids in live preview", () => {
  const ID_DOC = "- [ ] Re-run gPTP [status:: in-progress] ^t-k3x7ab\n  detail ^t-aaaaaa\n- [ ] no id\n- [ ] odd ^t-short\n- [ ] sub\n  - [ ] nested ^t-bbbbbb\n\nlast";
  const hidden = (v: EditorView) => ranges(v).filter((x) => x.replace && !x.widget).map((x) => ID_DOC.slice(x.from, x.to));

  it("are hidden (the document text is untouched), only at the end of a task's first line", () => {
    const v = mk(ID_DOC, ID_DOC.length);
    expect(hidden(v)).toEqual([" ^t-k3x7ab", " ^t-bbbbbb"]);
    expect(v.state.doc.toString()).toBe(ID_DOC);
  });

  it("come back as source while the selection touches the line (D9)", () => {
    const v = mk(ID_DOC, ID_DOC.indexOf("gPTP"));
    expect(hidden(v)).toEqual([" ^t-bbbbbb"]);
    expect(v.state.doc.toString()).toBe(ID_DOC);
  });
});

describe("inline fields in live preview", () => {
  it("render as chips (a status shows only its value); the raw text is replaced, not changed", () => {
    setTodoSettings(SETTINGS);
    const v = mk(DOC);
    const w = ranges(v).filter((x) => x.widget && x.widget.key);
    expect(w.map((x) => DOC.slice(x.from, x.to))).toEqual(["[status:: in-progress]", "[scheduled:: 2026-11-29]", "[due:: 2026-12-03]"]);
    expect(w[0]!.widget).toMatchObject({ key: "status", value: "in-progress", colour: "blue" });
    expect(w[1]!.widget).toMatchObject({ key: "scheduled", value: "2026-11-29", colour: null });
    const dom = w[0]!.widget as unknown as { toDOM(): HTMLElement };
    const el = dom.toDOM();
    expect(el.textContent).toBe("in-progress");
    expect(el.style.getPropertyValue("--chip")).toBe("var(--y-task-blue)");
    const plain = (w[1]!.widget as unknown as { toDOM(): HTMLElement }).toDOM();
    expect(plain.textContent).toBe("scheduled 2026-11-29");
    expect(plain.className).toBe("y-field");
  });

  it("the raw text is revealed on the lines the selection touches (D9)", () => {
    setTodoSettings(SETTINGS);
    const v = mk(DOC, at("Re-run"));
    const fields = ranges(v).filter((x) => x.cls.includes("y-field"));
    expect(fields.map((x) => DOC.slice(x.from, x.to))).toEqual(["[status:: in-progress]", "[scheduled:: 2026-11-29]"]);
    expect(fields[0]!.cls).toContain("y-field-status");
    expect(fields[0]!.style).toBe("--chip: var(--y-task-blue)");
    // The other task line still shows chips.
    expect(ranges(v).filter((x) => x.widget && x.widget.key === "due")).toHaveLength(1);
  });

  it("are not parsed as links: one InlineField node each, no Link, no link styling", () => {
    const v = mk(DOC);
    expect(nodes(v, "Link")).toEqual([]);
    expect(nodes(v, "InlineField")).toEqual(["[status:: in-progress]", "[scheduled:: 2026-11-29]", "[due:: 2026-12-03]"]);
    expect(ranges(v).filter((x) => x.cls.includes("y-link"))).toEqual([]);
    // Real links on a task line still are links.
    const w = mk("- [ ] see [docs](https://x.org) and [ref] [due:: 2026-12-03]\n\nlast");
    expect(nodes(w, "Link")).toEqual(["[docs](https://x.org)", "[ref]"]);
    expect(nodes(w, "InlineField")).toEqual(["[due:: 2026-12-03]"]);
    expect(ranges(w).filter((x) => x.cls.includes("y-link"))).toHaveLength(2);
  });

  it("only well-formed fields: keys are words, values stay inside one bracket pair", () => {
    const v = mk("- [ ] a [key::value] [two words:: x] [k:: a [b] c] [:: x] [k:: open\n\nlast");
    expect(nodes(v, "InlineField")).toEqual(["[key::value]"]);
  });

  it("a status chip takes the colour of its status; unknown statuses stay neutral", () => {
    setTodoSettings({ ...SETTINGS, statuses: [{ name: "parked", category: "active", color: "purple", key: null }, ...SETTINGS.statuses] });
    const v = mk("- [ ] a [status:: parked]\n- [ ] b [status:: nonsense]\n\nlast");
    const w = ranges(v).filter((x) => x.widget && x.widget.key);
    expect(w[0]!.widget!.colour).toBe("purple");
    expect(w[1]!.widget!.colour).toBeNull();
    expect((w[1]!.widget as unknown as { toDOM(): HTMLElement }).toDOM().textContent).toBe("nonsense");
  });

  it("never change the document text, whatever the selection does", () => {
    const v = mk(DOC);
    for (const pos of [0, at("Re-run"), at("[due"), DOC.length]) {
      v.dispatch({ selection: EditorSelection.cursor(pos) });
      ranges(v);
      expect(v.state.doc.toString()).toBe(DOC);
    }
  });

  it("`[a:: b]` in a paragraph is a chip too, as well as a bare `key:: value` line", () => {
    const v = mk("some text [key:: value]\n\nstatus:: active\n\n- [ ] t [key:: value]\n\nlast");
    expect(ranges(v).filter((x) => x.widget && x.widget.key)).toHaveLength(3);
    expect(nodes(v, "InlineField")).toEqual(["[key:: value]", "status:: active", "[key:: value]"]);
  });

  it("`std::vector` and a mid-line `a:: b` are not fields", () => {
    const v = mk("std::vector is a type\n\nsee a:: b here\n\nlast");
    expect(nodes(v, "InlineField")).toEqual([]);
  });

  it("[std::vector](url) and reference links stay links, on task lines and elsewhere", () => {
    const v = mk("see [std::vector](https://x.org) and [a::b][ref]\n\n- [ ] use [std::map](u) and [k::v][r] [due:: 2026-12-03]\n\n[ref]: https://y.org\n\nlast");
    expect(nodes(v, "InlineField")).toEqual(["[due:: 2026-12-03]"]);
    expect(nodes(v, "Link").sort()).toEqual(["[a::b][ref]", "[k::v][r]", "[std::map](u)", "[std::vector](https://x.org)"]);
  });

  it("a field in a plain list item is claimed too", () => {
    const v = mk("- plain item [key:: value]\n\nlast");
    expect(nodes(v, "InlineField")).toEqual(["[key:: value]"]);
  });

  it("a done task keeps its fields as chips too", () => {
    const v = mk("- [x] done [status:: done] [done:: 2026-11-27]\n\nlast");
    expect(ranges(v).filter((x) => x.widget && x.widget.key)).toHaveLength(2);
    expect(ranges(v).filter((x) => x.cls.includes("y-link"))).toEqual([]);
  });
});
