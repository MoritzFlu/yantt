import { Decoration, EditorView } from "@codemirror/view";
import { syntaxTree } from "@codemirror/language";
import type { Extension, Range } from "@codemirror/state";
import type { SyntaxNode } from "@lezer/common";
import type { Hover, Syntax } from "../../../registry";
import { noteDir } from "../note-path";
import type { PreviewFeature } from "../feature";
import { children, hide } from "../helpers";

const linkMark = Decoration.mark({ class: "y-link" });

/** `[text](url)` shows only the text; `[text][ref]` likewise. */
export const linkSyntax: Syntax = {
  id: "link",
  nodes: ["Link"],
  decorate(n, ctx) {
    const marks = children(n, "LinkMark");
    if (marks.length < 2 || marks[0].to - marks[0].from !== 1 || marks[1].to - marks[1].from !== 1) return [];
    const out: Range<Decoration>[] = [];
    if (marks[1].from > marks[0].to) out.push(linkMark.range(marks[0].to, marks[1].from));
    if (!ctx.revealed(n.from, n.to)) {
      out.push(hide.range(marks[0].from, marks[0].to));
      if (n.to > marks[1].from) out.push(hide.range(marks[1].from, n.to));
    }
    return out;
  },
};

/** `<http://x>` hides the angle brackets; bare URLs are styled. */
export const autolinkSyntax: Syntax = {
  id: "autolink",
  nodes: ["Autolink", "URL"],
  decorate(n, ctx) {
    if (n.name === "URL") {
      const p = n.node.parent?.name;
      if (p === "Link" || p === "Image" || p === "Autolink" || p === "LinkReference") return [];
      return n.to > n.from ? [linkMark.range(n.from, n.to)] : [];
    }
    const url = n.node.getChild("URL");
    if (!url) return [];
    const out: Range<Decoration>[] = [linkMark.range(url.from, url.to)];
    if (!ctx.revealed(n.from, n.to)) {
      if (url.from > n.from) out.push(hide.range(n.from, url.from));
      if (n.to > url.to) out.push(hide.range(url.to, n.to));
    }
    return out;
  },
};

/** Destination of a Link / Autolink / URL node, if any. */
export function linkUrl(node: SyntaxNode, doc: { sliceString(from: number, to: number): string }): string | null {
  const u = node.name === "URL" ? node : node.getChild("URL");
  return u ? doc.sliceString(u.from, u.to) : null;
}

export const linkHover: Hover = {
  id: "link-hover",
  nodes: ["Link", "Autolink", "URL"],
  render(node, view) {
    const url = linkUrl(node.node, view.state.doc);
    if (!url) return null;
    const el = document.createElement("div");
    el.className = "y-hover-link";
    const u = document.createElement("div");
    u.textContent = url;
    const hint = document.createElement("div");
    hint.className = "y-hover-hint";
    hint.textContent = "Ctrl+click to open";
    el.append(u, hint);
    return el;
  },
};

const SCHEME = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;

/**
 * Vault-relative path of an internal Markdown link, or null for external links,
 * anchors and anything leaving the vault. `dir` is the note's directory
 * ("" for the vault root).
 */
export function internalNoteTarget(url: string, dir: string): string | null {
  if (!url || url.startsWith("#") || url.startsWith("//") || url.startsWith("/") || SCHEME.test(url)) return null;
  let p = url.replace(/[?#].*$/, "");
  try {
    p = decodeURIComponent(p);
  } catch {
    return null;
  }
  if (!/\.md$/i.test(p)) return null;
  const out = dir ? dir.split("/") : [];
  for (const seg of p.split("/")) {
    if (seg === "" || seg === ".") continue;
    if (seg === "..") {
      if (out.length === 0) return null;
      out.pop();
    } else out.push(seg);
  }
  return out.length ? out.join("/") : null;
}

let opener: (path: string) => void = (path) => {
  void import("../../../views/editor").then((m) => m.openNote(path));
};

/** Replaces how internal links are opened (tests). */
export function setNoteOpener(fn: (path: string) => void): () => void {
  const old = opener;
  opener = fn;
  return () => {
    opener = old;
  };
}

/** Link target at `pos`: the nearest Link / Autolink / URL ancestor's destination. */
export function linkAt(view: EditorView, pos: number): string | null {
  for (let n: SyntaxNode | null = syntaxTree(view.state).resolveInner(pos, 1); n; n = n.parent) {
    if (n.name === "Link" || n.name === "Autolink" || n.name === "URL") return linkUrl(n, view.state.doc);
  }
  return null;
}

/** Ctrl/Cmd+click opens internal `.md` links; external links only show their hover. */
const domEvents: Extension = EditorView.domEventHandlers({
  mousedown(e, view) {
    if (!(e.ctrlKey || e.metaKey) || e.button !== 0) return false;
    const pos = view.posAtCoords({ x: e.clientX, y: e.clientY });
    if (pos == null) return false;
    const url = linkAt(view, pos);
    if (!url) return false;
    const target = internalNoteTarget(url, noteDir(view.state));
    if (!target) return false;
    e.preventDefault();
    opener(target);
    return true;
  },
});

/** Links: styled text, URL hover, Ctrl/Cmd+click on internal links. */
export const linkFeature: PreviewFeature = {
  syntaxes: [linkSyntax, autolinkSyntax],
  hovers: [linkHover],
  extensions: [domEvents],
};
