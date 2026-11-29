import type { MarkdownConfig } from "@lezer/markdown";
import { tags } from "@lezer/highlight";

const AT = 64;
const LBRACKET = 91;
const RBRACKET = 93;
const LPAREN = 40;
const NEWLINE = 10;
/** Bound on the text between `[` and `]` of a citation group. */
const MAX_INNER = 300;

export interface CiteKeyRef {
  key: string;
  /** Range of `@key` (the `@` included, a `-` suppress-author prefix excluded). */
  from: number;
  to: number;
}

export interface CiteMatch {
  from: number;
  to: number;
  /** `[@a; @b, p. 3]` (else a bare `@key`). */
  bracket: boolean;
  keys: CiteKeyRef[];
}

const isAlnum = (c: number): boolean => (c >= 48 && c <= 57) || (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c === 95;
/** Pandoc: punctuation allowed inside a key when followed by a letter, digit or `_`. */
const INNER = new Set(":.#$%&-+?<>~/".split("").map((c) => c.charCodeAt(0)));

/** Length of the key starting after the `@` at `i` in `s` (0 if there is none). */
function keyLength(s: string, i: number): number {
  const c0 = s.charCodeAt(i);
  if (!isAlnum(c0)) return 0;
  let j = i + 1;
  while (j < s.length) {
    const c = s.charCodeAt(j);
    if (isAlnum(c)) j++;
    else if (INNER.has(c) && isAlnum(s.charCodeAt(j + 1))) j += 2;
    else break;
  }
  return j - i;
}

/** What may precede a bare `@key`: nothing, whitespace or an opening/separating character (never a word: emails, `/@user` in URLs). */
function startsKey(prev: number | undefined, bracket: boolean): boolean {
  if (prev === undefined || Number.isNaN(prev) || prev < 0) return true;
  if (prev <= 32) return true;
  const ch = String.fromCharCode(prev);
  return (bracket ? "[;-(,\"'" : "([{\"'*_;,>").includes(ch);
}

/** Keys of `@key` occurrences in `s` (no brackets); offsets are relative to `s`. */
function scanKeys(s: string, base: number, bracket: boolean): CiteKeyRef[] {
  const out: CiteKeyRef[] = [];
  for (let i = s.indexOf("@"); i >= 0; i = s.indexOf("@", i + 1)) {
    const prev = i === 0 ? undefined : s.charCodeAt(i - 1);
    if (!startsKey(prev, bracket)) continue;
    const n = keyLength(s, i + 1);
    if (n === 0) continue;
    out.push({ key: s.slice(i + 1, i + 1 + n), from: base + i, to: base + i + 1 + n });
    i += n;
  }
  return out;
}

/**
 * The citation starting at `s[i]`: `[...]` with at least one `@key` (not followed by `(` or `[`:
 * that is a link), or a bare `@key`. `prev` is the character code before `i`.
 */
export function citationAt(s: string, i: number, prev?: number): CiteMatch | null {
  const c = s.charCodeAt(i);
  if (c === LBRACKET) {
    const limit = Math.min(s.length, i + 1 + MAX_INNER + 1);
    let close = -1;
    for (let j = i + 1; j < limit; j++) {
      const d = s.charCodeAt(j);
      if (d === RBRACKET) {
        close = j;
        break;
      }
      if (d === LBRACKET || d === NEWLINE) return null;
    }
    if (close < 0) return null;
    const after = s.charCodeAt(close + 1);
    if (after === LPAREN || after === LBRACKET) return null;
    const keys = scanKeys(s.slice(i + 1, close), i + 1, true);
    return keys.length ? { from: i, to: close + 1, bracket: true, keys } : null;
  }
  if (c === AT && startsKey(prev, false)) {
    const n = keyLength(s, i + 1);
    if (n === 0) return null;
    const to = i + 1 + n;
    return { from: i, to, bracket: false, keys: [{ key: s.slice(i + 1, to), from: i, to }] };
  }
  return null;
}

/** Every citation of `text`, in order (the same rules as the editor's parser, for tests and tools). */
export function parseCitations(text: string): CiteMatch[] {
  const out: CiteMatch[] = [];
  let i = 0;
  while (i < text.length) {
    const c = text.charCodeAt(i);
    if (c === LBRACKET || c === AT) {
      const m = citationAt(text, i, i === 0 ? undefined : text.charCodeAt(i - 1));
      if (m) {
        out.push(m);
        i = m.to;
        continue;
      }
    }
    i++;
  }
  return out;
}

/**
 * Pandoc citations. Nodes: Citation > CitationMark (`[`, `]` of the bracket form),
 * CitationKey (`@key`) per key. Bare `@key` is a Citation with one CitationKey.
 */
export const CitationExtension: MarkdownConfig = {
  defineNodes: [{ name: "Citation" }, { name: "CitationMark", style: tags.processingInstruction }, { name: "CitationKey" }],
  parseInline: [
    {
      name: "CitationGroup",
      parse(cx, next, pos) {
        if (next !== LBRACKET || cx.char(pos + 1) === LBRACKET) return -1;
        const s = cx.slice(pos, Math.min(cx.end, pos + MAX_INNER + 3));
        const m = citationAt(s, 0);
        if (!m) return -1;
        const kids = [cx.elt("CitationMark", pos, pos + 1)];
        for (const k of m.keys) kids.push(cx.elt("CitationKey", pos + k.from, pos + k.to));
        kids.push(cx.elt("CitationMark", pos + m.to - 1, pos + m.to));
        return cx.addElement(cx.elt("Citation", pos, pos + m.to, kids));
      },
      before: "Link",
    },
    {
      name: "CitationBare",
      parse(cx, next, pos) {
        if (next !== AT) return -1;
        const s = cx.slice(pos, Math.min(cx.end, pos + 200));
        const m = citationAt(s, 0, pos > 0 ? cx.char(pos - 1) : undefined);
        if (!m) return -1;
        return cx.addElement(cx.elt("Citation", pos, pos + m.to, [cx.elt("CitationKey", pos, pos + m.to)]));
      },
      before: "Emphasis",
    },
  ],
};
