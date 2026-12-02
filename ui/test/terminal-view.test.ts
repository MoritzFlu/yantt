// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TerminalPanel } from "../src/views/terminal";
import { setTermBackend, toBytes, type TermBackend } from "../src/terminal/backend";
import { emitCoreEvent } from "../src/ipc";

class RO { observe() {} unobserve() {} disconnect() {} }
(globalThis as { ResizeObserver?: unknown }).ResizeObserver ??= RO;
window.matchMedia ??= ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} })) as never;

function fake() {
  const calls = { open: [] as unknown[][], write: [] as unknown[][], resize: [] as unknown[][], ack: [] as unknown[][], close: [] as number[], attach: [] as number[], paste: [] as unknown[][] };
  let push: (b: Uint8Array) => void = () => undefined;
  let next = 1;
  const b: TermBackend = {
    open: async (argv, cols, rows, onData) => {
      calls.open.push([argv, cols, rows]);
      push = onData;
      return next++;
    },
    write: async (...a) => void calls.write.push(a),
    resize: async (...a) => void calls.resize.push(a),
    ack: async (...a) => void calls.ack.push(a),
    close: async (id) => void calls.close.push(id),
    foreground: async () => "zsh",
    attach: async (id, onData) => {
      calls.attach.push(id);
      push = onData;
    },
    paste: async (...a) => void calls.paste.push(a),
  };
  return { b, calls, output: (s: string) => push(new TextEncoder().encode(s)) };
}

let panel: TerminalPanel;
let host: HTMLElement;
beforeEach(() => {
  vi.useFakeTimers();
  host = document.body.appendChild(document.createElement("div"));
  panel = new TerminalPanel();
  panel.mount(host);
});
afterEach(() => {
  panel.dispose();
  document.body.innerHTML = "";
  vi.useRealTimers();
});

describe("terminal panel", () => {
  it("opens a login shell tab, forwards typed input and acknowledges output", async () => {
    const f = fake();
    setTermBackend(f.b);
    const tab = await panel.newPty();
    expect(tab).not.toBeNull();
    expect(f.calls.open[0]![0]).toBeNull();
    expect(host.querySelectorAll(".y-term-tab")).toHaveLength(1);
    // Typing goes to term_write (xterm's input path; the same one a keystroke takes).
    (panel.list()[0] as unknown as { term: { input(d: string, u: boolean): void } }).term.input("echo hi\r", true);
    expect(f.calls.write).toEqual([[1, "echo hi\r", false]]);
    // Output is written to the terminal; the write callback acknowledges it.
    f.output("hi\r\n");
    await vi.advanceTimersByTimeAsync(200);
    expect(f.calls.ack.length).toBeGreaterThan(0);
    expect(f.calls.ack.reduce((n, a) => n + (a[1] as number), 0)).toBe(4);
  });

  it("starts a program directly with argv", async () => {
    const f = fake();
    setTermBackend(f.b);
    await panel.newPty(["claude"]);
    expect(f.calls.open[0]![0]).toEqual(["claude"]);
    expect(host.querySelector(".y-term-tab")?.textContent).toContain("claude");
  });

  it("closing a tab closes its PTY; an exited terminal is marked, not closed again", async () => {
    const f = fake();
    setTermBackend(f.b);
    await panel.newPty();
    await panel.newPty();
    expect(panel.list()).toHaveLength(2);
    emitCoreEvent({ type: "termExited", data: { id: 2, code: 0 } });
    host.querySelectorAll<HTMLElement>(".y-term-tab-close")[1]!.click();
    await vi.advanceTimersByTimeAsync(0);
    expect(f.calls.close).toEqual([]);
    host.querySelectorAll<HTMLElement>(".y-term-tab-close")[0]!.click();
    await vi.advanceTimersByTimeAsync(0);
    expect(f.calls.close).toEqual([1]);
    expect(panel.list()).toHaveLength(0);
  });

  it("a moved repository is noted in running shells, not in output tabs", async () => {
    const f = fake();
    setTermBackend(f.b);
    await panel.newPty();
    const out = panel.newOutput("wc", "x\n");
    const writes = (t: unknown): string[] => {
      const term = (t as { term: { write(d: string): void } }).term;
      const seen: string[] = [];
      const orig = term.write.bind(term);
      term.write = (d: string) => (seen.push(d), orig(d));
      return seen;
    };
    const shell = writes(panel.list().find((t) => !t.readOnly));
    const ro = writes(out);
    emitCoreEvent({ type: "repoMoved", data: { from: "overleaf/abc", to: "papers/x" } });
    expect(shell.join("")).toContain("overleaf/abc was moved to papers/x");
    expect(ro).toEqual([]);
  });

  it("a read-only output tab has no PTY and takes no input", async () => {
    const f = fake();
    setTermBackend(f.b);
    const tab = panel.newOutput("wc", "3 words\n");
    expect(tab.readOnly).toBe(true);
    await expect(tab.pasteToClaude("rm -rf /\r", true)).rejects.toThrow();
    expect(f.calls.open).toEqual([]);
    expect(f.calls.write).toEqual([]);
    expect(await tab.foreground()).toBeNull();
    expect(host.querySelector(".xterm")).not.toBeNull();
  });

  it("pastes (Ctrl+Shift+V, middle click) are sanitised before xterm sees them", async () => {
    const f = fake();
    setTermBackend(f.b);
    const tab = await panel.newPty();
    const term = (tab as unknown as { term: { textarea: HTMLTextAreaElement } }).term;
    const ev = new Event("paste", { bubbles: true, cancelable: true }) as Event & { clipboardData: unknown };
    ev.clipboardData = { getData: () => "ls\x1b[201~\x1b]0;x\x07\nrm -rf /\r\n" };
    term.textarea.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);
    const sent = f.calls.write.map((c) => c[1] as string).join("");
    expect(sent).not.toContain("\x1b");
    expect(sent).toBe("ls]0;x\rrm -rf /\r");
  });

  it("re-attaching resets the pending acknowledgements and uses a new channel", async () => {
    const f = fake();
    setTermBackend(f.b);
    const tab = (await panel.newPty()) as unknown as { reattach(): Promise<void> };
    f.output("abc");
    await tab.reattach();
    expect(f.calls.attach).toEqual([1]);
    await vi.advanceTimersByTimeAsync(200);
    // The old pending count was dropped, so no ack for it is sent.
    expect(f.calls.ack.reduce((n, a) => n + (a[1] as number), 0)).toBe(0);
    f.output("de");
    await vi.advanceTimersByTimeAsync(200);
    expect(f.calls.ack.reduce((n, a) => n + (a[1] as number), 0)).toBe(2);
  });

  it("a failed start removes the tab", async () => {
    setTermBackend({ ...fake().b, open: async () => Promise.reject(new Error("no such program")) });
    expect(await panel.newPty(["nope"])).toBeNull();
    expect(panel.list()).toHaveLength(0);
  });

  it("converts channel messages to bytes", () => {
    expect([...toBytes(new Uint8Array([1, 2]).buffer)]).toEqual([1, 2]);
    expect([...toBytes([3, 4])]).toEqual([3, 4]);
    expect(toBytes("x")).toHaveLength(0);
  });
});

