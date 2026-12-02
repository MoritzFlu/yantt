// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from "vitest";
import type { GitRepoState } from "../src/gen";
import { setInvoke } from "../src/ipc";
import { stripMetadataFlow } from "../src/git/strip";

const repo = (over: Partial<GitRepoState> = {}): GitRepoState => ({
  root: "papers",
  mode: "shared",
  kind: "plain",
  branch: "main",
  upstream: null,
  ahead: 0,
  behind: 0,
  files: [],
  folders: null,
  metadata: "minimal",
  busy: false,
  error: null,
  conflicts: [],
  merging: false,
  ...over,
});

const tick = (): Promise<void> => new Promise((r) => setTimeout(r, 0));
async function modal(title: string): Promise<HTMLElement> {
  for (let i = 0; i < 200; i++) {
    const t = document.querySelector(".y-modal-title")?.textContent;
    if (t === title) return document.querySelector<HTMLElement>(".y-modal")!;
    await tick();
  }
  throw new Error(`no dialog ${title}`);
}
const button = (m: HTMLElement, label: string): HTMLButtonElement => [...m.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label)!;

type Sent = { type: string; data?: Record<string, unknown> };
function core(): Sent[] {
  const sent: Sent[] = [];
  setInvoke(async (_c, args) => {
    const cmd = (args as { cmd: Sent }).cmd;
    sent.push(cmd);
    if (cmd.type === "stripPreview")
      return {
        type: "stripPreview",
        data: {
          files: [{ path: "papers/a.md", expect: "h1", lines: [{ del: true, line: 2, text: "created: 2026-01-02" }, { del: true, line: 7, text: "- [ ] x ^t-abcdef" }, { del: false, line: 7, text: "- [ ] x" }] }],
          skipped: ["papers/bad.md: invalid: the frontmatter is not valid YAML"],
          kept: ["papers/a.md: ^t-kkkkkk kept: referenced by b.md"],
        },
      };
    if (cmd.type === "stripApply") return { type: "stripApplied", data: { written: ["papers/a.md"], skipped: [] } };
    return { type: "ok" };
  });
  return sent;
}

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("Strip YANTT Metadata", () => {
  it("previews every change, asks again in a shared repository and applies with the previewed hashes", async () => {
    const sent = core();
    const done = stripMetadataFlow(repo());
    const k = await modal("Strip YANTT metadata");
    // Task fields hold dates: off unless asked for.
    expect(k.querySelector<HTMLInputElement>("input[data-kind=fields]")!.checked).toBe(false);
    button(k, "Preview").click();
    const p = await modal("Strip YANTT metadata: preview");
    expect(sent.some((s) => s.type === "stripApply")).toBe(false);
    expect(p.textContent).toContain("- 2: created: 2026-01-02");
    expect(p.textContent).toContain("+ 7: - [ ] x");
    expect(p.textContent).toContain("papers/bad.md");
    expect(p.textContent).toContain("^t-kkkkkk kept: referenced by b.md");
    button(p, "Strip 1 note").click();
    const c = await modal("Strip in a shared repository?");
    button(c, "Strip anyway").click();
    await done;
    expect(sent.find((s) => s.type === "stripPreview")!.data).toEqual({ scope: "papers", kinds: { frontmatter: true, ids: true, fields: false } });
    expect(sent.find((s) => s.type === "stripApply")!.data).toEqual({ files: [{ path: "papers/a.md", expect: "h1" }], kinds: { frontmatter: true, ids: true, fields: false } });
  });

  it("Cancel on the preview writes nothing", async () => {
    const sent = core();
    const done = stripMetadataFlow(repo({ mode: "backup" }));
    button(await modal("Strip YANTT metadata"), "Preview").click();
    button(await modal("Strip YANTT metadata: preview"), "Cancel").click();
    await done;
    expect(sent.map((s) => s.type)).toEqual(["stripPreview"]);
  });
});
