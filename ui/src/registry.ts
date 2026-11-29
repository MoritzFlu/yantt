import type { EditorState, Range } from "@codemirror/state";
import type { Decoration, EditorView, WidgetType } from "@codemirror/view";
import type { SyntaxNodeRef } from "@lezer/common";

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
  /**
   * D49: a global command keeps its key even while a terminal has the focus.
   * Without it the terminal gets every key except Ctrl+Shift+* chords.
   */
  global?: boolean;
}

export interface StatusItem {
  id: string;
  side: "left" | "right";
  priority: number;
  render(el: HTMLElement): void;
  onClick?: () => void;
}

export interface DecorateCtx {
  state: EditorState;
  /** True if any selection range touches the lines of [from, to] (D9). */
  revealed(from: number, to: number): boolean;
}

/** Decorates syntax-tree nodes of the given names (inline preview). */
export interface Syntax {
  id: string;
  nodes: string[];
  decorate(node: SyntaxNodeRef, ctx: DecorateCtx): Range<Decoration>[];
}

/** Replaces a whole node by a block widget (cannot come from a plugin; see preview/block.ts). */
export interface BlockSyntax {
  id: string;
  /** Syntax-tree node name. */
  node: string;
  /** The widget replacing the node's lines, or null to leave the node as source. */
  build(node: SyntaxNodeRef, state: EditorState): WidgetType | null;
  /** Replaces the default reveal rule (D9: a selection touches the node's lines). */
  revealed?(state: EditorState, from: number, to: number): boolean;
}

/** Renders a hover tooltip for syntax-tree nodes of the given names. */
export interface Hover {
  id: string;
  nodes: string[];
  render(node: SyntaxNodeRef, view: EditorView): HTMLElement | null;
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
export const syntaxes = new Registry<Syntax>();
export const hovers = new Registry<Hover>();
export const blocks = new Registry<BlockSyntax>();

export async function runCommand(id: string): Promise<void> {
  const cmd = commands.get(id);
  if (!cmd) throw new Error(`unknown command: ${id}`);
  if (cmd.when && !cmd.when()) return;
  await cmd.run();
}
