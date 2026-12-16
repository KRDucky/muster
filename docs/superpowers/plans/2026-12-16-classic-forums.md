# Classic Forums Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Turn forum channels into a classic web forum: one board for the community and one per gaming group, topic cards with pages, numbered posts with an author strip, quotes, permalinks and unread markers.

**Architecture:** Forums stay `forum` channels and keep channel permissions. The server gains fixed post numbers, page-number paging, per-topic read markers, author stats and a post locator; forum channels leave the chat unread badges. The app replaces `ForumView`/`ThreadView` with a board scoped to one area, topic cards and a topic page, and renders three forum tags on top of Markdown.

**Tech Stack:** Rust (axum, sqlx, Postgres), React + TypeScript (TanStack Query, dockview), vitest.

**Spec:** `docs/superpowers/specs/2026-12-16-classic-forums-design.md`. Mockups: `/mnt/tank/claude-vms/artifacts/muster-forums-classic/` (forum-index-v2.html, topic-list.html, topic-page.html).

## Global Constraints

- Branch `feat/classic-forums` (the spec commits are already on it).
- Commits `git -c commit.gpgsign=false commit`, ending `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Server DB tests only against `muster_voice_test` (set `DATABASE_URL` without printing it; see `/mnt/tank/claude-vms/artifacts/muster-voice-quality-limit/testdb.sh`). Run `cargo test -- --include-ignored --test-threads=1`.
- New http tests use fresh addresses starting at `[127, 0, 9, 89]` and counting up.
- Apply the Postgres best-practices skill to every migration and new query (indexes for each new access path, no per-row subquery that scans a whole thread when an index answers it).
- Page sizes: **25 topics**, **20 posts**.
- New posts are Markdown only; the app never sends `markup: "bbcode"`. Old `bbcode` posts still render.
- Forum tags, exact syntax: `[quote="NAME, post:N"]…[/quote]`, `[spoiler]…[/spoiler]`, `[details="SUMMARY"]…[/details]`. Rendered in forum posts only.
- Copy: sidebar entry "Forum"; board footer "N topics · N posts · Newest member: NAME"; deleted post "Post #N removed"; locked note "Moderators locked this topic. Replies are closed."; quote header "NAME wrote:".
- UI follows the picked mockups and the app's own tokens (`--mu-*`); no new colours.
- `docs/backend/API.md` is updated in the task that changes each route.

## Review Focus

1. Two replies to one topic at the same moment must get different numbers, and a reply rolled back (locked topic, idempotent retry) must not reuse or skip into another post's number. Pinned in Task 1 (`concurrent_replies_get_distinct_numbers`).
2. A member who can't see a forum channel (category override) must get `404` from the post locator, the paged lists and mark-read, and must not see that forum counted in board totals or unread. Pinned in Tasks 2 and 3.
3. A permalink or notification to a post on page 3 must open page 3 scrolled to that post, and a link to a since-deleted post opens the topic list with "That post was removed" (no crash). Pinned in Task 8.
4. Quote text containing `[/quote]`, `<script>` or nested quotes must not break out of the quote block or the sanitiser. Pinned in Task 5.
5. Leaving and rejoining a community must forget topic read markers, as channel reads are forgotten (migration 0020 trigger). Pinned in Task 3.

---

### Task 1: Fixed post numbers

**Files:**
- Create: `server/migrations/0064_forum_post_numbers.sql`
- Modify: `server/src/messages/mod.rs` (`insert`, `message_columns!`, `Message`)
- Test: `server/tests/http.rs`

**Interfaces:**
- Produces: column `messages.post_number integer` (null outside forum threads); `forum_threads.last_post_number integer NOT NULL DEFAULT 0`; unique index `messages_thread_number_idx ON messages (thread_id, post_number) WHERE thread_id IS NOT NULL`; `Message.post_number: Option<i32>` serialised as `postNumber` (omitted when null).

- [ ] **Step 1: Write the failing test `forum_post_numbers`** (address `[127, 0, 9, 89]`): owner starts a thread, member replies twice. Assert posts list `postNumber` = 1, 2, 3. Delete post #2 (existing message delete route), reply again: new post is `4`; list reads 1, 3, 4.
- [ ] **Step 2: Write `concurrent_replies_get_distinct_numbers`** (`[127, 0, 9, 90]`): 8 replies fired together with `futures::future::join_all`; assert the numbers are exactly 2..=9, each once. Also: reply to a locked topic as a member (409), then a moderator reply gets the next number with no gap from the refused one.
- [ ] **Step 3: Run them; expect FAIL** (`postNumber` missing). `cargo test --test http forum_post_numbers concurrent_replies -- --include-ignored --test-threads=1`
- [ ] **Step 4: Migration.** Add both columns; backfill `post_number` with `row_number() OVER (PARTITION BY thread_id ORDER BY id)` for `thread_id IS NOT NULL`; set each thread's `last_post_number` to its max; then create the unique partial index.
- [ ] **Step 5: Assign numbers in `insert`** when `thread` is `Some`: `UPDATE forum_threads SET last_post_number = last_post_number + 1 WHERE id = $1 RETURNING last_post_number` inside the same transaction (the row lock serialises replies), and insert it as `post_number`. A rolled-back transaction rolls the counter back too, so refused replies leave no gap. Add `m.post_number` to `message_columns!` and the field to `Message`.
- [ ] **Step 6: Run the two tests, then the whole server suite; expect PASS.** `cargo clippy --all-targets -- -D warnings` clean.
- [ ] **Step 7: Commit** `feat(server): fixed post numbers in forum topics`.

### Task 2: Pages, author stats and the post locator

**Files:**
- Modify: `server/src/messages/forum.rs`, `docs/backend/API.md`
- Create (index only, if the plans need it): `server/migrations/0065_forum_pages.sql`
- Test: `server/tests/http.rs`

**Interfaces:**
- Consumes: `messages.post_number` (Task 1).
- Produces:
  - `GET /api/v1/channels/{id}/threads?page=N` (1-based; without `page` the cursor mode stays as it is) → `{ items: Topic[], page, pageCount, total }`. `Topic` = every `Thread` field plus `preview: string` (opening post's first non-empty line, Markdown markers stripped, ≤ 140 chars, `…` when cut), `lastPostNumber: number`, `lastPosterId: string|null`, `recentRepliers: string[]` (up to 3 distinct latest reply authors, newest first), `replierCount: number` (distinct reply authors). Order unchanged (pinned first, then last activity). Page size 25.
  - `GET /api/v1/threads/{id}/posts?page=N` → `{ items: Message[], authors: { [userId]: { postCount, joinedAt|null } }, page, pageCount, total }`. 20 per page by `post_number`. `postCount` = that author's posts in this community's forum threads; `joinedAt` from `community_members` (null if they left).
  - `GET /api/v1/forum-posts/{messageId}` → `{ threadId, channelId, postNumber, page }`. `404` for a missing post, a non-forum message, or a forum the caller can't view.
  - `page` beyond the last returns an empty `items` with the real `pageCount`; `page=0` or non-numeric → `400` field `page`.

- [ ] **Step 1: Write `forum_pages`** (`[127, 0, 9, 91]`): 30 topics (set `last_activity_at` in SQL to fix the order, as `forum_threads` test does); page 1 has 25, page 2 has 5, `pageCount` 2, `total` 30; pinned topic first on page 1; `preview` of a body `"## Hello\n\nworld"` is `"Hello"`; a 200-char first line is cut to 140 with `…`; `recentRepliers`/`replierCount` after replies from 4 people.
- [ ] **Step 2: Write `forum_post_pages_and_locator`** (`[127, 0, 9, 92]`): 45 posts → pages 20/20/5; `authors[member].postCount` counts posts across two forums of the community and not a forum of another community; locator for post #41 returns page 3; `page=0` → 400; locator for a post in a forum hidden by a category override → 404 for the member, 200 for the owner; locator for a chat message → 404.
- [ ] **Step 3: Run; expect FAIL.**
- [ ] **Step 4: Implement** in `forum.rs`: a `PageNumber` query (`page: Option<u32>`), `Topic` with `#[serde(flatten)] thread: Thread`, the three handlers. Use `OFFSET` by page on the existing `forum_threads_channel_idx` order and on `messages_thread_number_idx`; check `EXPLAIN` on the dev DB and add `0065` only if a scan shows up. Route `/api/v1/forum-posts/{id}` in `router()`.
- [ ] **Step 5: Document** the three routes and the `postNumber` field in `docs/backend/API.md` (forum section).
- [ ] **Step 6: Run the tests and the server suite; clippy clean. Expect PASS.**
- [ ] **Step 7: Commit** `feat(server): forum pages, author stats and post locator`.

