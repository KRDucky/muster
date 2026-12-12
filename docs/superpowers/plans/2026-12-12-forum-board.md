# Forum board (Guilded style) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a forums board from Muster's groups, categories and forum channels, as Guilded did:
- areas, then sections, then sub-forums with counts and the latest thread;
- admins can arrange sections and sub-forums from the board.

**Architecture:**
- One new server endpoint returns a per-forum-channel summary. It is filtered by the same view check as the channel list.
- The client builds the board from `getGroups` (the community-wide pseudo-group first, then groups; each has categories, plus a pseudo `#uncategorized` category with ordered `channelIds`), `getChannels` and the summaries.
- Arranging reuses the structure dialogs and adds move up/down, implemented by renumbering sibling positions.

**Tech Stack:**
- Server: Rust, Axum, sqlx, Postgres; tests in `server/tests/http.rs`, `#[ignore]`d, needing `DATABASE_URL`.
- Client: React 19, TanStack Query, vitest.

**Spec:** `docs/superpowers/specs/2026-12-12-forum-categories-design.md`

## Global Constraints

- **Guilded mapping:** area = group (or "Community" when the forum is community-wide), section = category ("Other forums" when uncategorised), sub-forum = `forum` channel, whose topic is its description.
- **Never leak:** the board never shows a forum channel, its counts or its latest thread title to a member who cannot view the channel.
- **Leave out empty levels:** an area or section with no visible forum channel is not shown.
- **Unchanged:** existing forum channels and threads behave exactly as before.
- **Ids and errors:** ids are server-tagged `<origin>|<id>`; a foreign id is refused `invalid_id` before any request; server refusals are shown with `problemOf`.
- **Commits:** `--no-gpg-sign`, ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- **Test database:** server tests never run against the dev database that holds alice and bob. Use a separate database, `muster_test`.

## Review Focus

1. **A forum hidden by a category override** (not only a channel override) is missing from the summary and the board. Server test: deny `channels.view` on a category.
2. **An archived forum channel** still shows on the board, marked "Archived". Server: included with `archived: true`. Client: test in Task 4.
3. **Move up / Move down at the edges:** the first item has no Move up and the last has no Move down. A move renumbers every sibling to its index, so positions that tie (all 0) still reorder. Tests in Task 5.
4. **A forum whose summary is missing** (created after the summary was fetched) shows with zero counts and "No threads yet", and is never dropped. Test in Task 4.
5. **A latest thread by a deleted account** (`authorId` null) shows "Deleted account". Test in Task 4.

---

### Task 1: Server: forum summaries endpoint

**Files:**
- Modify: `server/src/messages/forum.rs` (router plus a new handler)
- Modify: `docs/backend/API.md` ("Forums" section and the route table near line 2214)
- Test: `server/tests/http.rs` (new test `forum_board_summaries`, placed after `forum_threads`)

**Interfaces:**
- Produces: `GET /api/v1/communities/{id}/forums` → `200` with
  `[{ channelId, archived, threadCount, postCount, lastActivityAt|null, latestThread: { id, title, authorId|null, lastActivityAt } | null }]`,
  as a plain JSON array in channel `position, id` order.

- [ ] **Step 1: Write the failing test** `forum_board_summaries`, set up as in `forum_threads`: an owner, a member who joined by invite, and an outsider.
  - Create forums `help` and `empty` (community-wide), forum `secret` in a category, and text channel `general`.
  - Deny `channels.view` to the default role through the category's overrides (`PUT {base}/categories/{cat}/overrides`, `{ roleId: everyone, deny: ["channels.view"] }`).
  - In `help`, the member starts thread A and then thread B. The owner replies twice in A, after B was started.
  - Assertions:
    - The member's `GET /api/v1/communities/{unit}/forums` lists exactly `[help, empty]`, without `secret` or `general`.
    - `help`: `threadCount == 2`, `postCount == 4`, `latestThread.id == A`, `latestThread.title` is A's title, `lastActivityAt == latestThread.lastActivityAt`.
    - `empty`: `threadCount == 0`, `postCount == 0`, `lastActivityAt == null`, `latestThread == null`.
    - The owner sees `secret` too.
    - The outsider gets `404`.
    - After archiving `empty` (`PUT` the channel with `archived: true`, other fields unchanged), it is still listed with `archived == true`.

