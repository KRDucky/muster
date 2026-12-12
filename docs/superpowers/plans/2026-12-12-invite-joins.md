# Invite links that let people in; one community per server — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A community invite link creates an active account that is already a member; a server
holds one community, created by an admin; pending accounts are approved in one click and land in
the community; community applications can be decided in the web client on a live server.

**Architecture:** Registration's existing `inviteCode` also accepts community invite codes, reusing
the join path's locking and side effects through one shared admission helper. A public invite
preview feeds a client invite page. Community creation is gated by a single-community rule on
`AppState`. New admin approve/deny endpoints activate and admit in one transaction; the static
admin page gets buttons for them.

**Tech Stack:** Rust (axum, sqlx, PostgreSQL), static admin page (vanilla JS), React 19 + TS web
client, vitest.

**Spec:** `docs/superpowers/specs/2026-12-12-invite-joins-design.md` (approved 2026-12-12).
Branch `feat/invite-joins`.

## Global Constraints

- `docs/backend/API.md` is the contract: every behaviour change below updates it in the same task.
- Migrations: `server/migrations/NNNN_name.sql`, next is `0056`.
- Server tests: `server/tests/http.rs`, `#[ignore = "requires a dedicated PostgreSQL test database"]`,
  `let _serial = serial().await;`, end with `h.cleanup().await` (CI smoke test expects an empty
  instance). Run: `cd server && DATABASE_URL=<muster_test url> cargo test --test http -- --ignored <name>`.
  Never the dev DB.
- Same error for every unusable invite code at registration:
  `inviteCode`: "Invalid, expired or already used up".
- Copy: admin page buttons `Approve`, `Deny`; deny confirm `Deny <username>? Their account is disabled.`;
  invite page heading `You're invited to <community>`; 409 message
  `This server already has its community`.
