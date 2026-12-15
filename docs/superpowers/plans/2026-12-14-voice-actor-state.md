# Voice PR 1: community state into its own actor — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every community's media room is owned by its own tokio task, so communities never wait on each other and
the global `Media.rooms` lock is gone; behaviour is otherwise unchanged.

**Architecture:** A small generic registry (`Actors<S>`) starts one task per community on first use, feeds it
boxed requests over a bounded `mpsc`, and stops it once its state is idle. `Media` keeps its public methods and
signatures (callers barely change); each method's body runs inside the community's actor. What is truly global
(workers, round-robin, per-worker router load, the id index) moves into a shared `Engine`.

**Tech Stack:** Rust, tokio, mediasoup, futures-util (already a dependency).

**Spec:** `docs/superpowers/specs/2026-12-14-voice-community-actor-design.md` (PR 1 of 3: "State into the actor").

## Global Constraints

- No change to the HTTP/WS API, the web client, the DB schema, or `calls.rs`.
- Behaviour unchanged: every existing test passes unmodified, except where a closure must become `move` /
  `'static` (Task 3).
- Actors never await another actor. No `std::sync::Mutex` held across an `.await`.
- Mailbox bounded at 256; a full mailbox answers `ApiError::unavailable("Voice is busy, try again")`.
- Server tests run only against `muster_voice_test` (from `/home/ian/Projects/muster/server/.env`, `/muster$` →
  `/muster_voice_test`, suffix asserted with `case`, never printed).
- `CARGO_TARGET_DIR=/mnt/tank/claude-vms/scratch/muster-voice-target`.
- Commits `git -c commit.gpgsign=false`, ending `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. A request that arrives while an actor is deciding to stop must not be lost (exit races the registry).
2. A caller that is cancelled (HTTP client gone) must not cancel the half-done mediasoup work: the actor finishes it.
3. Per-worker router load must stay right when a room is dropped by any path (tidy, close_member, close_transport,
   close_app, close_producer, route's cut-off).
4. The id index must never point a transport at a community whose actor no longer owns it (ownership rechecked
   inside the actor; stale index entries answer `not_found`).
5. `close_app`'s hold: a returning user either keeps their media or registers after the close finishes.

Items 1, 2 and 3 get tests in Tasks 1 and 2; 4 and 5 are covered by `media_signalling`,
`voice_media_ends_with_the_last_socket` and the whip `close_app` test, which must stay green.

---

### Task 1: Generic actor registry

**Files:**
- Create: `server/src/media/actors.rs` (declare `mod actors;` in `server/src/media/mod.rs`)

**Interfaces:**
- Produces:
  - `pub(crate) struct Actors<S>` where `S: Default + Send + 'static`
  - `pub(crate) fn new(capacity: usize, idle: fn(&S) -> bool) -> Actors<S>`
  - `pub(crate) async fn ask<R: Send + 'static>(&self, key: Uuid, request: impl for<'a> FnOnce(&'a mut S) -> BoxFuture<'a, R> + Send + 'static) -> Result<R, Refused>`
  - `pub(crate) fn keys(&self) -> Vec<Uuid>` (running actors)
  - `pub(crate) enum Refused { Busy, Failed }` (`Busy`: mailbox full; `Failed`: the request panicked)

Rules the implementation must keep (the tests pin them):
- Registry: `std::sync::Mutex<HashMap<Uuid, mpsc::Sender<Job<S>>>>`. `ask` takes the lock, `try_send`s, releases,
  then awaits the `oneshot`. A closed sender (actor gone) is replaced by a fresh actor and the send retried once.
- The actor runs each job to completion in its own task (`tokio::spawn`ed loop), wrapped in
  `AssertUnwindSafe(..).catch_unwind()`; a panic drops the answer (`Refused::Failed`) and the loop goes on.
- After each job, if `idle(&state)`: take the registry lock, `try_recv`; if empty, remove its own entry and end;
  if a job was waiting, run it and check again. (No job can slip in: sends happen under the same lock.)
- A dropped `ask` future does not stop the job.