- [ ] **Step 2: Run it and watch it fail**

  Run: `cd server && DATABASE_URL=postgresql://<dev user>:<pw>@127.0.0.1:<dev port>/muster_test cargo test --test http forum_board_summaries -- --ignored`
  - Create `muster_test` once with `psql` against the dev Postgres. Read the connection details from the server's dev env; never use or alter the database holding alice and bob.

  Expected: FAIL, because the route returns `404` or `405`.

- [ ] **Step 3: Implement handler `summaries(State, Authenticated, Path<Uuid>) -> ApiResult<Json<Vec<ForumSummary>>>` in `forum.rs`, routed at `/api/v1/communities/{id}/forums`.**
  - Access: `permissions::check(&mut conn, id, user.user_id, Need::View)`, then filter exactly as `communities/channels.rs::list` does (`me.is_owner || me.in_channel(group_id, category_id, id).contains(&Permission::ChannelsView)`).
  - One grouped query over `channels ch LEFT JOIN forum_threads t`, with post counts from `messages` via `thread_id`, and `DISTINCT ON` (or a lateral join) for the latest thread by `last_activity_at DESC, id DESC`.
  - `ForumSummary` is a `#[serde(rename_all = "camelCase")]` struct; times use `time::serde::rfc3339` (`::option` for the nullable ones).

- [ ] **Step 4: Run the test again.** Expected: PASS. Also run `cargo test --test http forum_threads -- --ignored`; expected: PASS.

- [ ] **Step 5: Document the endpoint.** In API.md "Forums":
  - the route, the entry shape, who may call it, and that hidden channels are left out;
  - a row in the route table: `GET …/forums` | member | forum board.

- [ ] **Step 6: Commit** `feat(server): forum board summaries`.

### Task 2: Client service: forum summaries

**Files:**
- Modify: `app/src/types/models.ts`, `app/src/services/types.ts`, `app/src/services/http/forums.ts` (or `collaboration.ts`, wherever `listThreads` is wired), `app/src/mocks/mockServices.ts`, `app/src/hooks/queries.ts`, `app/src/app/realtime.ts`
- Test: `app/src/services/http/forums.test.ts`, `app/src/app/realtime.test.ts`

**Interfaces:**
- Produces:
  - `interface ForumSummary { channelId: Id; archived: boolean; threadCount: number; postCount: number; lastActivityAt: string | null; latestThread: { id: Id; title: string; authorId: Id | null; lastActivityAt: string } | null }`
  - `CollaborationService.getForumSummaries(communityId: Id): Promise<ForumSummary[]>`
  - `qk.forumSummaries(c) = ['forumSummaries', c]`
  - `useForumSummaries(communityId: Id | null | undefined)`: enabled only with an id; refetches every 60 s.

- [ ] **Step 1: Write failing tests** in `forums.test.ts`:
  - `"reads a community's forum summaries, tagging every id"`: the fake route `/communities/k1/forums` returns one entry with a latest thread, and the ids come back tagged with `A`.
  - `"refuses a foreign community id before asking"`: rejects with `invalid_id`, and no call is made.
  - `"says the answer was unexpected when it is not a list"`.

  In `realtime.test.ts`:
  - `"a forum thread event or a thread post refreshes the forum board"`: `forum.thread.created` and `message.created` with a `threadId` both invalidate `['forumSummaries']`.

- [ ] **Step 2: Run them.** Command: `cd app && npx vitest run src/services/http/forums.test.ts src/app/realtime.test.ts`. Expected: FAIL.

- [ ] **Step 3: Implement.**
  - Write a strict wire parser `toSummary`, as the other adapters do.
  - Mock: summaries for the mock forum channels.
  - Realtime: invalidate `{ queryKey: ['forumSummaries'] }` in both cases, and on `forum.thread.deleted`.

