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

/** One changed run of lines: `a[aFrom, aTo)` became `b[bFrom, bTo)`. */
export interface LineHunk {
  aFrom: number;
  aTo: number;
  bFrom: number;
  bTo: number;
}

/** The separate changed runs between `a` and `b` (LCS; one single hunk when the middle is too large). */
export function lineHunks(a: readonly string[], b: readonly string[]): LineHunk[] {
  const r = changedRegion(a, b);
  if (r.endA === r.start && r.endB === r.start) return [];
  const n = r.endA - r.start;
  const m = r.endB - r.start;
  const whole: LineHunk = { aFrom: r.start, aTo: r.endA, bFrom: r.start, bTo: r.endB };
  if ((n + 1) * (m + 1) > MAX_CELLS) return [whole];
  const w = m + 1;
  const t = new Uint32Array((n + 1) * w);
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      t[i * w + j] = a[r.start + i] === b[r.start + j] ? t[(i + 1) * w + j + 1]! + 1 : Math.max(t[(i + 1) * w + j]!, t[i * w + j + 1]!);
    }
  }
  const out: LineHunk[] = [];
  let i = 0;
  let j = 0;
  let open: LineHunk | null = null;
  const close = (): void => {
    if (open) out.push(open);
    open = null;
  };
  while (i < n || j < m) {
    if (i < n && j < m && a[r.start + i] === b[r.start + j]) {
      close();
      i++;
      j++;
    } else if (j >= m || (i < n && t[(i + 1) * w + j]! >= t[i * w + j + 1]!)) {
      open ??= { aFrom: r.start + i, aTo: r.start + i, bFrom: r.start + j, bTo: r.start + j };
      open.aTo = r.start + ++i;
    } else {
      open ??= { aFrom: r.start + i, aTo: r.start + i, bFrom: r.start + j, bTo: r.start + j };
      open.bTo = r.start + ++j;
    }
  }
  close();
  return out;
}

/** A change from the agent applied to the user's text (indexes are lines of `mine`, and of the merged text). */
export interface TheirsHunk {
  /** Lines `mine[from, to)` are replaced by `lines`. */
  from: number;
  to: number;
  lines: string[];
  /** First line of `lines` in the merged text. */
  mergedFrom: number;
}

export type Merge3 = { ok: true; merged: string[]; hunks: TheirsHunk[] } | { ok: false };

/**
 * Three-way line merge of `mine` and `theirs` against their common `base`. Succeeds only when no
 * change of one side touches a change of the other (identical changes count as one), so applying
 * it never discards a line either side wrote; otherwise `ok` is false and nothing is merged.
 */
export function merge3(base: readonly string[], mine: readonly string[], theirs: readonly string[]): Merge3 {
  const hm = lineHunks(base, mine);
  const ht = lineHunks(base, theirs);
  const touches = (x: LineHunk, y: LineHunk): boolean => {
    const ex = x.aFrom === x.aTo;
    const ey = y.aFrom === y.aTo;
    if (ex && ey) return x.aFrom === y.aFrom;
    if (ex) return y.aFrom < x.aFrom && x.aFrom < y.aTo;
    if (ey) return x.aFrom < y.aFrom && y.aFrom < x.aTo;
    return x.aFrom < y.aTo && y.aFrom < x.aTo;
  };
  const same = (x: LineHunk, y: LineHunk): boolean =>
    x.aFrom === y.aFrom && x.aTo === y.aTo && x.bTo - x.bFrom === y.bTo - y.bFrom && mine.slice(x.bFrom, x.bTo).join("\n") === theirs.slice(y.bFrom, y.bTo).join("\n");
  const theirsOnly: LineHunk[] = [];
  for (const t of ht) {
    const hit = hm.filter((m) => touches(m, t));
    if (hit.length === 0) theirsOnly.push(t);
    else if (!(hit.length === 1 && same(hit[0]!, t))) return { ok: false };
  }
  // Walk `mine`, replacing the base range of each theirs-only hunk (translated to mine's lines).
  // `line` of base as a line of mine; an insertion of mine exactly at `line` counts only for a hunk's start.
  const toMine = (aLine: number, start: boolean): number => {
    let delta = 0;
    for (const m of hm) {
      const ins = m.aFrom === m.aTo && m.aFrom === aLine;
      if (m.aTo <= aLine && (!ins || start)) delta += m.bTo - m.bFrom - (m.aTo - m.aFrom);
      else break;
    }
    return aLine + delta;
  };
  const merged: string[] = [];
  const hunks: TheirsHunk[] = [];
  let at = 0;
  for (const t of theirsOnly) {
    const from = toMine(t.aFrom, true);
    const to = toMine(t.aTo, false);
    merged.push(...mine.slice(at, from));
    const lines = theirs.slice(t.bFrom, t.bTo);
    hunks.push({ from, to, lines, mergedFrom: merged.length });
    merged.push(...lines);
    at = to;
  }
  merged.push(...mine.slice(at));
  return { ok: true, merged, hunks };
}
