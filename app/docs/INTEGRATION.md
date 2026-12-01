# Integration requirements

## Backend (Rust)

Implement `Services` (`src/services/types.ts`) as `createHttpServices(baseUrl, auth)` and register it in `services/container.ts` behind `VITE_API_MODE=http`. Each method maps to one endpoint. Suggested shape:

| Service | Endpoints |
| --- | --- |
| identity | `GET /me`, `GET /users?ids=`, `PUT /me/presence` |
| communities | `GET /instances`, `GET /me/communities`, `GET /communities/:id/groups`, `GET /communities/:id/channels`, `GET /channels/:id`, `GET /me/dms`, `POST /channels/:id/read` |
| messaging | `GET /channels/:id/messages?cursor=`, `POST /channels/:id/messages`, `PATCH/DELETE /messages/:id`, `POST /messages/:id/reactions/:emoji`, `PUT /messages/:id/pin`, `GET /channels/:id/messages/search?q=` |
| voiceDirectory | `GET /channels/:id/rooms`, `POST /channels/:id/rooms` (temporary) |
| streaming | `GET /streams/live?community=`, `POST /channels/:id/ingest` |
| calendar | `GET /events?from&to&calendars`, `PUT /events/:id/rsvp`, `POST /events`, `GET/PUT /groups/:id/availability`, `GET /events.ics?ids=` |
| documents | tree, content (with `revision` for optimistic concurrency, 409 on conflict), publish, revisions, restore, comments |
| collaboration | threads, tasks, polls/votes, forms (server-side validation returns field errors) |
| federation | directory search, `GET /federation/lookup?host=`, join, apply |
| administration | roles CRUD + reorder, applications, moderation log, kick/ban/unban, archive, Discord template import |
| notifications | list, read state, snooze |

**Realtime:** one authenticated WebSocket per home instance emitting `RealtimeEvent` (see `services/types.ts`). Federated instances relay through the home instance. Reconnect with backoff; emit `connection.state`. On reconnect the client invalidates all queries.

**Models:** `src/types/models.ts` is the wire contract. Dates are ISO 8601 UTC strings. Generate Rust types from it (or the reverse with `ts-rs`/`specta`) so the two never drift.

**Errors:** return `{ code, message, fields? }`; the HTTP adapter should throw `Error(message)` so `QueryState` shows it.

## Media (Jitsi)

Implement `MediaService` (`src/services/media.ts`) as `JitsiMediaService` using `lib-jitsi-meet` (Apache-2.0). Do not write a WebRTC engine.

- Voice room = Jitsi conference; switching rooms keeps the device tracks and joins the next conference before leaving the last (no audible gap).
- Push-to-talk: mute/unmute the local audio track from `setTransmitting`.
- Whisper and commander broadcast need server cooperation: either a second, short-lived conference per whisper target or SFU-level forwarding rules. Specify this with the backend team before implementing.
- Screen share: `createLocalTracks({ devices: ['desktop'] })`; in Tauri, list sources via a Rust command (e.g. `scap`/`xcap`) because webviews do not expose a picker on all platforms.
- Quality: map `Resolution`/`FrameRate` to Jitsi constraints; report `ConnectionQuality` from Jitsi stats.

## Tauri

Create `src-tauri/` with `cargo tauri init`, keep `tauri.conf.json` from this folder, and add:

| Need | Plugin / API | Bridge method |
| --- | --- | --- |
| Frameless window controls | `@tauri-apps/api/window` | `window.minimize/toggleMaximize/close` (done) |
| Detached panels, monitors | `WebviewWindow`, `availableMonitors` | `window.openDetached`, `listMonitors` (done; detached route TODO) |
| Window position/size memory | `tauri-plugin-window-state` | n/a |
| Notifications | `tauri-plugin-notification` | `notify` |
| Global push-to-talk | `tauri-plugin-global-shortcut` | `registerGlobalShortcut` |
| Tray + badge + voice state | Tray API | `tray.*` |
| Local persistence | `tauri-plugin-store` | `storage.*` |
| Credentials | `tauri-plugin-stronghold` or `keyring` crate | `secrets.*` |
| Save dialogs (exports) | `tauri-plugin-dialog` + `tauri-plugin-fs` | add `saveFile()` and use it in `lib/download.ts` |
| OS theme | `window.theme()` / `onThemeChanged` | `osTheme`, `onOsThemeChange` |

Capabilities must allow only the plugins above. The CSP in `tauri.conf.json` allows the Twitch/YouTube/Kick embed origins; extend it per provider. Test on Windows (WebView2), macOS (WKWebView) and Linux (WebKitGTK); CSS `zoom` and `backdrop` behaviour differ slightly on WebKitGTK.
