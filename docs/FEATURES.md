# Implemented vs simulated

## Frontend behaviour implemented (both codebases unless noted)

- Modular workspace: tabbed groups, splits, drag-and-drop docking with targets and previews (custom engine in `prototype`, Dockview in `app`), resizing with minimum panel sizes, collapse (prototype), maximize, floating/detached panels, lock, edit mode that hides customization controls when off, keyboard panel moves.
- Ten workspace presets from data; save as, duplicate, rename/delete (custom), reset, per-community assignment, JSON export/import, share via clipboard, local persistence.
- Module library, command palette, community switcher, breadcrumbs, favorites and recents (prototype), overview scope filter.
- Every channel type with its own interface; DMs and group DMs; chat with Markdown + BBCode, mentions, emotes, replies, reactions, pins, edit/delete, search, drafts.
- Voice rooms with join/switch/leave, push-to-talk / voice activation, whisper (person, room, group), commander broadcast, per-user volume, temporary rooms, room limits and permissions; persistent voice bar.
- Call surface with tiles, screen-share picker (screen/window/app, up to 4K/60, system audio), picture-in-picture.
- Unified stream player for external / P2P / relay, stream browser, chat, viewers, OBS broadcast setup with public-stream notice.
- Calendar (month, week, day, agenda), recurrence, time zones, RSVP with limits, `.ics` export; availability grid with suggestions that create events.
- Documents: rich text, Markdown, split preview, tables, code, images, video, internal links, publish, revisions, comments, outline, related links, templates (prototype).
- Administration: members (search, filter, kick, ban), roles (hierarchy, clone, permissions), groups, channels (clone, archive, restore), applications, moderation log, bans, emotes, levels, templates (Discord import, export), ownership transfer, deletion. Some of these are prototype-only (see HANDOFF parity gaps).
- Federated discovery: directory with game/language/region/recruiting/favorites filters, featured, instance list with trust and federation state, connect by hostname with validation and error states, join/apply.
- Notifications center with filters, grouping, snooze, read state, game mode.
- Onboarding (prototype), preferences (themes incl. OLED and high contrast, accent, colorblind-safe, scale, density, reduced motion, compact conversations, devices, shortcuts).
- Loading, empty, error, offline and reconnecting states.

## Simulated (no real backend or media)

| Area | Prototype | App |
| --- | --- | --- |
| Data | Constants in `Muster.jsx`, state in memory + localStorage | `app/src/mocks/*` behind typed `Services`, async with latency and failure injection |
| Realtime (other users typing, replies, stream chat) | Timers in `tickFn()` and `send()` | Mock realtime emitter |
| Voice/video/screen share | State flags + timer-driven "speaking" | `MediaService` mock adapter; Jitsi adapter to be written |
| Stream playback | Striped placeholder | Twitch iframe for one fixture, placeholders otherwise |
| Federation (lookup, join, apply) | Local lists | Mock `FederationService` |
| Native windows, monitors, tray, global PTT, notifications, keychain | Labelled "simulated" in the UI | `DesktopBridge` with browser and partial Tauri implementations |
| Accounts / authentication | Onboarding form only | Not implemented |
| Uploads (attachments, emotes, media) | Fake entries | Toast only |
