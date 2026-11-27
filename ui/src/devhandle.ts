import { activeEditor } from "./editor/controllers";
import { devReconfigure, type DevConfig } from "./editor/editor-view";
import { prof } from "./devperf";

// Build-time flag (esbuild `define`, set by YANTT_DEV=1); release builds drop this block.
declare const __YANTT_DEV__: boolean;

if (typeof __YANTT_DEV__ !== "undefined" && __YANTT_DEV__) {
  (globalThis as Record<string, unknown>).__yanttDev = {
    activeView: () => activeEditor()?.view ?? null,
    /** Reconfigures the active editor with a reduced extension set (see DevConfig). */
    configure: (cfg: DevConfig) => {
      const v = activeEditor()?.view;
      if (v) devReconfigure(v, cfg);
    },
    /** Accumulated per-label timings (plugin.update, block.update); `profReset()` clears. */
    prof: () => JSON.parse(JSON.stringify(prof)) as typeof prof,
    profReset: () => {
      for (const k of Object.keys(prof)) delete prof[k];
    },
  };
}
