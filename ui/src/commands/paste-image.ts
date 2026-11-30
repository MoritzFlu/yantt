import { dispatch } from "../ipc";
import { commands } from "../registry";
import { DEV } from "../devperf";
import { toast, toastError } from "../shell/toast";
import { errorText } from "../util/error";

/** Dev-only (YANTT_DEV=1): a manual test of the clipboard path; release builds paste with Ctrl+V. */
export function registerPasteImageCommand(getActiveNote: () => string | null): void {
  if (!DEV) return;
  commands.register("image.paste", {
    id: "image.paste",
    title: "Image: Paste from Clipboard (test)",
    run: async () => {
      const note = getActiveNote();
      if (!note) {
        toast("Open a note first");
        return;
      }
      try {
        const r = await dispatch({ type: "pasteImage", data: { note } });
        if (r.type === "imageSaved") toast(`Image saved: ${r.data.path}`);
      } catch (e) {
        toastError(`Could not paste the image: ${errorText(e)}`, "Copy an image to the clipboard and try again.");
      }
    },
  });
}
