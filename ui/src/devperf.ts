// Dev-only (YANTT_DEV=1) cost attribution: accumulates wall time per label; read via __yanttDev.prof.
// The only declaration of the esbuild `define` __YANTT_DEV__.
declare const __YANTT_DEV__: boolean;

export const DEV = typeof __YANTT_DEV__ !== "undefined" && __YANTT_DEV__;

export const prof: Record<string, { ms: number; n: number }> = {};

/** Runs `fn`, adding its duration to `label` in dev builds; a plain call otherwise. */
export function timed<T>(label: string, fn: () => T): T {
  if (!DEV) return fn();
  const t = performance.now();
  try {
    return fn();
  } finally {
    const e = (prof[label] ??= { ms: 0, n: 0 });
    e.ms += performance.now() - t;
    e.n++;
  }
}
