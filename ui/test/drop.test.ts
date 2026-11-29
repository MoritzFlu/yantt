// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { EditorFixture } from "./support/editor-fixture";
import { dropMarkdown, handleDrop, relativePath } from "../src/commands/drop";
import { setInvoke } from "../src/ipc";
import { setActiveController } from "../src/editor/controllers";
import type { DropItem } from "../src/gen/DropItem";

const fx = new EditorFixture();
afterEach(() => {
  fx.disposeAll();
  document.body.innerHTML = "";
});

const it_ = (over: Partial<DropItem>): DropItem => ({ kind: "image", name: "cat.png", abs: "/tmp/cat.png", path: "assets/cat.png", size: 10, error: null, ...over });

describe("drop markdown", () => {
  it("relative paths from the note directory", () => {
    expect(relativePath("", "assets/a.png")).toBe("assets/a.png");
    expect(relativePath("notes", "assets/a.png")).toBe("../assets/a.png");
    expect(relativePath("notes/x", "notes/y/a.png")).toBe("../y/a.png");
    expect(relativePath("notes", "notes/a.png")).toBe("a.png");
  });
  it("images become image links, files plain links, outside files file:// links", () => {
    const md = dropMarkdown(
      [it_({}), it_({ kind: "link", name: "my paper (v2).pdf", abs: "/home/u/my paper (v2).pdf", path: null }), it_({ kind: "link", name: "n.md", path: "x/n.md" }), it_({ kind: "failed", path: null })],
      "notes",
    );
    expect(md).toBe("![cat](../assets/cat.png)\n\n[my paper \\(v2\\).pdf]".replace("\\(", "(").replace("\\)", ")") + "(file:///home/u/my%20paper%20%28v2%29.pdf)\n\n[n.md](../x/n.md)");
  });
});

describe("handleDrop", () => {
  let calls: unknown[] = [];
  beforeEach(() => {
    calls = [];
  });
  const reply = (items: DropItem[]) => async (_c: string, a?: Record<string, unknown>) => {
    const cmd = (a as { cmd: { type: string } }).cmd;
    if (cmd.type === "dropFiles") calls.push(cmd);
    return { type: "dropped", data: { items } };
  };

  it("inserts the markdown at the cursor of the active note", async () => {
    const c = fx.make({ text: "hello\n" });
    setActiveController(c);
    c.view.posAtCoords = () => 6; // jsdom has no layout
    setInvoke(reply([it_({})]));
    await handleDrop(["/tmp/cat.png"], 0, 0);
    expect(c.view.state.doc.toString()).toBe("hello\n![cat](assets/cat.png)");
    expect(calls).toEqual([{ type: "dropFiles", data: { note: "n.md", paths: ["/tmp/cat.png"], allowLarge: false } }]);
    setActiveController(null);
  });

  it("a non-image is only linked", async () => {
    const c = fx.make({ text: "" });
    setActiveController(c);
    setInvoke(reply([it_({ kind: "link", name: "p.pdf", abs: "/h/p.pdf", path: null })]));
    await handleDrop(["/h/p.pdf"], 0, 0);
    expect(c.view.state.doc.toString()).toBe("[p.pdf](file:///h/p.pdf)");
    setActiveController(null);
  });

  it("large images are copied only after the user confirms", async () => {
    const c = fx.make({ text: "" });
    setActiveController(c);
    let n = 0;
    setInvoke(async (_c, a) => {
      const cmd = (a as { cmd: { data: { allowLarge: boolean; paths: string[] } } }).cmd;
      if (!cmd.data) return { type: "ok" };
      calls.push(cmd.data.allowLarge);
      n++;
      return n === 1
        ? { type: "dropped", data: { items: [it_({ kind: "confirm", name: "big.png", abs: "/o/big.png", path: null, size: 30e6 })] } }
        : { type: "dropped", data: { items: [it_({ name: "big.png", abs: "/o/big.png", path: "assets/big.png" })] } };
    });
    const p = handleDrop(["/o/big.png"], 0, 0);
    await new Promise((r) => setTimeout(r, 0));
    const dialog = document.querySelector(".y-modal")!;
    expect(dialog.textContent).toContain("big.png (28.6 MB)");
    [...dialog.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "Copy")!.click();
    await p;
    expect(calls).toEqual([false, true]);
    expect(c.view.state.doc.toString()).toBe("![big](assets/big.png)");
    setActiveController(null);
  });

  it("declining the confirmation copies nothing and inserts nothing", async () => {
    const c = fx.make({ text: "x" });
    setActiveController(c);
    setInvoke(reply([it_({ kind: "confirm", name: "big.png", abs: "/o/big.png", path: null, size: 30e6 })]));
    const p = handleDrop(["/o/big.png"], 0, 0);
    await new Promise((r) => setTimeout(r, 0));
    [...document.querySelectorAll<HTMLButtonElement>(".y-modal button")].find((b) => b.textContent === "Cancel")!.click();
    await p;
    expect(calls.length).toBe(1);
    expect(c.view.state.doc.toString()).toBe("x");
    setActiveController(null);
  });
});