### Task 3: Topic read markers and badges

**Files:**
- Create: `server/migrations/0066_forum_reads.sql`
- Modify: `server/src/messages/forum.rs`, `server/src/communities/channels.rs` (`with_unread`), `docs/backend/API.md`
- Test: `server/tests/http.rs`

**Interfaces:**
- Consumes: `post_number`, `Topic` (Tasks 1–2).
- Produces:
  - Table `forum_thread_reads (user_id uuid REFERENCES users ON DELETE CASCADE, thread_id uuid REFERENCES forum_threads ON DELETE CASCADE, last_read_number integer NOT NULL, PRIMARY KEY (user_id, thread_id))`, index on `thread_id`; the 0020 forget-on-leave trigger extended (or a sibling trigger) to delete the leaver's rows for threads in that community.
  - Seed in the migration: for each `channel_reads` row on a forum channel, every thread in it gets `last_read_number` = the highest `post_number` with `id <= last_read_id` (skip zero).
  - `Topic.unread: boolean`, `Topic.firstUnreadNumber: number|null`: posts with `post_number > coalesce(last_read_number, 0)`, `created_at > joined_at`, author not the caller.
  - `POST /api/v1/threads/{id}/read` body `{ number }` → `204`; moves forward only; clamps to `last_post_number`.
  - `POST /api/v1/communities/{id}/forums/read` body `{ groupId: string|null }` → `204`; marks every topic the caller can view in that area read to its `last_post_number`.
  - `GET /api/v1/communities/{id}/forums` becomes `{ forums: ForumSummary[], newestMemberId: string|null }`; `ForumSummary` gains `unread: boolean`.
  - Channel lists report `unreadCount: 0`, `mentionCount: 0` for forum channels. Mention notifications are still created.

