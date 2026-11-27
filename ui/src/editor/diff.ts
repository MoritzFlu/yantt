/** Line-based diff helpers (plain, no dependencies). */

export interface LineRegion {
  /** First differing line index (same in both inputs). */
  start: number;
  /** End (exclusive) of the differing region in `a`. */
  endA: number;
  /** End (exclusive) of the differing region in `b`. */
  endB: number;
}

/** Common line prefix/suffix; the remaining middle is the changed region. */
export function changedRegion(a: readonly string[], b: readonly string[]): LineRegion {
  let start = 0;
  const max = Math.min(a.length, b.length);
  while (start < max && a[start] === b[start]) start++;
  let endA = a.length;
  let endB = b.length;
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) {
    endA--;
    endB--;
  }
  return { start, endA, endB };
}

const MAX_CELLS = 4_000_000;
const CONTEXT = 3;

/** Unified-style diff lines (prefix " ", "-", "+") of `a` (mine) against `b` (disk). */
export function unifiedDiff(a: readonly string[], b: readonly string[]): string[] {
  const r = changedRegion(a, b);
  const out: string[] = [];
  const ctxFrom = Math.max(0, r.start - CONTEXT);
  for (let i = ctxFrom; i < r.start; i++) out.push("  " + a[i]);
  const ma = a.slice(r.start, r.endA);
  const mb = b.slice(r.start, r.endB);
  if ((ma.length + 1) * (mb.length + 1) > MAX_CELLS) {
    for (const l of ma) out.push("- " + l);
    for (const l of mb) out.push("+ " + l);
  } else {
    out.push(...lcsDiff(ma, mb));
  }
  const tailTo = Math.min(a.length, r.endA + CONTEXT);
  for (let i = r.endA; i < tailTo; i++) out.push("  " + a[i]);
  return out;
}

function lcsDiff(a: string[], b: string[]): string[] {
  const n = a.length;
  const m = b.length;
  const w = m + 1;
  const t = new Uint32Array((n + 1) * w);
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      t[i * w + j] = a[i] === b[j] ? t[(i + 1) * w + j + 1]! + 1 : Math.max(t[(i + 1) * w + j]!, t[i * w + j + 1]!);
    }
  }
  const out: string[] = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[i] === b[j]) {
      out.push("  " + a[i]);
      i++;
      j++;
    } else if (t[(i + 1) * w + j]! >= t[i * w + j + 1]!) {
      out.push("- " + a[i++]);
    } else {
      out.push("+ " + b[j++]);
    }
  }
  while (i < n) out.push("- " + a[i++]);
  while (j < m) out.push("+ " + b[j++]);
  return out;
}
