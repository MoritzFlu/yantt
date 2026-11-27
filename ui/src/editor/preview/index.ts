import type { Extension } from "@codemirror/state";
import { hovers, syntaxes } from "../../registry";
import { previewPlugin } from "./engine";
import { hoverExtension } from "./hover";
import { builtinSyntaxes } from "./inline";
import { structureSyntaxes } from "./syntax/index";
import { linkClick, linkHover } from "./syntax/links";
import { blockField } from "./block";
import { inlineMathSyntax, registerBlockMath } from "./math";

function registerBuiltins(): void {
  if (!hovers.has(linkHover.id)) hovers.register(linkHover.id, linkHover);
  registerBlockMath();
  for (const s of [...builtinSyntaxes, ...structureSyntaxes, inlineMathSyntax]) if (!syntaxes.has(s.id)) syntaxes.register(s.id, s);
}

/** Live-preview extension: inline decorations from the registered syntaxes plus hovers. */
export function livePreview(): Extension {
  registerBuiltins();
  return [previewPlugin, blockField, hoverExtension(), linkClick()];
}
