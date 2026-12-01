# Muster desktop — frontend foundation

Muster is a modular, federated community workspace for gaming groups. This folder is the production frontend foundation built from the approved design prototype. The approved prototype runs from `../prototype/` (faithful React port) and `../design-source/` (original files).

> **Status:** engineering handoff. This source was written in a design environment that cannot run `npm`, so it has **not been compiled or executed yet**. Your first task is to run `npm install && npm run typecheck && npm test` and fix whatever the toolchain reports. Expect small API drift with Dockview and Tiptap; see `docs/FEATURES.md › Known limitations`.

## Stack

| Concern | Choice |
| --- | --- |
| Desktop shell | Tauri 2 (`src-tauri/`, Rust) |
| UI | React 18 + strict TypeScript, Vite 5 |
| Docking | Dockview (`dockview`) |
| Primitives | Radix UI (dialog, dropdown, popover, tabs, switch, tooltip), cmdk for the palette |
| Client state | Zustand (persisted through the desktop bridge) |
| Server state | TanStack Query |
| Icons | lucide-react |
| Rich text | Tiptap 2 + tiptap-markdown; BBCode via @bbob; sanitising with DOMPurify |
| Styling | Plain CSS on design tokens (`src/styles/tokens.css`). Tailwind was not added; see `docs/DECISIONS.md` |
| Media | `MediaService` interface; mock adapter now, Jitsi adapter later |

## Commands

```bash
npm install          # creates package-lock.json (not included: generate it locally)
npm run dev          # Vite dev server on :1420, mock services
npm run build        # typecheck + production bundle in dist/
npm run typecheck
npm run lint
npm run test         # vitest (jsdom)
npm run tauri dev    # desktop app; requires Rust + Tauri prerequisites and src-tauri/Cargo.toml (see docs/INTEGRATION.md)
```

Useful dev switches:

- `?mockFail=messaging,calendar` makes those mock services reject, which exercises the error states.
- In the console, `__muster.setConnection('reconnecting' | 'offline' | 'online')` exercises the connection states.

## Layout

```
src/
  app/            App shell composition, shortcuts, realtime → cache binding
  components/
    shell/        Title bar, voice bar, palette, toasts, picture-in-picture
    ui/           Primitives (Button, IconButton, Row, Avatar, Segmented…), QueryState, ConfirmDialog
  features/
    workspaces/   Module registry, presets, Dockview host, layout builder, serialization, library, menu
    channels/     The single Channel panel + purpose-built views per channel type
    messaging/    ChatView, DMs, markup rendering, drafts
    voice/        Voice channel/room panels, call panel, share dialog
    streaming/    Unified player, browser, chat, viewers, broadcast/OBS
    calendar/     Calendar, availability (scheduling), event details, date helpers
    documents/    Tiptap editor, tree, outline, revisions, comments, related
    overview/     Dashboard widgets (scoped to all communities or one)
    communities/  Communities + Navigator
    operations/   Operation + objectives (client-side for now)
    federation/   Discover: directory, instances, connect by hostname
    administration/ Members, roles & permissions, channels, applications, log, templates, danger zone
    settings/     Preferences dialog
  hooks/          TanStack Query hooks and query keys (the only data access from UI)
  services/       Typed service contracts, media contract, desktop bridge, composition root
  mocks/          Fixture data + async mock implementations (UI may not import these; lint-enforced)
  stores/         Zustand: settings, workspaces, session (voice/calls), ui
  styles/         tokens.css, global.css
  types/          Domain models and workspace types
src-tauri/        tauri.conf.json (Rust crate to be added)
docs/             Architecture, decisions, features, integration, dependencies, tokens
```

## Where to start

1. `src/features/workspaces/registry.tsx`: every dockable module, its min size and multi-instance rule.
2. `src/features/workspaces/presets.ts`: the ten default workspaces as data.
3. `src/services/types.ts` and `src/services/media.ts`: contracts the Rust backend and Jitsi adapter must satisfy.
4. `src/stores/sessionStore.ts`: why closing a panel never ends a call.

Read `docs/ARCHITECTURE.md` next.

## License

No license has been chosen yet; `package.json` says `UNLICENSED` until the project picks one (AGPL-3.0, MPL-2.0 and Apache-2.0 are all compatible with the current dependencies; see `docs/DEPENDENCIES.md`).
