export function toast(msg: string, ms = 3000): void {
  const el = document.createElement("div");
  el.className = "y-toast";
  el.textContent = msg;
  document.body.appendChild(el);
  setTimeout(() => el.remove(), ms);
}