- [ ] **Step 1: Write the failing tests** (in `actors.rs`, `#[cfg(test)] mod tests`, `#[tokio::test]`, state
  `Vec<u32>` for ordering tests, `u32` elsewhere; `idle = |s| s.is_empty()` / `|s| *s == 0`)
  - `one_key_runs_in_order`: two concurrent asks on key K, the first sleeps 20 ms then pushes 1, the second pushes
    2; a third ask returns the state: `assert_eq!(state, vec![1, 2])`.
  - `keys_do_not_wait_on_each_other`: an ask on A awaits a `oneshot` that is only released at the end of the
    test; `tokio::time::timeout(1s, ask on B returning 7)` → `Ok(Ok(7))`.
  - `a_panic_answers_failed_and_keeps_state`: set 5; an ask that panics → `Err(Refused::Failed)`; read → `5`.
  - `an_idle_key_stops_and_starts_fresh`: set 3 → `keys() == [K]`; set 0 → after the answer, `keys()` is empty;
    read → `0` (a fresh actor).
  - `a_full_mailbox_is_busy`: capacity 1; ask 1 blocks on a `oneshot` (spawned), ask 2 queued (spawned), ask 3 →
    `Err(Refused::Busy)`.
  - `a_dropped_caller_does_not_cancel_its_job`: start an ask that sleeps 20 ms then sets 9, drop it after 5 ms;
    read → `9`.

- [ ] **Step 2: Run them to see them fail**
  Run: `cd server && cargo test --locked --lib media::actors`
  Expected: compile errors (`Actors` not found).

- [ ] **Step 3: Implement `Actors<S>` as above.**

- [ ] **Step 4: Run them to see them pass**
  Run: `cargo test --locked --lib media::actors` → 6 passed. Run each test 20 times
  (`for i in $(seq 20); do cargo test -q --locked --lib media::actors || break; done`) → no failure.

- [ ] **Step 5: Commit** `feat(server): an actor registry, one task per key`

### Task 2: Shared engine, id index and worker load

**Files:**
- Modify: `server/src/media/mod.rs` (`Media`, `Rooms`, `Shard`, `room`, `place`, every `owners` use)

**Interfaces:**
- Produces:
  - `struct Engine { settings, workers, next: AtomicUsize, loads: Arc<std::sync::Mutex<Vec<usize>>>, index: std::sync::Mutex<Index> }`;
    `Media { _manager, died, engine: Arc<Engine>, rooms: Mutex<Rooms> }` for now (Task 3 removes `rooms`).
  - `struct Index { transports: HashMap<TransportId, (Uuid, Uuid)>, communities: HashMap<Uuid, HashSet<Uuid>> }`
    (member → communities they have a peer in). Methods: `add_transport`, `remove_transport`, `add_peer(user,
    community)`, `remove_peer(user, community)`, `transport(id) -> Option<(Uuid, Uuid)>`, `communities_of(user)`.
  - `Shard` gains a load guard: created via `Engine::router(worker) -> ApiResult<Shard>` which increments
    `loads[worker]`; `impl Drop for Shard` decrements it. `place` reads `loads` instead of counting all rooms.
  - `#[cfg(test)] pub(crate) fn loads(&self) -> Vec<usize>` on `Media`.
- `Rooms` keeps only `by_community`; every `rooms.owners` use becomes `engine.index`; every peer insert/remove
  site calls `add_peer` / `remove_peer` (tidy, close_transport, close_member, close_app, cut_off, place).

- [ ] **Step 1: Write the failing tests** (in `media/mod.rs` tests, alongside `spreads_over_workers`, using its
  engine setup with 2 workers and `with_router_peers(1)`)
  - `a_removed_room_frees_its_worker_load`: create a recv transport for two members in community C (two routers,
    `loads()` sums to 2); `close_member` both → `loads() == vec![0, 0]`.
  - `close_producer_looks_only_in_the_members_communities`: member M has a producer in C1; `close_producer(id,
    other_user)` → `not_found`; `close_producer(id, M)` → `Ok((C1, source))`.

- [ ] **Step 2: Run to see them fail**
  Run: `cargo test --locked --lib media::tests::a_removed_room media::tests::close_producer_looks`
  Expected: `loads` not found.

- [ ] **Step 3: Implement the split.** Index updates happen while `rooms` is held (it still is until Task 3).

- [ ] **Step 4: Run all media tests**
  Run: `cargo test --locked --lib media::` → all pass (the existing 7 + whip tests + 2 new).

- [ ] **Step 5: Commit** `refactor(server): media engine, id index and router load apart from the rooms`

