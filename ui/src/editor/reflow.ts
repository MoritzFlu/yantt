// Sentence-per-line reflow. Pure: text in, minimal changes out.
// Changes are whitespace only (space <-> line break), with one amendment (D15):
// inside a blockquote a split inserts, and a join removes, the "> " prefix of the
// continuation line (likewise the list-continuation indent). The invariant is
// thus "whitespace and blockquote/list continuation prefixes only"; nothing else
// (words, punctuation, code, math, tables, HTML, headings, list markers) changes.
// Offsets are UTF-16 offsets relative to `text`. `sep` is the document's line
// separator; a lone \r (not part of `sep`) is ordinary text and is never a
// split/join point.

export interface ReflowChange {
  from: number;
  to: number;
  insert: string;
}

export interface ReflowOptions {
  /** Replaces the default abbreviation list (entries include the final dot). */
  abbreviations?: string[];
}

export const DEFAULT_ABBREVIATIONS: readonly string[] = [
  "e.g.", "i.e.", "etc.", "vs.", "cf.", "Dr.", "Mr.", "Mrs.", "Ms.", "Prof.",
  "Fig.", "Figs.", "Eq.", "Eqs.", "Sec.", "No.", "Vol.", "al.", "approx.", "resp.",
  "Jan.", "Feb.", "Mar.", "Apr.", "Jun.", "Jul.", "Aug.", "Sep.", "Sept.", "Oct.", "Nov.", "Dec.",
  "U.S.", "U.K.", "Ph.D.",
];

