import { Channel, invoke } from "@tauri-apps/api/core";

/** What the terminal UI needs from the core (the `term_*` Tauri commands). */
export interface TermBackend {
  /** Starts a terminal (`argv` null: the login shell); output arrives on `onData`. */
  open(argv: string[] | null, cols: number, rows: number, onData: (bytes: Uint8Array) => void): Promise<number>;
  write(id: number, data: string, binary: boolean): Promise<void>;
  resize(id: number, cols: number, rows: number): Promise<void>;
  /** Reports processed output bytes (flow control). */
  ack(id: number, bytes: number): Promise<void>;
  close(id: number): Promise<void>;
  /** Name of the foreground process, if known. */
  foreground(id: number): Promise<string | null>;
}

/** A channel message as bytes (raw payloads arrive as ArrayBuffer; be lenient about the rest). */
export function toBytes(m: unknown): Uint8Array {
  if (m instanceof ArrayBuffer) return new Uint8Array(m);
  if (ArrayBuffer.isView(m)) return new Uint8Array(m.buffer, m.byteOffset, m.byteLength);
  if (Array.isArray(m)) return Uint8Array.from(m as number[]);
  return new Uint8Array(0);
}

export const tauriBackend: TermBackend = {
  open(argv, cols, rows, onData) {
    const ch = new Channel<unknown>();
    ch.onmessage = (m) => onData(toBytes(m));
    return invoke<number>("term_open", { argv, cols, rows, onData: ch });
  },
  write: (id, data, binary) => invoke("term_write", { id, data, binary }),
  resize: (id, cols, rows) => invoke("term_resize", { id, cols, rows }),
  ack: (id, bytes) => invoke("term_ack", { id, bytes }),
  close: (id) => invoke("term_close", { id }),
  foreground: (id) => invoke<string | null>("term_foreground", { id }),
};

let current: TermBackend = tauriBackend;

export function termBackend(): TermBackend {
  return current;
}

/** Test hook. */
export function setTermBackend(b: TermBackend): void {
  current = b;
}
