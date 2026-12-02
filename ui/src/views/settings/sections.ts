import type { SettingDef } from "../../gen";
import { dispatch } from "../../ipc";
import { gitStore } from "../../git/store";
import { gitEnableBackup } from "../../git/actions";
import { runCommand } from "../../registry";
import { errorText } from "../../util/error";
import { button, h, sectionHead, type SettingsHost } from "./host";
import { renderKeybindings } from "./keybindings";
import { sectionOf, type SectionId } from "./model";
import { settingRow } from "./rows";
import { renderTasks } from "./tasks";

const rowsOf = (host: SettingsHost, id: SectionId): HTMLElement[] =>
  host.snapshot().schema.filter((d: SettingDef) => sectionOf(d) === id && d.kind.type !== "theme").map((d) => settingRow(host, d));

function note(text: string): HTMLElement {
  return h("p", "y-set-note", text);
}

function general(host: SettingsHost): HTMLElement {
  const s = host.snapshot();
  const root = h("div", "y-set-section");
  root.append(sectionHead("General", "Where your notes and settings live."));
  const info = h("dl", "y-set-info");
  const configFile = s.files.find((f) => f.file === "config")?.path ?? "";
  const dir = configFile.replace(/\/[^/]*$/, "");
  for (const [k, v] of [
    ["Notes folder", s.vault ?? "none open"],
    ["Settings folder", dir],
    ["User settings", "config.toml and keymap.toml in the settings folder (all notes folders)"],
    ["Vault settings", ".notes.toml in the notes folder (tasks, repositories)"],
  ] as const) info.append(h("dt", "", k), h("dd", "", v));
  root.append(info);
  const row = h("div", "y-set-actions");
  row.append(button("Open another notes folder…", () => void runCommand("vault.open").catch(() => undefined)));
  root.append(row, note("Changes apply as you make them. Every control writes to the matching file and keeps its comments."));
  return root;
}

function editor(host: SettingsHost): HTMLElement {
  const root = h("div", "y-set-section");
  root.append(sectionHead("Editor", "How the text looks while you write."));
  root.append(...rowsOf(host, "editor"));
  return root;
}

function appearance(host: SettingsHost): HTMLElement {
  const root = h("div", "y-set-section");
  root.append(sectionHead("Appearance", "The theme is stored in config.toml. The moon button in the top bar only switches for this session."));
  const s = host.snapshot();
  const chosen = (s.values.find((v) => v.key === "theme")?.value ?? null) as string | null;
  if (s.themeOverride !== null) {
    const bar = h("div", "y-set-override");
    bar.append(h("span", "", `Overridden by the quick toggle for this session: ${s.themeOverride}.`));
    bar.append(button("Use the setting again", () => void host.clearThemeOverride()));
    root.append(bar);
  }
  const grid = h("div", "y-theme-grid");
  grid.setAttribute("role", "radiogroup");
  grid.setAttribute("aria-label", "Theme");
  const cards = new Map<string, HTMLButtonElement>();
  for (const t of host.themes()) {
    const card = h("button", "y-theme-card");
    card.type = "button";
    card.dataset.theme = t.id;
    card.setAttribute("role", "radio");
    const [bg, fg, accent, heading, link, codeBg] = t.swatches;
    const prev = h("div", "y-theme-preview");
    if (bg) prev.style.background = bg;
    if (fg) prev.style.color = fg;
    const hd = h("div", "y-theme-sample-heading", "Heading");
    if (heading) hd.style.color = heading;
    const body = h("div", "y-theme-sample-body");
    body.append(document.createTextNode("Body text with a "));
    const a = h("span", "", "link");
    if (link) a.style.color = link;
    const code = h("span", "y-theme-sample-code", "code");
    if (codeBg) code.style.background = codeBg;
    body.append(a, document.createTextNode(" and "), code);
    const bar = h("div", "y-theme-sample-accent");
    if (accent) bar.style.background = accent;
    prev.append(hd, body, bar);
    card.append(prev, h("div", "y-theme-name", t.title), h("div", "y-theme-kind y-muted", `${t.appearance}${t.builtin ? "" : " · yours"}`));
    card.addEventListener("click", () => void host.save("config", [{ type: "set", key: "theme", value: t.id }]).then(() => update()));
    cards.set(t.id, card);
    grid.append(card);
  }
  const update = (): void => {
    const v = (host.snapshot().values.find((x) => x.key === "theme")?.value ?? null) as string | null;
    for (const [id, c] of cards) c.setAttribute("aria-checked", String(id === v));
  };
  host.onUpdate(update);
  update();
  root.append(grid);
  const err = h("div", "y-set-error");
  err.hidden = true;
  host.onUpdate(() => {
    const m = host.errors.get("theme");
    err.textContent = m ?? "";
    err.hidden = !m;
  });
  root.append(err);
  if (chosen === null) root.append(note("No theme chosen: Paper in light mode and Ink in dark mode, following the system."));
  if (chosen !== null) root.append(button("Follow the system again", () => void host.save("config", [{ type: "reset", key: "theme" }]).then(() => host.clearThemeOverride())));
  root.append(...rowsOf(host, "appearance"));
  const css = h("div", "y-set-actions");
  css.append(h("span", "y-set-label", "User CSS"), button("Edit user.css as text", () => host.openText("userCss")));
  root.append(h("h3", "y-set-subtitle", "Your own styles"), note("user.css is applied after the theme and reloaded when saved."), css);
  return root;
}

