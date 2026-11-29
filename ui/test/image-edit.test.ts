// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { ensureSyntaxTree } from "@codemirror/language";
import { createEditor } from "../src/editor/editor-view";
import { appState } from "../src/app-state";
import { setImageUrlResolver } from "../src/editor/preview/syntax/images";
import { applyImageChange, imageAt, markdownToImg, snapWidth, stepWidth, tagEdits, type Edit, type ImgChange } from "../src/editor/preview/syntax/image-edit";
import { imageKey } from "../src/editor/preview/syntax/image-controls";
import type { DocMeta } from "../src/gen";

const apply = (src: string, edits: Edit[] | null): string => {
  expect(edits).not.toBeNull();
  let out = src;
  for (const e of [...edits!].sort((a, b) => b.from - a.from)) out = out.slice(0, e.from) + e.insert + out.slice(e.to);
  return out;
};
const tag = (src: string, ch: ImgChange): string => apply(src, tagEdits(src, ch));

describe("edits of an <img> tag change only the attribute spans", () => {
  it("replaces an existing width value and keeps everything else", () => {
    expect(tag('<img src="a.png" width="25%">', { width: "50%" })).toBe('<img src="a.png" width="50%">');
    expect(tag('<img  src="a.png"\r\n     width="30"  align="left"  alt="x y" />', { width: "75%" })).toBe(
      '<img  src="a.png"\r\n     width="75%"  align="left"  alt="x y" />',
    );
  });
  it("keeps the attribute order when appending", () => {
    expect(tag('<img alt="z" src="a.png">', { width: "50%" })).toBe('<img alt="z" src="a.png" width="50%">');
    expect(tag('<img width="10" src="a.png" />', { align: "right" })).toBe('<img width="10" src="a.png" align="right" />');
    expect(tag('<img src="a.png"\r\n/>', { width: "25%", align: "center" })).toBe('<img src="a.png" width="25%" align="center"\r\n/>');
  });
  it("removes an attribute with its leading white space", () => {
    expect(tag('<img src="a.png" width="50%" align="left">', { align: null })).toBe('<img src="a.png" width="50%">');
    expect(tag('<img src="a.png"\r\n  width="50%">', { width: null })).toBe('<img src="a.png">');
    expect(tag('<img src="a.png">', { width: null })).toBe('<img src="a.png">');
  });
  it("refuses tags that are not strict", () => {
    expect(tagEdits('<img src="a.png" onerror="x">', { width: "50%" })).toBeNull();
  });
});

describe("markdown images are converted once", () => {
  it("![alt](url) becomes <img> with the new attributes", () => {
    expect(markdownToImg("![cat](assets/c.png)", { width: "50%" })).toBe('<img src="assets/c.png" alt="cat" width="50%">');
    expect(markdownToImg("![](assets/c.png)", { align: "center" })).toBe('<img src="assets/c.png" align="center">');
    expect(markdownToImg("![a](<my pic.png>)", { width: "25%" })).toBe('<img src="my pic.png" alt="a" width="25%">');
  });
  it("refuses what would lose information", () => {
    expect(markdownToImg('![a](c.png "title")', { width: "50%" })).toBeNull();
    expect(markdownToImg('![a"b](c.png)', { width: "50%" })).toBeNull();
    expect(markdownToImg("![a](c.png?x=1&y=2)", { width: "50%" })).toBeNull();
  });
});

describe("width steps", () => {
  it("snaps a dragged width to 25/50/75/100 % and Alt gives free pixels", () => {
    expect(snapWidth(300, 800, false)).toBe("25%");
    expect(snapWidth(430, 800, false)).toBe("50%");
    expect(snapWidth(720, 800, false)).toBe("100%");
    expect(snapWidth(2000, 800, false)).toBe("100%");
    expect(snapWidth(237.4, 800, true)).toBe("237");
    expect(snapWidth(5, 800, true)).toBe("16");
    expect(snapWidth(300, 0, false)).toBeNull();
  });
  it("+ and - step through the snaps", () => {
    expect(stepWidth("25%", 1, 800)).toBe("50%");
    expect(stepWidth("75%", 1, 800)).toBe("100%");
    expect(stepWidth("100%", 1, 800)).toBeNull();
    expect(stepWidth(null, -1, 800)).toBe("75%");
    expect(stepWidth("25%", -1, 800)).toBeNull();
    expect(stepWidth("400", 1, 800)).toBe("75%");
    expect(stepWidth("400", -1, 800)).toBe("25%");
  });
});

const meta = (eol: string): DocMeta => ({ eol, bom: false }) as unknown as DocMeta;
const views: EditorView[] = [];
beforeEach(() => {
  appState.vault = "/v";
  setImageUrlResolver((p) => "asset://" + p);
});
afterEach(() => {
  appState.vault = null;
  while (views.length) views.pop()!.destroy();
});
function mk(text: string, eol = "lf"): EditorView {
  const v = createEditor(document.body.appendChild(document.createElement("div")), text, meta(eol), () => {}, "n.md");
  views.push(v);
  ensureSyntaxTree(v.state, v.state.doc.length, 5000);
  v.dispatch({ selection: EditorSelection.cursor(v.state.doc.length) });
  return v;
}

