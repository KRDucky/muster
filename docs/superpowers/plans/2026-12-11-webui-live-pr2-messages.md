# Web client live wiring — PR 2: Messages Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In live mode, chat in text and announcement channels works against the real server as a member uses it: read with older pages, send, reply, edit, delete, react, pin, search, unread and mark-read, typing, and live updates from other members.

**Architecture:** A `services/http/messages.ts` adapter (one per area, as PR 1) maps the server's message to `Message` with server-tagged ids. Its `toMessage` mapper is also used for realtime message events, so a socket payload is checked the same way as a REST one. `useMessages` becomes an infinite query whose `select` gives the screens the same `{ items }` shape they use today, oldest first. Typing indicators live in a small zustand store fed by realtime events.

**Tech Stack:** React 19, TanStack Query v5 (`useInfiniteQuery`), zustand, vitest + Testing Library (`fireEvent`; `user-event` is not installed).

**Spec:** `docs/superpowers/specs/2026-12-11-webui-live-wiring-design.md` (§1 tagged ids, §4 names, §6 live adapters, §7 item 2, §8 testing). Server contract: `docs/backend/API.md` "Messages" and "Realtime events".

## Global Constraints

- In live mode an area is real or visibly "not available on this server yet", never fake (spec anti-goal).
- Ids from one server never reach calls to another: every id going into a path passes `untag`; every id coming back passes `tag` (spec §1).
- Server responses are untrusted: validate shape before use; a bad shape is `ApiError('invalid_response', 'The server sent an unexpected answer.')` (pattern of `communities.ts`).
- A message whose `authorId` is `null` shows `webhook.name` or `automation.name` (as `Message.authorName`), else "Deleted account" (spec §4).
- Reactions toggle with `PUT` when `byMe` is false and `DELETE` when it is true, never a blind toggle (API.md: "so a retried request cannot undo itself").
- The emoji in a reaction path is `encodeURIComponent(emoji)`.
- Message list: newest first from the server, `limit=50`, `cursor` = previous page's `nextCursor`.
- Search: `q` is trimmed, 1–200 characters, one line; outside that, no request.
- Typing: call `POST /channels/{id}/typing` at most once every 3 seconds while typing; show an indicator 10 seconds after the last `typing.started`, cleared when that member's message arrives.
- CI gates: `npm run typecheck`, `npm run test`, `npm run build`, `npm audit`. Commits `--no-gpg-sign`, ending `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Web client only: no server changes. A backend gap goes in the PR description.

## Review Focus

1. A message from a webhook, an automation or a deleted account (`authorId: null`) renders with that name or "Deleted account", and nothing crashes or calls `untag(null)`. Pinned in Task 1 (mapping) and Task 4 (screen).
2. A reaction with a multi-code-point emoji (`👨‍👩‍👧`, `1️⃣`) is sent percent-encoded, and clicking an active reaction removes it (DELETE) rather than adding again. Pinned in Task 1.
3. A send the server refuses (body over 4000, `429`, archived `409`) keeps the draft and shows the server's message. Pinned in Task 4.
4. A malformed message in a realtime frame is dropped, not passed to the cache with untagged ids. Pinned in Task 2.
5. A search over 200 characters, or only spaces, sends no request and says why. Pinned in Task 3.

---

### Task 1: Live messaging adapter

**Files:**
- Create: `app/src/services/http/messages.ts`, `app/src/services/http/messages.test.ts`
- Create: `app/src/services/http/fakeApi.testutil.ts` (move `fakeApi`, `page`, `me` from `communities.test.ts`; `communities.test.ts` imports them)
- Modify: `app/src/types/models.ts` (`Message`), `app/src/services/types.ts` (`MessagingService`), `app/src/mocks/mockServices.ts` (messaging), `app/src/mocks/data.ts` (`'✓'` → `'✅'`), `app/src/services/http/createHttpServices.ts`

**Interfaces:**
- Consumes: `ServerApi` (`call`, `signedIn`), `tag`/`tagOrNull`/`untag` from `scopedId.ts`, `RequestOptions.idempotencyKey` and `query` from `client.ts`.
- Produces:
  - `Message.authorId: Id | null`; new optional `Message.authorName?: string`.
  - `MessagingService.setReaction(messageId: Id, emoji: string, on: boolean): Promise<Message>`, replacing `toggleReaction`.
  - `MessagingService.typing(channelId: Id): Promise<void>`.
  - `MessagingService.listMessages` contract: newest first (as the server; the mock reverses its chronological data).
  - `export function toMessage(origin: string, wire: unknown): Message`, throwing `invalid_response` on a bad shape.
  - `export function createMessaging(api: ServerApi): MessagingService`.

- [ ] **Step 1: Write the failing tests** in `messages.test.ts`, using `fakeApi` with a wire message builder `wire(id, extra)` matching the API.md example:
  - `maps a message and tags every id with its server`: `listMessages(tag(A,'c1'))` calls `GET /channels/c1/messages` with query `limit=50`; the result's `id`, `channelId`, `authorId` and `replyToId` equal `tag(A, …)`; `nextCursor` is passed through.
  - `passes the cursor for older messages`: `listMessages(tag(A,'c1'), 'cur2')` sends `cursor=cur2`.
  - `names webhook, automation and deleted authors`: wire `authorId: null, webhook: { id: null, name: 'CI bot' }` → `authorId: null, authorName: 'CI bot'`; `automation: { name: 'Greeter' }` → `'Greeter'`; neither → `authorName` undefined, `authorId` null.
  - `refuses a message with a bad shape`: `reactions: 'x'` → rejects `{ code: 'invalid_response' }`.
  - `sends with markup, reply and an idempotency key`: `send(tag(A,'c1'), 'hi', { replyToId: tag(A,'m0'), markup: 'bbcode' })` posts `{ body: 'hi', markup: 'bbcode', replyToId: 'm0' }` to `/channels/c1/messages` with a non-empty `idempotencyKey`.
  - `refuses a reply on another server`: `send(tag(A,'c1'), 'hi', { replyToId: tag(B,'m0') })` rejects `{ code: 'invalid_id' }` and makes no call.
  - `adds a reaction with PUT and removes it with DELETE, emoji encoded`: `setReaction(tag(A,'m1'), '👨‍👩‍👧', true)` calls `PUT /messages/m1/reactions/${encodeURIComponent('👨‍👩‍👧')}`; with `false`, `DELETE` on the same path.
  - `edits, deletes and pins`: `PATCH /messages/m1 { body }`, `DELETE /messages/m1`, `PUT /messages/m1/pin { pinned: true }`.
  - `searches the first page of matches`: `search(tag(A,'c1'), ' ops ')` calls `GET /channels/c1/messages/search` with `q=ops&limit=50` and returns tagged messages.
  - `says it is typing`: `typing(tag(A,'c1'))` → `POST /channels/c1/typing`.
- [ ] **Step 2: Run** `npx vitest run src/services/http/messages.test.ts`. Expected: FAIL, `messages.ts` not found.
- [ ] **Step 3: Implement** `messages.ts`: type guards for the wire message (`webhook`/`automation` are `null` or an object with string `name`; `reactions` items `{ emoji: string, count: number, byMe: boolean }`; `markup` is `markdown` or `bbcode`), `toMessage`, and `createMessaging`. `attachments` maps to `[]` and `embeds` to `[]` (attachments display is PR 4). Use `crypto.randomUUID()` for the idempotency key. Change the types, update the mock (newest-first list, `setReaction` sets or clears the caller's reaction by `on`, `typing` resolves), rename the announcement acknowledgement emoji to `✅` in mock data, and wire `messaging: createMessaging(access.api)` in `createHttpServices`. Callers of `toggleReaction` (`ChatView`, `AnnouncementView`) are updated in Task 4; until then change them to `setReaction(id, emoji, !byMe)` so typecheck stays green.
- [ ] **Step 4: Run** `npx vitest run && npx tsc -b --noEmit`. Expected: all pass, no type errors.
- [ ] **Step 5: Commit** `feat(client): live messaging adapter (list, send, edit, delete, react, pin, search, typing)`.

### Task 2: Realtime — message mapping, typing and read events

**Files:**
- Modify: `app/src/services/types.ts` (`RealtimeEvent`), `app/src/services/http/realtime.ts` (`parseRealtimeEvent`, `tagEvent`, emit site), `app/src/app/realtime.ts` (`bindRealtime`)
- Create: `app/src/stores/typingStore.ts`, `app/src/stores/typingStore.test.ts`
- Test: `app/src/services/http/realtime.test.ts`, `app/src/app/realtime.test.ts`

**Interfaces:**
- Consumes: `toMessage` (Task 1).
- Produces:
  - `RealtimeEvent` gains `{ type: 'typing.started'; channelId: Id; userId: Id }` and `{ type: 'channel.read'; channelId: Id; lastReadId: Id }`.
  - `tagEvent(origin, event): RealtimeEvent | null`: `null` when a message payload fails `toMessage`.
  - `useTyping` store: `{ byChannel: Record<Id, Record<Id, number>>; started(channelId, userId, now = Date.now()); stopped(channelId, userId); typingIn(channelId, now = Date.now()): Id[] }`, where `typingIn` returns users whose last event is under 10 000 ms old.

- [ ] **Step 1: Write the failing tests**:
  - `realtime.test.ts` `maps message events through the message mapper`: a `message.created` frame with a full wire message emits a `Message` with tagged ids and `authorName` from `webhook.name`.
  - `realtime.test.ts` `drops a message event with a bad message`: frame `{ type: 'message.updated', message: { channelId: 'c1' } }` emits nothing.
  - `realtime.test.ts` `parses and tags typing and read events`: `typing.started { channelId, userId }` and `channel.read { channelId, lastReadId }` are emitted with tagged ids; either with a missing field emits nothing.
  - `typingStore.test.ts` `shows a member typing for 10 seconds`: `started('c','u',0)`; `typingIn('c', 9_999)` is `['u']`, `typingIn('c', 10_000)` is `[]`; `stopped('c','u')` clears it at once.
  - `app/realtime.test.ts` `refreshes unread counts when a message arrives or a channel is read`: emitting `message.created` invalidates `['channels']` as well as `qk.messages(channelId)`; `channel.read` invalidates `['channels']`.
  - `app/realtime.test.ts` `tracks typing and clears it when the member's message arrives`: `typing.started` → `typingIn(channelId)` contains the user; then `message.created` by that author → it does not.
