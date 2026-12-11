# Web client on the real server — design

Date: 2026-12-11. Status: approved by Ian 2026-12-11.

## Intent

Ian wants a web client good enough to test the backend **the way a member would use it**:
sign in, find a community, read and post, answer events, run a forum, moderate — through the
product's own screens, against a real Muster server. Not an endpoint console.

Today the client talks to the server only for server connections, accounts and sessions,
discovery (indexers) and the realtime socket (`app/src/services/http/createHttpServices.ts`).
Every other service is the mock (`app/src/mocks/mockServices.ts`), spread underneath.

## Goals

- Each feature area's screens read and write the real server in live mode (`VITE_API_MODE=http`).
- Realtime events keep what's on screen current, as they already do for mock data.
- Where the screens were built on assumptions the server doesn't share, follow the server
  (API.md "Frontend alignment" table).
- Every area is usable end to end against the dev stack (`scripts/dev-start.sh`).

## Non-goals

- Desktop (Tauri) work, backend changes, interconnect (focus decision 2026-12-10). A backend gap
  found while wiring is written down in the PR and worked around in the client, not fixed.
- Visual redesign. Screens change only as far as the server's model requires.
- Voice and video media (Backend 12/13 still in progress) — last, separately.
- Removing mock mode. Mock mode stays for UI work without a server.

## Anti-goals

- A screen that looks wired but silently shows mock data in live mode. In live mode an area is
  either real, or visibly "not available on this server yet" — never fake.
- Ids from one server leaking into calls to another.
- One giant PR. Each area lands on its own and is usable when it lands.

## Constraints

- One client, many servers: each server has its own accounts, session and socket
  (`serverAccess.ts`). Service contracts in `services/types.ts` take bare ids today.
- Server responses are untrusted input: validate shape before use, as `indexers.ts` does.
- CI: typecheck, vitest, build, `npm audit` must pass; oxlint/oxfmt are advisory.
- Commits unsigned (`--no-gpg-sign`); one branch and PR per area.

## Approaches considered

How does a call know which server owns the item it names?

- **A. Server-tagged ids — chosen.** The HTTP layer tags every id coming in from a server with its
  origin and untags on the way out. Screens and contracts stay as they are; ids survive reloads
  and deep links; mock mode keeps plain ids. Cost: one shared codec and the rule that every id
  field is tagged, enforced by tests.
- B. A lookup table (id → server) filled as responses arrive. Smaller change, but breaks on a
  fresh reload or deep link and grows without bound.
- C. An explicit server argument on every service method. Most explicit, but a refactor of every
  screen and hook before anything works.

Ian picked A, and the order below, on 2026-12-11.

## Design

### 1. Server-tagged ids

- Format: `<origin>|<serverId>`, e.g. `https://muster.example|01JH…`. `|` cannot appear in an
  origin. A codec module (`services/http/scopedId.ts`) exports `tag(origin, id)`, `untag(id)`
  → `{ origin, id }`, and `originOf(id)`. Untagging a malformed id throws an `ApiError`
  (`invalid_id`) rather than calling a guessed server.
