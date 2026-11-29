# Third-party notices

YANTT bundles the following third-party components. Each is used under the licence named here; the full texts are in the linked files or in the package.

## Fonts (SIL Open Font License 1.1)

Variable woff2 subsets (Latin, punctuation, arrows, a few symbols) built with `pyftsubset` from the official releases, in `ui/src/fonts/`.
None of the fonts declares a Reserved Font Name.

| Font | Version | Source | Licence text |
|---|---|---|---|
| Inter | 4.1 | https://github.com/rsms/inter (Copyright 2016 The Inter Project Authors) | `ui/src/fonts/OFL-Inter.txt` |
| Literata | 3.103 | https://github.com/googlefonts/literata (Copyright 2017 The Literata Project Authors) | `ui/src/fonts/OFL-Literata.txt` |
| JetBrains Mono | 2.304 | https://github.com/JetBrains/JetBrainsMono (Copyright 2020 The JetBrains Mono Project Authors) | `ui/src/fonts/OFL-JetBrainsMono.txt` |

## Icons

- Lucide (https://lucide.dev), ISC licence, copyright (c) Lucide Contributors; parts derived from Feather (MIT, Cole Bemis).
  Icon geometry is copied into `ui/src/shell/icons.ts` and a few inline SVGs in `ui/src/views/`.

## JavaScript libraries (ui/)

| Package | Licence |
|---|---|
| CodeMirror 6 (`@codemirror/*`) and Lezer (`@lezer/*`) | MIT, Marijn Haverbeke and others |
| dockview-core | MIT |
| KaTeX (incl. its bundled KaTeX fonts) | MIT (fonts: SIL OFL 1.1), Khan Academy and other contributors |
| Tauri API and dialog plugin (`@tauri-apps/*`) | Apache-2.0 OR MIT |

Rust dependencies and their licences are listed by `cargo metadata` / `cargo deny`; build-time tools (esbuild, TypeScript, vitest, jsdom) are not distributed.
