# Tidy shell, PR 1: fixed presets, community rail, quiet top bar — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the free-form workspaces with four fixed, locked presets plus Home, a community
rail on the left, preset tabs in the top bar, and an admin-dashboard menu item, removing the edit
mode, module library, community dropdown/chips and the debug strip.

**Architecture:** Dockview stays as the engine, but it is never user-arranged: `WorkspaceHost`
builds the active view from a preset *function* of the active community's channels every time the
view or community changes, with drag-and-drop off and group tab headers hidden. A small persisted
`useShell` store (view + last preset) replaces `useWorkspaces`; saved layouts are no longer read.

**Tech Stack:** React 19, TypeScript, zustand, dockview 8.11, Radix (popover, dropdown-menu),
TanStack Query, vitest + Testing Library.

**Spec:** `docs/superpowers/specs/2026-12-12-tidy-shell-design.md` (approved). This plan covers
decisions 1, 2, 4, 7 and the chrome removal / rail / saved-layout calls. Later plans: PR 2 cards
style + channel rows + right-click menu; PR 3 message blend; PR 1b content routing (decision 8),
empty-state defaults for Events/Streaming, Home overview sections, call bar, document side card.

## Global Constraints

- Web client only (`app/`). Gates: `npm run -s typecheck`, `npx vitest run`, `npm run build`, `npm audit`.
- Preset tab labels exactly: `Community`, `Operations`, `Events`, `Streaming`; default `Community`.
- Home is a mode, not a fifth tab: while on Home the preset tabs are hidden.
- Menu item copy exactly: `Server admin dashboard`; shown only when `account.isInstanceAdmin` and
  `hasFeature(caps, 'admin.web')` (same rule as `features/servers/AccountSettings.tsx:54`).
- No user arranging: no drag, split, float, close, add-module, maximise, or tab strips.
- Saved custom layouts are dropped (old `muster.workspaces.v1` key is not read).
- The "Live: servers…" strip is gone in live mode; mock mode shows a small `Mock` badge in the top bar.
- When in doubt about navigation, do what Guilded did.
- Commits `--no-gpg-sign`, ending `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. Switching community on the rail while on Operations rebuilds Operations for the new community
   (its chat/voice are that community's, never the previous one's) — Task 1 test `operations uses the community's channels`, Task 2 test.
2. A community with no text or no voice channel: the preset still builds, with that card omitted
   rather than an empty "No channel selected" card — Task 1 test `omits cards with nothing to show`.
3. Reloading the page restores the view and last preset, but a stored view for a preset id that no
   longer exists falls back to `community` — Task 1 test `unknown stored preset falls back`.
4. Keyboard users: preset tabs are a real tablist (arrow keys move, Enter/Space activates), rail
   buttons have names and `aria-pressed` — Task 3 and Task 4 tests.
5. `openChannel`/`openModule` callers keep working with headers hidden: opening a channel retargets
   the channel card instead of adding an invisible tab — Task 2 test.

---

### Task 1: Shell store and preset functions

**Files:**
- Create: `app/src/stores/shellStore.ts`
- Rewrite: `app/src/features/workspaces/presets.ts`
- Modify: `app/src/types/workspace.ts` (remove `WorkspaceDocument`, `WORKSPACE_FORMAT*`; add types below)
- Delete: `app/src/stores/workspaceStore.ts`, `app/src/features/workspaces/serialization.ts`, `persistence.ts`, `persistence.test.ts`
- Test: `app/src/features/workspaces/presets.test.ts` (new), `app/src/stores/shellStore.test.ts` (new); trim `workspace.test.ts` to the module-registry tests.

**Interfaces:**
- Produces (types, in `types/workspace.ts`):
  `export type PresetId = 'community' | 'operations' | 'events' | 'streaming';`
  `export type ShellView = PresetId | 'home';`
  `export interface PresetContext { textChannelId: Id | null; voiceChannelId: Id | null }`
- Produces (`presets.ts`): `PRESET_TABS: { id: PresetId; name: string; icon: LucideIcon }[]` (order
  Community, Operations, Events, Streaming); `buildPreset(view: ShellView, ctx: PresetContext): WorkspacePreset`;
  `presetContext(channels: Channel[], lastTextChannelId?: Id | null): PresetContext`.
- Produces (`shellStore.ts`): `useShell` zustand store persisted as `muster.shell.v1` with
  `{ view: ShellView; lastPreset: PresetId; lastText: Record<Id, Id>; showPreset(id: PresetId): void; goHome(): void; leaveHome(): void; rememberText(communityId: Id, channelId: Id): void }`.
  `leaveHome` sets `view = lastPreset`. Persist only `view`, `lastPreset`, `lastText`; on rehydrate an
  unknown `view`/`lastPreset` becomes `community`.

