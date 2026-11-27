#!/usr/bin/env node
// Generates the 5k-line mixed note used by the typing benchmarks
// (ui/test/bench-preview.test.ts and scripts/gui/bench-typing.sh).
// 200 inline $math$, 50 $$ blocks, 50 images, code fences, lists, tasks, links.
import { fileURLToPath } from "node:url";

export function genNote(lines = 5000) {
  const out = [];
  let math = 0;
  let blocks = 0;
  let images = 0;
  let i = 0;
  const lorem = "lorem ipsum dolor sit amet consectetur adipiscing elit";
  while (out.length < lines) {
    const k = i++;
    out.push(`## Section ${k}`, "");
    out.push(`Paragraph with *emphasis*, **strong**, ==mark==, \`code\` and a [link](https://example.com/${k}). ${lorem}.`);
    if (math < 200) out.push(`Inline math $x_${k}^2 + \\alpha$ and ${lorem} $\\frac{${k}}{2}$ in text.`), (math += 2);
    out.push(`${lorem} ${lorem}.`, "");
    out.push(`- item ${k} one`, `- item ${k} two with [[wiki]] and *em*`, `  - nested ${k}`, `- [ ] task ${k}`, `- [x] done ${k}`, "");
    if (k % 4 === 0 && blocks < 50) out.push("$$", `\\int_0^${k + 1} x^2 \\, dx = \\frac{${k + 1}^3}{3}`, "$$", ""), blocks++;
    if (k % 4 === 1 && images < 50) out.push(`![image ${k}](img/pic-${k}.png)`, ""), images++;
    if (k % 5 === 0) out.push("```js", `const v${k} = ${k}; // ${lorem}`, "console.log(v" + k + ");", "```", "");
    out.push(`> quote ${k}: ${lorem}`, "");
  }
  return out.slice(0, lines).join("\n") + "\n";
}

if (process.argv[1] === fileURLToPath(import.meta.url)) process.stdout.write(genNote(Number(process.argv[2] ?? 5000)));
