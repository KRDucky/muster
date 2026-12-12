# Tidy shell, PR 1b: routing, empty states, Home overview, entry points — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Finish the fixed-preset shell so nothing is unreachable and nothing shows sample data as real:
each layout opens what belongs to it (decision 8), cards have sensible defaults, Home gets its
overview, and every module keeps an entry point.

**Architecture:** Routing gains a "home view" per module, so a module opens in the content card of
the layout it belongs to (Community by default). Presets learn which modules have a live backend
and omit the rest, as they already omit cards with no channel. New UI is small: a community menu in
the channel list header, a Home overview card, a document side card, and a couple of buttons.

**Tech Stack:** React 19, TypeScript, zustand, dockview 8.11, Radix, TanStack Query, vitest.

**Spec:** `docs/superpowers/specs/2026-12-12-tidy-shell-design.md` (approved; decision 8 and
"Settled after the builder check"). Same branch and PR as PR 1 (`feat/tidy-shell`; Ian chose to
merge both together). The module facts below (which modules have a live backend, what opens
what) come from a read of `app/src` on 2026-12-12; re-check a module's file before relying on them.

## Global Constraints

- Web client only (`app/`). Gates: typecheck, vitest, build, npm audit.
- When in doubt about navigation, do what Guilded did.
- Never show mock data as real in live mode (`import.meta.env.VITE_API_MODE === 'http'`): a card
  whose module has no live backend is omitted from presets in live mode, and opening it shows
  "Not available on this server yet".
- Live-backend-less modules (from recon): `operation`, `objectives`, `friends`, `steam-friends`,
  `active-voice`, `live-now`, `viewers`, `broadcast` (voice-room, stream-* use services that reject
  `not_available` and already say so — they stay).
- Copy: menu items exactly `Community settings`, `Invite people`, `Server capabilities`, `Servers`;
  buttons `Go live`, `Viewers`; side-card buttons `Outline`, `Comments`, `Revisions`, `Related`;
  call bar `Back to #<channel>`; Home overview headings `Unread`, `Upcoming`, `Invitations`,
  `Announcements`, `Activity`, `My tasks`; all-empty text `All caught up`.
