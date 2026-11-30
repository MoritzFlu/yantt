import { dispatch } from "../ipc";
import { commands } from "../registry";
import { toastError } from "../shell/toast";

/** "Citations: Refresh Library": fetches the whole Zotero library once, on request only. */
export function registerCiteCommands(): void {
  if (commands.has("cite.refreshLibrary")) return;
  commands.register("cite.refreshLibrary", {
    id: "cite.refreshLibrary",
    title: "Citations: Refresh Library",
    run: () => {
      void dispatch({ type: "citeRefreshLibrary" }).catch((e) => toastError(`Cannot refresh the library: ${(e as { message?: string } | null)?.message ?? String(e)}`));
    },
  });
}
