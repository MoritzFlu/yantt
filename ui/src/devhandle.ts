import { activeEditor } from "./editor/controllers";

// Build-time flag (esbuild `define`, set by YANTT_DEV=1); release builds drop this block.
declare const __YANTT_DEV__: boolean;

if (typeof __YANTT_DEV__ !== "undefined" && __YANTT_DEV__) {
  (globalThis as Record<string, unknown>).__yanttDev = { activeView: () => activeEditor()?.view ?? null };
}
