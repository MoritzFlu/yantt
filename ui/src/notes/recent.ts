/** Notes opened or focused in this session, most recent first (quick-open lists them first). */
const MAX = 50;
let paths: string[] = [];

export function touchRecent(path: string): void {
  if (!path) return;
  paths = [path, ...paths.filter((p) => p !== path)].slice(0, MAX);
}

export function recentPaths(): readonly string[] {
  return paths;
}

export function resetRecent(): void {
  paths = [];
}
