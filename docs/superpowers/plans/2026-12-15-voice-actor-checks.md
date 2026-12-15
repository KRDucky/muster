# Voice PR 3: checks into each community's task — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every check that guards a voice action runs inside the community's own task, right before the action, so the three check-then-act windows in the voice design close.

**Architecture:** Whispers, broadcasts and nets move from the shared `transmit::Transmissions` map into the community's routing task state (`Routes`), and start, end and the routing pass all touch them there. Media actions that create sending capability (transport create, produce, WHIP ingest) take a guard future that the media task awaits first, in the same job that acts. `media::revoke` and the 15 s check's take-out also run inside the media task. Task order stays one way: a routing task may await its media task; a media task only awaits the database.

**Tech Stack:** Rust 2024, tokio, axum, sqlx/Postgres, mediasoup. Reuses `media::actors::Actors` (PR 1) and `voice::queue_pass` (PR 2).

**Spec:** `docs/superpowers/specs/2026-12-15-voice-actor-checks-design.md` ("PR 3"), which follows `docs/superpowers/specs/2026-12-14-voice-community-actor-design.md`.

## Global Constraints

- No change to the web client, the HTTP/WS API, the database schema or private calls.
- No behaviour change beyond closing the windows. Any visible difference is a `Ruling:` and goes in the PR body under "Behaviour changes".
- A media task never awaits a routing task. Guards and take-outs run inside a media task and may await only the database and `state.realtime`.
- Starting a transmission on a full routing mailbox answers 503 "Voice is busy, try again" (`ask`). Ending one waits for room (`ask_waiting`), so an end is never lost.
- Race tests are library tests (`#[ignore = "requires a dedicated PostgreSQL test database"]`) using test-only pause points. Each is shown red by reverting the piece it guards, then green again (spec: red-green-revert).
- Server tests run only against the `muster_voice_test` database. Take DATABASE_URL from `server/.env`, replace `/muster$` with `/muster_voice_test`, check the suffix with `case`, and never print it. Run the ignored suite with `--test-threads=1` (pause points are process-wide).
- Commits: `git -c commit.gpgsign=false`, ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. Deadlock: nothing that runs inside a media task awaits a routing task (guards, `may_send`, `take_out`, revoke's check). A cycle here would freeze a community's voice. Check every new closure passed to `Media::on`.
2. A refused guard leaves nothing behind: no room, router, peer or owner entry from a create that was refused. (Test: Task 2 `a_refused_create_leaves_nothing`.)
3. An end is never lost: join, leave, move, mute, disconnect and `DELETE /voice/transmit` end the transmission even when the routing mailbox is full. (Task 1 uses `ask_waiting`; existing http whisper tests.)
4. Ordering: join and leave write the voice state first and end the transmission after the commit. (Test: Task 1 `a_whisper_started_during_a_move_ends`.)
5. Expiry is unchanged: a transmission past `MAX_HOLD` is gone at the next read, and a routing task holding only expired transmissions may stop. (Test: Task 1 `an_expired_transmission_is_gone`.)

---

### Task 1: Transmissions in the community's routing task (window 1)

**Files:**
- Create: `server/src/pause.rs`, declared in `lib.rs` as `pub(crate) mod pause;`.
- Modify: `server/src/voice/transmit.rs`: `Transmissions` goes. `Transmission` and its map move into `Routes`. The `start` handler body moves into `pub(super) async fn start_for(state: &AppState, speaker: Uuid, target: Target) -> ApiResult<()>` (validation, rate limit stays in the handler).
- Modify: `server/src/voice/routing.rs`: `Routes { transmissions: HashMap<Uuid, Transmission> }`; `pass` uses `routes` (no `_`).
- Modify: `server/src/voice/mod.rs` (`Server` loses `transmissions`), `states.rs` (join, leave), `moderation.rs` (3 sites).

**Interfaces:**
- Produces:
  - `pause::point(name: &'static str)` (async). Under `cfg(test)` it waits if a test armed `name`; otherwise an empty `#[inline(always)]` async fn. `#[cfg(test)] pause::arm(name) -> Armed`, `Armed { reached: oneshot::Receiver<()>, release: oneshot::Sender<()> }`; arming is one-shot.
  - On `Routes` (`&mut self`): `current(speaker, community) -> Option<Target>`, `end(speaker) -> bool`, `start(speaker, community, target)`, same `MAX_HOLD` expiry as today. `is_idle` is true when every transmission has expired.
  - On `voice::Server`: `async fn end_transmission(&self, speaker: Uuid) -> Option<Uuid>` asks every running routing task (`keys()`) with `ask_waiting` and returns the community it ended in; `#[cfg(test)] async fn transmitting(&self, speaker: Uuid) -> Option<Uuid>`.
  - `states::join_channel(state: &AppState, user: Uuid, channel: Uuid) -> ApiResult<VoiceState>`: the join handler's body after the rate limit.
  - Test fixture in `voice/mod.rs` tests: `seed(state: &AppState) -> anyhow::Result<Seeded>`, `Seeded { owner, community, a, b }`, inserting the minimum rows the migrations require for a user who owns a community with two voice channels `a` and `b`. The owner passes every permission check.

- [ ] **Step 1: Write the failing tests** in `voice/mod.rs` `mod tests` (ignored, test DB, `with_voice` with a fresh port range each):
  - `a_whisper_started_during_a_move_ends`: owner in `a` (`join_channel`). Arm `"voice.join.commit"`. Spawn `join_channel(owner, b)`; await `reached`. Spawn `start_for(owner, Target::Channel { channel_id: b })`; sleep 50 ms; `release`. Await both (both `Ok`). `assert_eq!(server.transmitting(owner).await, None)`.
  - `a_move_during_a_whisper_start_ends_it`: owner in `a`. Arm `"transmit.start.checked"`. Spawn `start_for(owner, Target::Channel { channel_id: b })`; await `reached`. Spawn `join_channel(owner, b)`; sleep 50 ms; `release`. Await both. `assert_eq!(server.transmitting(owner).await, None)`.
  - `an_expired_transmission_is_gone` (plain unit test on `Routes`): `start` with the clock past `MAX_HOLD` (use `tokio::time::pause` + `advance`); `assert_eq!(routes.current(s, c), None)` and `assert!(routes.is_idle())`.
- [ ] **Step 2: Place the pause points** in today's code: `"voice.join.commit"` right before `tx.commit()` in join; `"transmit.start.checked"` after `check` returns `Allowed`, before recording. Run `cargo test --locked --lib voice::tests::a_ -- --ignored --test-threads=1` on the test DB. Expected: both window tests FAIL (still transmitting).
- [ ] **Step 3: Implement.**
  - `start_for`: everything from reading `voice_states` to recording runs in one `server.routes.ask(community, ..)` job, where `community` comes from a first read of `voice_states` (409 "Join a voice channel first" if none). Inside the job read the voice state again and answer the same 409 if it is gone or now in another community. Then the server-mute check, `check`, `pause::point("transmit.start.checked")`, `routes.start(..)`. Map `Refused::Busy` to 503 "Voice is busy, try again" and `Refused::Failed` to 500. Then `resync`.
  - join: drop the `end` before the insert; after `tx.commit()` call `server.end_transmission(user)` and `resync` the community it returns if that differs from both the old and new community. Leave: `remove` first, then `end_transmission`. Moderation's 3 sites and `stop` await `end_transmission` where they called `end`.
- [ ] **Step 4: Run green.** The two window tests and `an_expired_transmission_is_gone` PASS. Revert only the join ordering (end before the insert): `a_whisper_started_during_a_move_ends` FAILS; restore. Then `cargo test --locked --lib` and the http whisper, broadcast, net and moderation tests in `tests/http.rs` (`-- --ignored --test-threads=1`) PASS.
- [ ] **Step 5: Commit** `fix(server): whispers start and end in the community's routing task`.

### Task 2: Media actions check inside the media task (window 2)

**Files:**
- Modify: `server/src/media/mod.rs`: `create_transport`, `produce` and `revoke`; the `create_transport` and `produce` handlers.
- Modify: `server/src/media/whip.rs`: `publish` and `Media::ingest`.

**Interfaces:**
- Consumes: `pause::point`, `Seeded`, `with_voice` (Task 1).
- Produces:
  - `pub(crate) type Guard = BoxFuture<'static, ApiResult<()>>`. `Media::create_transport(.., guard: Guard)`, `Media::produce(.., guard: Guard)`, `Media::ingest(.., guard: Guard)` await `guard` as the first thing inside their `on` job, before `place` or anything else, then `pause::point("media.transport.checked")` in `create_transport`.
  - `pub(crate) fn may_connect(state: AppState, community: Uuid, user: Uuid) -> Guard` (today's `allowed` check) and `pub(crate) fn may_connect_and_send(state: AppState, community: Uuid, user: Uuid, source: Source) -> Guard` (`allowed` then `voice::may_send`).
  - `pub(crate) async fn open_transport(state: &AppState, user: Uuid, community: Uuid, direction: Direction, rtp_capabilities: Option<RtpCapabilities>) -> ApiResult<WebRtcTransport>`: the handler's body; the handler only builds its response from it.
  - `Media::close_members_unless(&self, community: Uuid, may_stay: Arc<dyn Fn(Uuid) -> BoxFuture<'static, Result<bool>> + Send + Sync>) -> Result<usize>`: in one job, for each peer awaits `may_stay` and closes those answering `false` (body as `close_member`). `revoke` calls it per community with the `voice.connect` check; a failure to decide stays an error.
  - Handlers no longer call `allowed` before these three actions; `capabilities`, `consumers`, `connect` and `close_*` keep it.

- [ ] **Step 1: Write the failing tests** in `media/mod.rs` `mod tests` (ignored, test DB):
  - `a_kick_during_transport_create_closes_it`: seed; arm `"media.transport.checked"`; spawn `open_transport(owner, community, Send, None)`; await `reached`. `UPDATE communities SET status = 'suspended' WHERE id = community`; spawn `revoke(&state)`; sleep 50 ms; `release`; await both. `assert!(!media.members(community).await.contains(&owner))`.
  - `a_refused_create_leaves_nothing`: seed; suspend first; `open_transport` → `Err` with a 4xx status; `assert!(media.members(community).await.is_empty())` (no peer, so no owner entry or router was made for it).
- [ ] **Step 2: Red.** Place the point in today's handler path between `allowed` and `create_transport`, add `open_transport` as a pure extraction, run: the kick test FAILS (owner still a member).
- [ ] **Step 3: Implement** as in Interfaces.
- [ ] **Step 4: Green**, then revert by moving the guard back before `on` in `create_transport`: FAILS; restore. `cargo test --locked --lib` and the media and WHIP tests in `tests/http.rs` (`--ignored --test-threads=1`) PASS.
- [ ] **Step 5: Commit** `fix(server): transports and producers are checked in the community's media task`.

### Task 3: The 15 s check takes out inside the media task (window 3)

**Files:**
- Modify: `server/src/media/mod.rs` (`with_members`), `server/src/voice/rooms.rs` (`reconcile_with`).

**Interfaces:**
- Produces: `Media::with_members<R: Send + 'static>(&self, community: Uuid, act: impl FnOnce(HashSet<Uuid>) -> BoxFuture<'static, R> + Send + 'static) -> ApiResult<R>`: runs `act` inside the community's media task with who has a transport now. `reconcile_with` groups `joined_before` by community and, per community, takes out (`take_out`, unchanged) the ones `act` sees without media, after `pause::point("voice.reconcile.listed")`. The sync loop after it is unchanged.

- [ ] **Step 1: Write the failing test** in `voice/mod.rs` tests: `a_connect_waits_for_a_running_check`: seed; owner in `a` with `joined_at = now() - interval '1 hour'`; arm `"voice.reconcile.listed"`; spawn `reconcile_with(&state, Duration::ZERO)`; await `reached`; spawn `media::open_transport(owner, community, Send, None)`; sleep 100 ms; `assert!(!connect.is_finished())`; `release`; await both `Ok`.
- [ ] **Step 2: Red.** Point placed after today's `media.members(..)` read: FAILS (the connect finished while the check was paused).
- [ ] **Step 3: Implement** as in Interfaces.
- [ ] **Step 4: Green**, then revert to reading members outside the task: FAILS; restore. Existing reconcile tests (`tests/http.rs`, `--ignored --test-threads=1`) PASS.
- [ ] **Step 5: Commit** `fix(server): the voice check takes people out inside the community's media task`.

### Task 4: Full checks, review, PR

- [ ] `cargo fmt --check`. `cargo clippy --locked --all-targets -- -D warnings` (check the exit code itself, not through a pipe). `cargo build --locked --release` (pause points compile away).
- [ ] `cargo test --locked --lib` and the whole ignored suite on the test DB with `--test-threads=1`.
- [ ] `grep -rn "transmissions\.\(end\|start\|current\)\|Transmissions" src` → only inside `Routes`.
- [ ] Fresh whole-branch Opus review with this Review Focus and the ledger rulings. One fix pass for Critical and Important findings, each RED→GREEN.
- [ ] Push, open `fix(server): voice checks run inside each community's task (voice 3/3)`. Body: what changes, "Behaviour changes" (or none), tests with their red evidence, "Moved to PR 4" (batched checks, parallel 15 s check), ending with the Claude Code line.
- [ ] Graphify merge bar; answer every thread before calling the PR mergeable.