- [ ] **Step 2: Run** `npx vitest run src/services/http/realtime.test.ts src/stores/typingStore.test.ts src/app/realtime.test.ts`. Expected: the new tests FAIL.
- [ ] **Step 3: Implement**: parse the two new event types; in `tagEvent` use `toMessage` for `message.created`/`message.updated` (catch → `null`) and tag `typing.started`/`channel.read` ids; emit only non-null; add the store; handle the events in `bindRealtime`.
- [ ] **Step 4: Run** `npx vitest run && npx tsc -b --noEmit`. Expected: all pass.
- [ ] **Step 5: Commit** `feat(client): realtime message mapping, typing and read events`.

### Task 3: Hooks — older pages and server search

**Files:**
- Modify: `app/src/hooks/queries.ts`, `app/src/components/ui/QueryState.tsx`
- Test: `app/src/hooks/messages.test.tsx` (new; `renderHook` with a `QueryClientProvider` and `vi.mock('@/services/container')`)

**Interfaces:**
- Consumes: `MessagingService.listMessages` (newest first), `search`.
- Produces:
  - `useMessages(channelId)`: `useInfiniteQuery` on `qk.messages(channelId)`, `initialPageParam: undefined`, `getNextPageParam: (p) => p.nextCursor ?? undefined`, `select` → `{ items: Message[] /* oldest first, all loaded pages */ }`. Callers use `query.data.items`, `query.hasNextPage`, `query.fetchNextPage()`, `query.isFetchingNextPage`.
  - `qk.messageSearch(channelId, q)` = `['messages', channelId, 'search', q]` (under the messages prefix, so realtime invalidation refreshes results).
  - `searchText(raw: string): { q: string } | { problem: string }`: trims; empty → `{ problem: '' }` (no message); over 200 → `{ problem: 'Search text can be at most 200 characters.' }`; a line break → `{ problem: 'Search text must be on one line.' }`.
  - `useMessageSearch(channelId, raw)`: enabled only when `searchText(raw)` gives `q`.
  - `QueryState` accepts a TanStack infinite query result as well as a plain one.