function git(host: SettingsHost): HTMLElement {
  const root = h("div", "y-set-section");
  root.append(sectionHead("Git", "Backup commits the notes folder after a few idle minutes and pushes it."));
  const status = h("div", "y-set-info-line");
  const result = h("div", "y-set-error");
  result.hidden = true;
  const enable = button("Enable backup", async () => {
    const e = await gitEnableBackup();
    result.textContent = e ?? "";
    result.hidden = e === null;
  });
  const draw = (): void => {
    const store = gitStore();
    const repo = store.vaultRepo();
    if (!host.snapshot().vault) status.textContent = "Open a notes folder first.";
    else if (!repo) status.textContent = "The notes folder is not a git repository yet.";
    else if (repo.mode === "backup") status.textContent = `Backup is on${repo.branch ? ` (branch ${repo.branch}` : " ("}${repo.ahead ? `, ${repo.ahead} to push` : ""}${repo.behind ? `, ${repo.behind} behind` : ""}).`;
    else status.textContent = "Backup is off for this repository.";
    enable.hidden = !repo || repo.mode === "backup";
    if (repo?.error) {
      result.textContent = repo.error;
      result.hidden = false;
    }
  };
  host.onDispose(gitStore().subscribe(draw));
  draw();
  root.append(status, enable, result);
  root.append(h("h3", "y-set-subtitle", "Repositories"), note("Other git repositories inside the notes folder. Add one, or choose which of its folders are checked out."));
  const repos = h("div", "y-set-repos");
  const drawRepos = (): void => {
    repos.textContent = "";
    for (const r of gitStore().repos().filter((x) => x.root !== "")) {
      const row = h("div", "y-set-repo");
      const what = r.kind === "overleaf" ? "Overleaf project" : r.folders ? `folders: ${r.folders.join(", ")}` : "all folders";
      row.append(h("span", "y-set-repo-name", r.root), h("span", "y-set-label", `${r.mode === "backup" ? "backup" : "shared"} · ${what}`), h("span", "y-set-label y-repo-badge", `metadata ${r.metadata}`));
      row.append(button("Edit…", () => void import("../../git/repodialog").then((m) => m.editRepositoryFlow(r.root)), "y-set-btn y-set-repo-config"));
      if (r.kind === "plain") row.append(button("Edit folders…", () => void import("../../git/repodialog").then((m) => m.editFoldersFlow(r.root)), "y-set-btn y-set-repo-edit"));
      repos.append(row);
    }
  };
  host.onDispose(gitStore().subscribe(drawRepos));
  drawRepos();
  const add = h("div", "y-set-actions");
  add.append(button("Add repository…", () => void import("../../git/repodialog").then((m) => m.addRepositoryFlow()), "y-set-btn y-set-repo-add"));
  root.append(repos, add);
  root.append(
    h("h3", "y-set-subtitle", "Identity"),
    note("Commits are made with your git identity. If a commit fails because none is set, run: git config --global user.name \"Your Name\" and git config --global user.email you@example.org"),
    h("h3", "y-set-subtitle", "More"),
    note("Repositories inside the notes folder and their modes (backup or shared) are listed in .notes.toml."),
  );
  const a = h("div", "y-set-actions");
  a.append(button("Open .notes.toml as text", () => host.openText("notes")));
  root.append(a);
  return root;
}

function zotero(host: SettingsHost): HTMLElement {
  const root = h("div", "y-set-section");
  root.append(sectionHead("Zotero", "Citations come from the Better BibTeX plug-in of the running Zotero on this machine."));
  root.append(...rowsOf(host, "zotero"));
  const out = h("div", "y-zotero-result");
  out.setAttribute("role", "status");
  const test = button("Test connection", async () => {
    out.textContent = "Testing…";
    out.className = "y-zotero-result";
    try {
      const r = await dispatch({ type: "testZotero" });
      if (r.type === "connectionTest") {
        out.textContent = r.data.result.message;
        out.classList.add(r.data.result.ok ? "y-zotero-ok" : "y-set-error");
      }
    } catch (e) {
      out.textContent = errorText(e);
      out.classList.add("y-set-error");
    }
  }, "y-set-btn y-zotero-test");
  const a = h("div", "y-set-actions");
  a.append(test, out);
  root.append(a);
  return root;
}

function lint(host: SettingsHost): HTMLElement {
  const root = h("div", "y-set-section");
  root.append(sectionHead("Lint", "Regex rules and external checkers run after a note is saved."));
  const rows = host.snapshot().lint;
  if (rows.length === 0) root.append(note("No rules or tools are configured."));
  else {
    const t = h("div", "y-set-list");
    for (const r of rows) {
      const row = h("div", "y-set-listrow");
      row.append(h("span", "y-set-badge", r.kind), h("span", "y-set-listname", r.name), h("code", "y-set-code", r.detail), h("span", "y-muted", r.severity ?? ""));
      t.append(row);
    }
    root.append(t);
  }
  root.append(note("Rules ([[lint.rule]]) and tools ([[lint.tool]]) are edited in config.toml; the commented template there shows every option."));
  const a = h("div", "y-set-actions");
  a.append(button("Open config.toml as text", () => host.openText("config")));
  root.append(a);
  return root;
}

function plots(host: SettingsHost): HTMLElement {
  const root = h("div", "y-set-section");
  root.append(sectionHead("Plots / Export", "Python for plot scripts and Pandoc for exports."));
  root.append(...rowsOf(host, "plots"));
  return root;
}

function userCommands(host: SettingsHost): HTMLElement {
  const root = h("div", "y-set-section");
  root.append(sectionHead("User commands", "Programs that appear in the palette as \"Run: <name>\". They are never run by a shell."));
  const rows = host.snapshot().commands;
  if (rows.length === 0) root.append(note("No user commands are configured."));
  else {
    const t = h("div", "y-set-list");
    for (const c of rows) {
      const row = h("div", "y-set-listrow");
      row.append(h("span", "y-set-listname", c.name), h("code", "y-set-code", c.run), h("span", "y-muted", `${c.output}${c.key ? ` · ${c.key}` : ""}`));
      t.append(row);
    }
    root.append(t);
  }
  root.append(note("Add or change commands ([[commands]]) in config.toml."));
  const a = h("div", "y-set-actions");
  a.append(button("Open config.toml as text", () => host.openText("config")));
  root.append(a);
  return root;
}

function advanced(host: SettingsHost): HTMLElement {
  const root = h("div", "y-set-section");
  root.append(sectionHead("Advanced", "Edit the files by hand. They open as plain text with TOML highlighting."));
  const s = host.snapshot();
  const list = h("div", "y-set-list");
  for (const [file, label] of [["config", "config.toml"], ["keymap", "keymap.toml"], ["notes", ".notes.toml"], ["userCss", "user.css"]] as const) {
    const st = s.files.find((f) => f.file === file);
    const row = h("div", "y-set-listrow");
    const open = button(`Open ${label} as text`, () => host.openText(file), "y-set-btn y-adv-open");
    open.dataset.file = file;
    open.disabled = file === "notes" && s.vault === null;
    row.append(open, h("code", "y-set-code", st?.path || "(no notes folder open)"), h("span", "y-muted", st?.exists ? "" : "not created yet"));
    list.append(row);
  }
  root.append(list);
  root.append(h("h3", "y-set-subtitle", "Load warnings"));
  if (s.warnings.length === 0) root.append(note("None."));
  else for (const w of s.warnings) root.append(h("div", "y-set-warning", w));
  return root;
}

export const RENDERERS: Record<SectionId, (host: SettingsHost) => HTMLElement> = {
  general,
  editor,
  appearance,
  keybindings: renderKeybindings,
  tasks: renderTasks,
  git,
  zotero,
  lint,
  plots,
  commands: userCommands,
  advanced,
};
