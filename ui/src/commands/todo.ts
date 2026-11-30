import { commands, statusItems } from "../registry";
import { refreshStatusBar } from "../shell/statusbar";
import { defaultCaptureDeps, openCaptureCard } from "./capture";
import { todoStore } from "../todo/store";
import { promptNewGroup } from "../todo/prompts";
import { showTasks } from "../views/tasks";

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

export function registerTodoCommands(): void {
  if (!commands.has("tasks.add"))
    commands.register("tasks.add", { id: "tasks.add", title: "Tasks: Add…", keybinding: "Ctrl+Alt+K", global: true, run: () => void openCaptureCard(defaultCaptureDeps, document.body, { mode: "task" }) });
  if (!commands.has("tasks.newGroup"))
    commands.register("tasks.newGroup", { id: "tasks.newGroup", title: "Tasks: New Group…", run: () => void promptNewGroup(todoStore()) });
  registerTodoStatusItem();
}
