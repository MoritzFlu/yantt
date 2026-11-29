// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TerminalPanel } from "../src/views/terminal";
import { setTermBackend, toBytes, type TermBackend } from "../src/terminal/backend";
import { emitCoreEvent } from "../src/ipc";

class RO { observe() {} unobserve() {} disconnect() {} }
(globalThis as { ResizeObserver?: unknown }).ResizeObserver ??= RO;
window.matchMedia ??= ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} })) as never;

function fake() {
  const calls = { open: [] as unknown[][], write: [] as unknown[][], resize: [] as unknown[][], ack: [] as unknown[][], close: [] as number[] };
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
    expect(f.calls.close).toEqual([]);
    host.querySelectorAll<HTMLElement>(".y-term-tab-close")[0]!.click();
    expect(f.calls.close).toEqual([1]);
    expect(panel.list()).toHaveLength(0);
  });

  it("a read-only output tab has no PTY and takes no input", async () => {
    const f = fake();
    setTermBackend(f.b);
    const tab = panel.newOutput("wc", "3 words\n");
    expect(tab.readOnly).toBe(true);
    tab.sendInput("rm -rf /\r");
    expect(f.calls.open).toEqual([]);
    expect(f.calls.write).toEqual([]);
    expect(await tab.foreground()).toBeNull();
    expect(host.querySelector(".xterm")).not.toBeNull();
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