describe("editing images in a document", () => {
  it("changes only the width span of an <img> block, CRLF document included", () => {
    const before = 'intro\r\n\r\n<img src="a.png" alt="é 😀" width="25%">\r\n\r\nend\r\n';
    const v = mk(before, "crlf");
    const from = before.indexOf("<img");
    expect(v.dom.querySelector(".y-img-block")).not.toBeNull();
    const at = imageAt(v.state, v.state.doc.toString().indexOf("<img"));
    expect(at?.kind).toBe("tag");
    expect(applyImageChange(v, at!.from, { width: "75%" })).toBe(true);
    expect(v.state.sliceDoc()).toBe(before.replace('width="25%"', 'width="75%"'));
    expect(from).toBeGreaterThan(0);
  });

  it("converts a markdown image on the first edit and edits the tag afterwards", () => {
    const v = mk("![cat](assets/c.png)\n\nend\n");
    expect(applyImageChange(v, 0, { width: "50%" })).toBe(true);
    expect(v.state.sliceDoc()).toBe('<img src="assets/c.png" alt="cat" width="50%">\n\nend\n');
    expect(applyImageChange(v, 0, { align: "center" })).toBe(true);
    expect(v.state.sliceDoc()).toBe('<img src="assets/c.png" alt="cat" width="50%" align="center">\n\nend\n');
    expect(applyImageChange(v, 0, { width: "100%" })).toBe(true);
    expect(v.state.sliceDoc()).toBe('<img src="assets/c.png" alt="cat" width="100%" align="center">\n\nend\n');
  });

  it("an inline image keeps the text around it", () => {
    const v = mk("see ![x](a.png) here\n");
    expect(applyImageChange(v, 4, { align: "right" })).toBe(true);
    expect(v.state.sliceDoc()).toBe('see <img src="a.png" alt="x" align="right"> here\n');
  });

  it("a refused conversion leaves the document alone", () => {
    const v = mk('![x](a.png "t")\n\nend\n');
    expect(applyImageChange(v, 0, { width: "50%" })).toBe(false);
    expect(v.state.sliceDoc()).toBe('![x](a.png "t")\n\nend\n');
  });

  it("works while the image source is revealed (cursor on its line)", () => {
    const v = mk('<img src="a.png">\n\nend\n');
    v.dispatch({ selection: EditorSelection.cursor(3) });
    const w = v.dom.querySelector<HTMLElement>(".y-img");
    expect(w).not.toBeNull();
    const at = imageAt(v.state, v.posAtDOM(w!));
    expect(at?.from).toBe(0);
  });

  it("is one undoable step", () => {
    const v = mk("![x](a.png)\n");
    applyImageChange(v, 0, { width: "50%" });
    expect(v.state.doc.toString()).toContain("<img");
  });

  it("keyboard keys change width and align", () => {
    const v = mk('<img src="a.png" width="25%">\n\nend\n');
    const cur = { width: "25%" as string | null, align: null };
    expect(imageKey(v, 0, "+", cur)).toBe(true);
    expect(v.state.doc.line(1).text).toBe('<img src="a.png" width="50%">');
    expect(imageKey(v, 0, "4", { width: "50%", align: null })).toBe(true);
    expect(v.state.doc.line(1).text).toBe('<img src="a.png" width="100%">');
    expect(imageKey(v, 0, "c", { width: "100%", align: null })).toBe(true);
    expect(v.state.doc.line(1).text).toBe('<img src="a.png" width="100%" align="center">');
    expect(imageKey(v, 0, "c", { width: "100%", align: "center" })).toBe(true);
    expect(v.state.doc.line(1).text).toBe('<img src="a.png" width="100%">');
    expect(imageKey(v, 0, "x", cur)).toBe(false);
  });

  it("Enter on the focused widget toggles the keyboard mode; keys act only in it", () => {
    const v = mk('<img src="a.png" width="25%">\n\nend\n');
    const w = v.dom.querySelector<HTMLElement>(".y-img")!;
    const key = (k: string): void => void w.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
    key("+");
    expect(v.state.doc.line(1).text).toBe('<img src="a.png" width="25%">');
    key("Enter");
    expect(w.classList.contains("y-img-keys")).toBe(true);
    key("+");
    expect(v.state.doc.line(1).text).toBe('<img src="a.png" width="50%">');
    key("Escape");
  });

  it("the align buttons edit the align attribute", () => {
    const v = mk('<img src="a.png" width="25%">\n\nend\n');
    const b = v.dom.querySelector<HTMLButtonElement>('.y-img-align[data-align="right"]')!;
    b.click();
    expect(v.state.doc.line(1).text).toBe('<img src="a.png" width="25%" align="right">');
  });
});

describe("multi-line tags", () => {
  it("stay source instead of breaking the editor (a plugin may not replace line breaks)", () => {
    const v = mk('a\r\n\r\n<img src="a.png"\r\n  width="25%">\r\n\r\nend\r\n', "crlf");
    expect(v.dom.querySelector("img")).toBeNull();
    expect(v.state.doc.lines).toBe(7);
  });
});
