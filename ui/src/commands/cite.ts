import { dispatch } from "../ipc";
import { commands } from "../registry";
import { toastError } from "../shell/toast";
import { errorText } from "../util/error";
import { activeEditor } from "../editor/controllers";
import { openCitePicker } from "../notes/cite-picker";

/**
 * "Citations: Refresh Library": fetches the whole Zotero library once, on request only (also
 * ends the wait after Zotero was unreachable). "Citations: Insert Citation…": multi-word search.
 */
export function registerCiteCommands(): void {
  if (commands.has("cite.refreshLibrary")) return;
  commands.register("cite.refreshLibrary", {
    id: "cite.refreshLibrary",
    title: "Citations: Refresh Library",
    run: () => {
      void dispatch({ type: "citeRefreshLibrary" }).catch((e) => toastError(`Cannot refresh the library: ${errorText(e)}`));
    },
  });
  commands.register("cite.insert", {
    id: "cite.insert",
    title: "Citations: Insert Citation…",
    keybinding: "Ctrl+Alt+C",
    when: () => !!activeEditor(),
    run: () => {
      const view = activeEditor()?.view;
      if (view) openCitePicker(view);
    },
  });
}
