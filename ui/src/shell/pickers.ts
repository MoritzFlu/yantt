import type { Item } from "./quickinput";

/**
 * Candidates for a "pick one or create" box (folders, topics, groups): existing values that
 * start with the typed text first, then those that contain it, and only then the row that
 * creates the typed text (ux3#4, D102). With no existing match the create row is the only one.
 */
export function existingFirst(known: readonly string[], query: string, what: string, opts: { create?: boolean } = {}): Item[] {
  const q = query.trim();
  const ql = q.toLowerCase();
  const starts: Item[] = [];
  const has: Item[] = [];
  for (const k of known) {
    const kl = k.toLowerCase();
    if (ql === "" || kl.startsWith(ql)) starts.push({ id: k, label: k });
    else if (kl.includes(ql)) has.push({ id: k, label: k });
  }
  const out = [...starts, ...has];
  if (q && opts.create !== false && !known.some((k) => k.toLowerCase() === ql)) out.push({ id: q, label: q, detail: `new ${what}` });
  return out;
}
