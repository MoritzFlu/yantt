import { describe, expect, it } from "vitest";
import { reflow, type ReflowChange } from "../src/editor/reflow";

function apply(text: string, changes: ReflowChange[]): string {
  let out = "";
  let pos = 0;
  for (const c of changes) {
    expect(c.from).toBeGreaterThanOrEqual(pos);
    out += text.slice(pos, c.from) + c.insert;
    pos = c.to;
  }
  return out + text.slice(pos);
}

const SEPS = ["\n", "\r\n"];
const conv = (s: string, sep: string) => s.replace(/\n/g, sep);

// [name, input, expected] written with \n; converted per separator.
const corpus: [string, string, string][] = [
  ["simple split", "One. Two. Three.", "One.\nTwo.\nThree."],
  ["bang and question", "Really? Yes! Fine.", "Really?\nYes!\nFine."],
  ["join in-sentence break", "This is\na sentence.", "This is a sentence."],
  ["join with trailing space", "foo \nbar", "foo bar"],
  ["double space between sentences", "One.  Two.", "One.\nTwo."],
  ["closing quote", 'He said "Stop." Then left.', 'He said "Stop."\nThen left.'],
  ["closing paren", "(See above.) Next one.", "(See above.)\nNext one."],
  ["e.g.", "Use tools, e.g. Make and Ninja. Then go.", "Use tools, e.g. Make and Ninja.\nThen go."],
  ["Dr.", "Dr. Smith arrived. He sat.", "Dr. Smith arrived.\nHe sat."],
  ["initial", "J. Smith wrote it. Good.", "J. Smith wrote it.\nGood."],
  ["decimal", "Pi is 3.14 and e is 2.72. Done.", "Pi is 3.14 and e is 2.72.\nDone."],
  ["ellipsis lowercase", "Well... maybe so. Okay.", "Well... maybe so.\nOkay."],
  ["ellipsis uppercase", "Well... Maybe.", "Well...\nMaybe."],
  ["url", "See https://a.b/c.d for more. Then.", "See https://a.b/c.d for more.\nThen."],
  ["et al.", "Smith et al. showed it. Next.", "Smith et al. showed it.\nNext."],
  ["Fig. and Eq.", "See Fig. 3 and Eq. (2) here. Next.", "See Fig. 3 and Eq. (2) here.\nNext."],
  ["month", "On Jan. 5 it rained. Next.", "On Jan. 5 it rained.\nNext."],
  ["U.S. and Ph.D.", "The U.S. Ph.D. holders won. Next.", "The U.S. Ph.D. holders won.\nNext."],
  ["lowercase after period joins", "foo.\nbar baz.", "foo. bar baz."],
  ["emphasis closer", "**Done.** Next one.", "**Done.**\nNext one."],
  ["numbered marker, split indented", "1. First item. Second sentence.\n2. Next", "1. First item.\n   Second sentence.\n2. Next"],
  ["bullet continuation joined", "- a long\n  item here.\n- two", "- a long item here.\n- two"],
  ["bullet split indented", "- One. Two.", "- One.\n  Two."],
  ["list lazy indent joined", "- one\n    two", "- one two"],
  ["fenced code", "```\nA. B.\n  c\n```\nText. More.", "```\nA. B.\n  c\n```\nText.\nMore."],
  ["tilde fence", "~~~js\na. B\n~~~\n\nOne. Two.", "~~~js\na. B\n~~~\n\nOne.\nTwo."],
  ["math block", "$$\na. B\nc\n$$\n\nAa. Bb", "$$\na. B\nc\n$$\n\nAa.\nBb"],
  ["one-line math block", "$$a. B$$\nOne. Two.", "$$a. B$$\nOne.\nTwo."],
  ["indented code", "Para one.\n\n    Code. Here.\n    more\n\nAfter. Two.", "Para one.\n\n    Code. Here.\n    more\n\nAfter.\nTwo."],
  ["inline code", "Use `a. B` here. Then `c\nd` ok.", "Use `a. B` here.\nThen `c\nd` ok."],
  ["inline math", "Let $a. B$ hold. Then $x$ is.", "Let $a. B$ hold.\nThen $x$ is."],
  ["dollar amounts not math", "It costs $5. Then $6. Next.", "It costs $5.\nThen $6.\nNext."],
  ["html block", "<div>A. B</div>\n\nOne. Two.", "<div>A. B</div>\n\nOne.\nTwo."],
  ["inline html tag", 'See <a href="x. Y">Link</a> now. Next.', 'See <a href="x. Y">Link</a> now.\nNext.'],
  ["table", "| a. B | c. D |\n|---|---|\n| e. F | g |\n\nOne. Two.", "| a. B | c. D |\n|---|---|\n| e. F | g |\n\nOne.\nTwo."],
  ["table without leading pipe", "a. B | c\n--- | ---\ne. F | g\n\nOne. Two.", "a. B | c\n--- | ---\ne. F | g\n\nOne.\nTwo."],
  ["heading", "# Title. More\nOne. Two.", "# Title. More\nOne.\nTwo."],
  ["setext heading", "Title. One\n===\nText. Two.", "Title. One\n===\nText.\nTwo."],
  ["front matter", "---\ntitle: A. B\n---\nOne. Two.", "---\ntitle: A. B\n---\nOne.\nTwo."],
  ["blockquote split", "> One. Two.\n> Three four.", "> One.\n> Two.\n> Three four."],
  ["blockquote join", "> a long\n> line.", "> a long line."],
  ["list in blockquote", "> - one. Two.", "> - one.\n>   Two."],
  ["blank lines preserved", "One. Two.\n\n\nThree. Four.", "One.\nTwo.\n\n\nThree.\nFour."],
  ["hard break spaces", "a  \nb\nc", "a  \nb c"],
  ["hard break backslash", "a\\\nb\nc", "a\\\nb c"],
  ["already one per line", "One.\nTwo.\nThree.", "One.\nTwo.\nThree."],
  ["no marker created at line start", "He won. 2. Then", "He won. 2.\nThen"],
  ["hr kept", "One. Two.\n\n---\n\nThree. Four.", "One.\nTwo.\n\n---\n\nThree.\nFour."],
];

