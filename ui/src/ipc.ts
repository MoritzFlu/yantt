import type { Cmd, CoreEvent, Reply } from "./gen";

export type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

let invokeImpl: Invoke = async () => {
  throw new Error("IPC not available");
};

export function setInvoke(f: Invoke): void {
  invokeImpl = f;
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
