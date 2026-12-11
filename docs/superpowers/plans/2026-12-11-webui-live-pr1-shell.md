# Web client on the real server — PR 1: plumbing and community shell

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In live mode, a member can sign in to one or more servers, see their communities, create one, invite a second account and join by invite link, and browse groups, categories and channels from the real server. Every area not wired yet says so instead of showing mock data.

**Architecture:** Ids from a server are tagged `<origin>|<id>` by per-model mappers in `services/http/`, and untagged on the way out. Calls that name no item ask every signed-in server and merge the results, and servers that failed are reported to a small store. Live mode wraps every not-yet-wired mock service so each method rejects with `not_available`.

**Tech Stack:** React 19, TanStack Query, zustand, Radix Dialog, vitest + Testing Library, TypeScript (ES2022).

**Spec:** `docs/superpowers/specs/2026-12-11-webui-live-wiring-design.md` (sections 1–6, step 1 of section 7).

## Global Constraints

- Tagged id format: `<origin>|<serverId>`; origin as produced by `normalizeServerOrigin`.
- Not tagged: fields holding a server's origin: `Community.instanceId`, `Instance.id`, `ServerAccount.serverId`.
- Live mode: an unwired method rejects with `ApiError('not_available', 'Not available on this server yet.')`; it never returns mock data.
- Calls with no id ask every signed-in server (state `authenticated` or `reconnecting`, see `isUsable`). Partial failure keeps the others; the query fails only if every server failed (or none is signed in → empty list).
- Unknown user id → placeholder `{ displayName: 'Unknown member', handle: '', presence: 'offline', activity: null }`.
- Server responses are validated before use; malformed items are dropped, not thrown.
- Mock mode (`VITE_API_MODE` unset) behaves as before. Existing tests keep passing.
- CI gates: `npm run typecheck`, `npm run test`, `npm run build`. Lint/format advisory; add no new lint warnings in touched lines.
- Commits: `git commit --no-gpg-sign`, ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Branch `feat/client-live-shell`.

## Review Focus

1. **A second server that is signed out or down while listing communities:** the first server's communities still show, plus a "<host> didn't answer" note. Tested in Task 3 and Task 6.
2. **A deep link or reload straight to a channel id** before the community's channels have loaded: `getChannel` still finds it. Tested in Task 6.
3. **Channels with no category, and community-wide channels (`groupId: null`)** must still appear in the navigator, not vanish. Tested in Task 6.
4. **An invite pasted as a link to a server the client isn't signed in to:** the join dialog says to sign in to that host first, and doesn't send the code anywhere else. Tested in Task 7.
5. **An id from server A used in a call to server B,** or a plain mock id reaching the HTTP layer: rejected with `invalid_id` before any request. Tested in Task 1.

---

### Task 1: Scoped-id codec

**Files:**
- Create: `app/src/services/http/scopedId.ts`
- Test: `app/src/services/http/scopedId.test.ts`

**Interfaces:**
- Produces:
  - `tag(origin: string, id: string): Id`
  - `tagOrNull(origin: string, id: string | null): Id | null`
  - `untag(id: Id): { origin: string; id: string }`: throws `ApiError('invalid_id', …)` when the id isn't tagged or its origin doesn't normalize to itself
  - `originOf(id: Id | null | undefined): string | undefined`: undefined for plain (mock) ids
  - `sameServer(...ids: Id[]): string`: the shared origin; throws `invalid_id` if the ids name different servers

- [ ] **Step 1: Write the failing tests.** Cover:
  - a round trip, `untag(tag('https://a.example', '01J'))` → `{ origin: 'https://a.example', id: '01J' }`;
  - a port is kept, `tag('https://a.example:8443','x')` → `'https://a.example:8443|x'`;
  - `untag('plain')`, `untag('https://a.example/path|x')` and `untag('|x')` each reject with `code: 'invalid_id'`;
  - `originOf('plain')` → `undefined`;
  - `sameServer(tag(A,'1'), tag(B,'2'))` throws `invalid_id`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd app && npx vitest run src/services/http/scopedId.test.ts`. Expected: FAIL, module not found.
- [ ] **Step 3: Implement the codec.** Split on the **last** `|` (an origin can't contain `|`, and server ids are UUIDs). Validate the origin with `normalizeServerOrigin(origin) === origin`.
- [ ] **Step 4: Run them and confirm they pass.** Run the same command. Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(client): server-tagged ids for live data`.

### Task 2: Live mode never shows mock data

