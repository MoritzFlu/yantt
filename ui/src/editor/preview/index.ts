import type { Extension } from "@codemirror/state";
import { blocks, hovers, syntaxes } from "../../registry";
import { previewPlugin } from "./engine";
import { hoverExtension } from "./hover";
import { blockField } from "./block";
import type { PreviewFeature } from "./feature";
import { inlineFeature } from "./syntax/inline";
import { structureFeature } from "./syntax/structure";
import { linkFeature } from "./syntax/links";
import { imageFeature } from "./syntax/images";
import { colourFeature } from "./syntax/colour";
import { mathFeature } from "./syntax/math";
import { wikiLinkFeature } from "./syntax/wikilinks";
import { frontmatterFeature } from "./syntax/frontmatter";
import { citationFeature } from "./syntax/citations";
import { fieldFeature } from "./syntax/fields";
import { plotFeature } from "./syntax/plots";

/** The built-in preview features, in registration order. */
const features: PreviewFeature[] = [inlineFeature, structureFeature, linkFeature, imageFeature, colourFeature, mathFeature, wikiLinkFeature, frontmatterFeature, citationFeature, fieldFeature, plotFeature];

let registered = false;

/** Registers every feature's syntaxes, hovers and blocks, once per page load. */
function registerFeatures(): void {
  if (registered) return;
  registered = true;
  for (const f of features) {
    for (const s of f.syntaxes ?? []) syntaxes.register(s.id, s);
    for (const h of f.hovers ?? []) hovers.register(h.id, h);
    for (const b of f.blocks ?? []) blocks.register(b.id, b);
  }
}

/** Live-preview extension: inline decorations from the registered syntaxes, block widgets and hovers. */
export function livePreview(only?: "plugin" | "block"): Extension {
  registerFeatures();
  if (only === "plugin") return [previewPlugin];
  if (only === "block") return [blockField];
  return [previewPlugin, blockField, hoverExtension(), ...features.flatMap((f) => f.extensions ?? [])];
}