const LB = ""; // stands for a line break inside a joined paragraph
const CLOSERS = "\"'”’)]*_~";
const OPENERS_RE = /^[("'“‘[*_]+/;

type Kind = "blank" | "protected" | "text" | "none";

interface Para {
  lines: { start: number; cs: number; end: number }[]; // abs offsets; cs = content start
  depth: number;
  quote: string;
  indent: string;
  skip: boolean;
}

const BLANK_RE = /^[ \t]*$/;
const HR_RE = /^ {0,3}([-*_])([ \t]*\1){2,}[ \t]*$/;
const UNDERLINE_RE = /^ {0,3}(=+|-+)[ \t]*$/;
const TDELIM_RE = /^ {0,3}\|?[ \t]*:?-+:?[ \t]*(\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*$/;
const HEADING_RE = /^ {0,3}#{1,6}([ \t]|$)/;
const FENCE_RE = /^ {0,3}(`{3,}|~{3,})(.*)$/;
const HTML_RE = /^ {0,3}<(\/?[A-Za-z][\w-]*([ \t>/]|$)|!--|\?|![A-Z])/;
const MARKER_RE = /^([ \t]*)([-*+]|\d{1,9}[.)])([ \t]+|$)/;
const QUOTE_RE = /^(?: {0,3}>[ \t]?)*/;

function indentOf(s: string): number {
  let n = 0;
  for (const c of s) {
    if (c === " ") n++;
    else if (c === "\t") n += 4;
    else break;
  }
  return n;
}

function isWs(c: string | undefined): boolean {
  return c === " " || c === "\t" || c === LB;
}

function countLeading(s: string, ch: string): number {
  let n = 0;
  while (s[n] === ch) n++;
  return n;
}

export function reflow(text: string, sep: string, opts?: ReflowOptions): ReflowChange[] {
  if (!sep) return [];
  const abbr = opts?.abbreviations ?? DEFAULT_ABBREVIATIONS;
  const abbrCI = new Set(abbr.filter((a) => a[0] === a[0].toLowerCase()).map((a) => a.toLowerCase()));
  const abbrCS = new Set(abbr.filter((a) => a[0] !== a[0].toLowerCase()));

  // Split into lines on sep only.
  const lines: { start: number; text: string }[] = [];
  {
    let pos = 0;
    for (;;) {
      const k = text.indexOf(sep, pos);
      if (k < 0) {
        lines.push({ start: pos, text: text.slice(pos) });
        break;
      }
      lines.push({ start: pos, text: text.slice(pos, k) });
      pos = k + sep.length;
    }
  }

  // Front matter.
  let frontEnd = -1;
  if (/^---[ \t]*$/.test(lines[0].text)) {
    for (let j = 1; j < lines.length; j++) {
      if (/^(---|\.\.\.)[ \t]*$/.test(lines[j].text)) {
        frontEnd = j;
        break;
      }
    }
  }

  const paras: Para[] = [];
  let cur: Para | null = null;
  type State = "none" | "front" | "fence" | "math" | "html" | "table";
  let state = (frontEnd >= 0 ? "front" : "none") as State;
  let fenceCh = "";
  let fenceLen = 0;
  let listCol = 0;
  let prev: Kind = "none";
  let prevDepth = 0;

  // Handles block starts that make the line (rest) protected; returns true if so.
  const blockStart = (rest: string, canHtml: boolean): boolean => {
    if (HEADING_RE.test(rest) || /^ {0,3}\|/.test(rest)) return true;
    const f = FENCE_RE.exec(rest);
    if (f && !(f[1][0] === "`" && f[2].includes("`"))) {
      state = "fence";
      fenceCh = f[1][0];
      fenceLen = f[1].length;
      return true;
    }
    const m = /^ {0,3}\$\$/.exec(rest);
    if (m) {
      if (rest.indexOf("$$", m[0].length) < 0) state = "math";
      return true;
    }
    if (canHtml && HTML_RE.test(rest)) {
      state = "html";
      return true;
    }
    return false;
  };

  for (let i = 0; i < lines.length; i++) {
    const { start, text: t } = lines[i];
    if (state === "front") {
      if (i === frontEnd) state = "none";
      prev = "protected";
      cur = null;
      continue;
    }
    const quote = QUOTE_RE.exec(t)![0];
    const depth = countLeading(quote.replace(/[ \t]/g, ""), ">");
    const rest = t.slice(quote.length);
    if (state === "fence") {
      const c = /^[ \t]*(`{3,}|~{3,})[ \t]*$/.exec(rest);
      if (c && c[1][0] === fenceCh && c[1].length >= fenceLen) state = "none";
      prev = "protected";
      prevDepth = depth;
      cur = null;
      continue;
    }
    if (state === "math") {
      if (rest.includes("$$")) state = "none";
      prev = "protected";
      prevDepth = depth;
      cur = null;
      continue;
    }
    if (BLANK_RE.test(rest)) {
      if (state === "html" || state === "table") state = "none";
      prev = "blank";
      prevDepth = depth;
      cur = null;
      continue;
    }
    if (state === "html" || state === "table") {
      prev = "protected";
      prevDepth = depth;
      cur = null;
      continue;
    }
    if (depth !== prevDepth) listCol = 0;
    prevDepth = depth;
    const indent = indentOf(rest);
    const mk = MARKER_RE.exec(rest);
    if (!mk && prev === "blank" && indent < listCol) listCol = 0;

    // Indented code.
    if (prev !== "text" && indent >= listCol + 4) {
      prev = "protected";
      cur = null;
      continue;
    }
    // hr / setext underline / table delimiter row.
    if (HR_RE.test(rest) || UNDERLINE_RE.test(rest)) {
      if (prev === "text" && UNDERLINE_RE.test(rest) && cur) cur.skip = true;
      prev = "protected";
      cur = null;
      continue;
    }
    if (TDELIM_RE.test(rest) && rest.includes("|")) {
      if (prev === "text" && cur) cur.skip = true;
      state = "table";
      prev = "protected";
      cur = null;
      continue;
    }
    if (blockStart(rest, prev !== "text")) {
      if (indent < listCol) listCol = 0;
      prev = "protected";
      cur = null;
      continue;
    }
    if (mk) {
      const after = rest.slice(mk[0].length);
      if (blockStart(after, true)) {
        listCol = indent + mk[2].length + 1;
        prev = "protected";
        cur = null;
        continue;
      }
      const spaces = mk[3].length;
      const col = indentOf(mk[1]) + mk[2].length + (spaces >= 1 && spaces <= 4 ? spaces : 1);
      listCol = col;
      cur = {
        lines: [{ start, cs: quote.length + mk[0].length, end: start + t.length }],
        depth,
        quote,
        indent: " ".repeat(col),
        skip: false,
      };
      cur.lines[0].cs += start;
      paras.push(cur);
      prev = "text";
      continue;
    }
    const lead = /^[ \t]*/.exec(rest)![0];
    const cs = start + quote.length + lead.length;
    if (cur && cur.depth === depth && prev === "text") {
      cur.lines.push({ start, cs, end: start + t.length });
    } else {
      cur = { lines: [{ start, cs, end: start + t.length }], depth, quote, indent: lead, skip: false };
      paras.push(cur);
    }
    prev = "text";
  }

  const changes: ReflowChange[] = [];

  for (const p of paras) {
    if (p.skip) continue;
    // Joined paragraph text with an offset map back to `text`.
    let P = "";
    const map: number[] = [];
    p.lines.forEach((ln, k) => {
      if (k > 0) {
        map.push(p.lines[k - 1].end);
        P += LB;
      }
      for (let x = ln.cs; x < ln.end; x++) map.push(x);
      P += text.slice(ln.cs, ln.end);
    });
    map.push(p.lines[p.lines.length - 1].end);
    const n = P.length;
    const prot = findProtected(P);
    const inProt = (x: number) => prot.some(([a, b]) => x >= a && x < b);
    let quote = p.quote;
    if (quote && !/[ \t]$/.test(quote)) quote += " ";
    const cont = sep + quote + p.indent;

    const isEnd = (s: number): boolean => {
      let j = s - 1;
      while (j >= 0 && CLOSERS.includes(P[j])) j--;
      if (j < 0 || !".!?".includes(P[j]) || inProt(j)) return false;
      if (P[j] !== ".") return true;
      let t0 = j;
      while (t0 >= 0 && !isWs(P[t0])) t0--;
      const tok = P.slice(t0 + 1, j + 1).replace(OPENERS_RE, "");
      if (/^\p{Lu}\.$/u.test(tok)) return false;
      if (/^(?:\p{L}\.){2,}$/u.test(tok)) return false;
      if (/^\d{1,3}\.$/.test(tok) && (t0 < 0 || P[t0] === LB)) return false;
      if (abbrCS.has(tok) || abbrCI.has(tok.toLowerCase())) return false;
      return true;
    };
    const startsSentence = (e: number): boolean => {
      const r = P.slice(e, e + 12);
      if (/^(\d{1,9}[.)]|[*+-])([ \t]|$)/.test(r)) return false;
      if (/^(`{3,}|~{3,})/.test(r)) return false;
      return /^(\p{Lu}|\d|["'“‘([*_`])/u.test(r);
    };

    let i = 0;
    while (i < n) {
      if (!isWs(P[i])) {
        i++;
        continue;
      }
      const s = i;
      while (i < n && isWs(P[i])) i++;
      const e = i;
      if (s === 0 || e === n) continue;
      if (prot.some(([a, b]) => s < b && e > a)) continue;
      const lb = P.indexOf(LB, s);
      const hasLb = lb >= 0 && lb < e;
      if (hasLb && P.indexOf(LB, lb + 1) < e && P.indexOf(LB, lb + 1) >= 0) continue;
      if (hasLb && (P[s - 1] === "\r" || P[e] === "\r")) continue;
      const brk = isEnd(s) && startsSentence(e);
      if (hasLb) {
        if (brk) continue;
        let spaces = 0;
        while (P[lb - 1 - spaces] === " " && lb - 1 - spaces >= s) spaces++;
        if (spaces >= 2) continue;
        let bs = 0;
        while (P[s - 1 - bs] === "\\") bs++;
        if (bs % 2 === 1) continue;
        changes.push({ from: map[s], to: map[e], insert: " " });
      } else if (brk) {
        changes.push({ from: map[s], to: map[e], insert: cont });
      }
    }
  }
  return changes;
}

