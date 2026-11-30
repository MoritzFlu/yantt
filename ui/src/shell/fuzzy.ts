export interface Scored {
  score: number;
  matches: number[];
}

const SEP = new Set(["/", "-", "_", " ", ".", "\\"]);
const NEG = -1e9;
// Scratch buffers reused across calls (ranking thousands of items allocates nothing).
let best = new Float64Array(4096);
let prev = new Int32Array(4096);

function isWordStart(t: string, j: number): boolean {
  if (j === 0) return true;
  const p = t[j - 1]!;
  if (SEP.has(p)) return true;
  const c = t[j]!;
  return p !== p.toUpperCase() && c !== c.toLowerCase(); // camelCase hump
}

/**
 * Case-insensitive subsequence match with the best-scoring alignment.
 * Bonuses: word starts, consecutive runs, and a match at the start of the
 * basename (text after the last "/"). Returns null if `query` is not a
 * subsequence of `target`.
 */
export function score(query: string, target: string): Scored | null {
  const n = query.length;
  const m = target.length;
  if (n === 0) return { score: 0, matches: [] };
  if (n > m) return null;
  const q = query.toLowerCase();
  const tl = target.toLowerCase();
  const base = target.lastIndexOf("/") + 1;
  // quick subsequence reject
  let k = 0;
  for (let j = 0; j < m && k < n; j++) if (tl[j] === q[k]) k++;
  if (k < n) return null;

  // best[i*m+j]: best score with query[i] matched at target[j]
  if (best.length < n * m) {
    best = new Float64Array(n * m * 2);
    prev = new Int32Array(n * m * 2);
  }
  best.fill(NEG, 0, n * m);
  for (let i = 0; i < n; i++) {
    let runMax = NEG; // max best[i-1][k] for k <= j-2
    let runArg = -1;
    for (let j = 0; j < m; j++) {
      if (i > 0 && j >= 2) {
        const c = best[(i - 1) * m + (j - 2)]!;
        if (c > runMax) {
          runMax = c;
          runArg = j - 2;
        }
      }
      if (tl[j] !== q[i]) continue;
      let bonus = 1;
      if (isWordStart(target, j)) bonus += 8;
      if (j >= base) bonus += 1;
      if (i === 0 && j === base) bonus += 10;
      if (i === 0) {
        best[j] = bonus - 0.05 * j;
        continue;
      }
      let b = NEG;
      let arg = -1;
      const adj = i > 0 && j >= 1 ? best[(i - 1) * m + (j - 1)]! : NEG;
      if (adj > NEG / 2) {
        b = adj + bonus + 6;
        arg = j - 1;
      }
      if (runMax > NEG / 2 && runMax + bonus > b) {
        b = runMax + bonus;
        arg = runArg;
      }
      if (arg >= 0) {
        best[i * m + j] = b;
        prev[i * m + j] = arg;
      }
    }
  }
  let bj = -1;
  let bs = NEG;
  for (let j = 0; j < m; j++) {
    const s = best[(n - 1) * m + j]!;
    if (s > bs) {
      bs = s;
      bj = j;
    }
  }
  if (bj < 0) return null;
  const matches = new Array<number>(n);
  let j = bj;
  for (let i = n - 1; i >= 0; i--) {
    matches[i] = j;
    j = prev[i * m + j]!;
  }
  return { score: bs, matches };
}

export interface Ranked<T> {
  item: T;
  score: number;
  matches: number[];
}

/** Best `limit` matches, highest score first; ties keep input order. Empty query keeps input order. */
export function rank<T>(query: string, items: T[], key: (t: T) => string, limit = 50): Ranked<T>[] {
  if (query === "") return items.slice(0, limit).map((item) => ({ item, score: 0, matches: [] }));
  const out: (Ranked<T> & { idx: number })[] = [];
  items.forEach((item, idx) => {
    const r = score(query, key(item));
    if (r) out.push({ item, idx, score: r.score, matches: r.matches });
  });
  out.sort((a, b) => b.score - a.score || a.idx - b.idx);
  return out.slice(0, limit);
}

/**
 * Whether a fuzzy match reads as intended rather than as scattered letters: at most two runs of
 * consecutive characters, or every matched character starts a word (an acronym such as `tsn`).
 * One or two typed characters always pass.
 */
export function isTight(matches: readonly number[], target: string): boolean {
  if (matches.length <= 2) return true;
  let runs = 1;
  for (let i = 1; i < matches.length; i++) if (matches[i] !== matches[i - 1]! + 1) runs++;
  if (runs <= 2) return true;
  return matches.every((j) => isWordStart(target, j));
}
