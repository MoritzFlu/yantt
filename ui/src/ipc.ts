import type { Cmd, CoreEvent, Reply } from "./gen";

export type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

// Views restored from the saved layout dispatch before the backend is
// connected, so calls wait until setInvoke() installs the transport.
let setReady: (f: Invoke) => void = () => {};
const ready = new Promise<Invoke>((resolve) => {
  setReady = resolve;
});
let invokeImpl: Invoke = async (cmd, args) => (await ready)(cmd, args);

export function setInvoke(f: Invoke): void {
  invokeImpl = f;
  setReady(f);
}

/** Makes pending and future calls fail (no backend, e.g. a plain browser). */
export function disableInvoke(): void {
  setInvoke(async () => {
    throw new Error("IPC not available");
  });
}

export function dispatch(cmd: Cmd): Promise<Reply> {
  return invokeImpl("dispatch", { cmd }) as Promise<Reply>;
}

export type EventHandler = (payload: CoreEvent) => void;

const handlers = new Set<EventHandler>();

export function onCoreEvent(h: EventHandler): () => void {
  handlers.add(h);
  return () => {
    handlers.delete(h);
  };
}

export function emitCoreEvent(payload: CoreEvent): void {
  for (const h of [...handlers]) h(payload);
}