/** Ranges [a, b) of inline code spans, inline math and HTML tags. */
function findProtected(P: string): [number, number][] {
  const out: [number, number][] = [];
  const n = P.length;
  let i = 0;
  while (i < n) {
    const c = P[i];
    if (c === "\\") {
      i += 2;
    } else if (c === "`") {
      let j = i;
      while (P[j] === "`") j++;
      const len = j - i;
      let k = j;
      let found = -1;
      while (k < n) {
        if (P[k] === "`") {
          let m = k;
          while (P[m] === "`") m++;
          if (m - k === len) {
            found = m;
            break;
          }
          k = m;
        } else k++;
      }
      if (found >= 0) {
        out.push([i, found]);
        i = found;
      } else i = j;
    } else if (c === "$") {
      if (P[i + 1] === "$") {
        const k = P.indexOf("$$", i + 2);
        if (k >= 0) {
          out.push([i, k + 2]);
          i = k + 2;
        } else i += 2;
      } else if (i + 1 < n && !isWs(P[i + 1])) {
        let k = i + 1;
        let found = -1;
        while (k < n) {
          if (P[k] === "\\") k += 2;
          else if (P[k] === "$" && !isWs(P[k - 1]) && !/\d/.test(P[k + 1] ?? "")) {
            found = k + 1;
            break;
          } else k++;
        }
        if (found >= 0) {
          out.push([i, found]);
          i = found;
        } else i++;
      } else i++;
    } else if (c === "<") {
      const m = /^<(?:\/?[A-Za-z][^<>]*|!--[\s\S]*?--)>/.exec(P.slice(i, i + 2000));
      if (m) {
        out.push([i, i + m[0].length]);
        i += m[0].length;
      } else i++;
    } else i++;
  }
  return out;
}
