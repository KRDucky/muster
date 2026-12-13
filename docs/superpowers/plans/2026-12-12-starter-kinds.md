# Starter Kinds Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A new community can start as one of five kinds, each with a ready-made set of categories and channels, picked in a create dialog laid out like mockup C (a live preview of the channels it will start with).

**Architecture:** The server keeps the kinds as constant data in `server/src/communities/starter.rs`. `POST /api/v1/communities` accepts `kind` and inserts that kind's categories and channels in the same transaction. `GET /api/v1/communities/kinds` serves the same data, so the client preview never drifts from it. The web client's `CreateCommunityDialog` loads the kinds, shows cards and the preview, and sends `kind`.

**Tech Stack:** Rust (axum, sqlx, PostgreSQL); React 19 + TypeScript, TanStack Query, vitest + Testing Library.

**Spec:** `docs/superpowers/specs/2026-12-12-starter-kinds-design.md`

## Global Constraints

- Kind ids: `milsim`, `clan`, `friends`, `creator`, `blank`. If `kind` is absent or `blank`, the community is created exactly as today. An unknown kind gives `400 validation_failed` keyed `kind`.
- The channel layouts are the spec's table, verbatim:
  - Categories and channels follow the table order, with positions 0..n.
  - Every starter channel has `group_id` NULL.
  - Only the spec's three staff-only channels carry overrides, each a deny for the default role (`everyone`) and an allow for each role that keeps the permission.
  - Topics are empty.
- Creating a community writes no `channel.create` audit entries for its starter channels. Only `community.create` is recorded, as today.
- Server tests run only against the `muster_test` database (`DATABASE_URL` ending `/muster_test`), and every test calls `h.cleanup().await`.
- Commits use `--no-gpg-sign` and end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Checks: `cd app && npm run -s typecheck && npx vitest run && npm run -s build`, then `cd server && cargo clippy --all-targets -q`.

## Review Focus

(Six items; the first was added for the staff-only overrides.)

1. **A kind whose staff overrides name a role that the preset roles no longer include** (if someone renames a preset later). `lay_out` must fail loudly in the tests, not skip silently: the role lookup returns a Rust error when a name is missing.
2. **The second community on a one-community server.** If `single_community` refuses the create, no starter rows may be left behind: the insert happens after that check, inside the same transaction.
3. **Kinds that can't be loaded** (an older server answers 404 on `/communities/kinds`). The dialog must still create a community: it offers Blank only and shows a note.
4. **Creating fails after a kind is picked** (for example, a validation error on the tag). The selected kind and the typed fields must stay as they were.
5. **The milsim kind's `net` channel** must use the channel type the server accepts (`net`), and it must appear in the client's channel list without crashing an icon lookup.
6. **A double click on Create** must make only one community.

---

### Task 1: Server — kinds data, `kind` on create, `GET /communities/kinds`

**Files:**
- Create: `server/src/communities/starter.rs`
- Modify:
  - `server/src/communities/mod.rs`: add `mod starter;`, the route, `CommunityInput.kind`, and the call in `create`.
  - `docs/backend/API.md`: the community create section, plus the new route.
- Test: `server/tests/http.rs` (append)

**Interfaces:**
- Produces:
  - `pub(super) struct Kind { id: &'static str, name: &'static str, summary: &'static str, categories: &'static [StarterCategory] }`
  - `pub(super) struct StarterCategory { name: &'static str, channels: &'static [StarterChannel] }`
  - `pub(super) struct StarterChannel { kind: &'static str, name: &'static str, staff: Option<(Permission, &'static [&'static str])> }`: the restricted permission and the preset role names that keep it
  - `pub(super) const KINDS: &[Kind]`
  - `pub(super) fn find(id: &str) -> Option<&'static Kind>`
  - `pub(super) async fn lay_out(conn: &mut PgConnection, community: Uuid, kind: &Kind) -> Result<(), sqlx::Error>`
  - `GET /api/v1/communities/kinds` → `{ items: [{ id, name, summary, categories: [{ name, channels: [{ type, name }] }] }] }`. It needs a signed-in session and lists every kind, `blank` included (with empty `categories`).
