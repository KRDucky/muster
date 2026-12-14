# Integration requirements

## Backend (Rust)

Set `VITE_API_MODE=http` to use direct server capability probing through
`GET /api/capabilities`. The probe accepts an HTTP(S) origin or a bare hostname
(which defaults to HTTPS). It checks the advertised API versions. Other service
methods still use fixtures in this increment.

The HTTP client accepts an injected fetch implementation for desktop transport
and tests. Browser fetch needs a same-origin API or a server origin that allows
the app's origin through CORS. The backend wire contract lives in
`docs/backend/API.md` at the repository root.

### Later service integrations

Implement `Services` (`src/services/types.ts`) as `createHttpServices(servers)` and register it in `services/container.ts` behind `VITE_API_MODE=http`. The adapter keeps **one authenticated connection per server** (token per server in `desktop().secrets`) and routes each call to the server that owns the entity (community → `instanceId`). There is no federation and no cross-server identity. Each method maps to one endpoint. Suggested shape:

| Service | Endpoints |
| --- | --- |
| identity | `GET /me`, `GET /users?ids=`, `PUT /me/presence` |
| communities | `GET /instances`, `GET /me/communities`, `GET /communities/:id/groups`, `GET /communities/:id/channels`, `GET /channels/:id`, `GET /me/dms`, `POST /channels/:id/read` |
| messaging | `GET /channels/:id/messages?cursor=`, `POST /channels/:id/messages`, `PATCH/DELETE /messages/:id`, `POST /messages/:id/reactions/:emoji`, `PUT /messages/:id/pin`, `GET /channels/:id/messages/search?q=` |
| voiceDirectory | `GET /channels/:id/rooms`, `POST /channels/:id/rooms` (temporary) |
| streaming | `GET /streams/live?community=`, `POST /channels/:id/ingest` |
| calendar | `GET /events?from&to&calendars`, `PUT /events/:id/rsvp`, `POST /events`, `PATCH/DELETE /events/:id`, `GET/PUT /groups/:id/availability`, `GET /events.ics?ids=` |
| documents | tree, content (with `revision` for optimistic concurrency, 409 on conflict), publish, revisions, restore, comments |
| collaboration | threads + `GET /threads/:id` (posts) + `POST /threads/:id/posts` (409 when locked), tasks, polls/votes, forms (server-side validation returns field errors) |
| discovery | indexer search (`GET {indexer}/listings?…`, indexers are optional third-party services); direct probe `GET {origin}/api/capabilities` (version, registration) |
| servers | `GET {host}/api/capabilities` (modules, limits, media backend), connect/disconnect = WebSocket lifecycle |
| accounts | `POST /auth/sign-in`, `POST /auth/2fa`, `POST /auth/register` (may return pending application), `POST /auth/reset` (always 202), `DELETE /auth/session`, `GET /me/sessions`, `DELETE /me/sessions/:id` |
| steam | client-side only: OpenID in the system browser via Tauri; Steam data never goes to a Muster server |
| administration | roles CRUD + reorder, applications, moderation log, kick/ban/unban, archive, Discord template import |
| notifications | list, read state, snooze |

**Realtime:** one authenticated WebSocket per connected server emitting `RealtimeEvent` (see `services/types.ts`). Servers never relay for each other. Reconnect with backoff; report per-server state through `ServerConnectionService.subscribe` (`types/capabilities.ts › ServerConnectionState`) and emit `connection.state` for the aggregate banner. On reconnect the client invalidates that server's queries. A server sharing no API version with the client (`negotiateApiVersion`) is `incompatible`.

**Capabilities:** the client hides channel types and panels whose module is off (`CHANNEL_MODULE`, `PANEL_MODULE`) and never requests more than `limits` allow (`clampShare`). Servers must still enforce limits.

**Documents:** `save(docId, markdown, baseRevision)` must return 409 when `baseRevision` is stale. The client already keeps the draft and shows a conflict banner.

**Models:** `src/types/models.ts` is the wire contract. Dates are ISO 8601 UTC strings. Generate Rust types from it (or the reverse with `ts-rs`/`specta`) so the two never drift.

**Errors:** return `{ code, message, fields? }`; the HTTP adapter should throw `Error(message)` so `QueryState` shows it.

## Media

Implement `MediaService` (`src/services/media.ts`) as an adapter. The UI never imports a media SDK.

