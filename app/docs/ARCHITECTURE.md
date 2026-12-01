# Architecture

## Principles

- **One implementation per panel.** Workspaces are data (`presets.ts`); they never get their own components. The Ops workspace's three voice panels are three instances of `voice-room` with different params.
- **Sessions outlive panels.** Voice, calls, shares, picture-in-picture and the watched stream live in `stores/sessionStore.ts`. Panels read the store and call its actions. Closing, moving, floating or popping out a panel unmounts UI only.
- **UI never touches transport.** Panels → `hooks/queries.ts` → `services/types.ts` contracts → implementation chosen in `services/container.ts`. Mock data is lint-blocked from UI imports.
- **Native behaviour behind one bridge.** `services/desktop/DesktopBridge.ts` covers window controls, detached windows, notifications, global shortcuts, tray, storage, secrets and OS theme. Browser and Tauri implementations exist; UI code never checks `isTauri()` itself.

## Data flow

```
React panel
  └─ useXxx() query hook (TanStack Query, keys in qk)
       └─ services().xxx.method()   ← contract in services/types.ts
            ├─ mocks/mockServices.ts       (now: in-memory, async, latency + failure injection)
            └─ http/ws implementation      (later: Rust backend REST + WebSocket)
realtime.subscribe() ──► app/realtime.ts ──► queryClient.invalidateQueries(qk…)
media.subscribe()    ──► sessionStore (speaking, quality)
```

## Workspace system

| Piece | File | Responsibility |
| --- | --- | --- |
| Registry | `features/workspaces/registry.tsx` | Module id → component, title, icon, category, `minWidth`, `minHeight`, `multiInstance`, default params, dynamic title. Wraps every panel in an error boundary. |
| Presets | `features/workspaces/presets.ts` | Columns → stacked groups → tabbed panels, with relative sizes. |
| Builder | `features/workspaces/layout.ts` | `applyPreset()` turns a preset into Dockview calls; `addModulePanel()` enforces single-instance and min sizes. |
| Host | `features/workspaces/WorkspaceHost.tsx` | Mounts `DockviewReact`, restores `toJSON()` layouts, debounced persistence on `onDidLayoutChange`, lock and edit mode (`disableDnd`, group `locked`), header actions (maximize always; add/float/detach/close only while editing). |
| Actions | `features/workspaces/actions.ts` | `openModule`, `openChannel` (reuse tab → retarget active channel tab → new tab), `moveActivePanel` (keyboard alternative to drag). |
| Persistence | `stores/workspaceStore.ts` + `serialization.ts` | Versioned `WorkspaceDocument` (format `muster.workspace`, version 1) with layout, base preset, lock, community assignment. Import validates and migrates; ids are never trusted from imports. |
| Library | `features/workspaces/ModuleLibrary.tsx` | Searchable catalogue from the registry. |
| Menu | `features/workspaces/WorkspaceMenu.tsx` | Switch, save as, duplicate, rename, assign to community, lock, reset, export, import, share, delete. |

Detach: Tauri opens a `WebviewWindow` with `?detached=<panelId>` (rendering only that panel is TODO, see FEATURES). In the browser it falls back to Dockview popout, then to a floating group.

## Component inventory

**Shell** (`components/shell`): `TitleBar` (menu, wordmark, `CommunitySwitcher`, `WorkspaceMenu`, palette trigger, Customize toggle, notifications popover, presence avatar, window controls), `EditBar`, `OverviewScopeBar`, `ConnectionBanner`, `VoiceBar`, `CommandPalette`, `Toasts`, `PictureInPicture`.

**Primitives** (`components/ui`): `Button`, `IconButton` (mandatory label = accessible name + tooltip), `Avatar`, `Row`, `Section`, `Segmented`, `Chip`, `QueryState` (loading/error/empty), `StateMessage`, `Skeleton`, `PanelErrorBoundary`, `ConfirmDialog` (typed-name confirmation for destructive actions).

**Modules** (35, see registry): navigator, channel, direct-messages, voice-room, call, members, friends, communities, activity, unread, upcoming-events, active-voice, live-now, invitations, announcements, my-tasks, notifications, stream-player, stream-chat, stream-browser, viewers, broadcast, calendar, availability, event-details, operation, objectives, document-tree, document-editor, document-outline, document-revisions, document-comments, document-related, administration, discover.

**Channel views** (inside the `channel` module, chosen by `channel.type`): ChatView (text, dm, group-dm), AnnouncementView, ForumView, VoiceChannelView, StreamPlayer, PageView (welcome, rules, blog), CalendarPanel, AvailabilityPanel (scheduling), FormView (application, form), PollView, MediaView, TaskListView, DocumentChannelView.

## State ownership

| Store | Persisted | Contents |
| --- | --- | --- |
| `settingsStore` | yes | theme (incl. system), accent, density, scale (auto/fixed), reduced motion, colorblind-safe, compact conversations, game mode, shortcuts |
| `workspaceStore` | yes | workspace documents, active id (editing flag is transient) |
| `sessionStore` | no | voice room, mute/deafen, mode, PTT, whisper, broadcast, volumes, quality, camera, share, call, PiP, watched stream |
| `uiStore` | no | active community, overview scope, selected event/document, dialogs, toasts |
| TanStack Query | cache | all server data |

## Scaling

`resolveScale()` applies CSS zoom: 100% below 2400px wide, 125% at 1440p, 150% at 4K and 3440-wide ultrawides. Users can force a fixed scale. Panel minimum sizes come from the registry, so Dockview refuses to squeeze a panel below a usable width at 1280×720; ultrawide and 4K simply fit more columns.