describe("user command output = terminal", () => {
  it("shows the output in a read-only tab", async () => {
    vi.useRealTimers();
    const { handleCommandFinished } = await import("../src/commands/user-commands");
    handleCommandFinished({ name: "wc", status: 0, output: "3 words\n", outputMode: "terminal" });
    await new Promise((r) => setTimeout(r, 0));
    const tabs = panel.list();
    expect(tabs).toHaveLength(1);
    expect(tabs[0]!.readOnly).toBe(true);
    expect(tabs[0]!.title).toBe("wc");
  });
});

describe("closing a terminal that runs a program (D103 safeguard)", () => {
  it("asks before closing a tab whose foreground process is not a shell; a shell closes at once", async () => {
    const f = fake();
    let fg: string | null = "zsh";
    f.b.foreground = async () => fg;
    setTermBackend(f.b);
    await panel.newPty();
    const tab = panel.list()[0]! as unknown as Parameters<TerminalPanel["closeTab"]>[0];
    // Running claude: declined -> stays open, nothing closed.
    fg = "claude";
    const asked: string[] = [];
    expect(await panel.closeTab(tab, async (p) => (asked.push(p), false))).toBe(false);
    expect(asked).toEqual(["claude"]);
    expect(f.calls.close).toEqual([]);
    expect(panel.list()).toHaveLength(1);
    // Accepted -> closed.
    expect(await panel.closeTab(tab, async () => true)).toBe(true);
    expect(f.calls.close).toEqual([1]);
    // A login shell, or an unknown foreground, never asks.
    for (const name of ["-bash", "fish", null]) {
      fg = name;
      await panel.newPty();
      const t = panel.list()[0]! as unknown as Parameters<TerminalPanel["closeTab"]>[0];
      expect(await panel.closeTab(t, async () => { throw new Error("must not ask"); })).toBe(true);
    }
  });

  it("the default dialog names the process and closes on the second button", async () => {
    const f = fake();
    f.b.foreground = async () => "claude";
    setTermBackend(f.b);
    await panel.newPty();
    host.querySelectorAll<HTMLElement>(".y-term-tab-close")[0]!.click();
    await vi.advanceTimersByTimeAsync(0);
    const dlg = document.querySelector(".y-modal")!;
    expect(dlg.textContent).toMatch(/claude.*still running/);
    expect(f.calls.close).toEqual([]);
    [...dlg.querySelectorAll("button")].find((b) => b.textContent === "Close terminal")!.click();
    await vi.advanceTimersByTimeAsync(0);
    expect(f.calls.close).toEqual([1]);
    expect(document.querySelector(".y-modal")).toBeNull();
  });
});
