import type { TrashItem } from "../gen";
import { dispatch } from "../ipc";
import { invalidateNotes } from "../notes/cache";
import { commands } from "../registry";
import { showModal } from "../shell/overlay";
import { toast, toastError } from "../shell/toast";
import { errorText } from "../util/error";

/** What the Trash view needs from the core (injectable for tests). */
export interface TrashDeps {
  list(): Promise<TrashItem[]>;
  restore(item: TrashItem): Promise<void>;
  purge(item: TrashItem): Promise<void>;
}

export const defaultTrashDeps: TrashDeps = {
  async list() {
    const r = await dispatch({ type: "trashList" });
    if (r.type !== "trashItems") throw new Error(`unexpected reply: ${r.type}`);
    return r.data.items;
  },
  async restore(item) {
    await dispatch({ type: "restore", data: { trash: item.id, to: item.path } });
    invalidateNotes();
  },
  async purge(item) {
    await dispatch({ type: "trashPurge", data: { trash: item.id } });
  },
};

/** "2 min ago", "3 h ago", "5 d ago". */
export function ago(at: number, now = Date.now()): string {
  const s = Math.max(0, Math.round((now - at) / 1000));
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86400) return `${Math.round(s / 3600)} h ago`;
  return `${Math.round(s / 86400)} d ago`;
}

function button(label: string, cls: string, run: (b: HTMLButtonElement) => void): HTMLButtonElement {
  const b = document.createElement("button");
  b.type = "button";
  b.className = `y-modal-btn ${cls}`;
  b.textContent = label;
  b.addEventListener("click", () => run(b));
  return b;
}

/** "Notes: Open Trash…": every deleted note or folder still in `.trash`, with Restore and Delete permanently. */
export async function openTrash(deps: TrashDeps = defaultTrashDeps): Promise<void> {
  let items: TrashItem[];
  try {
    items = await deps.list();
  } catch (e) {
    toastError(`Could not read the trash: ${errorText(e)}`);
    return;
  }
  const body = document.createElement("div");
  body.className = "y-trash";
  const render = (): void => {
    body.replaceChildren();
    if (items.length === 0) {
      const p = document.createElement("p");
      p.className = "y-trash-empty";
      p.textContent = "The trash is empty. Deleted notes and folders stay here until you delete them permanently.";
      body.append(p);
      return;
    }
    for (const it of items) {
      const row = document.createElement("div");
      row.className = "y-trash-row";
      row.dataset.id = it.id;
      const name = document.createElement("span");
      name.className = "y-trash-name";
      name.textContent = it.isDir ? `${it.path}/` : it.path;
      const when = document.createElement("span");
      when.className = "y-trash-when";
      when.textContent = `deleted ${ago(it.at)}`;
      const restore = button("Restore", "y-trash-restore", () => {
        void deps.restore(it).then(
          () => {
            items = items.filter((x) => x !== it);
            toast(`Restored ${it.path}`);
            render();
          },
          (e) => toastError(`Could not restore ${it.path}: ${errorText(e)}`, "Move or rename what is at that path, then try again."),
        );
      });
      const purge = button("Delete permanently", "y-trash-purge", (b) => {
        if (b.dataset.sure !== "1") {
          b.dataset.sure = "1";
          b.textContent = "Really delete?";
          return;
        }
        void deps.purge(it).then(
          () => {
            items = items.filter((x) => x !== it);
            render();
          },
          (e) => toastError(`Could not delete ${it.path}: ${errorText(e)}`),
        );
      });
      row.append(name, when, restore, purge);
      body.append(row);
    }
  };
  render();
  showModal({ title: "Trash", body, actions: [{ label: "Close", primary: true, run: (close) => close() }], dismissable: true });
}

export function registerTrashCommands(): void {
  if (commands.has("notes.openTrash")) return;
  commands.register("notes.openTrash", { id: "notes.openTrash", title: "Notes: Open Trash…", run: () => openTrash() });
}
