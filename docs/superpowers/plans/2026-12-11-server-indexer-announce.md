# Server announces itself to discovery indexers — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A server with `MUSTER_DISCOVERY_INDEXERS` set submits its `MUSTER_PUBLIC_URL` to those indexers at startup, daily, and whenever public listing changes.

**Architecture:** A new `server/src/announce.rs` holds the setting's parser, one submission (`submit`), and the scheduling loop (`run_with`), which takes the listing check as a closure so it is testable without a database. `run(state, indexers)` wraps it with the real database read. `put_settings` wakes the loop through a `tokio::sync::Notify` in `AppState` when `publicListing` changes.

**Tech Stack:** Rust (pinned 1.100.1), axum, tokio, reqwest via `outbound::client`, sqlx/PostgreSQL.

**Spec:** `docs/superpowers/specs/2026-12-11-server-indexer-announce-design.md`. Indexer contract: `docs/backend/API.md` "Discovery indexer".

## Global Constraints

- `MUSTER_DISCOVERY_INDEXERS`: comma-separated `https://` origins (scheme, host, optional port, nothing else); empty = off. Errors name the variable.
- Set without `MUSTER_PUBLIC_URL`: log a warning at startup, announce nothing.
- Submission: `POST <indexer>/api/v1/directory/instances` with JSON `{ "url": "<public origin, no trailing slash>" }`.
- Timing: first announcement 30 s after start (if listing is on); every 24 h while listing is on; immediately on a `publicListing` change either way; a failed indexer retried after 1 h.
- Requests only through `outbound::client(user_agent, allow_local)` and `outbound::check` (HTTPS, public addresses, no redirects, 10 s).
- Results go to the log only (`tracing`): info for listed/removed, warn for refused/failed, naming the indexer.
- Server tests: `cargo test --locked` (unit), `cargo test --locked -- --ignored` (PostgreSQL, `DATABASE_URL`). `cargo fmt --check` and `cargo clippy --locked --all-targets -- -D warnings` stay clean. Commits `--no-gpg-sign`, ending `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. Listing turned on and then off within a minute: the indexer answers a resubmission within a minute of its last check with the cached entry (`200`, no fetch), so the server would stay listed for up to 6 h. Expected: removal still happens soon. The loop re-submits once after 2 minutes when listing is off and the answer was "listed". Pinned in Task 2.
2. One indexer down or slow must not delay or block the others. Pinned in Task 1 (`submit` returns `Failed`) and Task 2 (the others still get their submission).
3. The listing check failing (database down) must not end the loop: it logs and tries again after the retry delay. Pinned in Task 2.
4. An indexer given with a trailing slash (`https://index.example/`) and one without both submit to `/api/v1/directory/instances` exactly once. Pinned in Task 1.
5. A `publicListing` PUT that doesn't change it (e.g. only the name changed) must not submit. Pinned in Task 3.

---

### Task 1: Setting and one submission

**Files:**
- Create: `server/src/announce.rs` (`#[cfg(test)] mod tests` inside)
- Modify: `server/src/lib.rs` (`pub mod announce;`), `server/src/config.rs` (field `discovery_indexers: Vec<reqwest::Url>` read from `MUSTER_DISCOVERY_INDEXERS`)

**Interfaces:**
- Produces:
  - `pub fn parse_indexers(value: Option<&str>) -> anyhow::Result<Vec<reqwest::Url>>`
  - `#[derive(Debug, PartialEq, Eq)] pub enum Outcome { Listed, Removed, Refused(String), Failed(String) }`, where `Refused` carries the indexer's error `code` (or the HTTP status if there's no body) and `Failed` a short transport reason.
  - `pub async fn submit(client: &reqwest::Client, allow_local: bool, indexer: &reqwest::Url, public_url: &reqwest::Url) -> Outcome`

