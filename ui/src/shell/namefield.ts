import "../styles/namefield.css";
import { errorText } from "../util/error";

export interface NameFieldOptions {
  placeholder: string;
  initial?: string;
  /** Runs on Enter with the raw text. Returns an error message (the field stays open) or null (success). */
  submit: (raw: string) => Promise<string | null> | string | null;
  /** The field was dismissed (Esc / blur) or finished (`done` true). */
  onClose?: (done: boolean) => void;
  /** Close on blur (default true). */
  closeOnBlur?: boolean;
  /** Esc clears instead of closing (for the always-visible field). */
  persistent?: boolean;
}

export interface NameField {
  el: HTMLElement;
  input: HTMLInputElement;
  error: HTMLElement;
  focus(): void;
}

/** An inline text field with an error line under it; used for new notes and renames. */
export function createNameField(opts: NameFieldOptions): NameField {
  const el = document.createElement("div");
  el.className = "y-namefield";
  const input = document.createElement("input");
  input.className = "y-namefield-input";
  input.type = "text";
  input.spellcheck = false;
  input.autocomplete = "off";
  input.placeholder = opts.placeholder;
  input.value = opts.initial ?? "";
  input.setAttribute("aria-label", opts.placeholder);
  const error = document.createElement("div");
  error.className = "y-namefield-error";
  error.setAttribute("role", "alert");
  error.hidden = true;
  el.append(input, error);
  let busy = false;
  let closed = false;
  const showError = (m: string | null): void => {
    error.textContent = m ?? "";
    error.hidden = m === null;
    input.setAttribute("aria-invalid", m === null ? "false" : "true");
  };
  const close = (done: boolean): void => {
    if (closed) return;
    closed = true;
    opts.onClose?.(done);
  };
  input.addEventListener("input", () => showError(null));
  input.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Enter") {
      e.preventDefault();
      if (busy) return;
      busy = true;
      void Promise.resolve(opts.submit(input.value))
        .then((err) => {
          if (err === null) {
            if (opts.persistent) {
              input.value = "";
              showError(null);
            } else close(true);
          } else showError(err);
        })
        .catch((err: unknown) => showError(errorText(err)))
        .finally(() => {
          busy = false;
        });
    } else if (e.key === "Escape") {
      e.preventDefault();
      if (opts.persistent) {
        input.value = "";
        showError(null);
        input.blur();
      } else close(false);
    }
  });
  if (opts.closeOnBlur !== false && !opts.persistent) input.addEventListener("blur", () => close(false));
  return { el, input, error, focus: () => input.focus() };
}

/** Opens a field in a small floating box next to `anchor` (or near the top centre). */
export function openFieldPopover(opts: NameFieldOptions, anchor?: DOMRect | { x: number; y: number }, root: HTMLElement = document.body): () => void {
  const box = document.createElement("div");
  box.className = "y-popover";
  const prev = document.activeElement as HTMLElement | null;
  const field = createNameField({
    ...opts,
    onClose: (done) => {
      box.remove();
      if (prev && prev.isConnected) prev.focus();
      opts.onClose?.(done);
    },
  });
  box.append(field.el);
  root.append(box);
  const w = window.innerWidth || 800;
  let left = w / 2 - 150;
  let top = 80;
  if (anchor) {
    left = "left" in anchor ? anchor.left : anchor.x;
    top = "bottom" in anchor ? anchor.bottom + 2 : anchor.y;
  }
  box.style.left = `${Math.max(4, Math.min(left, w - 304))}px`;
  box.style.top = `${Math.max(4, top)}px`;
  field.focus();
  return () => field.input.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
}
