# Muster desktop — frontend foundation

Muster is a modular, self-hosted community workspace for gaming groups. Each server is independent; the client connects to several at once, with a separate account on each. This folder is the production frontend foundation built from the approved design prototype. The approved prototype runs from `../prototype/` (faithful React port) and `../design-source/` (original files).

> **Status:** V2 integration applied (see `../docs/v2/MIGRATION-CHANGELOG.md`). The V2 changes were written without running the toolchain; run the commands in `../docs/v2/VALIDATION-REPORT.md`.

## Stack

| Concern | Choice |
| --- | --- |
| Desktop shell | Tauri 2 (`src-tauri/`, Rust) |
| UI | React 19 + strict TypeScript 7, Vite 8 (Node 26 dev/CI, Node 24 minimum) |
| Docking | Dockview 8: `dockview` (core types/API) + `dockview-react` (React component and panel prop types) |
| Primitives | Radix UI (dialog, dropdown, popover, tabs, switch, tooltip), cmdk for the palette |
| Client state | Zustand (persisted through the desktop bridge) |
| Server state | TanStack Query |
| Icons | lucide-react |
| Rich text | Tiptap 3 + official `@tiptap/markdown`; BBCode via @bbob; sanitising with DOMPurify |
| Styling | Plain CSS on design tokens (`src/styles/tokens.css`). Tailwind was not added; see `docs/DECISIONS.md` |
| Media | `MediaService` interface; mock adapter now; mediasoup adapter (Muster's own media engine) later; P2P WebRTC for private calls |
| Lint / format | Oxlint, Oxfmt |

## Commands

```bash
npm ci               # uses the committed package-lock.json
npm run dev          # Vite dev server on :1420, mock services
npm run build        # typecheck + production bundle in dist/
npm run typecheck
npm run lint
npm run test         # vitest (jsdom)
npm run tauri dev    # desktop app; requires Rust + Tauri prerequisites and src-tauri/Cargo.toml (see docs/INTEGRATION.md)
# The desktop icons are generated, not committed; make them once before tauri dev/build:
#   python3 ../scripts/make-icon.py /path/to/icon.png && npx tauri icon /path/to/icon.png
```

Live server mode (`VITE_API_MODE=http`): server connections, capabilities, password sign-in with
two-factor, registration (by the server's policy) and the session list talk to a real Muster server.
Each signed-in server also gets its realtime socket (`/api/v1/realtime`), which reconnects by itself;
the server shows "Reconnecting" meanwhile, and a session the server ends signs that server out.
Communities, chat and media are still mock data.

- The web build's primary server is the origin that serves it (`MUSTER_WEB_ROOT` on the server).
  For `npm run dev`, set `VITE_MUSTER_SERVER=https://your-server`. Servers and indexers accept API
  calls from any origin (bearer tokens, no cookies), so the web build can also use other servers
  and indexers.
- Each server has its own bearer token, kept for the session's lifetime (7 days, not sliding): in the
  OS keychain on desktop, in this origin's `localStorage` on the web, stored with its expiry and
  removed on sign-out or when it expires.
- Sign-in addresses are masked in the service layer (`src/lib/addresses.ts`); the UI never receives
  a raw address.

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
    discovery/    Server directory (optional indexers), connect by address, indexer management
    servers/      Connections, per-server sign-in/2FA/registration, capabilities, Steam friends
    administration/ Members, roles & permissions, channels, applications, log, templates, danger zone
    settings/     Preferences dialog
  hooks/          TanStack Query hooks and query keys (the only data access from UI)
  services/       Typed service contracts, media contract, desktop bridge, composition root
  mocks/          Fixture data + async mock implementations (UI never imports these; only services/container.ts does)
  stores/         Zustand: settings, workspaces, session (voice/calls), ui
  styles/         tokens.css, global.css
  types/          Domain models and workspace types
src-tauri/        tauri.conf.json (Rust crate to be added)
docs/             Architecture, decisions, features, integration, dependencies, tokens
```

## Where to start

1. `src/features/workspaces/modules.ts`: every dockable module, its min size and multi-instance rule (components are attached in `registry.tsx`).
2. `src/features/workspaces/presets.ts`: the ten default workspaces as data.
3. `src/services/types.ts`, `src/services/media.ts` and `src/types/capabilities.ts`: contracts the Rust backend and media adapter must satisfy.
4. `src/stores/sessionStore.ts`: why closing a panel never ends a call.

Read `docs/ARCHITECTURE.md` next.

## License

No license has been chosen yet; `package.json` says `UNLICENSED` until the project picks one (AGPL-3.0, MPL-2.0 and Apache-2.0 are all compatible with the current dependencies; see `docs/DEPENDENCIES.md`).