- **mediasoup (the media engine):** persistent voice and video channels, server-forwarded (SFU), run inside the Muster server (`docs/backend/MEDIA.md`). The adapter uses mediasoup-client (ISC) or, on desktop, libwebrtc in the Tauri core, against the media API (`docs/backend/API.md`, Media): fetch the router capabilities, create a send and a receive transport, connect them, produce the microphone (Opus with in-band FEC), camera and screen. It never asks to consume: the server makes paused consumers for it, announces them with `media.consumer.created` / `media.consumer.closed`, and resumes exactly the ones the member may hear. `GET /media/communities/{id}/consumers` catches up after a reconnect.
- **Private calls:** P2P WebRTC with TURN fallback (`MediaPath`: `p2p` / `turn`); `forceRelay` hides the peer address. Never surface IP addresses in the UI.
- **Audio:** Opus at 48 kHz, profiles 24–256 kbps (`VOICE_PROFILES`), all free; clamp to `limits.maxAudioKbps`. Processing chain (`AudioProcessing`) runs in the adapter (WebRTC APM or an AudioWorklet).
- **Tactical voice:** `beginTransmit(target)` / `endTransmit()` for room, room group, role and commander broadcast targets; emit `receiving` events for incoming whisper/broadcast. The server applies them by pausing and resuming consumers; the client only calls the transmit API.
- **Screen share:** up to 2160p60 where the server and encoder allow; return the negotiated `ShareResult` (height, fps, reduced, encoder). In Tauri, list sources via a Rust command because webviews do not expose a picker on all platforms.
- **Quality:** report `ConnectionQuality` (RTT, jitter, loss, bitrate) and `path` events from adapter stats.

## Tauri

Create `src-tauri/` with `cargo tauri init`, keep `tauri.conf.json` from this folder, and add:

| Need | Plugin / API | Bridge method |
| --- | --- | --- |
| Frameless window controls | `@tauri-apps/api/window` | `window.minimize/toggleMaximize/close` (done) |
| Window position/size memory | `tauri-plugin-window-state` | n/a |
| Notifications | `tauri-plugin-notification` | `notify` |
| Global push-to-talk and transmit-target hotkeys (hold: down/up) | `tauri-plugin-global-shortcut` | `registerGlobalShortcut` |
| Tray + badge + voice state | Tray API | `tray.*` |
| Local persistence | `tauri-plugin-store` | `storage.*` |
| Credentials | `tauri-plugin-stronghold` or `keyring` crate | `secrets.*` |
| Save dialogs (exports) | `tauri-plugin-dialog` + `tauri-plugin-fs` | add `saveFile()` and use it in `lib/download.ts` |
| OS theme | `window.theme()` / `onThemeChanged` | `osTheme`, `onOsThemeChange` |

Add each plugin to `Cargo.toml`, `lib.rs` and `capabilities/default.json` only when its bridge method is wired; today only window-state is. Capabilities must allow only the plugins above. The main window shows only the app (`navigation_decision` and `new_window_decision` in `src-tauri/transport`, applied in `src-tauri/src/lib.rs`, which builds the window itself: `"create": false`). On Windows a stream player page is refused at top level by the navigation hook. On macOS and Linux that hook also reports iframe loads with only the URL, so the players have to pass it or the embeds never load; there the page-load hook, which reports the main frame only, sends a main frame that started loading anything but the app straight back to it (`returns_to_app`). Any other navigation of the window is ignored: WebKitGTK and WKWebView also report iframe loads and redirects as navigations, so they must never open anything. Links leave the app only as new windows: every rendered link has `target=_blank rel=noopener`, and an http(s) or mailto new-window request opens in the system browser or mail client through `tauri-plugin-opener`, at most one per second (`OpenThrottle`). If the system cannot open it, the shell logs a fixed line to stderr and emits the Tauri event `desktop-link-open-failed` with no payload (the URL may carry tokens); the web app shows "Couldn't open the link in your browser." (`watchLinkFailures` in `services/container.ts`). The opener is called from Rust only: the plugin is not registered, so the page gets no opener command or permission. Other schemes (javascript:, data:, file:, ...) are ignored, and no second window ever opens. The capability applies to the `main` window only. The CSP in `tauri.conf.json` allows the Twitch/YouTube/Kick embed origins; extend it, and `EMBED_HOSTS` in `src-tauri/transport`, per provider. Test on Windows (WebView2), macOS (WKWebView) and Linux (WebKitGTK); CSS `zoom` and `backdrop` behaviour differ slightly on WebKitGTK.