- Commits `--no-gpg-sign`, ending `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. A voice channel clicked on Operations goes to the voice card, never into the chat card — Task 1 test.
2. Opening a module from a layout that is not its home (e.g. event details from a Home notification) switches to its home layout and shows it there, with the selection kept — Task 1 test.
3. Live mode never builds a card for a module without a backend (Operations has no objectives card live) — Task 2 test.
4. Home overview with everything empty shows one "All caught up", not six empty headings — Task 4 test.
5. Document side card with no document selected shows a message, never an endless skeleton — Task 6 test.

---

### Task 1: Route by each module's home layout (decision 8)

**Files:** Modify `app/src/features/workspaces/actions.ts`, `app/src/features/calendar/CalendarPanels.tsx` (CalendarPanel reads `params.channelId`); Test `actions.test.ts`, `CalendarPanels.test.tsx` (or the existing calendar test file).

**Interfaces:**
- Produces: `moduleHome(module: ModuleId): ShellView` — `direct-messages`, `friends`, `steam-friends` → `home`; `voice-room`, `transmit-targets`, `operation`, `objectives` → `operations`; `calendar`, `event-details`, `availability` → `events`; `stream-player`, `stream-chat`, `stream-browser`, `viewers`, `broadcast` → `streaming`; everything else → `community`.
- `routeOpen(view, module, on)` keeps its signature; target = `moduleHome(module)` (was community/home only).
- `openChannel(channelId)`: by channel type and current view — on `operations`: `text` → retarget the `channel` card, `voice` → retarget the `voice-room` card (`{channelId}`); on `events`: `calendar` → retarget the `calendar` card (`{channelId}`); on `streaming`: `stream` → `stream-player` (`{channelId}`); on `community`: retarget the `channel` card as now; otherwise → `openIn('community', {module:'channel', params:{channelId}})`.
- `CalendarPanel` module: when `params.channelId` is set and no `channel` prop, fetch it with `useChannel` and scope to it.

- [ ] **Step 1: Failing tests** — `it('a voice channel on Operations goes to the voice card')` (fake dock with channel + voice-room panels on `operations`; `openChannel('v1')` → voice-room `updateParameters({channelId:'v1'})`, channel card untouched); `it('a forum on Operations goes to Community')`; `it('a calendar channel on Events scopes the calendar card')`; `it('event details opened from Home switches to Events and shows it there')` (`useShell.view='home'`; `openModule('event-details')` → `view 'events'`, pending event-details); `it('moduleHome maps every module')` (table of the above). Calendar: `it('the calendar module scopes to params.channelId')`.
- [ ] **Step 2: Run** `npx vitest run src/features/workspaces/actions.test.ts` (+calendar test) — Expected: FAIL.
- [ ] **Step 3: Implement.** Getting the channel type: `openChannel` already fetches the channel.
- [ ] **Step 4: Run** the files, then the suite — Expected: PASS.
- [ ] **Step 5: Commit** `feat(web): each layout opens what belongs to it`.

### Task 2: Presets omit modules with no live backend

**Files:** Modify `app/src/types/workspace.ts` (`PresetContext` gains `live: boolean`), `presets.ts`, `WorkspaceHost.tsx`, `app/src/features/operations/OperationPanels.tsx`, `app/src/features/overview/OverviewPanels.tsx` (FriendsPanel); Test `presets.test.ts`, `OperationPanels.test.tsx` (new).

**Interfaces:**
- Produces: `MOCK_ONLY: ReadonlySet<ModuleId>` (the Global Constraints list) and `isShown(module, live): boolean` in `presets.ts`; `presetContext(channels, last, live = false)`; `buildPreset` omits a card when `!isShown`. Operations right column becomes `transmit-targets` over `operation` over `objectives` (spec), so in mock mode all three show and live only transmit-targets.
- `OperationPanel`, `ObjectivesPanel`, `FriendsPanel` render `StateMessage title="Not available on this server yet"` when live (they are reachable only by explicit open).

- [ ] **Step 1: Failing tests** — `it('live mode leaves out cards without a backend')` (`buildPreset('operations', {…, live:true})` has no `objectives`/`operation`; mock has both); `it('objectives says it is not available on a live server')`.
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement**; WorkspaceHost passes `import.meta.env.VITE_API_MODE === 'http'`.
- [ ] **Step 4: Run** suite — Expected: PASS.
- [ ] **Step 5: Commit** `fix(web): no sample data in live layouts`.

### Task 3: Community menu and Servers entry

**Files:** Modify `app/src/features/communities/CommunityPanels.tsx` (NavigatorPanel header), `app/src/components/shell/AccountMenu.tsx`; Test `CommunityPanels.test.tsx` (or new `NavigatorHeader.test.tsx`), `TitleBar.test.tsx`.

**Interfaces:**
- Navigator header: community name (bold) with a Radix dropdown trigger `aria-label "Community menu"`: `Invite people` (opens existing `InviteDialog`, members with invite permission as today's CommunitiesPanel rule), `Community settings` (owners: `canManageStructure`) → `openModule('administration')`, `Server capabilities` → `openModule('capabilities')`. The filter input and StructureMenu stay below it.
- AccountMenu: `Servers` → `openModule('connections')`.

- [ ] **Step 1: Failing tests** — `it('owners reach community settings from the community menu')` (menuitem present for Owner, absent otherwise; selecting calls `openModule('administration')` — mock actions); `it('the account menu opens the servers list')`.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** suite — PASS.
- [ ] **Step 5: Commit** `feat(web): community menu and servers entry`.

### Task 4: Home overview card

**Files:** Create `app/src/features/overview/HomeOverview.tsx` + test; modify `modules.ts`/`registry.tsx`/`types/workspace.ts`/`types/capabilities.ts` (module `home-overview`, title "Overview"), `presets.ts` (Home = `direct-messages` | `home-overview`).

**Interfaces:**
- `HomeOverviewPanel()`: one scroll column of sections in order `Unread`, `Upcoming`, `Invitations`, `Announcements`, `Activity`, `My tasks`, each rendered only when it has items; when none has items, one `StateMessage` "All caught up". Data: unread from the hook `UnreadPanel` uses; upcoming from the hook `UpcomingEventsPanel` uses; invitations/announcements/activity from `useNotifications()` filtered by the same kinds `NotificationsPanel` uses for those modules; my tasks from the query `TaskListView channelId={null}` uses. Rows reuse the existing row components/handlers (clicking routes via Task 1).
- Sections whose query errors are omitted (not shown as an error block).

- [ ] **Step 1: Failing tests** — `it('shows only sections that have something')`; `it('says All caught up when everything is empty')`; `it('Home builds DMs beside the overview')` (presets test).
- [ ] **Step 2–4** as usual. **Step 5: Commit** `feat(web): Home overview`.

### Task 5: Events and Streaming defaults, Go live, Viewers

**Files:** Modify `app/src/features/calendar/CalendarPanels.tsx` (EventDetailsPanel), `app/src/features/streaming/StreamingPanels.tsx`; tests alongside.

**Interfaces:**
- `EventDetailsPanel` with no `selectedOccurrence`: shows the next upcoming occurrence (same source as Home's Upcoming), heading prefixed `Next up`; only if there is none, "No upcoming events".
- `StreamPlayerPanel` with nothing to watch (no stream id and the list empty or unavailable): renders the stream browser content instead of "Nobody is live".
- Player header buttons: `Go live` → `openModule('broadcast')`; `Viewers` (toggle, `aria-pressed`) → `openModule('viewers')` / back to `stream-chat`. Both hidden in live mode (MOCK_ONLY).

- [ ] **Step 1: Failing tests** — `it('event details shows the next event when none is picked')`; `it('the player shows the stream browser when nothing is on')`; `it('Go live and Viewers are not offered on a live server')`.
- [ ] **Step 2–4.** **Step 5: Commit** `feat(web): event and stream cards always have something to show`.

### Task 6: Document side card

**Files:** Modify `app/src/features/documents/DocumentPanels.tsx` (`DocumentChannelView`, outline/related empty states); test `DocumentPanels.test.tsx`.

**Interfaces:**
- In `DocumentChannelView` (not `treeOnly`), beside the page: a side area with a segmented group of four buttons `Outline`, `Comments`, `Revisions`, `Related` (`aria-pressed`), default `Comments` if the page currently shows comments inline (move them here), rendering the existing panel bodies for the selected document.
- `DocumentOutlinePanel`/`DocumentRelatedPanel` with no selected document: `StateMessage "No document selected"` (no endless skeleton).

- [ ] **Step 1: Failing tests** — `it('switches the side card between outline, comments, revisions and related')`; `it('outline without a document says so')`.
- [ ] **Step 2–4.** **Step 5: Commit** `feat(web): document side card`.

### Task 7: Call bar and leftovers from review

**Files:** Modify `app/src/features/voice/VoicePanels.tsx` (CallPanel), `narrow.ts`/`narrow.test.ts`, `styles/global.css`, `OverviewPanels.tsx`/`uiStore.ts` (overviewScope), `PresetTabs.tsx`.

**Interfaces:**
- CallPanel with an active call: a bar at the top `Back to #<last text channel>` → `openChannel(lastText[community])` (call keeps running; VoiceBar shows it). Hidden when there is no last channel.
- Remove: `withoutMaximized` + its test + stale comment, `.mu-editbar` CSS, `overviewScope`/`inScope`/`useScope` (always all), Radix `aria-controls` on preset triggers (strip the attribute).

- [ ] **Step 1: Failing test** — `it('the call card offers the way back to the channel')`; `it('preset tabs point at no missing panel')` (no `aria-controls`).
- [ ] **Step 2–4.** **Step 5: Commit** `feat(web): way back from a call; remove leftovers`.

### Task 8: Live walkthrough

- [ ] Dev stack live as alice: Operations (no objectives/operation cards), voice channel click → voice card; Events default event; Home overview sections; community menu → Community settings and Server capabilities; avatar → Servers; a document channel's side card. Screenshots to `/mnt/tank/claude-vms/artifacts/muster-tidy-shell/` (`4-…`). Stop own server/Vite. Defects: RED→GREEN before review.
