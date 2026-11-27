// M0: layout lives in localStorage ("yantt.layout.v1"); the Rust-side per-vault
// file replaces this later.
export interface StoredLayout {
  version: 1;
  dockview: unknown;
  hidden: { left: boolean; right: boolean; bottom: boolean };
}

export function serialise(dockviewJson: unknown, hidden: StoredLayout["hidden"]): string {
  const s: StoredLayout = { version: 1, dockview: dockviewJson, hidden };
  return JSON.stringify(s);
}

export function parse(text: string | null): StoredLayout | null {
  if (text === null) return null;
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch {
    return null;
  }
  if (typeof v !== "object" || v === null) return null;
  const o = v as Record<string, unknown>;
  if (o.version !== 1 || o.dockview === undefined || o.dockview === null) return null;
  const h = o.hidden as Record<string, unknown> | null | undefined;
  if (typeof h !== "object" || h === null) return null;
  if (typeof h.left !== "boolean" || typeof h.right !== "boolean" || typeof h.bottom !== "boolean") {
    return null;
  }
  return { version: 1, dockview: o.dockview, hidden: { left: h.left, right: h.right, bottom: h.bottom } };
}
