import { build, context } from "esbuild";
import { copyFile, mkdir } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";

const root = path.dirname(fileURLToPath(import.meta.url));
const dist = path.join(root, "dist");
const options = {
  entryPoints: [path.join(root, "src/main.ts")],
  outdir: dist,
  entryNames: "main",
  chunkNames: "chunks/[name]-[hash]",
  assetNames: "assets/[name]-[hash]",
  splitting: true,
  format: "esm",
  bundle: true,
  sourcemap: true,
  minify: true,
  loader: { ".css": "css", ".woff2": "file", ".woff": "file", ".ttf": "file" },
  target: "es2022",
  // Debug handle (src/devhandle.ts) only with YANTT_DEV=1; release builds strip it.
  define: { __YANTT_DEV__: process.env.YANTT_DEV === "1" ? "true" : "false" },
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
