# Voice PR 2: routing into each community's task — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Each community's routing pass and its transmissions (whispers, broadcasts) live in a task of their own, so one community's pass never waits on another's. The global `routing` mutex and `Passes` / `Running` go.

**Architecture:** A second `Actors` registry, in `voice::Server`, runs one routing task per community. Its state holds that community's transmissions. A pass runs inside the task and calls the media actor (PR 1) of the same community. The calls go one way only: nothing that runs inside a media actor awaits a voice task, because `resync` only queues. A shared `Queued` set merges pass requests: while a pass waits in the mailbox, further requests add nothing, and a request made while a pass is running queues exactly one more.

**Tech Stack:** Rust 2024, tokio, axum, sqlx/Postgres, mediasoup. Reuses `media::actors::Actors` from PR 1.

**Spec:** `docs/superpowers/specs/2026-12-14-voice-community-actor-design.md` ("Delivery" item 2)

## Global Constraints

- No change to the web client, the HTTP/WS API, the database schema or private calls (spec Goals).
- Behaviour unchanged apart from the per-community task. Any visible difference is a `Ruling:` and goes in the PR body under "Behaviour changes" (spec Anti-goals: no behaviour changes hidden in refactor PRs).
- Actors never await each other across communities. A voice task may await its own community's media actor. A media actor never awaits a voice task.
- Bounded mailboxes. A full mailbox answers 503 "Voice is busy, try again" to HTTP callers, and is logged and forgotten by background `resync`.
- `voice::sync(&state, community)` and `voice::reconcile_with` stay public and awaitable (spec Tests).
- Server tests run only against the `muster_voice_test` database. Take DATABASE_URL from `server/.env`, replace `/muster$` with `/muster_voice_test`, check the suffix with `case`, and never print it.
- Commits: `git -c commit.gpgsign=false`, ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. A `resync` made while its community's pass waits in the mailbox adds no second pass. One made while a pass is running queues exactly one more, which reads the newest state. (Tests: Task 1, coalescing.)
2. A `resync` refused because the mailbox is full is forgotten, so the next `resync` runs. A flag left stuck would stop that community's routing until restart. (Test: Task 1.)
3. A pass that panics or returns an error leaves the next request free to run. (Test: Task 1.)
4. A community whose pass is stuck on mediasoup does not hold up another community's `sync`. (Test: Task 1, red on main.)
5. Joining again ends a whisper started before, wherever it was held, as `transmissions.end(user)` does today. (Existing http whisper tests; Task 2 keeps the "anywhere" form for parity.)

---

### Task 1: Routing passes in a per-community task

**Files:**
- Modify: `server/src/media/mod.rs`: change `mod actors` to `pub(crate) mod actors`, make `MAILBOX` `pub(crate)`, and add the test-only `hold` (below).
- Modify: `server/src/voice/mod.rs`: delete `Passes`, `Running`, `routing: Mutex<()>` and their 3 tests. Add `Queued`, `queue_pass`, `routes: Actors<Routes>` and the new tests.
- Modify: `server/src/voice/routing.rs`: `resync` queues a pass through `queue_pass`. `sync` asks the task and awaits it. The pass body moves into `async fn pass(state: &AppState, community: Uuid, routes: &mut Routes) -> Result<()>` unchanged, minus the `_turn` lock.
- Modify: `server/src/voice/rooms.rs`: no change expected, since `sync` keeps its signature.

**Interfaces:**
- Consumes: `media::actors::{Actors, Refused}`: `Actors::new(capacity, idle: fn(&S) -> bool)`, `ask(key, impl for<'a> FnOnce(&'a mut S) -> BoxFuture<'a, R> + Send + 'static) -> Result<R, Refused>`, `keys()`.
- Produces:
  - `pub(crate) struct Routes` in `voice/routing.rs` (`Default`; empty in Task 1; Task 2 adds the transmissions). `fn is_idle(&Routes) -> bool`.
  - `#[derive(Clone, Default)] struct Queued(Arc<std::sync::Mutex<HashSet<Uuid>>>)` in `voice/mod.rs`, with `fn ask(&self, community) -> bool` (true when newly queued) and `fn take(&self, community)` (removes).
  - `fn queue_pass<S: Default + Send + 'static>(actors: &Arc<Actors<S>>, queued: &Queued, community: Uuid, pass: impl for<'a> FnOnce(&'a mut S) -> BoxFuture<'a, ()> + Send + 'static)`. It returns at once. Unless `community` is already queued, it spawns `actors.ask(community, job)`, where the job first calls `queued.take(community)` and then runs `pass`. On `Err(Refused::Busy)` it calls `queued.take(community)` and logs a warning.
  - `voice::Server { media, wake, routes: Arc<Actors<Routes>>, queued: Queued }`.
  - `#[cfg(test)] pub(crate) async fn hold(&self, community: Uuid, until: tokio::sync::oneshot::Receiver<()>)` on `Media`. It queues a job in `community`'s media actor that awaits `until`, and returns once the job is queued. It is built the same way as PR 1's `peek` and tests.

