import { Decoration, WidgetType } from "@codemirror/view";
import type { Range } from "@codemirror/state";
import type { Syntax } from "../../../registry";
import { appState } from "../../../app-state";
import { noteDir } from "../note-path";

export interface ImageSpec {
  src: string;
  alt: string;
  width: string | null;
  align: "left" | "center" | "right" | null;
}

/**
 * Parses a strict `<img src width align alt>` tag: only these four attributes,
 * double-quoted, nothing else. Returns null for anything different.
 */
export function parseImgTag(text: string): ImageSpec | null {
  const m = /^<img((?:\s+(?:src|width|align|alt)="[^"<>]*")+)\s*\/?>$/.exec(text);
  if (!m) return null;
  const attrs = new Map<string, string>();
  for (const a of m[1].matchAll(/\s+(src|width|align|alt)="([^"]*)"/g)) {
    if (attrs.has(a[1])) return null;
    attrs.set(a[1], a[2]);
  }
  const src = attrs.get("src");
  if (!src) return null;
  const width = attrs.get("width") ?? null;
  if (width !== null && !/^\d{1,4}(px|%)?$/.test(width)) return null;
  const align = attrs.get("align") ?? null;
  if (align !== null && align !== "left" && align !== "center" && align !== "right") return null;
  return { src, alt: attrs.get("alt") ?? "", width, align };
}

/**
 * Resolves an image `src` against the note's directory. Returns the
 * vault-relative path, or null for remote/absolute sources and paths leaving the vault.
 */
export function resolveImagePath(src: string, dir: string): string | null {
  if (!src || /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(src) || src.startsWith("/") || src.startsWith("//")) return null;
  let p = src.replace(/[?#].*$/, "");
  try {
    p = decodeURIComponent(p);
  } catch {
    return null;
  }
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

/** Absolute filesystem path of a vault-relative path. */
export function absoluteImagePath(vaultRoot: string, rel: string): string {
  return vaultRoot.replace(/\/+$/, "") + "/" + rel;
}

/**
 * Maps an absolute path to a URL the webview may load, or null when images
 * cannot be shown. The Tauri asset protocol is not enabled in tauri.conf.json
 * (it cannot be scoped to the vault statically), so the default is null and a
 * placeholder is rendered. Wire `convertFileSrc` in here once it is enabled.
 */
let urlFor: (absPath: string) => string | null = () => null;

export function setImageUrlResolver(fn: (absPath: string) => string | null): () => void {
  const old = urlFor;
  urlFor = fn;
  return () => {
    urlFor = old;
  };
}

class ImageWidget extends WidgetType {
  constructor(
    readonly spec: ImageSpec,
    readonly dir: string,
    readonly vault: string | null,
  ) {
    super();
  }
  eq(o: ImageWidget): boolean {
    return o.spec.src === this.spec.src && o.spec.alt === this.spec.alt && o.spec.width === this.spec.width && o.spec.align === this.spec.align && o.dir === this.dir && o.vault === this.vault;
  }
  toDOM(): HTMLElement {
    const { src, alt, width, align } = this.spec;
    const wrap = document.createElement("span");
    wrap.className = "y-img" + (align ? ` y-img-${align}` : "");
    const rel = resolveImagePath(src, this.dir);
    const url = rel && this.vault ? urlFor(absoluteImagePath(this.vault, rel)) : null;
    if (url) {
      const img = document.createElement("img");
      img.src = url;
      img.alt = alt;
      if (width) img.style.width = /^\d+$/.test(width) ? `${width}px` : width;
      wrap.append(img);
    } else {
      const box = document.createElement("span");
      box.className = "y-img-missing";
      box.textContent = alt || src;
      box.title = src;
      wrap.append(box);
    }
    return wrap;
  }
  ignoreEvent(): boolean {
    return false;
  }
}

function widget(spec: ImageSpec, view: { dir: string }): ImageWidget {
  return new ImageWidget(spec, view.dir, appState.vault);
}

function place(from: number, to: number, w: ImageWidget, revealed: boolean): Range<Decoration>[] {
  if (revealed) return [Decoration.widget({ widget: w, side: 1 }).range(to)];
  return [Decoration.replace({ widget: w }).range(from, to)];
}

/** `![alt](path)`: markup replaced by the image unless its line is revealed (then the image follows it). */
export const imageSyntax: Syntax = {
  id: "image",
  nodes: ["Image"],
  decorate(n, ctx) {
    const url = n.node.getChild("URL");
    if (!url) return [];
    const marks = n.node.getChildren("LinkMark");
    const alt = marks.length >= 2 ? ctx.state.sliceDoc(marks[0].to, marks[1].from) : "";
    const spec: ImageSpec = { src: ctx.state.sliceDoc(url.from, url.to), alt, width: null, align: null };
    return place(n.from, n.to, widget(spec, { dir: noteDir(ctx.state) }), ctx.revealed(n.from, n.to));
  },
};

/** HTML `<img src width align alt>` (strict). */
export const htmlImageSyntax: Syntax = {
  id: "html-image",
  nodes: ["HTMLTag", "HTMLBlock"],
  decorate(n, ctx) {
    const spec = parseImgTag(ctx.state.sliceDoc(n.from, n.to));
    if (!spec) return [];
    return place(n.from, n.to, widget(spec, { dir: noteDir(ctx.state) }), ctx.revealed(n.from, n.to));
  },
};

export const imageSyntaxes: Syntax[] = [imageSyntax, htmlImageSyntax];
