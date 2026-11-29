let vault: string | null = null;
const subs = new Set<() => void>();

export const appState = {
  get vault(): string | null {
    return vault;
  },
  set vault(v: string | null) {
    vault = v;
    for (const f of subs) f();
  },
};

/** Calls `f` whenever the open notes folder changes; returns the unsubscribe function. */
export function onVaultChange(f: () => void): () => void {
  subs.add(f);
  return () => subs.delete(f);
}