- Display names and summaries:
  - `milsim`: "Milsim unit" / "Ops calendar, applications, squad voice"
  - `clan`: "Gaming clan" / "Chat, LFG, events, voice, clips"
  - `friends`: "Friends" / "Chat, voice, media"
  - `creator`: "Community or creator" / "Welcome, forum, stream, polls"
  - `blank`: "Blank" / "Start empty"

- [ ] **Step 1: Write the failing test** `starter_kinds_lay_out_new_communities`, with `Harness::new([127, 0, 9, 81])` and one admin account.
  - `GET /api/v1/communities/kinds` → 200. The ids are `["milsim","clan","friends","creator","blank"]`. `milsim`'s categories are `["Information","Operations","Voice"]`, and the Voice channels are `[{type:"net",name:"command net"},{type:"voice",name:"alpha squad"},{type:"voice",name:"bravo squad"}]`.
  - `POST /api/v1/communities {name:"Kind Unit", tag:"KU", kind:"nope"}` → 400 `validation_failed` with `fields.kind`.
  - `POST` with `kind:"milsim"` → 201. The community's channels (`GET {base}/channels`), sorted by (category position, position), give `(type,name)` exactly as in the spec's milsim row, with every `groupId` null.
  - `permission_overrides` for the operations channel: the `everyone` role denies `messages.send`, and Admin, Moderator and Officer each allow it. For the command net, the same with `net.transmit`. The `general` channel has no overrides.
  - A signed-in Member (default role only) gets 403 creating an event in operations, and a Moderator gets 201. Use the calendar's create-event route. Its categories (`GET {base}/categories`, or however the categories list is exposed) have the names `["Information","Operations","Voice"]`. `community_audit` for the community has no `channel.create` rows.
  - Delete that community the way other tests do between creations (or use a fresh Harness owner per kind if the harness is one-community), then `POST` with no `kind` → 201 and 0 channels.
  - `h.cleanup().await`.
- [ ] **Step 2: Run it and watch it fail.**
  - Run: `DATABASE_URL=…/muster_test cargo test -q --test http starter_kinds -- --ignored`
  - Expected: FAIL (the kinds route returns 404 or 405).
- [ ] **Step 3: Implement it.**
  - `starter.rs` holds `KINDS` per the spec table and `lay_out`. `lay_out` inserts `channel_categories` (id `Uuid::now_v7()`, position i) and then `channels` (category_id, type, name, topic '', position j, archived false). It calls neither the channel handler nor `record`. For a channel with `staff`, it looks up the community's role ids by name (`everyone` is the `is_default` role) and inserts `permission_overrides` rows with channel_id: deny `[perm]` on the default role, and allow `[perm]` on each named role.
  - In `mod.rs`, add `#[serde(default)] kind: Option<String>` to `CommunityInput`.
  - Resolve the kind in `validate`, or right after it: an unknown kind is a validation problem keyed `kind`, `blank` becomes `None`.
  - Call `starter::lay_out` after the roles are inserted and before `record(... "community.create" ...)`.
  - Route: `.route("/api/v1/communities/kinds", get(kinds))`.
- [ ] **Step 4: Document it in API.md,** under community create: the `kind` field, its five ids, the 400, and the `GET …/communities/kinds` shape.
- [ ] **Step 5: Run the test, then the full server suite.**
  - Expected: PASS. `cargo clippy --all-targets -q` is clean, and `cargo test -q -- --include-ignored` (on `muster_test`) passes everything.
- [ ] **Step 6: Commit** `feat(server): starter kinds for new communities`.

### Task 2: Client services — `listKinds`, `kind` on create