- [ ] **Step 4: Run them again, then the full gate.** Command: `cd app && npm run -s typecheck && npx vitest run`. Expected: everything passes.

- [ ] **Step 5: Commit** `feat(web): forum summaries service`.

### Task 3: Client service: ordering channels and categories

**Files:**
- Modify: `app/src/services/types.ts` (`ChannelPatch` gains `position?: number`; new `moveCategory`), `app/src/services/http/communities.ts`, `app/src/mocks/mockServices.ts`
- Test: `app/src/services/http/communities.test.ts`

**Interfaces:**
- Produces:
  - `updateChannel(c, ch, { position })`: sends the given position, with the other fields from the server as today.
  - `CommunityService.moveCategory(communityId: Id, categoryId: Id, position: number): Promise<void>`: a `PUT` with the current name and the new position.
  - Exported helper `reorderPositions(ids: Id[], from: number, to: number): { id: Id; position: number }[]`, in `app/src/lib/reorder.ts`. It returns every id with its new index; the caller sends only the entries whose index changed.

- [ ] **Step 1: Write failing tests.**
  - `"updateChannel sends a new position"`.
  - `"moveCategory keeps the name and sends the position"`.
  - In `app/src/lib/reorder.test.ts`:
    - `reorderPositions(['a','b','c'], 2, 0)` gives `c:0, a:1, b:2`;
    - moving index 0 to 0 gives the same order.

- [ ] **Step 2: Run them.** Expected: FAIL.

- [ ] **Step 3: Implement.**

- [ ] **Step 4: Run the full gate.** Expected: everything passes.

- [ ] **Step 5: Commit** `feat(web): move channels and categories`.

### Task 4: Forum board view

**Files:**
- Create: `app/src/features/forums/ForumBoard.tsx`, `app/src/features/forums/ForumBoard.test.tsx`
- Modify: `app/src/types/workspace.ts` (ModuleId `'forum-board'`), `app/src/features/workspaces/modules.ts` (title "Forums", category with the channel modules, `multiInstance: false`), `app/src/features/workspaces/registry.tsx`, `app/src/types/capabilities.ts` (`'forum-board': 'forums'`), `app/src/features/communities/CommunityPanels.tsx` (a "Forums" row under the community header when a visible forum channel exists, opening `openModule('forum-board', { communityScope: community.id })`), `app/src/features/channels/ChannelViews.tsx` (`ForumView` header gets an "All forums" button opening the board for `channel.communityId`)

**Interfaces:**
- Consumes: `useGroups`, `useChannels`, `useForumSummaries` (Task 2), `useUsers`, `openChannel`, `openModule`.
- Produces:
  - `ForumBoard({ communityId }: { communityId: Id })`;
  - `ForumBoardPanel` (module), which uses `params.communityScope` or the active community;
  - an exported pure function `buildBoard(groups: GameGroup[], channels: Channel[], summaries: ForumSummary[]): BoardArea[]`, where
    - `BoardArea = { id: Id; name: string; sections: BoardSection[] }`,
    - `BoardSection = { id: Id; name: string; forums: { channel: Channel; summary: ForumSummary }[] }`.
  - `buildBoard` keeps group, category and `channelIds` order. The pseudo `#uncategorized` section is named "Other forums" and comes last in its area. Only `forum` channels present in `channels` are kept. A missing summary becomes zeros with `latestThread: null`. Empty sections and areas are dropped.

- [ ] **Step 1: Write failing tests** in `ForumBoard.test.tsx`:
  - `buildBoard`:
    - keeps area and section order;
    - "Other forums" comes last;
    - non-forum channels are dropped;
    - empty sections and areas are dropped;
    - a missing summary gives zeros.
  - Render:
    - headings for area and section (`role="heading"`, names "Community" and "Squads", section "Strategy");
    - a row (`role="link"` or button named after the forum) showing its topic, "2 threads · 4 posts" and the latest thread's title with its author's name;
    - with `authorId: null`, it shows "Deleted account";
    - an archived forum shows "Archived";
    - an empty forum shows "No threads yet";
    - clicking a row calls `openChannel(channelId)`;
    - with no forum channels at all, it shows "No forums yet".
  - `ForumView`: an "All forums" button opens `forum-board` with `{ communityScope }`.