- [ ] **Step 1: Write `forum_read_markers`** (`[127, 0, 9, 93]`): member sees a new topic `unread: true, firstUnreadNumber: 1`; after `read {number: 1}` and two replies by others, `firstUnreadNumber: 2`; their own reply doesn't make it unread; `read` with a lower number doesn't move back; area mark-read clears every topic and the summary's `unread`; a topic in a hidden forum → `404` on `read`; leaving and rejoining the community leaves no `forum_thread_reads` rows (check in SQL) and old topics don't count (joined-at rule).
- [ ] **Step 2: Write `forum_posts_leave_chat_badges`** (`[127, 0, 9, 94]`): a reply mentioning the member: the forum channel's `unreadCount` and `mentionCount` stay 0 in the channel list, a `mention` notification for that message exists; a text channel still counts as before.
- [ ] **Step 3: Write `forum_reads_seeded_from_channel_reads`** as a migration test in the style of existing migration tests if the repo has them; otherwise a SQL test in `tests/http.rs` that inserts a `channel_reads` row, runs the seed statement (factor it into a SQL function `muster_seed_forum_reads()` called by the migration) and checks the result.
- [ ] **Step 4: Run; expect FAIL.**
- [ ] **Step 5: Implement** the migration, the two routes, `unread`/`firstUnreadNumber` in the topic query, `unread` and `newestMemberId` in summaries, and in `with_unread` pass only non-forum channel ids to `unread_counts`.
- [ ] **Step 6: Document** in `API.md`. Run tests and suite; clippy clean. Expect PASS.
- [ ] **Step 7: Commit** `feat(server): topic read markers; forum posts leave chat badges`.

### Task 4: App services, types and mocks

**Files:**
- Modify: `app/src/types/models.ts`, `app/src/services/types.ts`, `app/src/services/http/forums.ts`, the mock collaboration service and its data, `app/src/hooks/queries.ts`
- Test: `app/src/services/http/forums.test.ts`, mock tests beside the mock