- Server documents already use origin as their id (`Instance.id === origin`); unchanged. Fields
  that hold a server's origin (`Community.instanceId`, `Instance.id`) are **not** tagged: they
  are already server ids, and `useCapabilities`, `TitleBar`, `CommunityPanels`, `ChannelPanel`
  and the workspace registry use them as origins. The "every id is tagged" test exempts exactly
  these fields. *(Builder's call, 2026-12-11.)*
- Each area's adapter has a `fromWire` mapper per model that tags **every** id-bearing field
  (`id`, `channelId`, `authorId`, `communityId`, `replyToId`, `assigneeId`, `groupId`, …,
  including ids inside arrays and nested objects) and a validator that drops malformed items.
  Outgoing bodies untag every id they carry. Per-area tests assert that no bare server id
  survives mapping (walk the mapped object; every field named `id`/`*Id`/`*Ids` is tagged).
- Realtime frames are tagged the same way before they reach the app, using the origin of the
  socket they arrived on.
- Cross-server references are impossible by construction: a call whose ids name two different
  origins is rejected before any request.

### 2. Calls with no id: every signed-in server

`listMyCommunities()`, `listDirectChannels()`, `notifications.list()`, `calendar.listEvents()`,
`listTasks(null)` and `streaming.listLive()` name no item, so they ask **every signed-in server**
and merge the results (the rail already shows communities from several servers). They follow
`discovery.search`: a server that fails is left out and the rest still show; the whole query
fails only when every server failed. Left-out servers are reported alongside the result so the
screen can say "opsnet.eu didn't answer" instead of hiding it. Merged lists keep each server's
own order within the server and sort across servers by the field the screen sorts on
(newest first for DMs and notifications, start time for events). *(Builder's call.)*

### 3. "Me" per server

The current user differs per server. `identity.me(serverId?)` takes an optional server: the
title bar passes the active community's `instanceId`; without one it means the primary server.
A new `identity.meOn(serverId)` (or a `useMeFor(entityId)` hook
built on `originOf`) answers "is this author me?" for an item. Screens that compare author ids
with `me.id` (`ChatView`, `ChannelViews`, `EventEditorDialog`) switch to the per-item form.
`User.handle` = `username`; `User.instanceHost` comes from the connection, not the payload.

### 4. Where names come from

The API has no "look up users by id" route; user data comes from `/auth/me`, community
`GET …/members`, DM channels (`name` is the other participant's display name, `participantIds`)
and admin routes. So `identity.getUsers(ids)` is served by a **per-server user directory** in
the HTTP layer, filled from those responses (members lists are fetched per community when its
shell loads and cached with the community). Ids it doesn't know resolve to a placeholder user
("Unknown member") instead of failing. Messages whose author is a webhook or automation
(`authorId: null` with `webhook`/`automation: { name }`) carry that name in a new optional
`Message.authorName`, shown in place of a user; a deleted author (`authorId: null`, neither
set) shows "Deleted account". A batch user lookup route is noted as a backend gap, not built.
*(Builder's call.)*

### 5. Creating things that have no parent item

Creating a community, joining by invite, and personal events and tasks need a server. A shared
`ServerPicker` (one select, signed-in servers only, defaulting to the active community's server,
hidden when only one server is signed in) is built in PR 1 and reused in PR 5. Joining by invite
accepts the invite **link**, which names its server (the direct-connect probe already accepts
`https://host/invite/…`); a bare code uses the picker. *(Builder's call.)*

### 6. Live adapters replace mocks area by area

`createHttpServices` swaps one service (or method group) at a time from mock to HTTP. In live
mode, any method not yet wired throws `ApiError('not_available', …)` instead of returning
mock data; `QueryState` shows it as "Not available on this server yet". (This replaces today's
silent mock fallback in live mode — anti-goal above.)

Each adapter: thin functions over `createHttpClient` per origin, `fromWire` mappers, `Page`
handling where the API paginates, and error mapping (`code`, `fields` → form fields).

### 7. Order — one PR each, usable when it lands

1. **Plumbing + community shell:** scoped-id codec, not-available fallback, multi-server list
   merge, me-per-server, user directory, `ServerPicker`;
   communities (list, create, join by invite), groups, categories and channels, members.
2. **Messages:** list/paginate, send, edit, delete, react, pin, search, unread and mark-read,
   typing; realtime created/updated/deleted and `channel.read`.
3. **DMs and notifications:** direct channels, notification list/read/snooze,
   `notification.created`.
4. **Forums, files, emotes:** threads and posts (+ `forum.thread.*` events), attachments upload
   and display, media channels, emotes.
5. **Calendar, polls, tasks, availability, forms:** the alignment-table changes (per-occurrence
   RSVP with waitlist, server-expanded recurrence object with time zone, paginated polls, my-tasks
   route, UTC sparse availability, form `fields["answers.<id>"]` errors, `.ics` export).
6. **Documents:** tree, content with `baseRevision`, publish, revisions, comments; create, move,
   delete (new).
7. **Roles and moderation:** roles (rank rules, clone, group roles), overrides, applications,
   kick/ban/unban, audit log, nicknames, archive.
8. **Profile and security:** 2FA, identity keys, address tags for instance admins (where a
   screen exists or is small to add).
9. **Bots, webhooks, automations:** management screens (new; minimal, in community settings).
10. **Voice and video:** after Backend 12/13 settle; separate design.

Blogs, channel pages and levels ride along with the area whose screens show them; if a screen
doesn't exist, a minimal one is added in that area's PR.

### 8. Testing each PR

- Unit tests per adapter with a fake fetch (pattern of `indexers.test.ts`): mapping, tagging,
  pagination, error mapping.
- Component tests where a screen's behaviour changes (pattern of `DiscoverPanel.test.tsx`).
- Manual run against the dev stack: two accounts, the area's member flows, plus one realtime
  check across two browser windows. The PR description lists what was exercised.

## Left to the builder

- Module layout inside `services/http/` (one file per area is the expectation).
- Exact `QueryState` copy for "not available".
- How hooks find the per-item user (`meOn` vs hook), as long as screens stop comparing tagged
  ids to one global `me.id`.
- The exact shape for reporting left-out servers with a merged list.

## Backend gaps noted (not fixed here)

- No batch user lookup by id; names come from members lists and payloads (section 4).
- Whether an area splits into two PRs if it grows large.
