import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";

const src = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../src");
const gen = path.join(src, "gen");
const literal = /#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(/;
const exts = [".ts", ".css", ".html"];
let hits = 0;

function walk(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (full !== gen) walk(full);
    } else if (exts.some((e) => entry.name.endsWith(e))) {
      readFileSync(full, "utf8").split("\n").forEach((line, i) => {
        if (literal.test(line)) {
          console.log(`${path.relative(path.resolve(src, ".."), full)}:${i + 1}: colour literal`);
          hits++;
        }
      });
    }
  }
}

walk(src);
process.exit(hits > 0 ? 1 : 0);
