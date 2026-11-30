export interface BannerAction {
  label: string;
  /** Alt+<key> triggers the action while the banner is shown. */
  key?: string;
  disabled?: boolean;
  run: () => void | Promise<void>;
}

export interface BannerSpec {
  text: string;
  /** Muted key hints after the text (what the buttons do, how to leave). */
  hint?: string;
  actions: BannerAction[];
  /** Names the two sides of the diff below the bar ("-" lines and "+" lines). */
  legend?: { del: string; add: string };
}

/** Thin alert bar at the top of an editor panel, with an optional inline diff below it. */
export class Banner {
  readonly bar: HTMLElement;
  readonly diffPane: HTMLElement;
  private actions: BannerAction[] = [];
  private legend: BannerSpec["legend"];
  private diffLines: (() => string[]) | null = null;
  private onEscape: () => void = () => {};

  constructor(private readonly root: HTMLElement) {
    this.bar = document.createElement("div");
    this.bar.className = "y-banner";
    this.bar.setAttribute("role", "alert");
    this.bar.hidden = true;
    this.diffPane = document.createElement("pre");
    this.diffPane.className = "y-banner-diff";
    this.diffPane.hidden = true;
    root.prepend(this.diffPane);
    root.prepend(this.bar);
    root.addEventListener("keydown", this.onKey);
  }

  get shown(): boolean {
    return !this.bar.hidden;
  }

  get text(): string {
    return this.bar.querySelector(".y-banner-text")?.textContent ?? "";
  }

  /** Called on Esc while the banner is shown. */
  setEscapeHandler(f: () => void): void {
    this.onEscape = f;
  }

  show(spec: BannerSpec, diff?: () => string[]): void {
    this.actions = spec.actions;
    this.diffLines = diff ?? null;
    this.legend = spec.legend;
    this.bar.replaceChildren();
    const t = document.createElement("span");
    t.className = "y-banner-text";
    t.textContent = spec.text;
    this.bar.append(t);
    if (spec.hint) {
      const h = document.createElement("span");
      h.className = "y-banner-hint";
      h.textContent = spec.hint;
      this.bar.append(h);
    }
    for (const a of spec.actions) {
      const b = document.createElement("button");
      b.className = "y-banner-btn";
      b.textContent = a.key ? `${a.label} (Alt+${a.key.toUpperCase()})` : a.label;
      b.disabled = a.disabled === true;
      b.addEventListener("click", () => void a.run());
      this.bar.append(b);
    }
    this.bar.hidden = false;
    if (!this.diffPane.hidden) this.renderDiff();
  }

  hide(): void {
    this.bar.hidden = true;
    this.bar.replaceChildren();
    this.diffPane.hidden = true;
    this.diffPane.replaceChildren();
    this.actions = [];
    this.diffLines = null;
  }

  toggleDiff(): void {
    if (!this.shown || !this.diffLines) return;
    this.diffPane.hidden = !this.diffPane.hidden;
    if (!this.diffPane.hidden) this.renderDiff();
  }

  dispose(): void {
    this.root.removeEventListener("keydown", this.onKey);
    this.bar.remove();
    this.diffPane.remove();
  }

  private renderDiff(): void {
    this.diffPane.replaceChildren();
    if (this.legend) {
      const l = document.createElement("div");
      l.className = "y-diff-legend";
      for (const [cls, sign, label] of [["y-diff-del", "\u2212", this.legend.del], ["y-diff-add", "+", this.legend.add]] as const) {
        const e = document.createElement("span");
        e.className = cls;
        e.textContent = `${sign} ${label}`;
        l.append(e);
      }
      this.diffPane.append(l);
    }
    for (const line of this.diffLines?.() ?? []) {
      const d = document.createElement("div");
      d.className = line.startsWith("+") ? "y-diff-add" : line.startsWith("-") ? "y-diff-del" : "y-diff-ctx";
      d.textContent = line;
      this.diffPane.append(d);
    }
  }

  private readonly onKey = (e: KeyboardEvent): void => {
    if (!this.shown) return;
    if (e.key === "Escape") {
      e.preventDefault();
      this.onEscape();
      return;
    }
    if (!e.altKey || e.ctrlKey || e.metaKey) return;
    const a = this.actions.find((x) => x.key && (x.key.toLowerCase() === e.key.toLowerCase() || e.code === "Key" + x.key.toUpperCase()));
    if (!a || a.disabled) return;
    e.preventDefault();
    void a.run();
  };
}