describe("reflow corpus", () => {
  for (const sep of SEPS) {
    for (const [name, input, expected] of corpus) {
      it(`${name} (${JSON.stringify(sep)})`, () => {
        const text = conv(input, sep);
        const out = apply(text, reflow(text, sep));
        expect(out).toBe(conv(expected, sep));
        expect(reflow(out, sep)).toEqual([]);
      });
    }
  }

  it("lone \\r is text, never a split or join point", () => {
    const t = "One. Two\rthree. Four.";
    expect(apply(t, reflow(t, "\n"))).toBe("One.\nTwo\rthree.\nFour.");
    const u = "One. Two\rthree. Four.".replace(/\n/g, "\r\n");
    expect(apply(u, reflow(u, "\r\n"))).toBe("One.\r\nTwo\rthree.\r\nFour.");
  });

  it("does not join across a line ending in a lone \\r", () => {
    const t = "a\r\nb";
    expect(reflow(t, "\n")).toEqual([]);
    const m = "foo\rbar\r\nbaz qux\rquux. Next";
    expect(apply(m, reflow(m, "\r\n"))).toBe("foo\rbar baz qux\rquux.\r\nNext");
    const x = "x\r\ny. Z";
    expect(apply(x, reflow(x, "\n"))).toBe("x\r\ny.\nZ");
  });

  it("separator \\r", () => {
    const t = "One. Two.\rthree\rfour.";
    expect(apply(t, reflow(t, "\r"))).toBe("One.\rTwo. three four.");
  });

  it("abbreviations option replaces defaults", () => {
    expect(reflow("Say foo. Bar.", "\n", { abbreviations: ["foo."] })).toEqual([]);
    const t = "Dr. Smith.";
    expect(apply(t, reflow(t, "\n", { abbreviations: [] }))).toBe("Dr.\nSmith.");
  });

  it("empty and trivial input", () => {
    expect(reflow("", "\n")).toEqual([]);
    expect(reflow("\n\n", "\n")).toEqual([]);
  });
});

// ---- property tests ----