- [ ] **Step 1: Write the failing tests**:
  - `lists messages oldest first across pages`: service pages `[m3, m2]` (cursor `c2`) then `[m1]` (cursor `null`); after `fetchNextPage`, `items` ids are `['m1','m2','m3']` and `hasNextPage` is false.
  - `does not search for blank or overlong text`: `useMessageSearch(ch, '   ')` and `useMessageSearch(ch, 'x'.repeat(201))` never call `search`; `searchText('x'.repeat(201))` returns the 200-character problem.
  - `searches with trimmed text`: `useMessageSearch(ch, ' ops ')` calls `search(ch, 'ops')`.
- [ ] **Step 2: Run** `npx vitest run src/hooks/messages.test.tsx`. Expected: FAIL.
- [ ] **Step 3: Implement** the hooks and widen `QueryState`'s `query` type.
- [ ] **Step 4: Run** `npx vitest run && npx tsc -b --noEmit`. Expected: all pass; `AnnouncementView`, `MediaView` and `ChatView` still typecheck on `data.items`.
- [ ] **Step 5: Commit** `feat(client): paged message history and server-side message search`.

### Task 4: Chat screen

**Files:**
- Modify: `app/src/features/messaging/ChatView.tsx`, `app/src/features/channels/ChannelViews.tsx` (`AnnouncementView` acknowledgement)
- Test: `app/src/features/messaging/ChatView.test.tsx` (new; mock `@/services/container` and `@/hooks/queries`' data via a real `QueryClient` with a fake `messaging`, pattern of `CommunityDialogs.test.tsx`)

**Interfaces:**
- Consumes: `useMessages`, `useMessageSearch`, `searchText` (Task 3); `setReaction`, `typing` (Task 1); `useTyping` (Task 2); `communities.markRead(channelId)` (PR 1).
- Produces: no new exports.

Behaviour:
- Author name: `m.authorName ?? (m.authorId ? user's displayName : 'Deleted account')`; `useUsers` gets only non-null ids.
- "Load older messages" button above the list while `hasNextPage`; disabled while fetching.
- With search open and `searchText` giving `q`, the list shows `useMessageSearch` results (empty: "No messages match"); with a non-empty `problem`, that text is shown and no results.
- Reaction chips and the React button call `setReaction(m.id, emoji, !byMe)` for that emoji.
- Every message action (send, edit, delete, react, pin) shows the error's message as a toast on failure; send and edit keep the draft.
- Typing: a draft change calls `typing(channel.id)` at most once per 3 seconds (errors ignored); below the list, "<name> is typing…" / "<a> and <b> are typing…" / "Several people are typing…" from `useTyping`, re-evaluated each second while non-empty.
- Mark read: when the newest loaded message's id changes and the document is visible, call `communities.markRead(channel.id)` (errors ignored).
- `AnnouncementView` acknowledges with `✅` via `setReaction(m.id, '✅', !ack?.byMe)`.

- [ ] **Step 1: Write the failing tests** in `ChatView.test.tsx`:
  - `names webhook and deleted authors`: messages with `authorName: 'CI bot'` and with `authorId: null` and no name show "CI bot" and "Deleted account".
  - `loads older messages`: first page has `nextCursor: 'c2'`; clicking "Load older messages" calls `listMessages(ch, 'c2')` and shows the older message.
  - `keeps the draft and shows the server's reason when sending fails`: `send` rejects `new ApiError('validation_failed', 'Message is too long.')`; after pressing Send the textarea still has the text and the toast received "Message is too long.".
  - `removes my reaction instead of adding it again`: a message with `{ emoji: '🔥', byMe: true }`; clicking the chip calls `setReaction(m.id, '🔥', false)`.
  - `searches on the server`: open search, type "ops"; `search` is called with `(ch, 'ops')` and its result is shown.
  - `says who is typing`: `useTyping.getState().started(ch, tag(A,'u2'))` with the directory naming u2 "Bob" → "Bob is typing…".
  - `marks the channel read when a new message arrives`: initial render calls `markRead(ch)` once; after the list refetches with a newer message, it is called again.
- [ ] **Step 2: Run** `npx vitest run src/features/messaging/ChatView.test.tsx`. Expected: FAIL.
- [ ] **Step 3: Implement** the behaviour above in `ChatView` and `AnnouncementView`.
- [ ] **Step 4: Run** `npx vitest run && npx tsc -b --noEmit && npm run build`. Expected: all pass, build succeeds.
- [ ] **Step 5: Commit** `feat(client): live chat — older pages, server search, typing, read position, clear errors`.

### Task 5: Walkthrough on the dev stack, then the PR

**Files:** evidence only, in `/mnt/tank/claude-vms/artifacts/muster-webui-pr2/`.

- [ ] **Step 1:** Start the server (`server/target/debug/muster-server`, default 127.0.0.1:8781) and Vite (`VITE_API_MODE=http VITE_MUSTER_SERVER=http://127.0.0.1:8781`). Record both PIDs (the real processes, not wrapper shells).
- [ ] **Step 2:** Two browser contexts as alice and bob in "Test Wing" #lobby. Exercise: send, reply, edit, delete, react and unreact (🔥 and 👨‍👩‍👧), pin (alice, owner), search, typing indicator across windows, message appearing live in the other window, unread badge on #loose-ends cleared by opening it, a webhook message (create an incoming webhook via the API and post) showing its name, more than 50 messages then "Load older messages", reload. Save screenshots and notes in `WALKTHROUGH.md`.
- [ ] **Step 3:** Fix anything found with a failing test first; run the CI gates (`npm run typecheck`, `npm run test`, `npm run build`, `npm audit`).
- [ ] **Step 4:** Push `feat/client-live-messages`, open the PR (what was exercised, rulings, deferred minors, backend gaps), stop the server and Vite PIDs started in Step 1.