**Files:**
- Modify:
  - `app/src/types/models.ts`: add `CommunityKind`.
  - `app/src/services/types.ts:41`: the `createCommunity` input gains `kind?: string`, and add `listKinds(serverId: Id): Promise<CommunityKind[]>`.
  - `app/src/services/http/communities.ts:218`: send `kind`, and add `listKinds`.
  - `app/src/mocks/mockServices.ts:86`: the mock serves the same five kinds and creates the starter channels.
  - `app/src/hooks/queries.ts`: add `useCommunityKinds(serverId)` and the key `qk.communityKinds(serverId)`.
- Test: `app/src/services/http/communities.test.ts` (existing file pattern)

**Interfaces:**
- Produces:
  - `interface CommunityKind { id: string; name: string; summary: string; categories: { name: string; channels: { type: ChannelType; name: string }[] }[] }`
  - `listKinds(serverId)` validates each item with the shared guards. A channel whose type isn't in `CHANNEL_TYPES` is dropped, not thrown.
  - `useCommunityKinds(serverId: Id | undefined)` returns the query result.

- [ ] **Step 1: Write failing tests.**
  - `listKinds` maps a `{ items: [...] }` reply to `CommunityKind[]`, and drops a channel with an unknown type.
  - `createCommunity` sends `kind` in the POST body.
  - The mock's `createCommunity` with `kind:'friends'` makes 3 channels.
- [ ] **Step 2: Run them.**
  - `cd app && npx vitest run src/services/http/communities.test.ts`
  - Expected: FAIL.
- [ ] **Step 3: Implement.** If `net` is missing from the client's `CHANNEL_TYPES` or from `CHANNEL_TYPE_META`, add it, with a radio icon and the label "Radio net".
- [ ] **Step 4: Run the tests.**
  - Expected: PASS, and typecheck is clean.
- [ ] **Step 5: Commit** `feat(web): community kinds in services`.

### Task 3: Create dialog — mockup C

**Files:**
- Modify: `app/src/features/communities/CommunityDialogs.tsx:43-100` (`CreateCommunityDialog`). Remove the "Start with a #general channel" checkbox and the `starter_failed` path, because the server lays channels out atomically now.
- Modify: `app/src/styles/global.css`: add `.mu-kind-grid`, `.mu-kind`, `.mu-kind[data-selected]` and `.mu-kind-preview`.
- Test: `app/src/features/communities/CommunityDialogs.test.tsx`

**Interfaces:**
- Consumes: `useCommunityKinds` and `createCommunity(serverId, { name, tag, description, kind })` from Task 2.
- Produces: the dialog's layout.
  - Server picker, then Name and Tag on one row, then Description.
  - Below those, two columns. Left: kind cards in a 2-column grid. Each card is a `button` with `aria-pressed`, a lucide icon picked by kind id, the name, and the summary. Right: "You'll start with", then each category name with its channels, each channel shown with its channel-type icon.
  - Milsim unit is selected by default. Under ~560px the columns stack.
  - Icons: `milsim` Crosshair, `clan` Gamepad2, `friends` Users, `creator` Megaphone, `blank` Square.

- [ ] **Step 1: Write failing tests.**
  - The dialog shows 5 kind buttons, and "Milsim unit" is pressed.
  - The preview lists "command net".
  - Clicking "Friends" changes the preview to exactly `general`, `media` and `hangout`.
  - Submitting sends `kind: 'friends'`.
  - With `listKinds` rejecting, only Blank shows, together with the note "Starter layouts aren't available from this server.", and submitting sends `kind: 'blank'`.
  - After a create error (tag problem), the picked kind and the fields keep their values.
- [ ] **Step 2: Run them.**
  - `npx vitest run src/features/communities/CommunityDialogs.test.tsx`
  - Expected: FAIL.
- [ ] **Step 3: Implement.** Create stays disabled while `busy`, which also covers the double click.
- [ ] **Step 4: Run the full web checks.**
  - typecheck, vitest and build all pass. Then look at the dialog in the browser in mock mode on port 1420, compare it with mockup C, and stop Vite afterwards.
- [ ] **Step 5: Commit** `feat(web): pick a kind when creating a community`.
