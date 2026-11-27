/** "5 minutes ago" style text for a Unix-seconds timestamp. */
export function relativeTime(tsSecs: number, nowMs: number = Date.now()): string {
  const s = Math.max(0, Math.round(nowMs / 1000 - tsSecs));
  if (s < 60) return "moments ago";
  const unit = (n: number, w: string): string => `${n} ${w}${n === 1 ? "" : "s"} ago`;
  if (s < 3600) return unit(Math.floor(s / 60), "minute");
  if (s < 86400) return unit(Math.floor(s / 3600), "hour");
  return unit(Math.floor(s / 86400), "day");
}
