export interface ModalAction {
  label: string;
  primary?: boolean;
  /** Runs on click; the modal stays open until `close` is called. */
  run: (close: () => void, button: HTMLButtonElement) => void | Promise<void>;
}

export interface ModalSpec {
  title: string;
  body: HTMLElement;
  actions: ModalAction[];
  /** Escape and a click on the backdrop close the dialog (only for dialogs without a decision to make). */
  dismissable?: boolean;
  /** A wider dialog for forms (up to 560 px instead of 420 px). */
  wide?: boolean;
}

/** Shows a modal dialog over the whole window; returns a function that closes it. */
export function showModal(spec: ModalSpec, root: HTMLElement = document.body): () => void {
  const backdrop = document.createElement("div");
  backdrop.className = "y-modal-backdrop";
  const modal = document.createElement("div");
  modal.className = spec.wide ? "y-modal y-modal-wide" : "y-modal";
  modal.setAttribute("role", "dialog");
  const h = document.createElement("h2");
  h.className = "y-modal-title";
  h.textContent = spec.title;
  const bar = document.createElement("div");
  bar.className = "y-modal-actions";
  const onKey = (e: KeyboardEvent): void => {
    if (e.key !== "Escape" || e.defaultPrevented) return;
    e.preventDefault();
    close();
  };
  const close = (): void => {
    backdrop.remove();
    document.removeEventListener("keydown", onKey, true);
  };
  if (spec.dismissable) {
    document.addEventListener("keydown", onKey, true);
    backdrop.addEventListener("mousedown", (e) => {
      if (e.target === backdrop) close();
    });
  }
  for (const a of spec.actions) {
    const b = document.createElement("button");
    b.className = a.primary ? "y-modal-btn y-modal-btn-primary" : "y-modal-btn";
    b.textContent = a.label;
    b.addEventListener("click", () => void a.run(close, b));
    bar.append(b);
  }
  modal.append(h, spec.body, bar);
  backdrop.append(modal);
  root.append(backdrop);
  return close;
}