- [ ] **Step 1: Write the failing tests** (`#[tokio::test]`, fake indexer = axum `Router` on `127.0.0.1:0` recording each request's path and JSON body; client = `outbound::client("muster-test", true)`, `allow_local = true`):
  - `parses_indexer_origins`: `parse_indexers(Some(" https://a.example , https://b.example:8443 "))` → two URLs; `None` and `Some("")` → empty; `Some("http://a.example")`, `Some("https://a.example/path")` and `Some("https://a.example?q=1")` → `Err` whose message contains `MUSTER_DISCOVERY_INDEXERS`.
  - `submits_the_public_origin`: fake answers `201`; `submit(.., indexer, "https://muster.example.org")` → `Outcome::Listed`; the fake saw path `/api/v1/directory/instances` and body `{"url":"https://muster.example.org"}`; an answer of `200` → `Listed` too.
  - `submits_once_with_or_without_a_trailing_slash`: the same fake given as `http://127.0.0.1:P` and as `http://127.0.0.1:P/` → each call records exactly one request at `/api/v1/directory/instances`.
  - `reads_the_indexers_answer`: `422 {"code":"not_published"}` → `Removed`; `422 {"code":"verification_failed"}` → `Refused("verification_failed")`; `429` with no body → `Refused("429")`.
  - `reports_an_unreachable_indexer`: an address with nothing listening → `Failed(_)`; with `allow_local = false` and an `http://127.0.0.1` indexer → `Failed(_)` without a request.
- [ ] **Step 2: Run** `cd server && cargo test --locked --lib announce`. Expected: does not compile (module missing).
- [ ] **Step 3: Implement** `parse_indexers` (split on `,`, trim, skip empties; each must parse, be `https`, have a host, and have path `/`, no query, fragment or credentials) and `submit` (`indexer.join("api/v1/directory/instances")`, `outbound::check` first, JSON body with the public URL's origin as `Url::origin().ascii_serialization()`). Read the config field in `Config::from_env`.
- [ ] **Step 4: Run** `cargo test --locked --lib announce` and `cargo clippy --locked --all-targets -- -D warnings`. Expected: PASS, no warnings.
- [ ] **Step 5: Commit** `feat(server): MUSTER_DISCOVERY_INDEXERS and submitting this server to an indexer`.

### Task 2: The announcement loop

**Files:**
- Modify: `server/src/announce.rs`

**Interfaces:**
- Consumes: `submit`, `Outcome` (Task 1).
- Produces:
  - `#[derive(Clone, Copy)] pub struct Timing { pub first: Duration, pub every: Duration, pub retry: Duration, pub recheck: Duration }` with `Timing::DEFAULT` = 30 s / 24 h / 1 h / 2 min.
  - `pub async fn run_with<F, Fut>(client: reqwest::Client, allow_local: bool, indexers: Vec<reqwest::Url>, public_url: reqwest::Url, timing: Timing, changed: Arc<tokio::sync::Notify>, mut listing: F)` where `F: FnMut() -> Fut`, `Fut: Future<Output = anyhow::Result<bool>>`. It never returns.

Behaviour per wake (after `first`, after `every`/`retry`/`recheck`, or on `changed.notified()`): read `listing()`.
- On `Err`: warn, and wake again after `retry`.
- Submit to each indexer when listing is on, or when the wake came from `changed`. Submitting while listing is off is what removes the server.
- Log each outcome.
- The next wake is the shortest that applies: `recheck` if listing is off and an indexer answered `Listed`; `retry` if any indexer `Failed` or the listing check failed; `every` if listing is on; otherwise wait only for `changed`.

- [ ] **Step 1: Write the failing tests**, using millisecond timings (`first` 10 ms, `every` 10 s, `retry` 50 ms, `recheck` 50 ms), a fake indexer counting submissions, and `listing` reading an `Arc<AtomicBool>`. Spawn `run_with` and abort it at the end of each test.
  - `announces_after_start_when_listed`: listing on → one submission within 200 ms.
  - `stays_quiet_when_not_listed`: listing off, no `changed` → no submission after 200 ms.
  - `announces_a_change_either_way`: listing off; set on and `notify_one()` → a submission; set off and `notify_one()` → another one (the fake answers `422 not_published` to the second).
  - `rechecks_a_removal_the_indexer_ignored`: listing off, the fake answers `200` (cached entry); `notify_one()` → a second submission arrives within ~100 ms (`recheck`), and none after the fake answers `422 not_published`.
  - `one_failing_indexer_does_not_stop_the_others`: indexers = [nothing listening, fake]; listing on → the fake gets its submission, and the dead one is retried (a second submission reaches the fake only because of `retry` → the fake sees ≥ 2 within 200 ms).
  - `survives_a_failing_listing_check`: `listing` returns `Err` on its first call and `Ok(true)` afterwards → a submission within 200 ms.
- [ ] **Step 2: Run** `cargo test --locked --lib announce`. Expected: the new tests fail to compile (`run_with` missing).
- [ ] **Step 3: Implement** `run_with` with `tokio::select!` over `tokio::time::sleep_until(next)` and `changed.notified()`. Submissions run one indexer after another (`submit` is bounded by the 10 s timeout).
- [ ] **Step 4: Run** `cargo test --locked --lib announce` and clippy. Expected: PASS.
- [ ] **Step 5: Commit** `feat(server): announce to indexers at start, daily and on listing changes`.

### Task 3: Wiring — state, settings change, startup

**Files:**
- Modify: `server/src/lib.rs` (`AppState`: `listing_changed: Arc<tokio::sync::Notify>`, `pub fn listing_changed(&self) -> Arc<Notify>`), `server/src/instance.rs` (`put_settings`), `server/src/announce.rs` (`pub async fn run(state: AppState, indexers: Vec<Url>)`), `server/src/main.rs` (spawn)
- Test: `server/tests/http.rs` (`#[ignore = "requires a dedicated PostgreSQL test database"]`, same harness)

**Interfaces:**
- Consumes: `run_with`, `Timing` (Task 2).
- Produces: `AppState::listing_changed()`, `AppState::public_url()` (the parsed URL, if any; add it if only `public_origin` is kept), `announce::run(state, indexers)`, `announce::run_timed(state, indexers, timing)` (used by the test).

- [ ] **Step 1: Write the failing test** `announces_when_public_listing_changes`:
  - Fake indexer as in Task 1.
  - `Harness::build_with(..)` with `with_public_url(Some("https://muster.example.org"))` and `with_local_outbound()`.
  - Spawn `announce::run_timed(state, vec![fake], Timing { first: 10 ms, every: 1 h, retry: 1 h, recheck: 1 h })`.
  - PUT `/api/v1/admin/instance` as the admin with `publicListing: true` → the fake gets `{"url":"https://muster.example.org"}`.
  - PUT again with only `name` changed → no new submission within 200 ms (Review Focus 5).
  - PUT `publicListing: false` → one more submission.
- [ ] **Step 2: Run** `DATABASE_URL=… cargo test --locked --test http -- --ignored announces_when_public_listing_changes`. Expected: does not compile, then FAIL.
- [ ] **Step 3: Implement**:
  - In `put_settings`, read the current `public_listing` in the same transaction before the UPDATE (`SELECT public_listing FROM instance_settings FOR UPDATE`), and after commit call `state.listing_changed().notify_one()` when it differs.
  - `run` is `run_timed` with `Timing::DEFAULT`.
  - `run_timed` returns at once with `info` when `indexers` is empty, and with `warn` ("MUSTER_DISCOVERY_INDEXERS is set but MUSTER_PUBLIC_URL is not; not announcing") when there is no public URL. Otherwise it calls `run_with`, with the listing check `SELECT public_listing FROM instance_settings`.
  - In `main.rs`, spawn `announce::run(state.clone(), config.discovery_indexers.clone())` after the outbound settings are applied.
- [ ] **Step 4: Run** the test with the database, then `cargo test --locked` and clippy. Expected: PASS.
- [ ] **Step 5: Commit** `feat(server): wake the indexer announcement when public listing changes`.

### Task 4: Docs and deployment files

**Files:** `docs/backend/API.md` (Discovery indexer intro: "Instances never call it" → "Instances call it only when their operator lists it in `MUSTER_DISCOVERY_INDEXERS` (see DEPLOYMENT.md)"; Instance settings: note that changing `publicListing` notifies those indexers), `docs/backend/DEPLOYMENT.md` (env table row and a short "Listing in an indexer" paragraph), `deploy/muster.env.example` (`# MUSTER_DISCOVERY_INDEXERS=https://index.servebeer.xyz`), `deploy/compose.yml` (`MUSTER_DISCOVERY_INDEXERS: ${MUSTER_DISCOVERY_INDEXERS:-}`), `server/.env.example`.

- [ ] **Step 1:** Make the edits. `docker compose -f deploy/compose.yml config -q` with the required variables set must still pass.
- [ ] **Step 2:** Full verification: `cargo fmt --check`, clippy, `cargo test --locked`, `cargo test --locked -- --ignored` against a dedicated test database, and a dev server started with `MUSTER_DISCOVERY_INDEXERS=https://index.servebeer.xyz` and no public URL, to check it logs the warning and keeps serving.
- [ ] **Step 3: Commit** `docs: MUSTER_DISCOVERY_INDEXERS`, then the final review, push `feat/server-announce-indexers`, and open the PR.
