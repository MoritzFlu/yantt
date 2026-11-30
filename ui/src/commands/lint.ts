import { commands } from "../registry";
import { activeEditor } from "../editor/controllers";
import { nextDiagnostic, openLintPanel, previousDiagnostic, quickFix } from "../editor/lint";
import { toast } from "../shell/toast";

/** Palette commands of the lint display (the keys F8, Shift+F8 and Ctrl+. work in the editor itself). */
export function registerLintCommands(): void {
  const reg = (id: string, title: string, run: (v: NonNullable<ReturnType<typeof activeEditor>>["view"]) => boolean | void): void => {
    commands.register(id, {
      id,
      title,
      run: () => {
        const c = activeEditor();
        if (!c) {
          toast("Open a note first");
          return;
        }
        run(c.view);
      },
    });
  };
  reg("lint.panel", "Lint: Show Problems", (v) => {
    activeEditor()?.requestLint();
    return openLintPanel(v);
  });
  reg("lint.next", "Lint: Next Problem", (v) => {
    if (!nextDiagnostic(v)) toast("No problems in this note");
  });
  reg("lint.prev", "Lint: Previous Problem", (v) => {
    if (!previousDiagnostic(v)) toast("No problems in this note");
  });
  reg("lint.fix", "Lint: Quick Fix", (v) => {
    if (!quickFix(v)) toast("No problem at the cursor");
  });
}
