import { dispatch } from "../ipc";
import { commands } from "../registry";
import { toast } from "../shell/toast";

export function registerPasteImageCommand(getActiveNote: () => string | null): void {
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
        const msg = (e as { message?: string } | null)?.message;
        toast(msg ?? String(e));
      }
    },
  });
}
