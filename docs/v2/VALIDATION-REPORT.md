# Validation report

These changes were written in an environment that cannot install packages or run Node. **None of the commands below were executed**, and no result is claimed.

| Command | Result |
| --- | --- |
| `npm ci` | Not executed |
| `npm run typecheck` | Not executed |
| `npm run test` | Not executed |
| `npm run build` | Not executed |
| `npm run lint -- --deny-warnings` | Not executed |
| `npm run format:check` | Not executed |
| `npm audit --audit-level=low` | Not executed |

## What was checked by reading
- Every changed file was written against the production source at c0fb809b25a6, not the earlier design scaffold.
- No remaining references to `federation`, `FederationService`, `TrustLevel`, `isHome`, `qk.directory` or `features/federation`.
- Every `ModuleId` has metadata in `modules.ts` and a component in `registry.tsx` (enforced by the type and by a test).
- `IDockviewPanelProps` is imported from `dockview-react` everywhere.

## Most likely to need a fix after running the toolchain
1. **`markdown.test.ts`** assumes the `@tiptap/markdown` editor option `contentType: 'markdown'` and `editor.getMarkdown()` (the production editor already uses both). Exact serializer output for emphasis and list markers may differ, so the assertions allow either form. Adjust them if the serializer differs, but keep the round-trip check.
2. **`tsc -b` with `noEmit` and no `composite`.** This matches the Vite React template. If TypeScript 7 requires `composite` for referenced projects, restore it and point `outDir` at `node_modules/.tmp` instead of emitting into `src`.
3. **Lucide 1.x icon names.** The new files use `BadgeCheck`, `CircleHelp`, `CircleCheck`, `CloudOff`, `Hourglass`, `Link2Off`, `LogIn`, `LogOut`, `OctagonAlert`, `Plug`, `PlugZap`, `RadioTower`, `RefreshCw`, `ShieldCheck`, `Unplug`, `Gamepad2`, `Pencil`, `Reply` and `ArrowLeft`. Rename any icon the compiler rejects.
4. **Oxlint warnings** from `jsx-a11y` on the calendar time-grid `onDoubleClick` cell and the hold-to-talk pointer handlers. Both also have keyboard paths (New event button, Space key). Resolve the warnings rather than disabling the rules.

## Out of scope for the prototype (typed mocks only)
Native global hotkey registration, live microphone access, real screen capture, media transport, Steam OpenID, and the HTTP/WebSocket service adapters.

## Integration checkout validation

The table above records the archive author's checks. The integration checkout used Node.js
24.19.0 because Node.js 26 was unavailable.

| Check | Integration result |
| --- | --- |
| `npm ci` | Registry DNS failed. The offline retry lacked the locked Zustand tarball. |
| `npm run typecheck` and `npm run build` | Missing locked dependencies and type definitions. |
| `npm run test` | Vitest unavailable. |
| `npm run lint -- --deny-warnings` | Oxlint unavailable. |
| `npm run format` and `npm run format:check` | Oxfmt unavailable. |
| `npm audit --audit-level=low` | Registry advisory endpoint could not be reached. |
| Browser validation | The development server could not start because Vite was unavailable. |
| Local source inspection | Parsed 77 TypeScript files and checked local module resolution, named imports and runtime import cycles. |
| Protected paths | The backend, CI, deployment, original prototype, Tauri code and frontend lockfile matched main. |

Backend-dependent server, account, discovery and media actions use the typed mocks.
External playback is restricted to supported HTTPS player origins. Custom Owncast
players remain unavailable pending a trust configuration for external servers.
Browser behavior, formatting, dependency security and CI acceptance still need validation.