- Web client: commits `--no-gpg-sign`, ending `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
  Gates: `cd app && npm run typecheck && npx vitest run && npm run build`.

## Review Focus

1. Two people registering at once with the last use of a community invite: exactly one gets in,
   the other gets the unusable-code error and no account is left behind — Task 1 test.
2. A community invite for a suspended or deleting community at registration: refused like a bad
   code, no account created — Task 1 test.
3. Approving a pending account on a server with zero or several communities: account activated,
   no membership guessed — Task 4 test.
4. Two admins creating the server's first community at once: one community — Task 3 test.
5. Invite page opened for a code that is used up: says so, never shows the sign-up form — Task 6 test.

---

### Task 1: Community invite codes at registration

**Files:** Create `server/migrations/0056_community_invite_signups.sql`; modify
`server/src/registration.rs` (`create_account`, `Registered`), `server/src/communities/invites.rs`
(extract admission), `server/src/steam/mod.rs`, `server/src/keys/mod.rs` (callers),
`server/tests/http.rs`, `docs/backend/API.md` (registration table).

**Interfaces:**
- Produces in `communities/invites.rs`:
  - `pub(crate) async fn lock_usable_invite(tx: &mut Transaction<'_, Postgres>, hash: &[u8]) -> Result<Option<(Uuid /*community*/, Uuid /*invite*/)>, sqlx::Error>` — community row `FOR UPDATE` (active, not deleting) then invite row `FOR UPDATE` (unrevoked, unexpired, uses left); the lock order `join` uses today.
  - `pub(crate) async fn admit(tx, instance_id: Uuid, community: Uuid, invite: Option<Uuid>, user: Uuid, via: &'static str) -> ApiResult<bool>` — inserts the member (`ON CONFLICT DO NOTHING`), and if inserted: `member.joined` webhook `("via", via)`, `uses + 1` when `invite` is `Some`, audit `member.join`. `join` is rewritten on these two.
- `create_account(tx, db, instance_id: Uuid, client, account, password_hash)` (new `instance_id` param). With a code: server invite first (`consume_invite`); if none, `lock_usable_invite`; if neither, the validation error. A community invite gives `active`; after the user row, `admit(.., Some(invite), user, "invite")`.
- Migration 0056: `ALTER TABLE users ADD COLUMN community_invite_id uuid REFERENCES community_invites(id) ON DELETE SET NULL;`
- `Registered` gains `#[serde(skip_serializing_if = "Option::is_none")] joined_community_id: Option<Uuid>` (JSON `joinedCommunityId`).
- `Policy::Closed` still refuses before any code is looked at.

- [ ] **Step 1: Failing tests** in `tests/http.rs`:
  - `community_invite_registers_an_active_member` — for each policy `invite`, `application`, `open`: register with a community invite code → 201, `status == "active"`, `joinedCommunityId == community`; `GET /communities/{id}/members` lists them; invite `uses == 1`; login works.
  - `community_invite_cannot_pass_closed_registration` — policy `closed` → 403 `registration_closed`, invite `uses == 0`.
  - `unusable_community_invite_creates_no_account` — revoked / expired / used-up code, and a code for a suspended community and for one in deletion: 422 with `inviteCode` "Invalid, expired or already used up"; no user row with that username.
  - `last_community_invite_use_goes_to_one_registration` — `max_uses: 1`, two concurrent registrations (`tokio::join!`): exactly one 201; the other 422; one member added.
- [ ] **Step 2: Run** them — Expected: FAIL (unknown code → 422 today).
- [ ] **Step 3: Implement** per Interfaces; migration; API.md registration table adds the community-invite column (spec table).
- [ ] **Step 4: Run** the four tests, then `registration_policies_and_invites`, `single_use_invite_is_used_once_under_concurrency`, `join_locks_the_community_before_the_invite` — Expected: PASS. `cargo clippy --all-targets -- -D warnings` clean.
- [ ] **Step 5: Commit** `feat(server): community invite links create active members`.

### Task 2: Invite preview

**Files:** Modify `server/src/communities/invites.rs`, `server/src/communities/mod.rs` (route), `server/tests/http.rs`, `API.md` (Invites).

**Interfaces:**
- `GET /api/v1/invites/{code}` (no auth): 200 `{ "communityName", "communityTag", "serverName", "registration": "<policy>", "usable": bool }`; unknown or malformed code → 404. `usable` false for revoked, expired, used up, or community not active/deleting. Rate limited with the same limiter as login (per client address).
- `serverName` from `instance::identity`.

- [ ] **Step 1: Failing test** `invite_preview_names_the_community` — usable code → 200 with name, tag and `usable: true`, no auth header; revoked code → `usable: false`; random 32-hex → 404.
- [ ] **Step 2–4** run (FAIL: 404 route), implement, run (PASS).
- [ ] **Step 5: Commit** `feat(server): public invite preview`.

### Task 3: One community per server, made by an admin; invites need trust

**Files:** Create `server/migrations/0057_invite_permission_default.sql`; modify `server/src/state.rs` (or wherever `AppState` lives), `server/src/communities/mod.rs` (`create`), `server/src/capabilities.rs`, `server/src/permissions.rs`, `server/tests/http.rs` (harness + tests), `API.md`.

**Interfaces:**
- `AppState.single_community: bool`, default `true`; `pub fn with_single_community(self, on: bool) -> Self` (for tests; no env var). The test harness `build_with` turns it **off** before `configure`, so existing tests keep creating communities freely; tests of this rule turn it on in `configure`.
- With it on, `create`: non-instance-admin → 403 `forbidden` "Only a server administrator can create the community"; serialise creations with `SELECT ... FROM instance_settings FOR UPDATE`; any row in `communities` (any status, including deleting) → 409 `community_exists` "This server already has its community".
- Capabilities gain `"singleCommunity": bool` and `"hasCommunity": bool`.
- `DEFAULT_ROLE_PERMISSIONS` drops `MembersInvite`. Migration 0057: `UPDATE community_roles SET permissions = array_remove(permissions, 'members.invite') WHERE is_default;`
- API.md: communities creation, default role permissions list, capabilities.

- [ ] **Step 1: Failing tests:**
  - `one_community_per_server_made_by_an_admin` (harness with `with_single_community(true)`): member create → 403; admin create → 201; second admin create → 409 `community_exists`; after suspending it still 409; capabilities `singleCommunity: true, hasCommunity: true`.
  - `first_community_is_created_once_under_concurrency`: two admins create at once → one 201, one 409.
  - `new_members_cannot_make_invites_by_default`: new community's default role lacks `members.invite`; a plain member's `POST …/invites` → 403; owner's → 201.
- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement.** Existing tests relying on members inviting by default (grep `members.invite` and invite-creating members in `tests/http.rs`) grant it explicitly through a role; record each in the ledger.
- [ ] **Step 4: Run** the new tests, then the full `cargo test --test http -- --ignored` — Expected: all PASS.
- [ ] **Step 5: Commit** `feat(server): one community per server, made by an admin; invites need trust`.

### Task 4: Admin approve and deny

**Files:** Modify `server/src/admin_web/users.rs`, `server/src/admin_web.rs` (routes), `server/tests/http.rs`, `API.md` (admin accounts).

**Interfaces:**
- `POST /api/v1/admin/users/{id}/approve` (instance admin): only for `status = 'pending'` (else 409). One transaction: status `active`; if the server has exactly one community with `status = 'active'` and not deleting, `admit(tx, instance_id, it, None, user, "approval")` (Task 1); audit `account.status.active`. 200 `{ "status": "active", "joinedCommunityId"?: id }`.
- `POST /api/v1/admin/users/{id}/deny`: pending only (else 409); status `disabled`; audit `account.status.disabled`; 200 `{ "status": "disabled" }`.

- [ ] **Step 1: Failing tests:**
  - `approving_a_pending_account_admits_them` — policy `application`, register → pending; admin approve → 200 with `joinedCommunityId`; they can log in and are a member.
  - `approval_without_one_community_only_activates` — zero communities, and two communities: approve → active, no `joinedCommunityId`, no membership.
  - `deny_disables_a_pending_account` — deny → login answers the disabled error; approving an active account → 409.
- [ ] **Step 2–4.** **Step 5: Commit** `feat(server): approve and deny pending accounts`.

### Task 5: Admin page buttons

**Files:** Modify `server/admin/app.js`, `server/admin/index.html`, `server/admin/style.css`.

**Interfaces:**
- Users table: a pending row shows its application message under the name and `Approve` / `Deny` buttons (Deny asks the confirm copy). They call Task 4's endpoints, then reload the list and the overview.
- Overview's pending count is a button that sets the status filter to pending and reloads.

- [ ] **Step 1:** Server test `admin_page_has_approve_buttons`: `GET /admin/app.js` contains `/approve` and `/deny` (the page is embedded; this pins the wiring) — run, FAIL.
- [ ] **Step 2: Implement**, run, PASS. Behaviour is verified in Task 8's walkthrough.
- [ ] **Step 3: Commit** `feat(admin): approve and deny buttons for pending accounts`.

### Task 6: Web client — invite page and sign-up with a community code

**Files:** Modify `app/src/lib/inviteLink.ts`, `app/src/services/types.ts` + `app/src/services/http/communities.ts` (preview), `app/src/services/http/serverAccess.ts` (register result), `app/src/features/communities/CommunityDialogs.tsx`, `app/src/features/servers/SignInDialog.tsx`, `app/src/app/App.tsx`; mock service for preview; tests alongside.

**Interfaces:**
- `communities.previewInvite(origin: string, code: string): Promise<InvitePreview>` with `InvitePreview { communityName: string; communityTag: string; serverName: string; registration: string; usable: boolean }`; 404 → rejects `not_found`.
- `inviteFromLocation(pathname: string, origin: string): { origin: string; code: string } | null` in `inviteLink.ts` — `/invite/<code>` on the page's own path, with the primary server's origin (`VITE_MUSTER_SERVER` or `location.origin`).
- On startup, App opens an `InviteDialog`-style join flow when `inviteFromLocation` matches (and replaces the URL with `/`):
  - `usable: false` → "This invite can't be used any more" only.
  - signed in on that server → `joinByInvite`, open the community.
  - signed out → heading `You're invited to <community>`, then the sign-up form with the code filled in (and a Sign in link for existing accounts, which joins after signing in).
- After a register result with `joinedCommunityId`, sign in and open that community.

- [ ] **Step 1: Failing tests:** `inviteFromLocation` cases (match, trailing slash, non-invite path); `the invite page says a used-up invite can't be used` (no sign-up form rendered); `a signed-out visitor sees the community and a filled sign-up form`; `registering with a community code opens the community joined`.
- [ ] **Step 2–4** (vitest + typecheck). **Step 5: Commit** `feat(web): invite links sign people up into the community`.

### Task 7: Web client — applications live; create hidden on single-community servers

**Files:** Modify `app/src/services/http/administration.ts` (+ test), `app/src/components/shell/CommunityRail.tsx` (+ test), capability types.

**Interfaces:**
- `createAdministration` gains `listApplications(communityId)` → `GET /communities/{id}/applications?status=pending` mapped to `MemberApplication` (`applicantName` = displayName, `submittedAt` = createdAt, `answers` = zip(questions, answers), `game`/`timezone` = ''), and `decideApplication(id, decision)` → `POST /communities/{cid}/applications/{aid}/approve|deny`, the community id remembered from the listing (tagged ids).
- Rail "Add a community": `Create community` hidden when the active server's capabilities say `singleCommunity && hasCommunity`.

- [ ] **Step 1: Failing tests:** `lists a community's pending applications`, `approves through the community's applications route`; `hides Create community on a server that has its community`.
- [ ] **Step 2–4.** **Step 5: Commit** `feat(web): decide community applications on a live server`.

### Task 8: Live walkthrough

- [ ] Build the server, run it and Vite against the dev DB; policy `application`. As alice (admin): make an invite in Weekend Wing; in a private window open `<server>/invite/<code>` → sign up → lands in Weekend Wing. Register a second account without a code → pending → admin page Approve → active (dev server has two communities: activated only, per spec). Try creating a third community as bob → refused. Screenshots to `/mnt/tank/claude-vms/artifacts/muster-invite-joins/`. Stop own processes. Remove the walkthrough's test accounts afterwards (they are created only for this).
