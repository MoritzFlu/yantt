// Shared setup of the editor, banner and git UI tests: one place that builds
// controllers (and disposes them), GitRepoState values, save transports and the
// banner button lookup.
import { EditorController } from "../../src/editor/controller";
import { registerController, unregisterController } from "../../src/editor/controllers";
import type { SaveTransport } from "../../src/editor/autosave";
import type { GitRepoState } from "../../src/gen/GitRepoState";

/** jsdom lacks the layout APIs that CodeMirror's measure pass calls. */
export function installLayoutShims(): void {
  Range.prototype.getClientRects = () => [] as unknown as DOMRectList;
  Range.prototype.getBoundingClientRect = () => new DOMRect();
}
installLayoutShims();

export const META = { eol: "lf", bom: false, finalNewline: true } as const;

/** A transport whose saves always succeed. */
export const noSave: SaveTransport = { save: async (_i, v) => ({ kind: "saved", version: v, hash: "hs" }) };

/** A repository state; override what a test cares about. */
export const repo = (over: Partial<GitRepoState> = {}): GitRepoState => ({
  root: "",
  mode: "backup",
  kind: "plain",
  branch: "main",
  upstream: "origin/main",
  ahead: 0,
  behind: 0,
  files: [{ path: "n.md", flag: "conflicted" }],
  folders: null,
  metadata: "full",
  busy: false,
  error: null,
  conflicts: ["n.md"],
  merging: true,
  ...over,
});

export type ControllerOptions = ConstructorParameters<typeof EditorController>[0];

/** What `make` takes: everything of the controller except the panel element. */
export type MakeOptions = Partial<Omit<ControllerOptions, "root">>;

/** Builds editor controllers in the document and disposes them all after a test. */
export class EditorFixture {
  readonly made: EditorController[] = [];

  /** A controller for a note `n.md` (document 1) with sensible defaults. */
  make(o: MakeOptions = {}): EditorController {
    const root = document.createElement("div");
    document.body.append(root);
    const c = new EditorController({
      root,
      path: "n.md",
      docId: 1,
      base: "h1",
      text: "a\nb\nc\n",
      meta: META,
      transport: noSave,
      ...o,
    });
    registerController(c);
    this.made.push(c);
    return c;
  }

  /** Disposes every controller made so far. */
  disposeAll(): void {
    for (const c of this.made) {
      unregisterController(c);
      c.dispose();
    }
    this.made.length = 0;
  }
}

/** The banner button of `c` whose label starts with `label` (labels end in "(Alt+X)"). */
export const btn = (c: EditorController, label: string): HTMLButtonElement =>
  [...c.banner.bar.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent!.startsWith(label))!;

/** The banner's buttons as `label` strings. */
export const bannerLabels = (c: EditorController): string[] => [...c.banner.bar.querySelectorAll("button")].map((b) => b.textContent!);
