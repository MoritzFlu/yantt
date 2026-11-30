import { Decoration, type EditorView, ViewPlugin, WidgetType, keymap } from "@codemirror/view";
import { Prec } from "@codemirror/state";
import { onVaultChange } from "../../../app-state";
import { onCoreEvent } from "../../../ipc";
import { refreshPreview } from "../refresh";
import { attachImageControls, enterImageMode } from "./image-controls";
import type { EditorState, Range } from "@codemirror/state";
import type { SyntaxNodeRef } from "@lezer/common";
import type { BlockSyntax, Syntax } from "../../../registry";
import type { PreviewFeature } from "../feature";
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
  if (/[\\\0]/.test(p)) return null;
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

/** True for http(s) sources: never loaded (the CSP allows no remote images), shown as a placeholder. */
export function isRemoteImage(src: string): boolean {
  return /^https?:\/\//i.test(src);
}

/**
 * Maps an absolute path to a URL the webview may load, or null when images
 * cannot be shown (tests, no backend). In the app this is `convertFileSrc`
 * (see bridge.ts); the asset protocol scope covers the notes folders opened in this session (Tauri resolves symlinks first).
 */
let urlFor: (absPath: string) => string | null = () => null;

const resolverSubs = new Set<() => void>();

/**
 * Per folder, how often it changed on disk. The webview remembers a failed or old load of an image URL
 * (a plot image that did not exist yet stays broken after the plot ran), so every change of the folder
 * gives its images a new query string.
 */
const folderVersions = new Map<string, number>();
let allVersion = 0;
let eventsInstalled = false;

function installImageEvents(): void {
  if (eventsInstalled) return;
  eventsInstalled = true;
  onCoreEvent((e) => {
    if (e.type === "dirChanged") {
      const dir = e.data.dir ?? "";
      folderVersions.set(dir, (folderVersions.get(dir) ?? 0) + 1);
    } else if (e.type === "plotsChanged") allVersion++;
    else return;
    for (const f of [...resolverSubs]) f();
  });
}

/** Version of the image at vault-relative `rel` (0 until its folder changed). */
function imageVersion(rel: string): number {
  const dir = rel.includes("/") ? rel.slice(0, rel.lastIndexOf("/")) : "";
  return allVersion + (folderVersions.get(dir) ?? 0);
}

function versioned(url: string | null, rel: string): string | null {
  const v = imageVersion(rel);
  return url && v > 0 ? `${url}${url.includes("?") ? "&" : "?"}v=${v}` : url;
}

export function setImageUrlResolver(fn: (absPath: string) => string | null): () => void {
  const old = urlFor;
  urlFor = fn;
  for (const f of [...resolverSubs]) f();
  return () => {
    urlFor = old;
  };
}

class ImageWidget extends WidgetType {
  /** Identity for eq(): everything that changes what is drawn. */
  private readonly key: string;
  /** What the image loads from; null when it cannot be shown (yet). */
  private readonly url: string | null;
  constructor(
    readonly spec: ImageSpec,
    readonly dir: string,
    readonly vault: string | null,
    readonly block = false,
  ) {
    super();
    const rel = resolveImagePath(spec.src, dir);
    this.url = rel && vault ? versioned(urlFor(absoluteImagePath(vault, rel)), rel) : null;
    this.key = [spec.src, spec.alt, spec.width, spec.align, dir, vault, block, this.url].join("\0");
  }
  /** Height assumed for an unrendered block image: the width attribute (px) or 200. */
  get estimatedHeight(): number {
    if (!this.block) return -1;
    const w = this.spec.width && /^\d+(px)?$/.test(this.spec.width) ? parseInt(this.spec.width, 10) : 0;
    return w > 0 ? w : 200;
  }
  eq(o: ImageWidget): boolean {
    return o.key === this.key;
  }
  toDOM(view: EditorView): HTMLElement {
    const { src, alt, width, align } = this.spec;
    const wrap = document.createElement(this.block ? "div" : "span");
    wrap.className = "y-img" + (this.block ? " y-img-block" : "") + (align ? ` y-img-${align}` : "");
    const url = this.url;
    if (url) {
      const img = document.createElement("img");
      img.src = url;
      img.alt = alt;
      if (width && /%$/.test(width)) {
        // A percentage is of the text column: the wrapper takes it, the image fills the wrapper.
        wrap.style.width = width;
        img.style.width = "100%";
      } else if (width) img.style.width = /^\d+$/.test(width) ? `${width}px` : width;
      wrap.append(img);
      attachImageControls(view, wrap, img, { width, align });
    } else {
      const box = document.createElement("span");
      box.className = "y-img-missing";
      const remote = isRemoteImage(src);
      box.textContent = (alt || src) + (remote ? " (remote image)" : "");
      box.title = remote ? `${src}\nRemote images are not loaded` : src;
      if (remote) box.classList.add("y-img-remote");
      wrap.append(box);
    }
    return wrap;
  }
  ignoreEvent(): boolean {
    return false;
  }
}

