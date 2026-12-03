# Features: functional vs simulated

“Functional” means the frontend behaviour is real and only the data source is a mock. “Simulated” means the behaviour itself is faked and needs real integration work.

## Functional in the frontend

- Dockview workspace: drag-and-drop docking, splits, tabbed groups, resizing, floating groups, popout windows (browser), maximize, lock/unlock, edit mode, keyboard panel moves (Alt+Shift+Arrows while customizing).
- Module registry with min sizes and single/multi-instance rules; module library; command palette (cmdk).
- Ten presets built from data; per-workspace layout persistence (debounced `toJSON`); reset to preset; create, duplicate, rename, delete; assign to a community (auto-switch); versioned JSON export/import with validation and v0 migration; share via clipboard.
- Theme (system/dark/light/OLED/high contrast), accent, density (compact/comfortable/spacious), auto/fixed scale, reduced motion, colorblind-safe statuses, compact conversations, rebindable shortcuts.
- Chat: Markdown + BBCode rendering (sanitised), mentions, custom emotes, replies, reactions, pins, edit, delete, search, per-channel persisted drafts, offline send error.
- Channel views for every channel type; forms/applications validated by the service.
- Calendar month/agenda/week/day (agenda-style for week/day), recurrence expansion, time-zone display, RSVP, `.ics` export; availability grid with toggling and suggestions that create events.
- Documents: Tiptap rich text, Markdown source, split preview, tables, code blocks, images, video embeds, internal `doc:` links, BBCode import, save/publish, revisions with restore, comments, outline, links.
- Administration: member search, kick/ban with confirmation, roles (rename, clone, reorder, permission toggles), channel archive/restore, application approve/deny, moderation log, Discord template import (validation only), typed-name confirmation for transfer/delete.
- Discovery: server directory from optional indexers (search, language/region/registration/recruiting filters), verified-listing vs trusted-by-you badges, connect by hostname/URL/invite with validation and unreachable/incompatible states, indexer management.
- Servers: per-server connection and account state (connected, connecting, reconnecting, signed out, disconnected, unavailable, incompatible, awaiting approval), sign-in with 2FA, registration (incl. pending application), password reset without account enumeration, capability panel, optional Steam friends.
- Capabilities: channels of disabled modules are hidden in the Navigator; open panels/channels explain the disabled module or the server state in place; module library and palette omit disabled modules.
- Forum: thread list, thread detail with replies (Markdown/BBCode, sanitised), reply-to, locked threads, new thread.
- Calendar: month, week and day time grids, agenda; create/edit/delete events with validation (double-click a slot to create).
- Documents: unsaved edits persist per document across switching/closing/restart; stale-revision conflict banner; discard; unload warning.
- Tactical voice: saved transmit targets (room, room group, role, commander broadcast) with hold-to-talk buttons and global hotkeys; TX and incoming whisper/broadcast indicators.
- Preferences: hotkey capture with conflict detection (shortcuts + transmit targets); Opus profile capped by the server limit; audio processing toggles (simulated).
- Loading, empty, error (per panel with retry; `?mockFail=`), offline and reconnecting states; panel error boundaries.

## Simulated (needs integration)

| Area | Current | Needed |
| --- | --- | --- |
| All server data | `mocks/mockServices.ts`, in memory, reset on reload | HTTP + WebSocket implementation of `Services` against the Rust backend |
| Voice, calls, shares | `mocks/mockMedia.ts` emits fake speaking/quality/receiving/path events | LiveKit adapter (primary) or Mumble adapter (voice); P2P WebRTC + TURN for private calls. Transmit targets need server-side forwarding rules |
| Global hotkeys | Browser bridge; no native registration | `tauri-plugin-global-shortcut` with key-down/up |
| Steam | `mocks/mockServices.ts › steam` | Client-side OpenID + Steam Web API through Tauri |
| External stream embeds | Twitch iframe URL in fixtures | Per-provider embed URL builders, `parent=` domain for Twitch, provider status webhooks |
| OBS ingest | Fixed URLs and fake key | Backend-issued keys, relay ingest (e.g. Owncast/MediaMTX) |
| Notifications | List only | Desktop notifications via bridge, game-mode suppression rules |
| Detached native windows | Tauri window opens, but the detached route does not render a single panel yet | `?detached=` route + cross-window state sync (Tauri events) |
| Global PTT | Browser fallback works only when focused | `tauri-plugin-global-shortcut` |
| Secure credentials | sessionStorage | OS keychain via Stronghold/keyring |
| Onboarding | In the HTML prototype only | Port the 7-step flow into `features/onboarding` |
| Operations | Local component state | `OperationsService` contract (not yet specified) |

## Known limitations of this handoff

- Not compiled in the design environment. Verify Dockview 4 API names (`addPopoutGroup`, `updateOptions({ disableDnd })`, `minimumWidth` on `addPanel`, group `locked`) and Tiptap 2 extension imports against installed versions.
- `package-lock.json` is not included; it is generated by `npm install`.
- Week/day calendar views use the agenda renderer; the hour-grid from the prototype is not ported.
- Forum thread detail, blog post detail and member role assignment are list-level only.
- Some inputs use `window.prompt`/`window.confirm` (workspace rename, image URL). Replace with Radix dialogs.
- No onboarding, friend requests or invitation accept/decline UI yet (data exists as notifications).
- Tests cover serialization, registry/preset integrity, markup sanitisation and date logic. Component and E2E tests (Playwright + Tauri driver) are still to be written.
