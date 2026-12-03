# Third-party dependencies

Licenses as published by each project at the time of writing; verify with `npx license-checker --summary` after install.

| Package | Purpose | License |
| --- | --- | --- |
| react, react-dom | UI | MIT |
| dockview, dockview-react | Docking layout (core / React bindings, v8) | MIT |
| @radix-ui/react-* (dialog, dropdown-menu, popover, switch, tabs, tooltip) | Accessible primitives | MIT |
| cmdk | Command palette | MIT |
| zustand | Client state | MIT |
| @tanstack/react-query | Server state | MIT |
| lucide-react | Icons | ISC |
| @tiptap/react, starter-kit, extension-* | Rich-text editor | MIT |
| @tiptap/markdown | Official Markdown in/out for Tiptap 3 | MIT |
| markdown-it | Markdown rendering | MIT |
| @bbob/html, @bbob/preset-html5 | BBCode rendering | MIT |
| dompurify | HTML sanitising | MPL-2.0 OR Apache-2.0 |
| @tauri-apps/api, @tauri-apps/cli | Desktop runtime | MIT OR Apache-2.0 |
| vite, @vitejs/plugin-react | Build | MIT |
| typescript | Compiler | Apache-2.0 |
| vitest, jsdom, @testing-library/* | Tests | MIT |
| oxlint, oxfmt | Lint and format | MIT |

Planned, not yet added: a media adapter behind `MediaService`: LiveKit client SDK (Apache-2.0, primary candidate) or a Mumble client (alternative voice backend); Tauri plugins listed in `INTEGRATION.md` (MIT/Apache-2.0).

Fonts used by the design: Geist and Geist Mono (SIL OFL 1.1). Bundle them locally (`@fontsource/geist`, `@fontsource/geist-mono`) rather than loading from Google Fonts in a desktop app. The HTML prototype uses Material Symbols for icons; this codebase uses Lucide instead, as specified.

All dependencies are permissive or weak-copyleft (MPL-2.0 option for DOMPurify), compatible with AGPL-3.0, MPL-2.0 or Apache-2.0 for the project itself.
