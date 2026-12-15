# Voice batched checks (voice 4) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The voice routing pass, the 15 s check and transmit starts work out permissions from one in-memory snapshot per community (a fixed number of queries), and one stuck community never delays another's 15 s check.

**Architecture:** `permissions::Snapshot` loads a community's owner, lock state, members, roles, held roles, overrides, channels and groups in one read-only repeatable-read transaction, optionally restricted to some users, and answers the same questions as `check_in_shared` in memory. The routing pass, `transmit::check`/`audience`, and `media::revoke` take a `&Snapshot` instead of querying per member. `rooms::reconcile_with` runs each community's work concurrently under a timeout.

**Tech Stack:** Rust 2024, tokio, sqlx/Postgres, axum.

**Spec:** docs/superpowers/specs/2026-12-15-voice-actor-checks-design.md, section "PR 4: batched checks". Plan reviewed by Ian (scratch plan-for-review.md, 2026-12-15).

## Global Constraints

- No change to the web client, the HTTP/WS API, or the database schema.
- Anti-goal: a batched answer that ever differs from the per-member check (`check_in_shared` / `channel_viewers`).
- Single-user request checks (`may_connect`, `may_send`) stay per request; transmit start uses a snapshot restricted to the speaker.
- DB tests only against muster_voice_test via testdb.sh; never print DATABASE_URL. Clippy `-D warnings`. Commits `--no-gpg-sign` with the Co-Authored-By line.
- Reconcile timeout: 10 s per community (inside the 15 s interval).

## Review Focus

1. Snapshot restricted to some users is asked about a user outside the set: must answer as "not allowed", never panic in release.
2. A community deleted or suspended between loads: snapshot answers false for every permission check (as `check_in_shared` does), while `views` (as `channel_viewers`) ignores the lock.
3. A channel moved between categories/groups: place comes from the snapshot's channel row, same as `decide`.
4. Timed-out community in reconcile: its in-flight actor job keeps running; nothing double-counts and the next pass retries.
5. Default role: held implicitly by every member; role-holder audience must include all members for a default role.

---

### Task 1: `permissions::Snapshot` with parity test

**Files:** Modify `server/src/permissions.rs` (snapshot + shared grants builder; tests module).

**Interfaces — Produces:**
- `pub struct Snapshot`; `pub enum Users<'a> { All, Only(&'a [Uuid]) }`
- `pub async fn Snapshot::load(conn: &mut PgConnection, community: Uuid, users: Users<'_>) -> sqlx::Result<Snapshot>`
- `pub fn allows(&self, user: Uuid, channel: Uuid, permission: Permission) -> bool` — exactly `check_in_shared(Scope::Channel, Need::Permission)` is Ok.
- `pub fn allows_here(&self, user: Uuid, permission: Permission) -> bool` — community scope.
- `pub fn views(&self, user: Uuid, channel: Uuid) -> bool` — exactly `channel_viewers` membership.
- `pub fn is_member(&self, user) -> bool`, `channel_kind(&self, channel) -> Option<&str>`, `has_role(&self, role) -> bool`, `has_group(&self, group) -> bool`, `role_holders(&self, role) -> Vec<Uuid>` (Only-loaded: among loaded users).
- Test-only per-community counter of `decide` calls: `#[cfg(test)] pub(crate) fn decides(community) -> usize`.

- [ ] Write parity test `snapshot_matches_check_in_shared` (DB, ignored): community with owner, default role, two group-scoped and community roles, user + role overrides at group/category/channel (allow and deny), a non-member, channels in and out of categories/groups. For every (user, channel, permission in ALL): `allows` == check_in_shared ok; `allows_here` == community-scope check; `views` == channel_viewers. Then suspend → all `allows*` false, `views` unchanged; then deleting → same. Also `Users::Only(&[a])` gives a's answers equal and others false.
- [ ] Run: fails to compile (no Snapshot). Implement. Run: passes.
- [ ] Commit.

### Task 2: routing pass and transmit use the snapshot

**Files:** Modify `server/src/voice/routing.rs`, `server/src/voice/transmit.rs`.

- `transmit::check(snapshot, ...)`, `audience(state, snapshot, ...)` (net monitors list still from DB, one query), `voice_channel_in_sight` → snapshot. `in_stream_channel`, net/role/group existence → snapshot.
- `pass` loads `Users::Only(voice users)` after reading voice states; channel view filter, speak/needs checks, may_speak, viewers (replacing per-channel `channel_viewers`) all from it. `routing::allowed` removed if unused.
- `start_for` loads `Users::Only(&[speaker])` inside the routing job; target-user membership via `is_member` (members always fully loaded as ids).

- [ ] Test `a_pass_decides_from_one_snapshot` (DB): community with 5 members in voice, one whispering to a role; run `sync`; assert `decides(community) == 0` and audiences unchanged. Red first (counter > 0).
- [ ] Implement; existing voice/whisper/net/moderation tests green.
- [ ] Commit.

### Task 3: revoke uses the snapshot

**Files:** `server/src/media/mod.rs` (`revoke`, `close_members_unless` may_stay closure).

- `close_members_unless` gets the member list, then one `Snapshot::load(Only(members))`, `allows_here(VoiceConnect)` per member. A load error keeps every member (as a check error does today).
- [ ] Test `revoke_decides_from_one_snapshot`: 3 media members, one loses voice.connect; revoke closes exactly that one and `decides == 0`. Red first; implement; commit.

### Task 4: reconcile per community, concurrently, with a timeout

**Files:** `server/src/voice/rooms.rs`, `server/src/media/mod.rs` (`revoke_community`), tests in `server/src/voice/mod.rs`.

- `reconcile_with(state, grace, timeout)` (callers updated; `reconcile` passes `GRACE`, `TIMEOUT = 10 s`). Per community: revoke, take-outs, ends, routing sync — as one future under `tokio::time::timeout`; all communities via `join_all`. Timeout logged `warn` with the community; sums returned.
- [ ] Test `a_stuck_community_does_not_hold_up_another` : arm `voice.reconcile.listed` for community A (never released), B has a member to take out; `reconcile_with(.., timeout 1 s)` returns within 5 s and B's member is out. Red first (hangs → test-side timeout), implement, commit.

### Task 5: carried-over fixes

- WHIP: `ingest_checked` takes the H.264-only decision as a future awaited inside the task after the guard. Test `a_broadcast_turned_on_during_publish_is_h264_only`: pause inside ingest after guard, turn broadcast on, release; offer without H.264 refused. Red first.
- `Speaking::take` drops entries older than `MAX_HOLD`. Test `take_drops_expired` (tokio paused time). Red first.
- [ ] Commit.

### Task 6: Postgres review and final checks

- [ ] EXPLAIN each snapshot query on the dev DB; confirm indexes on community_member_roles(community_id, user_id), permission_overrides(community_id, ...), channels(community_id). Note findings in the PR.
- [ ] Full suite `--include-ignored --test-threads=1`; lib DB `--ignored --test-threads=4` ×3; clippy; release build.
- [ ] Fresh Opus review of the branch; one fix pass; PR; merge when Graphify leaves only minor quibbles.
