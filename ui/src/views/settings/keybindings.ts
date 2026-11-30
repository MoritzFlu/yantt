import { commands } from "../../registry";
import { bindingFor, keyTable, setKeyCapture } from "../../shell/keys";
import { assignBinding, filterRows, findConflict, keyRows, recordKey, removeBinding, resetBinding, type KeyRow } from "./model";
import { button, h, sectionHead, type SettingsHost } from "./host";

const titleOf = (id: string): string => commands.get(id)?.title ?? id;

/** Saves a new bind list; returns an error text (or null). */
async function saveBinds(host: SettingsHost, binds: ReturnType<typeof assignBinding>): Promise<string | null> {
  try {
    const r = await host.save("keymap", [{ type: "setBinds", binds }]);
    return r.ok ? null : (r.errors[0]?.message ?? "Could not save the key bindings");
  } catch (e) {
    return e instanceof Error ? e.message : String(e);
  }
}

export function renderKeybindings(host: SettingsHost): HTMLElement {
  const root = h("div", "y-set-section");
  root.append(sectionHead("Keybindings", "Every command with the key in effect. Record a new key, or reset to the default. Changes are written to keymap.toml and apply at once."));

  let query = "";
  let modifiedOnly = false;
  let recording: string | null = null;
  const notes = new Map<string, { text: string; conflictCombo?: string }>();

  const bar = h("div", "y-keys-bar");
  const search = h("input", "y-set-input y-keys-search");
  search.type = "search";
  search.placeholder = "Search commands, ids or keys";
  search.setAttribute("aria-label", "Search key bindings");
  const modLabel = h("label", "y-keys-mod");
  const mod = h("input", "y-set-check");
  mod.type = "checkbox";
  modLabel.append(mod, document.createTextNode("Modified only"));
  const count = h("span", "y-muted y-keys-count");
  bar.append(search, modLabel, count);

  const table = h("div", "y-keys-table");
  table.setAttribute("role", "table");
  root.append(bar, table);

  const stopRecording = (): void => {
    recording = null;
    setKeyCapture(null);
  };

  host.onDispose(stopRecording);

  const apply = async (row: KeyRow, binds: ReturnType<typeof assignBinding>): Promise<void> => {
    const err = await saveBinds(host, binds);
    if (err) notes.set(row.id, { text: err });
    else notes.delete(row.id);
    stopRecording();
    draw();
  };

  const startRecording = (row: KeyRow): void => {
    stopRecording();
    recording = row.id;
    notes.delete(row.id);
    setKeyCapture((e) => {
      const r = recordKey(e);
      if (r.kind === "ignore") return;
      if (r.kind === "cancel") {
        notes.delete(row.id);
        stopRecording();
        draw();
        return;
      }
      if (r.kind === "invalid") {
        notes.set(row.id, { text: r.reason });
        draw();
        return;
      }
      const other = findConflict(keyTable(), r.combo, row.id);
      if (other !== null) {
        notes.set(row.id, { text: `${r.combo} is already used by "${titleOf(other)}".`, conflictCombo: r.combo });
        stopRecording();
        draw();
        return;
      }
      void apply(row, assignBinding(host.snapshot().binds, row.id, r.combo));
    });
    draw();
  };

  const rowEl = (row: KeyRow): HTMLElement => {
    const el = h("div", "y-keys-row");
    el.setAttribute("role", "row");
    el.dataset.command = row.id;
    const name = h("div", "y-keys-name");
    name.append(h("span", "y-keys-title", row.title), h("span", "y-keys-id", row.id));
    const key = h("div", "y-keys-key");
    if (recording === row.id) {
      key.append(h("span", "y-keys-recording", "Press the new key… (Esc cancels)"));
    } else if (row.key) {
      key.append(h("kbd", "y-kbd", row.key));
    } else key.append(h("span", "y-muted", "unbound"));
    const meta = h("div", "y-keys-meta");
    meta.append(h("span", `y-set-badge y-keys-src-${row.source}`, row.source === "user" ? "User" : row.source === "default" ? "Default" : "None"));
    if (row.global) {
      const g = h("span", "y-set-badge y-keys-global", "Global");
      g.title = "Keeps working while a terminal has the focus";
      meta.append(g);
    }
    const acts = h("div", "y-keys-actions");
    acts.append(button(recording === row.id ? "Recording…" : "Record", () => startRecording(row), "y-set-btn y-keys-record"));
    if (row.key) acts.append(button("Remove", () => void apply(row, removeBinding(host.snapshot().binds, row.id, row.defaultKey)), "y-set-btn y-keys-remove", "Leave the command without a key"));
    if (row.modified) acts.append(button("Reset", () => void apply(row, resetBinding(host.snapshot().binds, row.id, row.defaultKey)), "y-set-btn y-keys-reset", row.defaultKey ? `Back to ${row.defaultKey}` : "Back to no key"));
    el.append(name, key, meta, acts);
    const note = notes.get(row.id);
    if (note) {
      const n = h("div", "y-keys-note y-set-error", note.text);
      n.setAttribute("role", "alert");
      if (note.conflictCombo) {
        const combo = note.conflictCombo;
        n.append(
          button("Use anyway", () => void apply(row, assignBinding(host.snapshot().binds, row.id, combo)), "y-set-btn y-keys-anyway", "The other command loses this key"),
          button("Cancel", () => {
            notes.delete(row.id);
            draw();
          }),
        );
      }
      el.append(n);
    }
    return el;
  };

  const draw = (): void => {
    const rows = filterRows(keyRows(commands.all(), bindingFor, host.snapshot().binds), query, modifiedOnly);
    count.textContent = `${rows.length} command${rows.length === 1 ? "" : "s"}`;
    table.replaceChildren(...rows.map(rowEl));
  };
  search.addEventListener("input", () => {
    query = search.value;
    draw();
  });
  mod.addEventListener("change", () => {
    modifiedOnly = mod.checked;
    draw();
  });
  host.onUpdate(() => {
    if (recording === null) draw();
  });
  draw();
  return root;
}