Preset contents (one panel per group, no tabs; omit a card whose id is null):
- `community`: [navigator 0.62] [channel{textChannelId} 1.9] [members 0.7]
- `operations`: [navigator 0.62] [voice-room{channelId: voiceChannelId} over channel{textChannelId}, 1.5] [transmit-targets over objectives, 0.9] (as in the mockup Ian approved; where the `operation` card (phase, squads) goes is PR 1b)
- `events`: [navigator 0.62] [calendar 1.6] [event-details over availability, 1]
- `streaming`: [stream-player 2] [stream-chat 0.8]
- `home`: [direct-messages 1.6] [unread over upcoming-events, 1]
`presetContext`: text = `lastTextChannelId` if it is a text channel in `channels`, else the first
`type === 'text'` by position; voice = first `type === 'voice'` by position; else null.

- [ ] **Step 1: Write the failing tests** — `presets.test.ts`:
  `it('builds the four tabs in order')` → `PRESET_TABS.map(t=>t.name)` equals `['Community','Operations','Events','Streaming']`;
  `it("operations uses the community's channels")` → `buildPreset('operations', {textChannelId:'t1', voiceChannelId:'v1'})` has a `voice-room` panel with `params.channelId 'v1'` and a `channel` panel with `'t1'`;
  `it('omits cards with nothing to show')` → `buildPreset('community', {textChannelId:null, voiceChannelId:null})` has no `channel` panel and no empty column;
  `it('every preset references registered modules')` for all five views;
  `it('presetContext prefers the last text channel, else the first by position')`.
  `shellStore.test.ts`: `it('remembers the last preset across Home')` (showPreset('events'); goHome(); leaveHome() → view 'events');
  `it('unknown stored preset falls back')` (rehydrate `{view:'ops', lastPreset:'docs'}` → `community`).
- [ ] **Step 2: Run** `cd app && npx vitest run src/features/workspaces/presets.test.ts src/stores/shellStore.test.ts` — Expected: FAIL (modules missing).
- [ ] **Step 3: Implement** types, `presets.ts`, `shellStore.ts` (persist via `bridgeStorage` as the old store did; use zustand `persist` `merge` to sanitise). Delete the old store/serialization/persistence files and their tests. Typecheck will fail in consumers; that is Task 2.
- [ ] **Step 4: Run** the two test files — Expected: PASS.
- [ ] **Step 5: Commit** `feat(web): fixed shell presets and shell store` (typecheck may still fail; Task 2 finishes it before any push).

### Task 2: Locked WorkspaceHost and rewired actions

**Files:**
- Modify: `app/src/features/workspaces/WorkspaceHost.tsx`, `actions.ts`, `app/src/app/useShortcuts.ts`, `app/src/components/shell/CommandPalette.tsx`, `app/src/features/communities/CommunityPanels.tsx`, `app/src/stores/settingsStore.ts`, `app/src/stores/uiStore.ts`
- Delete: `app/src/features/workspaces/WorkspaceMenu.tsx`, `ModuleLibrary.tsx`
- Test: `app/src/features/workspaces/actions.test.ts` (extend), `app/src/app/useShortcuts.test.ts` (new, if absent)

**Interfaces:**
- Consumes: `buildPreset`, `presetContext`, `useShell` (Task 1).
- Produces: `openChannel(channelId)` also calls `useShell.getState().rememberText(communityId, channelId)` for text channels; with hidden headers it **retargets** the existing `channel` panel (never adds a second channel panel; `newTab` option removed).

WorkspaceHost: drop `HeaderActions`, persister and edit/lock logic. `DockviewReact` gets
`disableDnd`, no `rightHeaderActionsComponent`. Build key = `${view}:${activeCommunityId}`; when it
changes, `applyPreset(api, buildPreset(view, presetContext(channels, lastText[community])))` using
`useChannels(activeCommunityId)` data; after building, hide every group's tab header (dockview 8.11
group header `hidden = true`) and set `locked = 'no-drop-target'`. Narrow picker stays.
Shortcuts: remove `customize` (settings type, defaults, any preferences UI row) and the
Alt+Shift+Arrow move; Alt+1..4 → `showPreset(PRESET_TABS[n-1].id)`. Palette: "Layouts" group lists
`PRESET_TABS` + Home; remove "Customize layout" and module-opening items that only made sense with
free panels (keep channel search). Navigator: delete the community `Chip` row (line ~75);
`CommunitiesPanel.select` just sets `activeCommunityId`. uiStore: drop `libraryOpen`, `overviewScope`.
`moveActivePanel` and its tests are deleted.

- [ ] **Step 1: Failing tests** — `actions.test.ts`: `it('opening a channel retargets the channel card instead of adding a tab')` (fake api with one `channel` panel; after `openChannel('c2')` panels count unchanged and params `channelId 'c2'`); `it('remembers the last text channel per community')`. `useShortcuts.test.ts`: `it('Alt+2 shows Operations')`.
- [ ] **Step 2: Run** them — Expected: FAIL.
- [ ] **Step 3: Implement** as above; fix every typecheck error from Task 1's removals.
- [ ] **Step 4: Run** `npm run -s typecheck && npx vitest run` — Expected: clean, all pass.
- [ ] **Step 5: Commit** `feat(web): locked dock built from presets; no customizing`.

