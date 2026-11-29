import { describe, expect, it } from "vitest";
import { PASTE_MODE_TIMEOUT_MS, buildPayload, lineRange, pasteInto, sanitisePaste, sendToClaude, type SendHost } from "../src/commands/claude";
import type { TerminalTab } from "../src/views/terminal";

describe("sanitisePaste", () => {
  const table: Array<[string, string, string]> = [
    ["plain text", "a b\tc\nd", "a b\tc\nd"],
    ["ESC sequences lose the ESC", "x\x1b[31my\x1b]0;t\x07z", "x[31my]0;tz"],
    ["C0 controls", "a\x00b\x01c\x08d\x0be\x0cf\x0eg\x1fh", "abcdefgh"],
    ["CRLF becomes LF, lone CR is dropped", "a\r\nb\rc", "a\nbc"],
    ["DEL", "a\x7fb", "ab"],
    ["C1 controls", "a\u0080b\u009bc\u009fd e", "abcd e"],
    ["paste end marker with ESC", "a\x1b[201~echo pwned\r", "aecho pwned"],
    ["paste end marker without ESC", "a[201~b[200~c", "abc"],
    ["marker assembled by removal", "[20[201~1~x", "x"],
    ["nested markers", "[2[200~0[201~1~", ""],
    ["unicode kept", "Grüße \u{1F600} 日本", "Grüße \u{1F600} 日本"],
  ];
  for (const [name, input, want] of table) it(name, () => expect(sanitisePaste(input)).toBe(want));

  it("never leaves ESC, C0 (except tab, newline) or C1", () => {
    let all = "";
    for (let c = 0; c < 0xa0; c++) all += String.fromCharCode(c);
    const out = sanitisePaste(`${all}[201~`);
    const printable = String.fromCharCode(...Array.from({ length: 0x7f - 0x20 }, (_, i) => 0x20 + i));
    expect(out).toBe(`\t\n${printable}`.replace(/\[20[01]~/g, ""));
    expect(out).not.toContain("\x1b");
  });
});

describe("payload", () => {
  const doc = (text: string) => {
    const starts = [0];
    for (let i = 0; i < text.length; i++) if (text[i] === "\n") starts.push(i + 1);
    return {
      lineAt(pos: number) {
        let n = 0;
        while (n + 1 < starts.length && starts[n + 1]! <= pos) n++;
        return { number: n + 1, from: starts[n]! };
      },
    };
  };
  it("computes the line range", () => {
    const d = doc("aa\nbb\ncc\ndd");
    expect(lineRange(d, 0, 2)).toEqual([1, 1]);
    expect(lineRange(d, 1, 7)).toEqual([1, 3]);
    // Ends at the start of line 3: line 3 is not included.
    expect(lineRange(d, 0, 6)).toEqual([1, 2]);
    expect(lineRange(d, 3, 3)).toEqual([2, 2]);
  });
  it("builds mention and fence, widening the fence around backticks", () => {
    expect(buildPayload("notes/a.md", 3, 5, "x\ny\n")).toBe("@notes/a.md#L3-5\n```\nx\ny\n```\n");
    expect(buildPayload("a.md", 1, 1, "```js\nx\n```")).toBe("@a.md#L1-1\n````\n```js\nx\n```\n````\n");
  });
});

class FakeTab implements TerminalTab {
  key = 0;
  title = "t";
  readOnly = false;
  ended = false;
  lastFocus = 0;
  sent: string[] = [];
  activated = false;
  constructor(
    public fg: string | null,
    public bracketed = true,
  ) {}
  foreground = async () => this.fg;
  bracketedPaste = () => this.bracketed;
  sendInput = (d: string) => void this.sent.push(d);
  activate = () => void (this.activated = true);
}

function host(tabs: FakeTab[], spawned?: () => FakeTab | null) {
  let t = 0;
  const notes: string[] = [];
  const h: SendHost & { notes: string[]; spawns: number } = {
    notes,
    spawns: 0,
    tabs: () => tabs,
    async spawnClaude() {
      h.spawns++;
      return spawned?.() ?? null;
    },
    reveal: (tab) => tab.activate(),
    notify: (m) => void notes.push(m),
    sleep: async (ms) => void (t += ms),
    now: () => t,
  };
  return h;
}

describe("sendToClaude", () => {
  const payload = "@a.md#L1-2\n```\nx\ny\n```\n";

  it("pastes into the first tab (MRU order) whose foreground is claude, as a bracketed paste", async () => {
    const shell = new FakeTab("zsh");
    const c1 = new FakeTab("claude");
    const c2 = new FakeTab("claude");
    const h = host([shell, c1, c2]);
    expect(await sendToClaude(payload, h)).toBe("sent");
    expect(h.spawns).toBe(0);
    expect(c1.sent).toEqual(["\x1b[200~@a.md#L1-2\r```\rx\ry\r```\r\x1b[201~"]);
    expect(c2.sent).toEqual([]);
    expect(shell.sent).toEqual([]);
    expect(c1.activated).toBe(true);
  });

  it("never sends Enter: the paste ends inside the bracket", async () => {
    const c = new FakeTab("claude");
    await sendToClaude(payload, host([c]));
    const s = c.sent[0]!;
    expect(s.endsWith("\x1b[201~")).toBe(true);
    expect(s.slice(0, -"\x1b[201~".length).endsWith("\r")).toBe(true); // newline inside the paste, not a submit
    expect(c.sent).toHaveLength(1);
  });

  it("never pastes into a terminal that is not running claude", async () => {
    const shell = new FakeTab("bash");
    const gone = new FakeTab("claude");
    gone.ended = true;
    const ro = new FakeTab("claude");
    ro.readOnly = true;
    const spawned = new FakeTab("claude");
    const h = host([shell, gone, ro], () => spawned);
    await sendToClaude(payload, h);
    expect(h.spawns).toBe(1);
    expect(shell.sent).toEqual([]);
    expect(gone.sent).toEqual([]);
    expect(ro.sent).toEqual([]);
    expect(spawned.sent).toHaveLength(1);
  });

  it("starts claude and waits for bracketed paste mode", async () => {
    const spawned = new FakeTab("claude", false);
    const h = host([], () => spawned);
    let polls = 0;
    const sleep = h.sleep;
    h.sleep = async (ms) => {
      await sleep(ms);
      if (++polls === 5) spawned.bracketed = true;
    };
    expect(await sendToClaude(payload, h)).toBe("sent");
    expect(polls).toBe(5);
    expect(spawned.sent).toHaveLength(1);
  });

  it("times out after 5 s without pasting", async () => {
    const spawned = new FakeTab("claude", false);
    const h = host([], () => spawned);
    expect(await sendToClaude(payload, h)).toBe("timeout");
    expect(spawned.sent).toEqual([]);
    expect(h.now()).toBeGreaterThanOrEqual(PASTE_MODE_TIMEOUT_MS);
    expect(h.notes).toHaveLength(1);
  });

  it("gives up when the spawned claude exits", async () => {
    const spawned = new FakeTab("claude", false);
    spawned.ended = true;
    const h = host([], () => spawned);
    expect(await sendToClaude(payload, h)).toBe("failed");
    expect(spawned.sent).toEqual([]);
  });

  it("does nothing more when claude cannot be started", async () => {
    const h = host([], () => null);
    expect(await sendToClaude(payload, h)).toBe("failed");
  });

  it("refuses a multi-line send without bracketed paste", async () => {
    const c = new FakeTab("claude", false);
    const h = host([c]);
    expect(await sendToClaude(payload, h)).toBe("refused");
    expect(c.sent).toEqual([]);
    expect(h.notes[0]).toMatch(/bracketed paste/);
  });

  it("sanitises what it sends", () => {
    const c = new FakeTab("claude");
    pasteInto(c, "a\x1b[201~\x1b]52;c;x\x07b\n", () => undefined);
    expect(c.sent).toEqual(["\x1b[200~a]52;c;xb\r\x1b[201~"]);
  });

  it("a single line without bracketed paste is typed without a newline", () => {
    const c = new FakeTab("claude", false);
    expect(pasteInto(c, "one line", () => undefined)).toBe("sent");
    expect(c.sent).toEqual(["one line"]);
  });
});
