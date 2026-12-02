# Muster V2: handoff

The production frontend (`app/`) is the single implementation. The temporary `app/src/v2` drafts have been folded into the existing directories; the originals are kept under `reference/v2-migration/` for traceability only.

## Apply
1. Copy `app/` from this archive over the repository and run the removals in `FILES-CHANGED.md`.
2. Run the commands in `VALIDATION-REPORT.md` and fix what they report. Do not loosen `tsconfig`, Oxlint rules or tests to get a pass.

## Where things live
| Concern | File |
| --- | --- |
| Server modules, limits, connection states | `src/types/capabilities.ts` |
| Service contracts (discovery, servers, accounts, Steam, data) | `src/services/types.ts` |
| Media contract (backend-independent) | `src/services/media.ts` |
| Per-server state, sign-in dialog target | `src/stores/serverStore.ts` |
| Gates and status badges | `src/components/ui/ServerGates.tsx` |
| Module metadata / components | `src/features/workspaces/modules.ts` / `registry.tsx` |
| Layout persistence | `src/features/workspaces/persistence.ts` |
| Document drafts | `src/stores/documentDraftStore.ts` |
| Tiptap extensions | `src/features/documents/editorExtensions.ts` |
| Tactical voice | `src/features/voice/TransmitTargetsPanel.tsx`, `settingsStore.transmitTargets`, `sessionStore.beginTransmit` |

## Remaining integration requirements
- **HTTP/WebSocket adapters** (`createHttpServices`): one connection and token per server; endpoint shapes in `app/docs/INTEGRATION.md`. Documents must return 409 on a stale `baseRevision`.
- **Media adapter:** LiveKit (primary) or Mumble behind `MediaService`; P2P WebRTC with TURN for private calls; server-side forwarding for transmit targets and commander broadcast.
- **Tauri:** `tauri-plugin-global-shortcut` with key-down/up for PTT and transmit targets; source listing for screen share; Steam OpenID in the system browser.
- **Admin WebUI** (`reference/v2-migration/design-source-v2/Muster Admin.dc.html`) is served by the Rust server, separate from the desktop app. It has no production frontend yet. `AdminService` in `reference/v2-migration/app-src-v2/contracts.ts` is the draft contract (secrets are write-only).
- **Not ported in this pass:** the V2 prototype screens for account sessions and profile editing (contract `AccountService.listSessions`/`revokeSession` exists), stream-key rotation, and the Steam conversation view. The command palette still lists channels of disabled modules; opening one shows the capability notice.
- **Prototype:** `Muster v2.dc.html` still uses Material Symbols, which is fine for a design reference. Production uses Lucide only.