### Task 3: Quiet top bar — preset tabs, avatar menu, chrome removal

**Files:**
- Modify: `app/src/components/shell/TitleBar.tsx`, `app/src/app/App.tsx`, `app/src/styles/*` (only classes needed)
- Create: `app/src/components/shell/PresetTabs.tsx`, `app/src/components/shell/AccountMenu.tsx`
- Test: `app/src/components/shell/TitleBar.test.tsx`

**Interfaces:**
- Consumes: `PRESET_TABS`, `useShell` (Task 1); `useMe(serverId)`, `useCapabilities(serverId)`, `hasFeature` (existing).
- Produces: `PresetTabs()` (renders nothing when `view === 'home'`); `AccountMenu()` (avatar trigger, Radix dropdown: `Preferences`, `Account settings`, and `Server admin dashboard` opening `${serverOrigin}/admin` in a new tab — the one place a new tab is right: it is a separate site).

TitleBar order: menu button, wordmark, `PresetTabs`, flex, search, flex, notifications, `AccountMenu`,
window controls. Removed: `CommunitySwitcher` (moves to the rail, Task 4), `WorkspaceMenu`,
Customize button, `EditBar`, `OverviewScopeBar`. App: delete the strip `<p className="mu-tag">…`; in
mock mode TitleBar shows `<span className="mu-tag">Mock</span>` after the wordmark.

- [ ] **Step 1: Failing tests** — `it('shows the four preset tabs as a tablist, Community selected')` (`getByRole('tablist')`, `getByRole('tab',{name:'Community',selected:true})`); `it('arrow keys move between tabs and Enter switches preset')`; `it('hides the tabs on Home')`; `it('offers the server admin dashboard to instance administrators only')` (two renders: admin with `admin.web` → menuitem `Server admin dashboard` present; non-admin → absent); `it('has no Customize button')`. Replace the old switcher test (it moves to Task 4).
- [ ] **Step 2: Run** `npx vitest run src/components/shell/TitleBar.test.tsx` — Expected: FAIL.
- [ ] **Step 3: Implement** (Radix Tabs or a hand-rolled roving-tabindex tablist; Radix dropdown-menu if installed, else popover with `role="menu"`).
- [ ] **Step 4: Run** the file, then the whole suite — Expected: PASS.
- [ ] **Step 5: Commit** `feat(web): preset tabs and account menu in a quieter top bar`.

### Task 4: Community rail

**Files:**
- Create: `app/src/components/shell/CommunityRail.tsx`, `CommunityRail.test.tsx`
- Modify: `app/src/app/App.tsx` (layout: rail left of `WorkspaceHost` in a row), CSS for `.mu-rail`

**Interfaces:**
- Consumes: `useShell` (`goHome`, `leaveHome`, `view`), `useUi` `activeCommunityId`, `useCommunities`, `CreateCommunityDialog`, `JoinCommunityDialog`, `openModule('discover')`.
- Produces: `CommunityRail()`.

Rail (wide): `Home` button (aria-pressed when `view==='home'`), separator, one 40px rounded button
per community (`aria-label` = community name, `Avatar` initials, `aria-pressed` when active and not
on Home; click → set `activeCommunityId`, `leaveHome()`), then `+` (`aria-label "Add a community"`)
popover with `Create community`, `Join with invite`, `Discover servers`. Unread dot is PR 2.
Narrow (`useNarrow()`): the rail renders as one `Communities` button in the top-left opening the same
list in a popover.

- [ ] **Step 1: Failing tests** — `it('lists every community and switches to it, leaving Home')`; `it('Home shows the Home view')`; `it('the add button offers create, join and discover')`; `it('collapses into one Communities button on narrow screens')` (stub `matchMedia`).
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the full gate `npm run -s typecheck && npx vitest run && npm run build` — Expected: clean.
- [ ] **Step 5: Commit** `feat(web): community rail with Home`.

### Task 5: Live walkthrough

- [ ] Start the dev stack (server + Vite, live mode, per CLAUDE.md), sign in as alice; check: rail
  lists both communities; each tab builds with that community's channels; switching community on
  Operations swaps chat/voice; Home and back restores the last tab; no tab strips/expand buttons;
  admin menu item opens `/admin`; bob (non-admin) has no such item.
- [ ] Screenshots to `/mnt/tank/claude-vms/artifacts/muster-tidy-shell/` (`1-community.png`,
  `2-operations.png`, `3-home.png`). Stop own server/Vite tasks.
- [ ] Any defect found: RED→GREEN test + fix + commit before review.
