# Build your community (PR 3a) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let a community owner create, edit and delete channels, categories and game groups (and import a Discord template) from the web client, so a new community can be chatted in.

**Architecture:** New methods on `CommunityService` backed by the HTTP adapter in `services/http/communities.ts` (tagged ids, `communityId` passed explicitly); two `AdministrationService` methods go live through a new `services/http/administration.ts`. UI: a structure menu and dialogs in `features/communities/StructureDialogs.tsx`, wired into `NavigatorPanel`; the create-community dialog gains a starter channel.

**Tech Stack:** React 19, TanStack Query, Radix Dialog/DropdownMenu, vitest + Testing Library.

**Spec:** `docs/superpowers/specs/2026-12-11-webui-community-structure-design.md`

## Global Constraints

- Controls are shown only when `community.myRole === 'Owner'`.
- Channel types offered as creatable: `text`, `announcement`. Other community types listed disabled with "coming to the web client"; types whose server module is disabled (`isChannelAvailable`) hidden.
- Group id `<communityId>#community` means `groupId: null` on the wire; category id `<groupId>#uncategorized` means `categoryId: null`.
- `PUT …/channels/{id}` sends the whole channel (name, topic, categoryId, position, archived), read first with `GET …/channels/{id}`.
- New channels/categories: position = max position among siblings + 1 (0 when none).
- Starter channel: text channel named `general`, community-wide, no category; checkbox "Start with a #general channel", on by default.
- Every mutation invalidates `qk.groups(communityId)` and `qk.channels(communityId)` (channel edits also `qk.channel(id)`).
- Errors: field errors under fields (`toProblem(...).fields`), others as the server's `message` in a `role="alert"` paragraph.
- Gates: `npm run typecheck`, `npx vitest run`, `npm run build` in `app/`.

## Review Focus

1. Creating a channel in a category of another group → the server rejects with `categoryId` field error; the dialog's category list must only offer the chosen place's categories (test in Task 3).
2. Archiving via PUT must not reset topic/category/position (test in Task 1: body echoes the GET).
3. Deleting a game group that still has roles → `409`; the message is shown, the dialog stays open (test in Task 3).
4. Pseudo ids (`#community`, `#uncategorized`) must never reach a URL or body (test in Task 1).
5. A non-owner never sees the "+" or "…" controls (test in Task 3).

---

### Task 1: Structure methods in the communities adapter

**Files:**
- Modify: `app/src/services/types.ts` (CommunityService), `app/src/services/http/communities.ts`, `app/src/mocks/mockServices.ts`
- Test: `app/src/services/http/communities.test.ts`

