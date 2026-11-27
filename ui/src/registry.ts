export interface ViewContext {
  // Reserved for services.
}

export interface View {
  readonly id: string;
  mount(el: HTMLElement, ctx: ViewContext): void;
  dispose(): void;
  state(): unknown;
}

export type ViewFactory = (params: unknown) => View;

export interface Command {
  id: string;
  title: string;
  run: () => void | Promise<void>;
  when?: () => boolean;
  keybinding?: string;
}

export interface StatusItem {
  id: string;
  side: "left" | "right";
  priority: number;
  render(el: HTMLElement): void;
  onClick?: () => void;
}

export class Registry<T> {
  private readonly items = new Map<string, T>();

  register(id: string, item: T): void {
    if (this.items.has(id)) throw new Error(`duplicate id: ${id}`);
    this.items.set(id, item);
  }

  /** Removes an item; returns false if there was none. */
  unregister(id: string): boolean {
    return this.items.delete(id);
  }

  get(id: string): T | undefined {
    return this.items.get(id);
  }

  all(): T[] {
    return [...this.items.values()];
  }

  has(id: string): boolean {
    return this.items.has(id);
  }
}

export const views = new Registry<ViewFactory>();
export const commands = new Registry<Command>();
export const statusItems = new Registry<StatusItem>();

export async function runCommand(id: string): Promise<void> {
  const cmd = commands.get(id);
  if (!cmd) throw new Error(`unknown command: ${id}`);
  if (cmd.when && !cmd.when()) return;
  await cmd.run();
}
