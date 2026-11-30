import { commands } from "../registry";
import type { Dock } from "./dock";
import { coreBackend, type LayoutBackend } from "./persist";
import { openQuickInput, openTextInput } from "./quickinput";
import { toast, toastError } from "./toast";
import { errorText } from "../util/error";

const fail = (what: string) => (e: unknown) => toastError(`${what}: ${errorText(e)}`);

async function pickName(be: LayoutBackend, placeholder: string, onPick: (name: string) => void): Promise<void> {
  let names: string[];
  try {
    names = (await be.get()).names;
  } catch (e) {
    fail("Layouts unavailable")(e);
    return;
  }
  if (names.length === 0) {
    toast("No saved layouts");
    return;
  }
  openQuickInput({
    placeholder,
    items: () => names.map((n) => ({ id: n, label: n })),
    onPick: (i) => onPick(i.id),
  });
}

/** Applies a preset by toggling the sides whose visibility differs. */
export function applyPreset(dock: Dock, visible: { left: boolean; right: boolean; bottom: boolean }): void {
  for (const side of ["left", "right", "bottom"] as const) {
    if (dock.isHidden(side) === visible[side]) dock.toggle(side);
  }
}

export function registerLayoutCommands(dock: Dock, be: LayoutBackend = coreBackend): void {
  commands.register("layout.write", {
    id: "layout.write",
    title: "Layout: Write",
    run: () => {
      applyPreset(dock, { left: false, right: false, bottom: false });
      toast("Layout: Write (side panels hidden)");
    },
  });
  commands.register("layout.research", {
    id: "layout.research",
    title: "Layout: Research",
    run: () => {
      applyPreset(dock, { left: true, right: true, bottom: true });
      toast("Layout: Research (all panels shown)");
    },
  });
  commands.register("layout.saveAs", {
    id: "layout.saveAs",
    title: "Layout: Save As…",
    run: () => {
      openTextInput({
        placeholder: "Layout name",
        onSubmit: (name) =>
          void be.save(name, dock.snapshot()).then(() => toast(`Layout saved: ${name}`), fail("Cannot save layout")),
      });
    },
  });
  commands.register("layout.load", {
    id: "layout.load",
    title: "Layout: Load…",
    run: () =>
      pickName(be, "Load layout", (name) => {
        be.load(name).then((l) => {
          if (!dock.apply(l)) toast("Layout could not be restored; default layout shown");
        }, fail("Cannot load layout"));
      }),
  });
  commands.register("layout.delete", {
    id: "layout.delete",
    title: "Layout: Delete…",
    run: () =>
      pickName(be, "Delete layout", (name) => {
        be.remove(name).then(() => toast(`Layout deleted: ${name}`), fail("Cannot delete layout"));
      }),
  });
}
