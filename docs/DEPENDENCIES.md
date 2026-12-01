# Dependencies and licences

## `prototype/`

| Package | Version | Licence |
| --- | --- | --- |
| react, react-dom | 18.3.1 | MIT |
| vite | ^5.4 | MIT |
| @vitejs/plugin-react | ^4.3 | MIT |
| typescript (editor support only) | ^5.6 | Apache-2.0 |

`smoke-test.html` additionally loads React UMD and `@babel/standalone` (MIT) from unpkg for a no-install check.

## `app/`

See `app/docs/DEPENDENCIES.md`: React, Dockview, Radix UI, cmdk, Zustand, TanStack Query, lucide-react, Tiptap + tiptap-markdown, markdown-it, @bbob, DOMPurify, Tauri API/CLI, Vite, Vitest, ESLint. All MIT/ISC/Apache-2.0, plus DOMPurify (MPL-2.0 OR Apache-2.0).

## Fonts and icons

| Asset | Used by | Licence | Note |
| --- | --- | --- | --- |
| Geist, Geist Mono | both | SIL OFL 1.1 | Loaded from Google Fonts; self-host for desktop/offline |
| Material Symbols Outlined | prototype | Apache-2.0 | Icon font |
| Lucide | app | ISC | The production icon set, as specified |

## Claude Design runtime

`design-source/support.js` is the Claude Design runtime that the original `.dc.html` files need. Nothing in `prototype/` or `app/` depends on it. Keep it only to open the original files; don't ship it.

## No licence chosen for Muster itself

Both `package.json` files say `UNLICENSED`. Every dependency above is compatible with AGPL-3.0, MPL-2.0 or Apache-2.0 if the project picks one of those.
