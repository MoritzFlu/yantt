import type { SettingDef, SettingEdit } from "../../gen";
import { button, h, type SettingsHost } from "./host";

const scopeOf = (d: SettingDef): string => (d.file === "notes" ? "Vault" : "User");

/** One setting: label, help, control, modified dot, reset button, inline error. */
export function settingRow(host: SettingsHost, def: SettingDef): HTMLElement {
  const row = h("div", "y-set-row");
  row.dataset.key = def.key;
  const text = h("div", "y-set-text");
  const head = h("div", "y-set-labelline");
  const label = h("label", "y-set-label", def.label);
  const dot = h("span", "y-set-dot");
  dot.title = "Changed from the default";
  const badge = h("span", "y-set-badge", scopeOf(def));
  badge.title = def.file === "notes" ? "Stored in this notes folder (.notes.toml)" : "Stored in your config folder";
  head.append(label, dot, badge);
  if (def.restart) head.append(Object.assign(h("span", "y-set-badge", "Restart")));
  const help = h("div", "y-set-help", def.description);
  const err = h("div", "y-set-error");
  err.setAttribute("role", "alert");
  text.append(head, help, err);

  const ctl = h("div", "y-set-control");
  let input: HTMLInputElement | HTMLSelectElement;
  const kind = def.kind;
  if (kind.type === "bool") {
    input = h("input", "y-set-check");
    input.type = "checkbox";
  } else if (kind.type === "int") {
    input = h("input", "y-set-input y-set-num");
    input.type = "number";
    input.min = String(kind.min);
    input.max = String(kind.max);
    input.step = "1";
  } else if (kind.type === "enum" || kind.type === "theme") {
    input = h("select", "y-set-input");
    const opts = kind.type === "enum" ? kind.options : host.themes().map((t) => t.id);
    if (kind.type === "theme") input.append(Object.assign(h("option"), { value: "", textContent: "(follow the system)" }));
    for (const o of opts) input.append(Object.assign(h("option"), { value: o, textContent: kind.type === "theme" ? (host.themes().find((t) => t.id === o)?.title ?? o) : o }));
  } else {
    input = h("input", "y-set-input y-set-text-input");
    input.type = "text";
    input.spellcheck = false;
    if (typeof def.default === "string") input.placeholder = def.default;
  }
  input.id = `y-set-${def.key}`;
  label.htmlFor = input.id;
  const reset = button("Reset", () => void commit(null), "y-set-reset", "Back to the default");
  ctl.append(input, reset);
  row.append(text, ctl);

  const value = (): { value: unknown; effective: unknown } => {
    const v = host.snapshot().values.find((x) => x.key === def.key);
    return { value: v?.value ?? null, effective: v?.effective ?? def.default };
  };
  const file = (): { problem: string | null } => host.snapshot().files.find((f) => f.file === def.file) ?? { problem: null };

  const update = (): void => {
    const { value: v, effective } = value();
    const modified = v !== null && v !== undefined;
    dot.hidden = !modified;
    reset.hidden = !modified;
    const msg = host.errors.get(def.key);
    err.textContent = msg ?? "";
    err.hidden = !msg;
    row.classList.toggle("y-set-invalid", !!msg);
    const problem = file().problem;
    input.disabled = problem !== null;
    if (problem !== null) help.textContent = `${def.description} (${problem})`;
    if (document.activeElement === input) return;
    if (input instanceof HTMLInputElement && input.type === "checkbox") input.checked = effective === true;
    else input.value = effective === null || effective === undefined ? "" : String(effective);
  };
  host.onUpdate(update);

  const commit = async (v: unknown): Promise<void> => {
    let edits: SettingEdit[];
    if (v === null || (v === "" && kind.type !== "text" && kind.type !== "url")) edits = [{ type: "reset", key: def.key }];
    else edits = [{ type: "set", key: def.key, value: v }];
    host.errors.delete(def.key);
    await host.save(def.file, edits).catch((e: unknown) => host.errors.set(def.key, e instanceof Error ? e.message : String(e)));
    update();
  };
  const read = (): unknown => {
    if (input instanceof HTMLInputElement && input.type === "checkbox") return input.checked;
    if (kind.type === "int") {
      if (input.value.trim() === "" || !Number.isInteger(Number(input.value))) {
        host.errors.set(def.key, "Enter a whole number");
        update();
        return undefined;
      }
      return Number(input.value);
    }
    return input.value;
  };
  input.addEventListener("change", () => {
    const v = read();
    if (v !== undefined) void commit(v);
  });
  input.addEventListener("keydown", (e) => {
    if ((e as KeyboardEvent).key === "Enter" && input instanceof HTMLInputElement && input.type !== "checkbox") input.blur();
  });
  update();
  return row;
}