### Task 3: Every community's room in its own actor

**Files:**
- Modify: `server/src/media/mod.rs`, `server/src/media/whip.rs` (`ingest`/`end_ingest` callers only if needed),
  `server/src/voice/routing.rs` (closures passed to `route` become `move` and own their data), `server/src/hls/mod.rs`
  only if it borrows across `Media` calls.

**Interfaces:**
- Consumes: `Actors<Option<Room>>` (Task 1; `idle = Option::is_none`), `Engine`/`Index` (Task 2).
- Produces (public signatures unchanged unless listed):
  - `Media { _manager, died, engine: Arc<Engine>, rooms: Actors<Option<Room>> }`; the `tokio::Mutex<Rooms>` and
    `Rooms` are gone. `room`/`place`/`cut_off`/`tidy` take `&Engine` and `&mut Option<Room>`.
  - Per-community methods run their body in `self.rooms.ask(community, move |room| async move { .. }.boxed())`.
  - Id-only methods (`owned`, `close_transport`, `produce`, `connect`'s lookup): community from
    `engine.index.transport(id)`, then ask that actor, which checks ownership again and answers `not_found` if the
    transport is no longer there.
  - `close_producer` / `set_layers`: ask each of `index.communities_of(user)` in turn until found.
  - `communities()` → `self.rooms.keys()`.
  - `route` and `consumers`: `may_know` and `receives` become `impl Fn(Uuid, Uuid[, Source]) -> bool + Send + Sync + 'static`.
  - `close_app`: calls `still_gone()` first (outside the actor), returns `false` on `None`, holds the hold until the
    actor's answer, then drops it. `H` needs no new bounds.
  - Refusals map to `ApiError`: `Busy` → `unavailable("Voice is busy, try again")`, `Failed` →
    `internal("voice request failed")`. Methods returning plain values (`members`, `senders`, `communities`,
    `placement`, `codec`, …) log `tracing::warn!` and return the default on a refusal.

- [ ] **Step 1: Write the failing test** (in `media/mod.rs` tests)
  - `a_dropped_request_still_finishes`: start `create_transport(C, alice, Recv, None)` and drop the future after it
    has been sent (`tokio::time::timeout(Duration::from_millis(1), ..)` then ignore); then `members(C)` eventually
    (poll up to 1 s) contains alice — the half-done work completed rather than being cut off. On main this is red:
    the dropped future releases the lock mid-create, so alice may never be added. If it happens to pass on main,
    keep it as a guard and say so in the ledger (it proves the property, not the change).

- [ ] **Step 2: Run to see it fail** (or record that it passes on the old code)
  Run: `cargo test --locked --lib media::tests::a_dropped_request_still_finishes`

- [ ] **Step 3: Move every `Media` method body into its community's actor; delete `Rooms` and the mutex; adjust
  `routing.rs` closures.**

- [ ] **Step 4: Run the whole server suite**
  ```bash
  cd server && export CARGO_TARGET_DIR=/mnt/tank/claude-vms/scratch/muster-voice-target
  export DATABASE_URL=$(grep '^DATABASE_URL=' /home/ian/Projects/muster/server/.env | cut -d= -f2- | sed 's#/muster$#/muster_voice_test#')
  case "$DATABASE_URL" in */muster_voice_test) ;; *) echo wrong-db; exit 1;; esac
  cargo test --locked --lib
  cargo test --locked --test http -- --ignored --test-threads=1 voice_ media_ whip_ private_call realtime
  ```
  Expected: lib all pass; every listed integration test passes (`voice_measure_routing` included).

- [ ] **Step 5: Commit** `refactor(server): each community's media room runs in its own task`

### Task 4: Full checks and PR

- [ ] `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked --lib`,
  `cargo test --locked -- --ignored --test-threads=1` (whole suite, muster_voice_test) → all 0 / pass.
- [ ] `grep -n "rooms.lock\|Mutex<Rooms>" server/src` → no matches.
- [ ] Fresh Opus review of the branch (superpowers:executing-plans "Final Review"), one fix pass.
- [ ] Push `feat/voice-actor-state`; `gh pr create --base main` titled
  `refactor(server): each community's voice runs in its own task (voice 1/3)`; body links the spec and lists what
  moved and what did not, ending with the Claude Code attribution line. Then the usual Graphify merge bar.