function widget(spec: ImageSpec, view: { dir: string }, block = false): ImageWidget {
  return new ImageWidget(spec, view.dir, appState.vault, block);
}

/** The markdown `Image` node as an ImageSpec, or null if it has no URL. */
function markdownImageSpec(n: SyntaxNodeRef, state: EditorState): ImageSpec | null {
  const url = n.node.getChild("URL");
  if (!url) return null;
  const marks = n.node.getChildren("LinkMark");
  const alt = marks.length >= 2 ? state.sliceDoc(marks[0].to, marks[1].from) : "";
  return { src: state.sliceDoc(url.from, url.to), alt, width: null, align: null };
}

/** True if the image is the only content of its paragraph (it then becomes a block widget). */
function aloneInParagraph(n: SyntaxNodeRef, state: EditorState): boolean {
  const par = n.node.parent;
  return !!par && par.name === "Paragraph" && state.sliceDoc(par.from, par.to).trim() === state.sliceDoc(n.from, n.to);
}

/** Block widgets for images alone on their lines (and the HTML `<img>` block). */
const imageBlocks: BlockSyntax[] = [
  {
    id: "image-block",
    node: "Paragraph",
    build(node, state) {
      const img = node.node.firstChild;
      if (!img || img.name !== "Image" || img.nextSibling || !aloneInParagraph(img, state)) return null;
      const spec = markdownImageSpec(img, state);
      return spec && widget(spec, { dir: noteDir(state) }, true);
    },
  },
  {
    id: "html-image-block",
    node: "HTMLBlock",
    build(node, state) {
      const spec = parseImgTag(state.sliceDoc(node.from, node.to).trim());
      return spec && widget(spec, { dir: noteDir(state) }, true);
    },
  },
];

function place(from: number, to: number, w: ImageWidget, revealed: boolean): Range<Decoration>[] {
  if (revealed) return [Decoration.widget({ widget: w, side: 1 }).range(to)];
  return [Decoration.replace({ widget: w }).range(from, to)];
}

/** `![alt](path)`: markup replaced by the image unless its line is revealed (then the image follows it). */
export const imageSyntax: Syntax = {
  id: "image",
  nodes: ["Image"],
  decorate(n, ctx) {
    const spec = markdownImageSpec(n, ctx.state);
    if (!spec) return [];
    const revealed = ctx.revealed(n.from, n.to);
    // Alone on its lines and not revealed: the block widget (see `imageBlocks`) shows it.
    if (!revealed && aloneInParagraph(n, ctx.state)) return [];
    return place(n.from, n.to, widget(spec, { dir: noteDir(ctx.state) }), revealed);
  },
};

/** HTML `<img src width align alt>` (strict). */
export const htmlImageSyntax: Syntax = {
  id: "html-image",
  nodes: ["HTMLTag", "HTMLBlock"],
  decorate(n, ctx) {
    const spec = parseImgTag(ctx.state.sliceDoc(n.from, n.to));
    if (!spec) return [];
    const revealed = ctx.revealed(n.from, n.to);
    // A standalone HTML block is shown by the block widget unless revealed.
    if (!revealed && n.name === "HTMLBlock") return [];
    // A plugin may not replace line breaks: a tag over several lines stays source (the block widget shows it).
    if (!revealed && /[\r\n]/.test(ctx.state.sliceDoc(n.from, n.to))) return [];
    return place(n.from, n.to, widget(spec, { dir: noteDir(ctx.state) }), revealed);
  },
};

/**
 * Editors restored at startup are built before the notes folder is known, so their image widgets
 * hold no URL: rebuild the previews once the folder is known (and whenever it changes).
 */
const vaultWatcher = ViewPlugin.fromClass(
  class {
    private readonly off: () => void;
    private dead = false;
    constructor(view: EditorView) {
      installImageEvents();
      const again = (): void => queueMicrotask(() => !this.dead && view.dispatch({ effects: refreshPreview.of(null) }));
      const offVault = onVaultChange(again);
      resolverSubs.add(again);
      this.off = () => {
        offVault();
        resolverSubs.delete(again);
      };
    }
    destroy(): void {
      this.dead = true;
      this.off();
    }
  },
);

/** Markdown and HTML images, inline or as block widgets. */
export const imageFeature: PreviewFeature = {
  syntaxes: [imageSyntax, htmlImageSyntax],
  blocks: imageBlocks,
  // Enter on a selected image starts the keyboard resize mode (see image-controls.ts).
  extensions: [Prec.high(keymap.of([{ key: "Enter", run: enterImageMode }])), vaultWatcher],
};