**Interfaces:**
- Produces (in `CollaborationService`):
  - `listTopics(channelId: Id, page: number): Promise<Paged<ForumTopic>>`
  - `getTopicPage(threadId: Id, page: number): Promise<{ thread: ForumThread; posts: ForumPost[]; authors: Record<Id, { postCount: number; joinedAt: IsoDateTime | null }>; page: number; pageCount: number; total: number }>`
  - `markTopicRead(threadId: Id, number: number): Promise<void>`
  - `markForumAreaRead(communityId: Id, groupId: Id | null): Promise<void>`
  - `locatePost(postId: Id): Promise<{ threadId: Id; channelId: Id; postNumber: number; page: number }>`
  - `getForumSummaries(communityId: Id): Promise<{ forums: ForumSummary[]; newestMemberId: Id | null }>` (shape change; update `ForumBoard` and `useForumSummaries` callers)
  - Types: `Paged<T> = { items: T[]; page: number; pageCount: number; total: number }`; `ForumTopic = ForumThread & { preview: string; lastPostNumber: number; lastPosterId: Id | null; recentRepliers: Id[]; replierCount: number; unread: boolean; firstUnreadNumber: number | null }`; `ForumPost.number: number`; `ForumSummary.unread: boolean`.
  - Query keys/hooks: `useTopics(channelId, page)`, `useTopicPage(threadId, page)`.
  - Remove `listThreads`/`getThread` once Tasks 7–8 no longer use them (Task 8 removes them).
- All ids pass through the server-tagged id helpers as the existing forum mappers do (`toThread(origin, …)`), including `authors` keys and `recentRepliers`.

- [ ] **Step 1: Failing tests** in `forums.test.ts` with the fake API: each new method hits the path above with the right query/body and maps tagged ids; `getForumSummaries` reads the object shape; `reply`/`createThread` send `markup: 'markdown'` (or no markup), never `bbcode`. Mock tests: `listTopics` pages 25 and reports `pageCount`; `markTopicRead` clears `unread`.
- [ ] **Step 2: Run; expect FAIL.** `cd app && npx vitest run src/services/http/forums.test.ts`
- [ ] **Step 3: Implement** the methods, types, mock behaviour (mock data gains post numbers and a few unread topics) and hooks.
- [ ] **Step 4: Run** `npm run typecheck` and the full `npx vitest run`; expect PASS.
- [ ] **Step 5: Commit** `feat(app): forum pages, read markers and locator in the services`.

### Task 5: Forum tags in Markdown

**Files:**
- Modify: `app/src/features/messaging/markup.ts`, `app/src/lib/sanitize.ts` (allow `details`, `summary`, and the spoiler/quote markup the renderer emits)
- Test: `app/src/features/messaging/markup.test.ts` (create if absent), `app/src/lib/sanitize.test.ts`

**Interfaces:**
- Produces: `renderMessage(body, markup, opts & { forumTags?: boolean })`. With `forumTags` and `markup === 'markdown'`:
  - `[quote="Jun, post:15"]text[/quote]` → `<blockquote class="mu-quote" data-post="15"><div class="mu-quote-head">Jun wrote:</div>…text rendered as Markdown…</blockquote>`; without `, post:N` no `data-post`; nests.
  - `[spoiler]x[/spoiler]` → `<span class="mu-spoiler" tabindex="0">x</span>` (inline) — revealed on click by CSS/JS in Task 8.
  - `[details="Logs"]x[/details]` → `<details><summary>Logs</summary>x</details>`.
  - Tags inside code spans/fences are left as text.
- `quoteFor(post: { body: string; authorName: string; number: number }): string` → the `[quote="NAME, post:N"]\nBODY\n[/quote]\n\n` text Quote inserts. A `"` or `]` in the name is replaced so it can't end the attribute; nested `[quote]` in BODY are kept (they nest).

- [ ] **Step 1: Failing tests:** each tag renders as above; tags in a fenced block stay literal; `forumTags` off → literal text; `[quote="x, post:1"]<script>alert(1)</script>[/quote]` contains no `<script>`; a body containing `[/quote]` inside the quoted text produced by `quoteFor` still yields one balanced outer block; an unclosed `[spoiler]` stays literal text; sanitiser keeps `details`/`summary` and drops `onclick` on them.
- [ ] **Step 2: Run; expect FAIL.** `npx vitest run src/features/messaging src/lib/sanitize.test.ts`
- [ ] **Step 3: Implement** as a markdown-it block/inline rule (or a pre-pass to tokens) in `markup.ts`, never by string-concatenating unsanitised HTML; extend the sanitiser allowlist minimally.
- [ ] **Step 4: Run the full app suite; expect PASS.**
- [ ] **Step 5: Commit** `feat(app): quote, spoiler and details tags in forum posts`.

### Task 6: One board per area, and the sidebar Forum entry