function prng(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const WORDS = ["alpha", "beta", "gamma", "delta", "3.14", "x", "e.g.", "i.e.", "etc.", "Dr.", "vs.", "(maybe)", "\"quoted\"", "J.", "Fig.", "a.b", "foo.py", "**bold**", "_it_", "$x$"];

function gen(seed: number) {
  const r = prng(seed);
  const pick = <T>(a: readonly T[]) => a[Math.floor(r() * a.length)];
  const sep = pick(["\n", "\r\n"]);
  let doc = "";
  const prot: [number, number][] = [];
  const add = (s: string) => (doc += s);
  const addProt = (s: string) => {
    prot.push([doc.length, doc.length + s.length]);
    doc += s;
  };
  const para = (list: boolean) => {
    const wrap = list ? [" ", sep + "  "] : [" ", sep, "  " + sep];
    const ns = 1 + Math.floor(r() * 4);
    for (let k = 0; k < ns; k++) {
      const nw = 1 + Math.floor(r() * 6);
      const words: string[] = [];
      for (let w = 0; w < nw; w++) words.push(r() < 0.12 ? "`c. D e`" : pick(WORDS));
      const first = words[0];
      if (!first.startsWith("`")) words[0] = first[0].toUpperCase() + first.slice(1);
      let any = "";
      for (let w = 0; w < words.length; w++) {
        if (w > 0) any += r() < 0.15 ? pick(wrap) : " ";
        if (words[w].startsWith("`")) {
          if (any) add(any);
          any = "";
          if (r() < 0.3) {
            // line break inside the code span must stay untouched
            const s = "`c" + sep + "D e`";
            addProt(s);
          } else addProt(words[w]);
        } else any += words[w];
      }
      add(any);
      add(pick([".", "!", "?", ".)", ".\""]).replace(/^\.\)$/, ".") );
      if (k < ns - 1) add(pick([" ", "  ", sep, " ", sep + "  "].slice(0, list ? 4 : 5)));
    }
  };
  const nb = 1 + Math.floor(r() * 6);
  if (r() < 0.2) {
    addProt("---" + sep + "title: A. B" + sep + "---" + sep);
  }
  for (let b = 0; b < nb; b++) {
    const k = r();
    if (k < 0.45) para(false);
    else if (k < 0.65) {
      const items = 1 + Math.floor(r() * 3);
      for (let it = 0; it < items; it++) {
        add("- ");
        para(true);
        if (it < items - 1) add(sep);
      }
    } else if (k < 0.75) addProt("```" + sep + "A. B. c" + sep + "d. E" + sep + "```");
    else if (k < 0.82) addProt("# Head. Line");
    else if (k < 0.88) addProt("| a. B | c. D |" + sep + "|---|---|" + sep + "| e. F | g |");
    else if (k < 0.93) addProt("$$" + sep + "a. B" + sep + "$$");
    else if (k < 0.97) addProt("        Code. Here. More");
    else addProt("<div>A. B." + sep + "C. D</div>");
    if (b < nb - 1) add(sep + sep);
  }
  return { doc, sep, prot };
}

describe("reflow properties", () => {
  // D15: reflow may add or remove the blockquote prefix of split/joined lines, so prefixes at line starts are not compared.
  const stripWs = (s: string, sep: string) =>
    s
      .replace(/(^|[\r\n])[ \t]*(>[ \t]*)+/g, "$1")
      .replace(new RegExp(`[ \\t${sep.replace(/\r/g, "\\r").replace(/\n/g, "\\n")}]`, "g"), "");

  it("blockquote splits and joins change only whitespace and the quote prefix", () => {
    for (const sep of ["\n", "\r\n"]) {
      for (const doc of ["> One. Two.\n> Three four.", "> a long\n> line.", "> - one. Two.\n\n>> Deep. Down. here"]) {
        const d = doc.replace(/\n/g, sep);
        const out = apply(d, reflow(d, sep));
        expect(out).not.toBe(d);
        expect(stripWs(out, sep)).toBe(stripWs(d, sep));
        expect(reflow(out, sep)).toEqual([]);
      }
    }
  });

  it("whitespace-only, idempotent, protected regions untouched", () => {
    let changed = 0;
    for (let seed = 1; seed <= 600; seed++) {
      const { doc, sep, prot } = gen(seed);
      const ch = reflow(doc, sep);
      const out = apply(doc, ch);
      const ctx = `seed ${seed}: ${JSON.stringify(doc)}`;
      expect(stripWs(out, sep), ctx).toBe(stripWs(doc, sep));
      expect(reflow(out, sep), ctx + ` -> ${JSON.stringify(out)}`).toEqual([]);
      for (const c of ch) {
        expect(doc.slice(c.from, c.to).replace(/[ \t]/g, "").replace(new RegExp(sep === "\n" ? "\\n" : "\\r\\n", "g"), ""), ctx).toBe("");
        for (const [a, b] of prot) expect(c.from < b && c.to > a, ctx).toBe(false);
      }
      if (ch.length) changed++;
    }
    expect(changed).toBeGreaterThan(200);
  });
});
