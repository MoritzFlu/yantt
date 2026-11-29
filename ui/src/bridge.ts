import type { CoreEvent } from "./gen";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { installDragDrop } from "./commands/drop";
import { setImageUrlResolver } from "./editor/preview/syntax/images";
import { emitCoreEvent, setInvoke } from "./ipc";

export async function connectTauri(): Promise<boolean> {
  if (!("__TAURI_INTERNALS__" in window)) return false;
  setInvoke((c, a) => invoke(c, a));
  // Backed by the asset protocol, whose scope the core limits to the open vault.
  setImageUrlResolver((p) => convertFileSrc(p));
  await listen<CoreEvent>("core", (e) => emitCoreEvent(e.payload));
  installDragDrop((h) => void getCurrentWebview().onDragDropEvent((e) => h({ ...e.payload, position: "position" in e.payload ? e.payload.position : undefined })));
  return true;
}
