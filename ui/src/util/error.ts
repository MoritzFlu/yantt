/**
 * A readable message for anything a promise can reject with: an `Error`, a string, or an IPC
 * `{ kind, message }` object. Never returns `[object Object]`.
 */
export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message || e.name;
  if (e && typeof e === "object") {
    const o = e as { message?: unknown; error?: unknown; kind?: unknown };
    if (typeof o.message === "string" && o.message !== "") return o.message;
    if (o.error !== undefined && o.error !== e) return errorText(o.error);
    if (typeof o.kind === "string") return o.kind;
    try {
      const j = JSON.stringify(e);
      if (j && j !== "{}") return j;
    } catch {
      /* circular */
    }
    return "Unknown error";
  }
  return e === undefined || e === null ? "Unknown error" : String(e);
}