- [ ] **Step 2: Run them.** Expected: FAIL.

- [ ] **Step 3: Implement the view, module registration, navigator row and button.**
  - Counts use singular and plural ("1 thread", "2 threads").
  - The relative time is formatted the way `ForumView` formats it.

- [ ] **Step 4: Run the full gate.** Expected: everything passes.

- [ ] **Step 5: Commit** `feat(web): forums board`.

### Task 5: Manage forums from the board

**Files:**
- Modify: `app/src/features/forums/ForumBoard.tsx`, `app/src/features/communities/StructureDialogs.tsx`
  - `NewChannelDialog` accepts optional `initial: { type?: ChannelType; groupId?: Id; categoryId?: Id }`.
  - `NewCategoryDialog` accepts optional `initialGroupId`.
- Test: `app/src/features/forums/ForumBoard.test.tsx`

**Interfaces:**
- Consumes: `useMyPermissions`, `can` (`lib/permissions.ts`), `reorderPositions`, `updateChannel`, `moveCategory` (Task 3), and the existing `NewChannelDialog`, `NewCategoryDialog`, `ChannelSettingsDialog` and `CategorySettingsDialog`.
- Produces: a "Manage forums" toggle, shown only with `can(perms, 'channels.manage')`.

- [ ] **Step 1: Write failing tests.**
  - Without `channels.manage` there is no "Manage forums" button.
  - In manage mode, each area has "New section" (it opens `NewCategoryDialog` with the area's group preselected), and each section has "New sub-forum" (it opens `NewChannelDialog` with type `forum`, the group and the category preselected).
  - Each section and each sub-forum has "Move up" and "Move down", named with the item (e.g. "Move Strategy up"). The first has no Move up and the last has no Move down.
  - Moving the second sub-forum up calls `updateChannel` with positions from `reorderPositions` over all the section's `channelIds`, including non-forum channels, so their relative order is kept. Only the changed entries are sent. Afterwards `['groups']`, `['channels']` and `['forumSummaries']` are invalidated.
  - Moving a section calls `moveCategory` for the changed entries among the area's real categories.
  - "Edit" opens `ChannelSettingsDialog` or `CategorySettingsDialog`.
  - A refusal from the server is shown (`problemOf`) as an alert.
  - The "Other forums" section has no Move or Edit.

- [ ] **Step 2: Run them.** Expected: FAIL.

- [ ] **Step 3: Implement.** Moves run one after another; a failure stops the rest, and the board refetches.

- [ ] **Step 4: Run the full gate.** Expected: everything passes.

- [ ] **Step 5: Commit** `feat(web): arrange forums from the board`.

### Task 6: Live walkthrough

- [ ] **Step 1:** Start the dev server (on port 8781, built from this branch) and Vite in live mode, as background tasks.
- [ ] **Step 2: Alice (owner), in the browser:**
  - Open Forums from the navigator.
  - Manage forums: create section "Strategy" in a group, then sub-forums "Fleet ops" (topic "Planning ops") and "Trade routes".
  - Move "Trade routes" up.
  - Create a section "Officers" and deny `channels.view` to everyone on it with bob's API helper (`bob.py` as alice, or curl), then add a sub-forum to it.
- [ ] **Step 3: Bob, through the API:**
  - Start a thread in "Fleet ops" and reply. The board updates its counts and latest thread live.
  - Bob's `GET …/forums` does not list the Officers sub-forum. In the browser as bob (or with the API), the Officers section does not appear.
- [ ] **Step 4:** Click through to a sub-forum, use "All forums" to come back, and check that the old forum channel "help" still works.
- [ ] **Step 5:** Save screenshots to `/mnt/tank/claude-vms/artifacts/muster-forum-board/`. Stop the server and Vite by their task ids. Record any finding fixed RED→GREEN in the ledger.
