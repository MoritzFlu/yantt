import { commands } from "../registry";
import { todoStore } from "../todo/store";
import { showTasks } from "../views/tasks";
import { registerExportCommands } from "./exports";
import { registerJobCommands } from "./jobs";
import { registerPlotCommands } from "./plots";

/** "Tasks: Show Note Tasks": the Tasks tab with the tasks of ordinary notes included (open ones). */
export function showNoteTasks(): void {
  todoStore().setShowNotes(true);
  showTasks("open");
}

/** Jobs, plots, exports and the note-task rollup. */
export function registerRunnerCommands(): void {
  registerJobCommands();
  registerPlotCommands();
  registerExportCommands();
  if (!commands.has("tasks.showNoteTasks"))
    commands.register("tasks.showNoteTasks", { id: "tasks.showNoteTasks", title: "Tasks: Show Note Tasks", run: showNoteTasks });
}
