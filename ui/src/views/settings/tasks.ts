import type { FieldError, TodoStatus } from "../../gen";
import { todoStore } from "../../todo/store";
import { addStatus, moveStatus, removeStatus, rowErrors } from "./model";
import { button, h, sectionHead, type SettingsHost } from "./host";
import { settingRow } from "./rows";

export const STATUS_COLOURS = ["red", "orange", "yellow", "green", "teal", "blue", "purple", "gray"] as const;
const CATEGORIES = ["open", "active", "done"] as const;

export function renderTasks(host: SettingsHost): HTMLElement {
  const root = h("div", "y-set-section");
  root.append(sectionHead("Tasks", "Task folder and statuses of this notes folder. The first status of a category is the default for it; the list order is the order of the status menu."));
  const snap = host.snapshot();
  if (snap.vault === null) {
    root.append(h("p", "y-muted", "Open a notes folder to edit its task settings."));
    return root;
  }
  for (const d of snap.schema.filter((x) => x.file === "notes")) root.append(settingRow(host, d));

  let draft: TodoStatus[] = snap.statuses.map((s) => ({ ...s }));
  let errors: FieldError[] = [];

  const title = h("h3", "y-set-subtitle", "Statuses");
  const table = h("div", "y-status-table");
  table.setAttribute("role", "table");
  const tableError = h("div", "y-set-error y-status-error");
  tableError.setAttribute("role", "alert");
  const foot = h("div", "y-status-foot");
  root.append(title, table, tableError, foot);

  const rowErrEls: Array<Partial<Record<"name" | "category" | "color" | "key", HTMLElement>>> = [];
  const showErrors = (): void => {
    draft.forEach((_, i) => {
      const e = rowErrors(errors, i);
      const els = rowErrEls[i];
      if (!els) return;
      for (const f of ["name", "category", "color", "key"] as const) {
        const el = els[f];
        if (el) {
          el.textContent = e[f] ?? "";
          el.hidden = !e[f];
        }
      }
    });
    const t = errors.filter((e) => e.key === "todo.status" || e.key === "").map((e) => e.message);
    tableError.textContent = t.join(" ");
    tableError.hidden = t.length === 0;
  };

  /** Writes the draft; keeps it (with the errors) when the core refuses it. */
  const persist = async (structural: boolean): Promise<void> => {
    try {
      const r = await host.save("notes", [{ type: "setStatuses", statuses: draft }]);
      errors = r.ok ? [] : r.errors;
      if (r.ok) void todoStore().refresh();
    } catch (e) {
      errors = [{ key: "todo.status", message: e instanceof Error ? e.message : String(e) }];
    }
    if (structural) drawRows();
    showErrors();
    drawFoot();
  };

  const field = (i: number, name: "name" | "category" | "color" | "key", ...ctl: HTMLElement[]): HTMLElement => {
    const cell = h("div", `y-status-cell y-status-${name}`);
    const err = h("div", "y-set-error y-status-cellerr");
    err.hidden = true;
    (rowErrEls[i] ??= {})[name] = err;
    cell.append(...ctl, err);
    return cell;
  };

  const drawRows = (): void => {
    rowErrEls.length = 0;
    table.replaceChildren(
      ...draft.map((s, i) => {
        const row = h("div", "y-status-row");
        row.setAttribute("role", "row");
        row.dataset.index = String(i);
        const order = h("div", "y-status-order");
        const up = button("↑", () => {
          draft = moveStatus(draft, i, -1);
          void persist(true);
        }, "y-set-btn y-status-up", "Move up");
        up.disabled = i === 0;
        const down = button("↓", () => {
          draft = moveStatus(draft, i, 1);
          void persist(true);
        }, "y-set-btn y-status-down", "Move down");
        down.disabled = i === draft.length - 1;
        order.append(up, down);

        const name = h("input", "y-set-input y-status-nameinput");
        name.type = "text";
        name.value = s.name;
        name.spellcheck = false;
        name.setAttribute("aria-label", "Status name");
        name.addEventListener("change", () => {
          draft[i] = { ...draft[i]!, name: name.value.trim() };
          void persist(false);
        });

        const cat = h("select", "y-set-input y-status-catselect");
        cat.setAttribute("aria-label", "Category");
        for (const c of CATEGORIES) cat.append(Object.assign(h("option"), { value: c, textContent: c }));
        cat.value = s.category;
        cat.addEventListener("change", () => {
          draft[i] = { ...draft[i]!, category: cat.value as TodoStatus["category"] };
          void persist(false);
        });

        const colours = h("div", "y-status-colours");
        colours.setAttribute("role", "radiogroup");
        colours.setAttribute("aria-label", "Colour");
        for (const c of STATUS_COLOURS) {
          const b = h("button", "y-status-swatch");
          b.type = "button";
          b.setAttribute("role", "radio");
          b.setAttribute("aria-checked", String(s.color === c));
          b.title = c;
          b.dataset.color = c;
          b.style.setProperty("--swatch", `var(--y-task-${c})`);
          b.addEventListener("click", () => {
            draft[i] = { ...draft[i]!, color: c };
            for (const o of colours.children) o.setAttribute("aria-checked", String((o as HTMLElement).dataset.color === c));
            void persist(false);
          });
          colours.append(b);
        }

        const key = h("input", "y-set-input y-status-keyinput");
        key.type = "text";
        key.maxLength = 1;
        key.value = s.key ?? "";
        key.setAttribute("aria-label", "Key");
        key.addEventListener("change", () => {
          const v = key.value.trim();
          draft[i] = { ...draft[i]!, key: v === "" ? null : v };
          void persist(false);
        });

        const rm = button("Remove", () => {
          draft = removeStatus(draft, i);
          void persist(true);
        }, "y-set-btn y-status-remove", "Remove this status");
        row.append(order, field(i, "name", name), field(i, "category", cat), field(i, "color", colours), field(i, "key", key), rm);
        return row;
      }),
    );
    showErrors();
  };

  const drawFoot = (): void => {
    const reset = button("Restore default statuses", () => {
      draft = [];
      void persist(false).then(() => {
        draft = host.snapshot().statuses.map((s) => ({ ...s }));
        drawRows();
      });
    }, "y-set-btn y-status-restore");
    reset.hidden = !host.snapshot().statusesExplicit && errors.length === 0;
    foot.replaceChildren(button("Add status", () => {
      draft = addStatus(draft);
      void persist(true);
    }, "y-set-btn y-status-add"), reset);
  };

  host.onUpdate(() => {
    if (errors.length > 0) return;
    const now = host.snapshot().statuses;
    if (JSON.stringify(now) !== JSON.stringify(draft)) {
      draft = now.map((s) => ({ ...s }));
      drawRows();
    }
    drawFoot();
  });
  drawRows();
  drawFoot();
  return root;
}