**Files:**
- Create: `app/src/services/http/notAvailable.ts`
- Modify: `app/src/services/http/createHttpServices.ts` (wrap `...mocks`), `app/src/components/ui/QueryState.tsx` (error branch)
- Test: `app/src/services/http/notAvailable.test.ts`, `app/src/components/ui/QueryState.test.tsx` (create)

**Interfaces:**
- Produces:
  - `notAvailable<T extends object>(service: T): T`: same keys, and every function rejects with `ApiError('not_available', 'Not available on this server yet.')`
  - `isNotAvailable(error: unknown): boolean`

- [ ] **Step 1: Write the failing tests.**
  - `notAvailable({ a: async () => 1 }).a()` rejects with `code: 'not_available'`.
  - In `createHttpServices(fetcher)`: `services.calendar.listEvents(...)` rejects with `not_available`. Already-live services are untouched: `services.discovery.listIndexers()` resolves.
  - `QueryState` with a query whose error is `ApiError('not_available', …)` renders the title "Not available on this server yet" and **no** "Try again" button. Any other error still renders "Could not load this" with "Try again".
- [ ] **Step 2: Run them and confirm they fail.** Run `cd app && npx vitest run src/services/http/notAvailable.test.ts src/components/ui/QueryState.test.tsx`. Expected: FAIL.
- [ ] **Step 3: Implement.** In `createHttpServices`, each mock service becomes `notAvailable(mocks.x)` before the live ones override it. Later tasks replace individual methods with `{ ...notAvailable(mocks.communities), ...live }`. In `QueryState`'s error branch, check `isNotAvailable(query.error)` first. Body copy: "This server doesn't offer this yet, or this client doesn't support it yet."
- [ ] **Step 4: Run all tests and confirm they pass.** Run `cd app && npx vitest run`. Expected: PASS. Existing http tests that relied on mock fallbacks must be updated to expect `not_available`.
- [ ] **Step 5: Commit.** Message: `feat(client): live mode says what isn't wired instead of showing mock data`.

### Task 3: Calling signed-in servers, and merging across them

**Files:**
- Modify: `app/src/services/http/serverAccess.ts`: add `api` to `ServerAccess`
- Create: `app/src/services/http/acrossServers.ts`, `app/src/stores/leftOutStore.ts`, `app/src/components/ui/LeftOutNotice.tsx`
- Modify: `app/src/services/http/createHttpServices.ts`: accept `onLeftOut`
- Test: `app/src/services/http/acrossServers.test.ts`, `app/src/services/http/serverAccess.test.ts` (extend)

**Interfaces:**
- Produces:
  - In `ServerAccess`: `api: { call<T>(origin: string, path: \`/${string}\`, settings?: RequestOptions): Promise<T>; signedIn(): string[] }`. `call` is the existing internal `authed`. `signedIn()` returns the origins whose state passes `isUsable`, in `servers.list()` order.
  - `acrossServers<T>(origins: string[], load: (origin: string) => Promise<T[]>, report: (failed: string[]) => void): Promise<T[]>`: it concatenates results in origin order and calls `report` with the failed origins (an empty array when none failed). It rejects with the first error only when every origin failed. No origins → `[]`.
  - `readAllPages<T>(load: (cursor: string | null) => Promise<Page<T>>, maxPages = 20): Promise<T[]>`, in the same file.
  - `useLeftOut` store: `{ byList: Record<string, string[]>; set(list: string, origins: string[]): void }`.
  - `HttpServiceOptions.onLeftOut?: (list: string, origins: string[]) => void`. `container.ts` passes `useLeftOut.getState().set`.
  - `<LeftOutNotice list="communities" />`: renders nothing when empty. Otherwise it renders one line, "<host>, <host> didn't answer.", with a "Retry" button that invalidates the given query key (prop `queryKey`).

- [ ] **Step 1: Write the failing tests.**
  - `acrossServers([A, B], load)` where B rejects → resolves with A's items, and `report` is called with `[B]`.
  - When both reject → it rejects.
  - With `[]` → `[]`, and `report([])`.
  - `readAllPages` follows `nextCursor` and stops at `maxPages`.
  - `api.signedIn()` lists only origins with a stored token whose state is `authenticated`.
  - `api.call` on a `401` ends that server's session, like the existing `authed` test.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd app && npx vitest run src/services/http/acrossServers.test.ts src/services/http/serverAccess.test.ts`. Expected: FAIL.