- [ ] **Step 1: Write the failing tests** in `voice/mod.rs` `mod tests`. Use `Actors<u32>`, where each pass does `*count += 1`. A `blocker` job on the same key holds the mailbox until released. The helper `settle(&actors, key) -> u32` asks for the count. Each test passes a fresh `Queued::default()`.
  - `resyncs_while_one_waits_run_one_pass`: blocker held; `queue_pass` ×3; release; `assert_eq!(settle, 1)`.
  - `a_resync_during_a_pass_runs_one_more`: the first pass waits on a signal (the job increments, then awaits). While it waits, `queue_pass` ×3; release; `assert_eq!(settle, 2)`.
  - `a_refused_resync_is_forgotten`: `Actors::new(1, ..)`; a held blocker plus one waiting filler, so the mailbox is full; `queue_pass` → Busy; release; `queue_pass` again; `assert_eq!(settle, 1)` (the filler adds 0).
  - `a_panicking_pass_leaves_the_next_to_run`: the first pass panics; `queue_pass` again; `assert_eq!(settle, 1)`.
  - `#[ignore = "requires a dedicated PostgreSQL test database"] a_stuck_community_does_not_hold_up_anothers_routing`:
    - Build `AppState::new(pool, Operator::new(opendal::services::Memory::default())?.finish(), Uuid::now_v7(), vec![]).await?.with_media(Some(media))`. `media` is `Media::start(Settings::new(127.0.0.1, None, 44500..=44599, 1))`, and the pool comes from `DATABASE_URL`.
    - `let (release, until) = oneshot::channel(); media.hold(a, until).await;`
    - Spawn `voice::sync(&state, a)` and sleep 50 ms.
    - `assert!(tokio::time::timeout(Duration::from_secs(1), voice::sync(&state, b)).await.is_ok())`.
    - `release.send(())`, then await the spawned pass.

- [ ] **Step 2: Run the red tests.** First add only `Media::hold` and the ignored test, on main's code, and run it:
  `cargo test --locked --lib voice::tests::a_stuck_community -- --ignored`, with DATABASE_URL set to the test DB.
  Expected: FAIL (timeout elapsed: B's `sync` waits on the global `routing` mutex held by A's pass). The 4 unit tests fail to compile until `queue_pass` exists, which is a compile red for new code.

- [ ] **Step 3: Implement.** Do the deletions and additions in the Files list. Build `routes` with `Actors::new(media::MAILBOX, Routes::is_idle)`.
  - `resync(state, community)`: `queue_pass(&server.routes, &server.queued, community, move |routes| async move { if let Err(e) = pass(&state, community, routes).await { warn!(...) } }.boxed())`. Keep the existing warning text.
  - `sync(state, community) -> Result<()>`: `server.routes.ask(community, move |routes| async move { pass(&state, community, routes).await }.boxed()).await`. Map `Refused::Busy` to `anyhow!("voice is busy")` and `Refused::Failed` to `anyhow!("voice routing pass failed")`, then flatten.

- [ ] **Step 4: Run the green tests.**
  `cargo test --locked --lib voice::` → all pass. `cargo test --locked --lib voice::tests::a_stuck_community -- --ignored` (test DB) → PASS. Then revert `voice/` to main and confirm the ignored test fails again; restore.

- [ ] **Step 5: Commit** `refactor(server): each community's routing pass runs in its own task`.

### Task 2: Transmissions in the community's task

**Files:**
- Modify: `server/src/voice/transmit.rs`: `Transmissions` (the `Mutex<HashMap>`) goes. Its map becomes `Routes.transmissions: HashMap<Uuid, Transmission>`. `current`, `end` and `start` become plain methods on `Routes` (`&mut self`; same expiry rule, `MAX_HOLD`).
- Modify: `server/src/voice/routing.rs`: the pass uses `routes.current(..)` and `routes.end(..)` directly. `Routes::is_idle` returns `transmissions.is_empty()`.
- Modify: `server/src/voice/mod.rs` (`Server` loses `transmissions`), `states.rs` (join, leave), `moderation.rs` (3 sites), `transmit.rs` (`start`, `stop`).

**Interfaces:**
- Consumes: Task 1's `Server.routes`, `Routes`.
- Produces, on `voice::Server`:
  - `async fn start_transmission(&self, community: Uuid, speaker: Uuid, target: Target) -> ApiResult<()>`. Busy maps to 503 "Voice is busy, try again"; Failed maps to 500.
  - `async fn end_transmission(&self, speaker: Uuid) -> Option<Uuid>`. It asks each running routes task in turn (`keys()`), skips refusals, and returns the community whose transmission it ended. This keeps today's `transmissions.end(user)`, which ended it wherever it was. Join, leave, moderation and `stop` all use it, for parity.

- [ ] **Step 1: Guard.** There is no new behaviour, so no new red test. The guard is the existing http whisper, broadcast, net, moderation and join tests, plus Task 1's tests. Ledger this as a `Ruling:`.
- [ ] **Step 2: Implement** as in the Files list. Every caller that used `server.transmissions.end(x)` now awaits `server.end_transmission(x)`, at the same point in its handler. In `join`, that is before the insert, as today.
- [ ] **Step 3: Verify.**
  - `cargo build --locked --all-targets`.
  - `cargo test --locked --lib`.
  - `cargo test --locked -- --ignored --test-threads=1` on the test DB → all pass.
  - `grep -rn "transmissions\.\(end\|start\|current\)\|Passes\|routing\.lock" src` → nothing outside `Routes`.
- [ ] **Step 4: Commit** `refactor(server): whispers and broadcasts live in the community's routing task`.

### Task 3: Full checks, review, PR

- [ ] `cargo fmt --check`. `cargo clippy --locked --all-targets -- -D warnings`: check the exit code itself, not through a pipe.
- [ ] Run `cargo test --locked --lib` and the whole ignored suite on the test DB.
- [ ] Fresh whole-branch Opus review, with this Review Focus and the ledger rulings. One fix pass for Critical and Important findings, each RED→GREEN.
- [ ] Push, then open the PR `refactor(server): each community's routing runs in its own task (voice 2/3)`. The body gets a "Behaviour changes" section (or "none"), and ends with the Claude Code line.
- [ ] Graphify merge bar. Answer every thread before calling the PR mergeable.
