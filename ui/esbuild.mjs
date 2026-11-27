import { build, context } from "esbuild";
import { copyFile, mkdir } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";

const root = path.dirname(fileURLToPath(import.meta.url));
const dist = path.join(root, "dist");
const options = {
  entryPoints: [path.join(root, "src/main.ts")],
  outfile: path.join(dist, "main.js"),
  format: "esm",
  bundle: true,
  sourcemap: true,
  minify: true,
  loader: { ".css": "css" },
  target: "es2022",
};

async function copyHtml() {
  await mkdir(dist, { recursive: true });
  await copyFile(path.join(root, "index.html"), path.join(dist, "index.html"));
}

await copyHtml();
if (process.argv.includes("--watch")) {
  const ctx = await context(options);
  await ctx.watch();
  console.log("watching for changes");
} else {
  await build(options);
}