- [ ] **Step 3: Implement.** Use the signatures above. `LeftOutNotice` maps origins to hosts with `new URL(o).host`.
- [ ] **Step 4: Run all tests and confirm they pass.** Run `cd app && npx vitest run`. Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(client): call signed-in servers and merge lists across them`.

### Task 4: Tag realtime events by the socket's server

**Files:**
- Modify: `app/src/services/http/realtime.ts` (the `emit` at line ~143)
- Test: `app/src/services/http/realtime.test.ts` (extend)

**Interfaces:**
- Consumes: `tag`, `tagOrNull` (Task 1).
- Produces: `tagEvent(origin: string, event: RealtimeEvent): RealtimeEvent`, exported from `realtime.ts`. It tags:
  - envelope fields: `channelId`, `messageId`, `userId`, `communityId`;
  - for `message.*`: `message.id`, `message.channelId`, `message.authorId`, `message.replyToId`;
  - for `notification.created`: `notification.id` only (PR 3 maps the rest).
  - `connection.state` passes through.

- [ ] **Step 1: Write the failing test.** A `message.created` frame on origin A's socket reaches subscribers with `message.channelId === tag(A, rawChannelId)`. A `presence.changed` frame reaches them with `userId === tag(A, rawUserId)`.
- [ ] **Step 2: Run it and confirm it fails.** Run `cd app && npx vitest run src/services/http/realtime.test.ts`. Expected: FAIL.
- [ ] **Step 3: Implement.** Use `emit(tagEvent(origin, event))` where frames are parsed.
- [ ] **Step 4: Run it and confirm it passes.** Run the same command. Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(client): tag realtime ids with their server`.

### Task 5: "Me" per server, and a user directory

**Files:**
- Create: `app/src/services/http/identity.ts`
- Modify: `app/src/services/types.ts` (`IdentityService.me(serverId?: Id)`), `app/src/mocks/mockServices.ts` (ignore the argument), `app/src/hooks/queries.ts` (`qk.me(serverId?)`, `useMe(serverId?)`, new `useMeFor(entityId?)`), `app/src/components/shell/TitleBar.tsx`, `app/src/features/messaging/ChatView.tsx`, `app/src/features/channels/ChannelViews.tsx`, `app/src/features/calendar/EventEditorDialog.tsx`, `app/src/services/http/createHttpServices.ts`
- Test: `app/src/services/http/identity.test.ts`

**Interfaces:**
- Consumes: `api` (Task 3), `tag` (Task 1).
- Produces:
  - `createIdentity(api, primary: () => string | undefined): IdentityService & { directory: UserDirectory }`
  - `UserDirectory`: `{ put(origin: string, wire: WireUser): User; get(id: Id): User | undefined }`
  - `WireUser`: `{ id: string; username: string; displayName: string }`. `nickname` is ignored here: nicknames are per community and are shown in PR 7.
  - `me(serverId?)`: `GET /auth/me` on `serverId ?? primary()`, mapped to `User` with `id` tagged, `handle = username` and `instanceHost = new URL(origin).host`. `presence` comes from the realtime `ready` frame later; use `'online'` for now. With no signed-in server it rejects with `ApiError('unauthorized', …)`.
  - `getUsers(ids)`: returns a directory hit, or the placeholder from Global Constraints with that `id` and `instanceHost` from `originOf`. It never calls the server.
  - `setPresence`: stays `not_available` (PR 3).
  - `useMeFor(entityId)`: `useMe(originOf(entityId))`. Screens compare `authorId === useMeFor(authorId).data?.id`.

- [ ] **Step 1: Write the failing tests.**
  - `me()` uses the primary origin, and `me(B)` calls B.
  - The result is `{ id: tag(origin, raw), handle: 'kestrel', instanceHost: 'a.example', displayName: 'Kestrel' }`.
  - After `directory.put(A, wire)`, `getUsers([tag(A, wire.id), tag(A, 'missing')])` returns the user and then the placeholder "Unknown member".
- [ ] **Step 2: Run them and confirm they fail.** Run `cd app && npx vitest run src/services/http/identity.test.ts`. Expected: FAIL.
- [ ] **Step 3: Implement, then update the callers.**
  - `primary` is `() => api.signedIn()[0]`.
  - TitleBar: `useMe(activeCommunity?.instanceId)`.
  - ChatView, ChannelViews and EventEditorDialog: replace `me.id` comparisons with `useMeFor` on the channel id they render.
