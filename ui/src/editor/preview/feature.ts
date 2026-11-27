import type { Extension } from "@codemirror/state";
import type { BlockSyntax, Hover, Syntax } from "../../registry";

/** What one preview feature module contributes; `index.ts` registers the list once. */
export interface PreviewFeature {
  syntaxes?: Syntax[];
  hovers?: Hover[];
  blocks?: BlockSyntax[];
  /** Editor extensions needed by the feature (event handlers etc.), added with the full preview. */
  extensions?: Extension[];
}