**Interfaces — Produces (on `CommunityService`):**
```ts
export interface NewChannelInput { name: string; type: ChannelType; groupId: Id | null; categoryId: Id | null; topic?: string }
export interface ChannelPatch { name?: string; topic?: string; categoryId?: Id | null; archived?: boolean }
createChannel(communityId: Id, input: NewChannelInput): Promise<Channel>;
updateChannel(communityId: Id, channelId: Id, patch: ChannelPatch): Promise<Channel>;
deleteChannel(communityId: Id, channelId: Id): Promise<void>;
createCategory(communityId: Id, input: { name: string; groupId: Id | null }): Promise<Category>;
renameCategory(communityId: Id, categoryId: Id, name: string): Promise<void>;
deleteCategory(communityId: Id, categoryId: Id): Promise<void>;
createGroup(communityId: Id, input: { name: string; game: string | null }): Promise<GameGroup>;
updateGroup(communityId: Id, groupId: Id, input: { name: string; game: string | null }): Promise<void>;
deleteGroup(communityId: Id, groupId: Id): Promise<void>;
```
`groupId`/`categoryId` inputs may be tagged ids or the pseudo ids; the adapter maps pseudo → `null`, tagged → wire id (must share the community's origin, else `ApiError('invalid_id')`).

- [ ] **Step 1: Failing tests** in `communities.test.ts`, describe `structure`:
  - `creates a channel last in its category, with wire ids`: channels list has `cat1` positions 0 and 3 → `POST /communities/k1/channels` body `{ type:'text', name:'general', topic:'', groupId:null, categoryId:'cat1', position:4 }`; result id `tag(A,'new')`.
  - `maps the community pseudo-group and uncategorized to null`: `groupId: \`${k1}#community\``, `categoryId: \`${k1}#community#uncategorized\`` → body `groupId:null, categoryId:null`, position 0 with no channels.
  - `archives by sending the whole channel back`: `GET /communities/k1/channels/c1` returns `{…topic:'t', categoryId:'cat1', position:5}` → `PUT /communities/k1/channels/c1` body `{ name:'c1', topic:'t', categoryId:'cat1', position:5, archived:true }`.
  - `deletes channels, categories and groups by wire id` → `DELETE /communities/k1/channels/c1`, `…/categories/cat1`, `…/groups/g1`.
  - `creates a category last in its group` and `creates a group` (`POST …/groups` body `{ name, game, position }` with position max+1 of existing groups).
  - `renames a category keeping its position` (`PUT …/categories/cat1` `{ name, position }` — position taken from the categories list).
- [ ] **Step 2: Run** `cd app && npx vitest run src/services/http/communities.test.ts` — Expected: FAIL (`createChannel is not a function`).
- [ ] **Step 3: Implement** in `createCommunities` the nine methods; helpers `wireGroup(origin, id)` / `wireCategory(origin, id)`; add the types to `types.ts`; mock implementations in `mockServices.ts` operating on `db.groups`/`db.channels` (enough for mock mode to work).
- [ ] **Step 4: Run** same command — Expected: PASS. Then `npm run typecheck` — clean.
- [ ] **Step 5: Commit** `feat(web): community structure in the communities adapter`.

### Task 2: Administration: archive and Discord import go live

**Files:**
- Create: `app/src/services/http/administration.ts`, `app/src/services/http/administration.test.ts`
- Modify: `app/src/services/types.ts` (`importDiscordTemplate(communityId: Id, url: string)`, `archiveChannel(communityId: Id, channelId: Id, archived: boolean)`), `createHttpServices.ts`, `mockServices.ts`, `features/administration/AdministrationPanel.tsx`

**Interfaces — Consumes:** `updateChannel` (Task 1). **Produces:** `createAdministration(api: ServerApi, communities: Pick<CommunityService,'updateChannel'>)` returning `{ importDiscordTemplate, archiveChannel }`; `liveAdministration(mock, live)` = `{ ...notAvailable(mock), ...live }`.

- [ ] **Step 1: Failing tests**: `imports a template into the community's server` → `POST /communities/k1/import/discord` body `{ url }`, returns `{categories, channels, roles}`; `answers invalid_response for a malformed result`; `archives through updateChannel`.
- [ ] **Step 2: Run** `npx vitest run src/services/http/administration.test.ts` — FAIL (module missing).
- [ ] **Step 3: Implement**; update the Templates and Channels tabs to pass `communityId`.
- [ ] **Step 4: Run** test + typecheck — PASS.
- [ ] **Step 5: Commit** `feat(web): Discord import and channel archive go live`.

### Task 3: Structure menu and dialogs in the navigator

**Files:**
- Create: `app/src/features/communities/StructureDialogs.tsx`, `StructureDialogs.test.tsx`
- Modify: `app/src/features/communities/CommunityPanels.tsx` (NavigatorPanel), `CommunityDialogs.tsx` (export `Shell`, `Problem`)

**Interfaces — Consumes:** Task 1 methods, Task 2 `importDiscordTemplate`. **Produces:** `StructureMenu({ community })`, `ChannelSettingsDialog`, `CategorySettingsDialog`, `GroupSettingsDialog`, `NewChannelDialog`, `NewCategoryDialog`, `NewGroupDialog`, `ImportTemplateDialog`.

Behaviour: "+" (label "Add to community") opens a menu with the four items. Each channel row gets an `IconButton` "Channel settings for <name>"; category label and group row get "Category settings"/"Group settings" buttons — all only for owners. Channel type select: Text, Announcements enabled; the rest disabled, labelled "<Label> — coming to the web client"; hidden if `!isChannelAvailable`. Place select lists groups (Community + game groups); category select lists only the chosen place's real categories plus "No category". Delete uses `ConfirmDialog`. After success: invalidate queries, close; after creating a text/announcement channel, `openChannel(id)`.

- [ ] **Step 1: Failing tests** (mock `services()` as in `CommunityDialogs.test.tsx`):
  - `creates a text channel in the chosen category` → `createChannel(k1, { name:'ops', type:'text', groupId: g1, categoryId: cat2 })`.
  - `offers only the chosen place's categories`.
  - `lists types the web client cannot open as disabled`.
  - `shows the server's field error under the name` (`ApiError` with `fields: { name: '…' }`).
  - `keeps the group dialog open and shows the refusal when the group still has roles` (409 message).
  - `hides the controls from members` (render `NavigatorPanel` piece / `StructureMenu` with `myRole:'Member'` → no "Add to community").
- [ ] **Step 2: Run** `npx vitest run src/features/communities/StructureDialogs.test.tsx` — FAIL.
- [ ] **Step 3: Implement** and wire into `NavigatorPanel` (menu in the header row; settings buttons in rows). Archived channels in the navigator show dimmed with "(archived)".
- [ ] **Step 4: Run** test, full `npx vitest run`, typecheck — PASS.
- [ ] **Step 5: Commit** `feat(web): build channels, categories and groups from the navigator`.

### Task 4: Starter #general on create; docs; live walkthrough

**Files:**
- Modify: `app/src/features/communities/CommunityDialogs.tsx`, `CommunityDialogs.test.tsx`, `createHttpServices.ts` doc comment
- [ ] **Step 1: Failing tests**: `creates #general after the community when the box is ticked` (`createChannel(newId, { name:'general', type:'text', groupId:null, categoryId:null })`, box checked by default); `skips it when unticked`; `still opens the community and says so if #general could not be made` (alert "The community was created, but #general could not be: <message>").
- [ ] **Step 2: Run** `npx vitest run src/features/communities/CommunityDialogs.test.tsx` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** full gates: `npm run typecheck && npx vitest run && npm run build` — PASS.
- [ ] **Step 5: Live walkthrough** on the dev stack (alice + bob, two windows): create community with #general; add category, game group, announcements channel; chat in #general with bob (invite); rename, archive, restore, delete a channel; delete a group; import a Discord template. Screenshot to `/mnt/tank/claude-vms/artifacts/muster-webui-structure/`.
- [ ] **Step 6: Commit** `feat(web): new communities start with #general`.