- [ ] **Step 4: Run all tests and typecheck, and confirm they pass.** Run `cd app && npx vitest run && npm run typecheck`. Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(client): current user per server, and a user directory`.

### Task 6: Communities, groups, categories, channels

**Files:**
- Create: `app/src/services/http/communities.ts`
- Modify: `app/src/types/models.ts` (`Community.onlineCount: number | null`), the two screens that print it (`CommunityPanels.tsx:30`, `TitleBar.tsx:43`: show "N online" only when it isn't null), `app/src/features/communities/CommunityPanels.tsx` (`<LeftOutNotice list="communities" queryKey={qk.communities} />` above the list), `app/src/services/http/createHttpServices.ts`
- Test: `app/src/services/http/communities.test.ts`

**Interfaces:**
- Consumes: `api`, `acrossServers`, `readAllPages` (Task 3), `tag`, `untag`, `originOf` (Task 1), `directory` (Task 5), and `onLeftOut('communities', …)`.
- Produces:
  - `createCommunities(api, directory, servers: ServerConnectionService, onLeftOut): CommunityService`.
  - `listInstances()`: `servers.list()`.
  - `listMyCommunities()`: `acrossServers(api.signedIn(), o => readAllPages(GET /communities))`, then sort by name inside each server. Wire → `Community`:
    - `id` is tagged, and `instanceId` is the origin;
    - `name`, `tag`, `description` and `memberCount` are copied;
    - `recruitment` passes through when it is one of `open`/`application`/`closed`, otherwise `'closed'`;
    - `onlineCount: null`, `myRole: ownerId === me ? 'Owner' : 'Member'` (me from `GET /auth/me` on that origin, cached for that origin), `games: []`, `language: ''`, `region: ''`, `featured: false`, `affiliatedCommunityIds: []`.
  - `getGroups(communityId)`: in parallel, it reads `GET /communities/{id}/groups`, `…/categories`, `…/channels` and every page of `…/members` (members go into `directory.put`). It returns `GameGroup[]` in this order:
    1. a synthesized community-wide group `{ id: \`${communityId}#community\`, communityId, name: 'Community', game: null }`, holding the categories and channels with `groupId: null`;
    2. one group per server group, by `position`.

    Inside each group, categories go by `position`, each with `channelIds` sorted by channel `position`. Channels with `categoryId: null` go into a final synthesized category `{ id: \`${groupId}#uncategorized\`, name: 'Channels' }`, present only when non-empty.
  - `getChannels(communityId)`: every page of `…/channels`. Wire → `Channel`: tagged `id`, `groupId` and `categoryId`; `communityId` from the route; the `type` `net` maps to `'voice'` until voice lands; any other unknown `type` drops the channel; `unreadCount` and `mentionCount` are copied. It fills a channel cache (`Map<Id, Channel>`).
  - `getChannel(channelId)`: a cache hit, or else `listMyCommunities` for `originOf(channelId)` only and then `getChannels` of each community until found. If it isn't found it rejects with `ApiError('not_found', 'This channel no longer exists or you cannot see it.')`.
  - `markRead(channelId)`: `POST /channels/{id}/read`.
  - Every method turns its id arguments back into server ids with `untag` (or `sameServer` when there are several) before building a path, so a plain or foreign id fails with `invalid_id` before any request.
  - `listDirectChannels`: stays `not_available` (PR 3).

- [ ] **Step 1: Write the failing tests** with a fake fetch, following the pattern in `indexers.test.ts`:
  - Communities from two servers merge. When server B fails, `onLeftOut` is called with `('communities', [B])` and A's communities still return.
  - Every id field in a mapped `Community`, `GameGroup` and `Channel` is tagged, except `instanceId`. Walk the object: every key `id`, `*Id`, or array `*Ids` (except `instanceId`) must satisfy `originOf(v) === origin`.
  - `getGroups` puts `groupId: null` channels in the "Community" group, and a channel with no category in "Channels". Empty "Channels" categories aren't emitted.
  - `getChannel` on an id that isn't cached finds it via the communities on its own server, and calls no other server.
  - A channel with an unknown `type` is dropped, and a `net` channel appears as `voice`.
  - `getGroups` fills the directory from members, so `getUsers` then returns their display names.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd app && npx vitest run src/services/http/communities.test.ts`. Expected: FAIL.
- [ ] **Step 3: Implement, and wire it in `createHttpServices` with `communities: { ...notAvailable(mocks.communities), ...createCommunities(...) }`.**
- [ ] **Step 4: Run all tests and typecheck, and confirm they pass.** Run `cd app && npx vitest run && npm run typecheck`. Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(client): communities, groups and channels from the real server`.

### Task 7: Create a community, invite, and join by invite link

**Files:**
- Modify: `app/src/services/types.ts`. Add to `CommunityService`:
  - `createCommunity(serverId: Id, input: { name: string; tag: string; description: string }): Promise<Community>`
  - `createInvite(communityId: Id, input: { maxUses: number; expiresInHours: number }): Promise<{ link: string; code: string }>`
  - `joinByInvite(input: string, serverId?: Id): Promise<Community>`
- Modify: `app/src/services/http/communities.ts`, `app/src/mocks/mockServices.ts` (mock versions that work against the mock data)
- Create: `app/src/lib/inviteLink.ts`, `app/src/components/ui/ServerPicker.tsx`, `app/src/features/communities/CommunityDialogs.tsx`
- Modify: `app/src/features/communities/CommunityPanels.tsx`. Add header buttons "Create community" and "Join with invite", and an "Invite people" action on the selected community. Remove the mock-only "Open #general in a new tab" button.
- Test: `app/src/lib/inviteLink.test.ts`, `app/src/features/communities/CommunityDialogs.test.tsx`, `app/src/services/http/communities.test.ts` (extend)

**Interfaces:**
- Produces:
  - `parseInvite(input: string): { origin: string; code: string } | { code: string } | null`.
    - It accepts `https://host[:port]/invite/<code>` (also without the scheme, which gets `https://`) and a bare code (`/^[A-Za-z0-9_-]{4,64}$/`). Anything else → `null`.
  - `inviteLink(origin: string, code: string): string`: `${origin}/invite/${code}`.
  - `<ServerPicker value onChange />`: signed-in servers only (`useServers()` + `isUsable(useServerState)`), defaulting to the active community's `instanceId`. It renders nothing when exactly one server is signed in, and that server is used.
  - `createCommunity`: `POST /communities` on that server; `tag` is 1–4 letters or digits. Server `fields` go to the form fields (`describeProblem` from `authForms.ts` for the message).
  - `createInvite`: `POST /communities/{id}/invites` → `{ code }`; it returns `{ code, link: inviteLink(origin, code) }`.
  - `joinByInvite(input, serverId?)`: a link uses its origin, and a bare code uses `serverId`. `POST /communities/join` `{ code }`. Then it invalidates `qk.communities`.
    - Origin not signed in → `ApiError('not_signed_in', \`Sign in to ${host} first, then open the invite again.\`)`.
    - `404` → `ApiError('invite_invalid', 'This invite is unknown, used up, expired or revoked.')`.

- [ ] **Step 1: Write the failing tests.**
  - `parseInvite`: `'https://a.example/invite/AbC123'` → `{ origin: 'https://a.example', code: 'AbC123' }`; `'a.example:8443/invite/x_y-z1'` keeps the port; `'AbC123'` → `{ code }`; `'https://a.example/other/x'` → `null`.
  - The join dialog with a link to an origin that isn't signed in shows "Sign in to a.example first" and makes no request. It offers a "Sign in" button calling `useServerConnections.getState().openSignIn(origin)` when that server is known.
  - The create dialog shows a server `fields.tag` error under the Tag field.
  - `createInvite` returns a link on the community's own origin.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd app && npx vitest run src/lib/inviteLink.test.ts src/features/communities`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - Dialogs use `@radix-ui/react-dialog`, like `SignInDialog`.
  - After a create or join: invalidate `qk.communities` and set `activeCommunityId` to the new community.
  - The invite result shows the link in a read-only input, with a "Copy" button (`navigator.clipboard.writeText`).
- [ ] **Step 4: Run all tests, typecheck and build, and confirm they pass.** Run `cd app && npx vitest run && npm run typecheck && npm run build`. Expected: PASS.
- [ ] **Step 5: Commit.** Message: `feat(client): create communities, invite, and join by invite link`.

### Task 8: Run it against the dev stack, then open the PR

- [ ] **Step 1: Start the stack.** Run `bash scripts/dev-start.sh` (after `scripts/dev-setup.sh` if `deploy/.env` is missing), with `VITE_API_MODE=http` and `VITE_MUSTER_SERVER` pointing at the dev server.
- [ ] **Step 2: Walk the member flows in a browser,** with account A in one window and account B in a private window:
  - register both;
  - A creates a community, then a group, a category and channels, including one without a category (with `curl` against the API if no screen exists yet);
  - A makes an invite, and B joins by pasting the link;
  - both see the navigator, including the "Community" and "Channels" synthesized entries;
  - reload on a channel tab;
  - stop the server and check that the left-out note shows;
  - other areas show "Not available on this server yet".

  Save notes and screenshots to `/mnt/tank/claude-vms/artifacts/muster-webui-pr1/`.
- [ ] **Step 3: Check that CI's checks pass locally.** Run `cd app && npm run typecheck && npm run test && npm run build`. Expected: all pass.
- [ ] **Step 4: Push and open the PR.** The PR lists what was exercised and any backend gaps found. Body ends with the Claude Code attribution line.
