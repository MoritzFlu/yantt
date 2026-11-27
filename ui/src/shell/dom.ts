/** A muted placeholder message (shared by views). */
export function mutedMessage(text: string): HTMLElement {
  const d = document.createElement("div");
  d.className = "y-muted";
  d.textContent = text;
  return d;
}
