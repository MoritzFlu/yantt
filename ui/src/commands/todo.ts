import { dispatch } from "../ipc";
import { commands, statusItems } from "../registry";
import { openNoteAt } from "../editor/navigate";
import { refreshStatusBar } from "../shell/statusbar";
import { toastError } from "../shell/toast";
import { errMessage } from "../todo/model";
import { openQuickAdd } from "../todo/quickadd";
import { todoStore } from "../todo/store";
import { showTasks } from "../views/tasks";

/** Vault file that holds the statuses. */
export const NOTES_TOML = ".notes.toml";

/** What a new `.notes.toml` starts with: the defaults, commented out. */
export const NOTES_TOML_EXAMPLE = `# Task statuses (Tasks tab). Name, category (open | active | done), colour and key are yours.
# Colours: red orange yellow green teal blue purple gray. The first status of a category is
# the default for it; list order is the order in the status menu.
#
# [todo]
# dir = "todos"
# default_group = "inbox"
#
# [[todo.status]]
# name = "open"
# category = "open"
# color = "gray"
# key = "o"
#
# [[todo.status]]
# name = "in-progress"
# category = "active"
# color = "blue"
# key = "i"
#
# [[todo.status]]
# name = "waiting"
# category = "active"
# color = "orange"
# key = "w"
#
# [[todo.status]]
# name = "done"
# category = "done"
# color = "green"
# key = "d"
`;

export interface TodoCommandDeps {
  open(path: string): Promise<void>;
  create(path: string): Promise<void>;
  copy(text: string): Promise<void>;
}

export const defaultTodoCommandDeps: TodoCommandDeps = {
  open: async (path) => {
    const r = await dispatch({ type: "open", data: { path } });
    if (r.type !== "opened") throw new Error(`unexpected reply: ${r.type}`);
    await dispatch({ type: "close", data: { id: r.data.id } }).catch(() => undefined);
    openNoteAt(path);
  },
  create: async (path) => {
    // The core creates `.notes.toml` with the commented defaults and never overwrites.
    await dispatch({ type: "createNotesConfig" });
    openNoteAt(path);
  },
  copy: (text) => navigator.clipboard.writeText(text),
};

/**
 * "Tasks: Edit Statuses…": opens `.notes.toml` in an editor tab. A missing file is created by the core
 * (commented defaults, never overwriting); if that fails the commented example goes to the
 * clipboard and an error toast says where to paste it.
 */
export async function editStatuses(deps: TodoCommandDeps = defaultTodoCommandDeps): Promise<void> {
  try {
    await deps.open(NOTES_TOML);
    return;
  } catch {
    /* missing: try to create it */
  }
  try {
    await deps.create(NOTES_TOML);
    return;
  } catch (e) {
    await deps.copy(NOTES_TOML_EXAMPLE).catch(() => undefined);
    toastError(`There is no ${NOTES_TOML} yet and it could not be created (${errMessage(e)}).`, `An example is on the clipboard: create ${NOTES_TOML} in the notes folder and paste it.`);
  }
}

/** The "3 today" item of the status pill; a click opens the Tasks tab on Today. */
export function registerTodoStatusItem(): void {
  if (statusItems.has("todo.today")) return;
  statusItems.register("todo.today", {
    id: "todo.today",
    side: "left",
    priority: 20,
    render(el) {
      const n = todoStore().todayCount();
      el.hidden = n === 0;
      el.textContent = n === 0 ? "" : `${n} today`;
      if (n) el.title = `${n} open task${n === 1 ? "" : "s"} scheduled or due today, overdue or in progress\nClick to open the Tasks tab`;
    },
    onClick: () => showTasks("today"),
  });
  todoStore().subscribe(refreshStatusBar);
}

export function registerTodoCommands(deps: TodoCommandDeps = defaultTodoCommandDeps): void {
  if (!commands.has("tasks.add"))
    commands.register("tasks.add", { id: "tasks.add", title: "Tasks: Add…", keybinding: "Ctrl+Alt+K", global: true, run: () => void openQuickAdd() });
  if (!commands.has("tasks.editStatuses"))
    commands.register("tasks.editStatuses", { id: "tasks.editStatuses", title: "Tasks: Edit Statuses…", run: () => editStatuses(deps) });
  registerTodoStatusItem();
}