**Files:**
- Modify: `app/src/features/forums/ForumBoard.tsx`, `app/src/features/workspaces/actions.ts` (`openForumBoard(communityId, groupId)`), `app/src/types/workspace.ts` (`ModuleParams.groupScope?: Id`), `app/src/features/communities/CommunityPanels.tsx`, the channel-list rendering that lists channels per category
- Test: `app/src/features/forums/ForumBoard.test.tsx`, `app/src/features/communities/CommunityPanels.test.tsx` (or the existing sidebar test)

**Interfaces:**
- Consumes: `getForumSummaries` object shape, `markForumAreaRead` (Task 4).
- Produces: `buildBoard` gains `areaId: Id` and returns that one area's sections; the panel title is "Forum" for the base group and "GROUP · Forum" for a game group (base group id is `${communityId}#community`, see `groups.ts`; pass `null` to the server for it).
- Layout (hybrid mockup): category bar with "Topics / Posts / Last post" headings; forum cards in a grid under it; unread dot; footer "N topics · N posts · Newest member: NAME" (sums of the area's forums); "Mark all read" button calls `markForumAreaRead`. Narrow panel (`< 560px`, use a container query or a `ResizeObserver` the app already uses): no column headings, numbers under the name. Keep "Manage forums" as it is.
- Sidebar: in the selected group's list, a "Forum" row at the top when that group has a forum channel the member can see, with an unread dot when any of its forums is `unread`; it calls `openForumBoard(community, group)`. The old "Forums · Every forum, by group and category" row is removed. Forum channels no longer appear as rows in the sidebar's category lists (search results too). Administration and channel settings still list them.

- [ ] **Step 1: Failing tests:** `buildBoard` for a game group excludes the base group's forums and vice versa; board footer totals and newest member render; "Mark all read" calls the service with `null` for the base group and the group id otherwise; sidebar shows "Forum" for a group with a visible forum, not for one without; unread dot follows `unread`; no forum channel row in the sidebar list; the old "Forums" row is gone.
- [ ] **Step 2: Run; expect FAIL.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Full app suite + typecheck; expect PASS.**
- [ ] **Step 5: Commit** `feat(app): a forum board per community and per group`.

### Task 7: Topic list (cards)

**Files:**
- Create: `app/src/features/forums/TopicList.tsx`, `app/src/features/forums/TopicList.test.tsx`
- Modify: `app/src/features/channels/ChannelPanel.tsx` (forum channels render `TopicList`), `app/src/features/channels/ChannelViews.tsx` (remove `ForumView` and `NewThread` once replaced; move `NewThread` into `TopicList.tsx` as "New topic"), `app/src/features/channels/ForumView.test.tsx` (retire or port its cases)

**Interfaces:**
- Consumes: `useTopics(channelId, page)`, `createThread`.
- Produces: `TopicList({ channel }: { channel: Channel })` with internal state `{ page, openTopic: { threadId, page?, postNumber? } | null }`; opening a topic renders `TopicPage` (Task 8) in the same panel, as `ForumView` did with `ThreadView`.
- Layout (topic cards mockup): breadcrumb "Forum › CATEGORY › FORUM" (Forum opens the area board); tag chips; "+ New topic"; "Pinned" block then "Topics"; each card: author avatar, title with unread dot, tags, `preview`, replier avatars + "A, B and N others", replies count, last poster and time, "Pages 1 2 3" links when `lastPostNumber > 20` (each opens that page); lock icon for locked topics. Page numbers at the bottom (current, neighbours, first, last, ellipsis, Next). Clicking an unread topic opens it at `firstUnreadNumber`'s page and post.
- Tag filter applies to the current page (server has no tag filter); note this in a code comment.

- [ ] **Step 1: Failing tests:** cards show preview, replies, last poster; pinned block on top; page 2 button fetches page 2; unread topic opens at its first unread post's page; "Pages 1 2 3" shown at 45 posts and absent at 20; New topic creates and opens the topic; locked icon shown.
- [ ] **Step 2: Run; expect FAIL.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Full app suite + typecheck; expect PASS.**
- [ ] **Step 5: Commit** `feat(app): forum topic list as cards with pages`.

### Task 8: Topic page, permalinks and notifications

**Files:**
- Create: `app/src/features/forums/TopicPage.tsx`, `app/src/features/forums/TopicPage.test.tsx`
- Modify: `app/src/features/channels/ChannelViews.tsx` (remove `ThreadView`), `app/src/lib/channelLink.ts` (post links), the notification opener (where a `mention` with `channelId`/`messageId` opens its channel), `app/src/services/types.ts` + `http/forums.ts` (drop `listThreads`/`getThread`), app CSS for `.mu-quote`, `.mu-spoiler`
- Test: `app/src/lib/channelLink.test.ts`, the notification opener's test

**Interfaces:**
- Consumes: `useTopicPage`, `markTopicRead`, `locatePost`, `reply`, `updateThread`, `deleteThread`, `renderMessage(…, { forumTags: true })`, `quoteFor` (Tasks 4, 5).
- Produces:
  - `TopicPage({ threadId, channel, page, focusPost, onBack })`.
  - `postLink(channelId: string, postId: string, pageOrigin: string): string` → `ORIGIN/channel/CID/post/PID`; `channelFromLocation` also accepts that path and returns `{ channelId, postId }` (or a new `postFromLocation`); opening such a link calls `locatePost` and opens the topic at that page and post.
- Layout (header-strip mockup): breadcrumb; title, tags, page links at top and bottom; each post: strip with avatar, name, highest role badge, "N posts · joined Mon YYYY" (omit "joined" when `joinedAt` is null), time, `#N` (click = copy `postLink` and toast "Link copied"); body via `renderMessage(…, { forumTags: true })`; Quote (inserts `quoteFor(...)` into the reply box and focuses it), Reply, and the existing edit/delete/moderation actions; spoilers reveal on click or Enter. Where numbers skip between two listed posts, a thin line "Post #N removed" stands for each missing number (spec: a deleted post leaves a visible gap). Reply box: toolbar Bold, Italic, Quote, Link, Code, Spoiler inserting Markdown (`**`, `_`, `> `, `[text](url)`, a fenced block, `[spoiler][/spoiler]`) around the selection; sends Markdown; after posting, go to the last page. Locked: "Moderators locked this topic. Replies are closed."
  - Reading: after a page renders, `markTopicRead(threadId, highest number on the page)` once; scroll to `focusPost` (or the first unread) on open.
- Notifications: a `mention` notification whose channel is a forum opens via `locatePost` to the post; a `404` from it opens the channel's topic list and toasts "That post was removed".

- [ ] **Step 1: Failing tests:** posts #1 and #3 listed → a "Post #2 removed" line between them; strip shows "38 posts · joined Nov 2026"; `#3` copies `…/channel/CID/post/PID`; Quote inserts the `[quote="NAME, post:N"]` block; toolbar Bold wraps the selection in `**`; reply sends `markup` markdown and moves to the last page; page view calls `markTopicRead` with the page's highest number; opening with `focusPost` scrolls it into view (assert `scrollIntoView` called on that article); locked note shown to members; `postLink`/location round-trip; a mention notification for a forum post calls `locatePost` and opens that page; a removed post → topic list + toast.
- [ ] **Step 2: Run; expect FAIL.**
- [ ] **Step 3: Implement; remove `ThreadView`, `ForumView`, `listThreads`, `getThread` and their now-dead tests.**
- [ ] **Step 4: Full app suite, typecheck, build, oxlint; expect PASS.** `cd app && npm run typecheck && npx vitest run && npm run build`
- [ ] **Step 5: Commit** `feat(app): classic topic page, permalinks and forum notifications`.

### Task 9: Whole-feature check

- [ ] **Step 1:** Server: `cargo test -- --include-ignored --test-threads=1` (against `muster_voice_test`) and clippy `-D warnings`. Expected: all pass.
- [ ] **Step 2:** Postgres review on the dev DB in a rolled-back transaction: run 0064–0066 on a copy of the dev data (`BEGIN; … ROLLBACK;`), check backfilled numbers have no duplicates and `EXPLAIN` of the topic page, post page and unread queries use the new indexes.
- [ ] **Step 3:** App: typecheck, vitest, build, `npm audit` (CI gates). Expected: all pass.
- [ ] **Step 4:** Live walkthrough against the dev stack (server on 8781, Vite on 1420, `VITE_API_MODE=http`): community board, a group board, topic cards with 2 pages, a topic with 45 posts, quote, spoiler, details, permalink copy and open, mark all read, a mention notification from a forum post. Screenshots to `/mnt/tank/claude-vms/artifacts/muster-forums-classic/`. Stop the server and Vite you started.
