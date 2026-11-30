// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { ensureSyntaxTree } from "@codemirror/language";
import { createEditor, setNotePath } from "../src/editor/editor-view";
import { blockDecorations } from "../src/editor/preview/block";
import { resolveImagePath, setImageUrlResolver } from "../src/editor/preview/syntax/images";
import { appState } from "../src/app-state";
import type { DocMeta } from "../src/gen";

const meta = { eol: "lf", bom: false } as unknown as DocMeta;
const views: EditorView[] = [];
let asked: string[] = [];
let restore: () => void;

beforeEach(() => {
  asked = [];
  appState.vault = "/v";
  restore = setImageUrlResolver((p) => {
    asked.push(p);
    return "asset://" + p;
  });
});
afterEach(() => {
  restore();
  appState.vault = null;
  while (views.length) views.pop()!.destroy();
});

function mk(text: string, path = "notes/n.md"): EditorView {
  const v = createEditor(document.body.appendChild(document.createElement("div")), text, meta, () => {}, path);
  views.push(v);
  ensureSyntaxTree(v.state, v.state.doc.length, 5000);
  v.dispatch({ selection: EditorSelection.cursor(v.state.doc.length) });
  return v;
}
const blocks = (v: EditorView): number => blockDecorations(v.state).size;

describe("image path resolution", () => {
  it("stays inside the vault", () => {
    expect(resolveImagePath("assets/p.png", "notes")).toBe("notes/assets/p.png");
    for (const bad of [
      "../../x.png",
      "a/../../../x.png",
      "%2e%2e/%2e%2e/x.png",
      "a/..%2f..%2f..%2fx.png",
      "..\\x.png",
      "a%00.png",
      "/etc/passwd",
      "//host/x.png",
      "file:///etc/passwd",
      "data:image/png;base64,AAAA",
      "http://h/x.png",
      "https://h/x.png",
      "",
    ]) {
      expect(resolveImagePath(bad, "notes"), bad).toBeNull();
    }
  });
});

describe("images in the editor", () => {
  it("resolves against vault root and note dir", () => {
    const v = mk("![x](assets/p.png)\n\ntext");
    expect(new Set(asked)).toEqual(new Set(["/v/notes/assets/p.png"]));
    expect(v.dom.querySelector("img")?.getAttribute("src")).toBe("asset:///v/notes/assets/p.png");
  });

  it("refuses escapes: no URL requested, placeholder shown", () => {
    const v = mk("![x](../../secret.png)\n\n![y](../../../etc/passwd)\n\nend");
    expect(asked).toEqual([]);
    expect(v.dom.querySelector("img")).toBeNull();
    expect(v.dom.querySelectorAll(".y-img-missing")).toHaveLength(2);
  });

  it("does not load remote images and says so", () => {
    const v = mk("![r](https://example.com/a.png)\n\n<img src=\"http://example.com/b.png\">\n\nend");
    expect(asked).toEqual([]);
    expect(v.dom.querySelector("img")).toBeNull();
    const boxes = [...v.dom.querySelectorAll(".y-img-remote")];
    expect(boxes).toHaveLength(2);
    expect(boxes[0]!.textContent).toContain("remote image");
  });

  it("an image alone in its paragraph is a block widget, an inline one stays inline", () => {
    const alone = mk("![x](a.png)\n\nend");
    expect(blocks(alone)).toBe(1);
    expect(alone.dom.querySelector("div.y-img-block")).not.toBeNull();
    const inline = mk("see ![x](a.png) here\n\nend");
    expect(blocks(inline)).toBe(0);
    expect(inline.dom.querySelector("span.y-img")).not.toBeNull();
  });

  it("an HTML img alone is a block widget with an estimated height", () => {
    const v = mk('<img src="a.png" width="300">\n\n<img src="b.png">\n\nend');
    expect(blocks(v)).toBe(2);
    const heights: number[] = [];
    blockDecorations(v.state).between(0, v.state.doc.length, (_f, _t, d) => {
      heights.push((d.spec.widget as { estimatedHeight: number }).estimatedHeight);
    });
    expect(heights).toEqual([300, 200]);
  });

  it("revealing the line shows the source (document unchanged)", () => {
    const doc = "![x](a.png)\n\nend";
    const v = mk(doc);
    v.dispatch({ selection: EditorSelection.cursor(3) });
    expect(blocks(v)).toBe(0);
    expect(v.state.sliceDoc()).toBe(doc);
  });

  it("notePath is reconfigurable: a rename re-resolves images", () => {
    const v = mk("![x](p.png)\n\nend", "a/n.md");
    expect(new Set(asked)).toEqual(new Set(["/v/a/p.png"]));
    setNotePath(v, "b/c/n.md");
    expect(asked.at(-1)).toBe("/v/b/c/p.png");
    expect(v.dom.querySelector("img")?.getAttribute("src")).toBe("asset:///v/b/c/p.png");
  });
});

describe("2.18 images of an editor built before the notes folder is known", () => {
  it("show the image once the folder becomes known (and once the resolver is installed)", async () => {
    appState.vault = null;
    const v = mk("# T\n\n![fig](assets/fig.png)\n\nend\n", "n.md");
    const img = (): string[] => [...v.dom.querySelectorAll<HTMLImageElement>(".y-img img:not(.cm-widgetBuffer)")].map((i) => i.src);
    expect(img()).toEqual([]);
    expect(v.dom.querySelector(".y-img-missing")).not.toBeNull();
    appState.vault = "/v";
    await Promise.resolve();
    expect(img()).toEqual(["asset:///v/assets/fig.png"]);
    // The URL resolver arriving later has the same effect.
    restore();
    appState.vault = "/w";
    await Promise.resolve();
    expect(v.dom.querySelector(".y-img-missing")).not.toBeNull();
    restore = setImageUrlResolver((p) => "asset://" + p);
    await Promise.resolve();
    expect(img()).toEqual(["asset:///w/assets/fig.png"]);
  });
});

describe("2.18 a plot image that did not exist when the note opened", () => {
  it("gets a fresh URL when its folder changes on disk or a plot finished", async () => {
    const { emitCoreEvent } = await import("../src/ipc");
    const v = mk("# T\n\n![fig](assets/fig.png)\n\nend\n", "n.md");
    const src = (): string | undefined => v.dom.querySelector<HTMLImageElement>(".y-img img:not(.cm-widgetBuffer)")?.src;
    expect(src()).toBe("asset:///v/assets/fig.png");
    emitCoreEvent({ type: "dirChanged", data: { dir: "other" } });
    await Promise.resolve();
    expect(src()).toBe("asset:///v/assets/fig.png"); // an unrelated folder: untouched
    emitCoreEvent({ type: "dirChanged", data: { dir: "assets" } });
    await Promise.resolve();
    const first = src();
    expect(first).toMatch(/^asset:\/\/\/v\/assets\/fig\.png\?v=\d+$/);
    emitCoreEvent({ type: "plotsChanged", data: { note: "n.md" } });
    await Promise.resolve();
    expect(src()).not.toBe(first);
  });
});
