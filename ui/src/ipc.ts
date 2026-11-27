export type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

let invokeImpl: Invoke = async () => {
  throw new Error("IPC not available");
};

export function setInvoke(f: Invoke): void {
  invokeImpl = f;
}

export function dispatch<R = unknown>(command: unknown): Promise<R> {
  return invokeImpl("dispatch", { cmd: command }) as Promise<R>;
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
