# Muster V2: migration changelog

Base: KRDucky/muster `main` at c0fb809b25a6. This overlay contains only added and changed files, at their repository paths. Production dependencies, the lockfile, the Rust server, migrations, workflows and deployment config are unchanged.

## Dependencies
- No version changes. Production `app/package.json` already specifies every required version (React 19.3, TypeScript 7.0, Vite 8.4, Dockview 8.11, Tiptap 3.35, lucide-react 1.85, Oxlint/Oxfmt). Only the `description` text changed.
- `package-lock.json` is untouched, and `npm ci` remains the install path.

## Build and toolchain fixes
- **Compiled files shadowed the sources.** `tsc -b` was emitting `.js`/`.d.ts` next to every `.ts`/`.tsx` in `app/src`, and those files are committed. Vite resolves `.js` before `.ts`, so the dev server and tests could run stale compiled code. Fix: `noEmit: true` in both tsconfigs (`composite` dropped, as in the Vite React template), `.gitignore` patterns, and deletion of the artifacts (see FILES-CHANGED.md).
- `tsconfig.node.json` no longer includes the removed `eslint.config.js`.
- Strict settings, bundler resolution, `@/` paths and the absence of `baseUrl` are all preserved.

## Dockview 8
- React types (`IDockviewPanelProps`, header action props) now import from `dockview-react` in every panel. Since Dockview 7, `dockview` is the framework-agnostic core and no longer exports React types. Core types (`DockviewApi`, `DockviewGroupPanel`) still come from `dockview`.
- `WorkspaceHost`: one `attach()` per Dockview instance. It binds the API and the layout listener (and disposes them later), handles `beforeunload`, and re-attaches when StrictMode replays effects on a surviving instance. A re-fired `onReady` tears down the previous binding first.
- `unbindDockviewApi(api)` only clears its own instance, so a late cleanup cannot null a newer API.
- `features/workspaces/persistence.ts`: debounced saves are pinned to the workspace that was loaded, and a pending save is flushed before the next workspace loads. This fixes a layout being saved into the wrong workspace when switching quickly.
- Lock and edit state is re-applied after every load, since new groups were coming up unlocked.
- `modules.ts` (metadata) is now separate from `registry.tsx` (components). This removes the cycle actions → layout → registry → panels → actions. The `Record<ModuleId, Component>` type makes a missing panel a compile error.

## React 19
- `Button` no longer uses `forwardRef`; `ref` is a regular prop.
- Async global-shortcut registration is released if StrictMode cleans up before it resolves.
- `main.tsx` checks for `#root` explicitly instead of using a non-null assertion.

## Tiptap 3
- `features/documents/editorExtensions.ts` holds the shared extension set: StarterKit 3 with its bundled Link disabled, the Link, Image, YouTube and Table extensions, and the official `@tiptap/markdown`.
- Server content is applied once per revision, so refetches no longer overwrite edits. Unsaved edits persist per document in `stores/documentDraftStore.ts`. A stale base revision shows a conflict banner (keep draft or load latest). There is also an explicit discard and an unload warning.

## Architecture (V2)
- Federation removed from models, services, mocks, UI copy and docs. `FederationService` is replaced by `DiscoveryService` (optional indexers, direct probe), `ServerConnectionService` (per-server state, capabilities), `AccountService` (sign-in, two-factor, registration, pending approval, password reset that cannot be used to enumerate accounts, sessions) and `SteamService` (optional).
- `features/federation/` is replaced by `features/discovery/`. New: `features/servers/` (connections, capabilities, Steam, sign-in dialog).
- `types/capabilities.ts`: module keys, channel/panel → module maps, limits, version check and connection states. `components/ui/ServerGates.tsx` gates panels and channels by server state and module.
- `services/media.ts` is backend-independent (LiveKit primary, Mumble alternative, P2P for private calls). It adds Opus profiles at 24–256 kbps (all free), the processing chain, transmit targets, the media path and `ShareResult`.

## Completed UI gaps
- Forum thread detail, replies, reply-to, locked threads, new thread.
- Calendar week and day time grids; event create, edit and delete with validation.
- Hotkey configuration with capture and conflict detection; transmit-target hotkeys.
- Tactical voice panel: room, room group, role and commander broadcast targets, hold-to-talk, TX and receiving indicators.
- Disabled-module and unavailable-capability states; per-server connection and authentication states.
- Share dialog: codec choice, server-limit notice, privacy acknowledgment.

## Tests added
- `features/workspaces/persistence.test.ts`: debounce, rapid switching, load-time events, disposed dock, API binding during StrictMode cleanup.
- `features/documents/markdown.test.ts`: Tiptap Markdown round-trip (headings, emphasis, lists, code, doc: links, tables, images, stability).
- `types/capabilities.test.ts`: gating maps, disabled channels, negotiated audio, share clamp, version compare.
- `stores/serverStore.test.ts`: per-server states, incompatible, two-factor, wrong password, sign-out isolation, pending approval.
- `stores/documentDraftStore.test.ts`: draft, conflict and discard resolution.
- `lib/hotkeys.test.ts`: formatting, matching, conflicts.
- `workspace.test.ts`: now also asserts that every module has a component. Existing tests are kept unchanged; `markup.test.ts` is not modified.
