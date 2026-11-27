import type { Extension } from "@codemirror/state";
import { syntaxes } from "../../registry";
import { previewPlugin } from "./engine";
import { hoverExtension } from "./hover";
import { builtinSyntaxes } from "./inline";

function registerBuiltins(): void {
  for (const s of builtinSyntaxes) if (!syntaxes.has(s.id)) syntaxes.register(s.id, s);
}

/** Live-preview extension: inline decorations from the registered syntaxes plus hovers. */
export function livePreview(): Extension {
  registerBuiltins();
  return [previewPlugin, hoverExtension()];
}
