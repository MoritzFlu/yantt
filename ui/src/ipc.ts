import type { Cmd, Reply } from "./gen";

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

export type EventHandler = (payload: unknown) => void;

const handlers = new Set<EventHandler>();

export function onCoreEvent(h: EventHandler): () => void {
  handlers.add(h);
  return () => {
    handlers.delete(h);
  };
}

export function emitCoreEvent(payload: unknown): void {
  for (const h of [...handlers]) h(payload);
}
