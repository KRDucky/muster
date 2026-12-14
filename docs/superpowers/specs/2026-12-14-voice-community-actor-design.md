# Voice: one handler per community — design

Approved by Ian on 2026-12-14 (option 1, three PRs).

## Why

Ian's ask after #153 kept turning up voice races: "simplify the design or spread it out ... so you dont have
collisions". The voice code at e659a75 shares its state across every community and closes races one by one.
This design removes the shared state, so a community's voice work runs in order and races cannot happen.

## What is wrong today (e659a75)

- `Media.rooms` (`server/src/media/mod.rs:595`) is one `tokio::Mutex` over every community's `Room`. It is held
  across mediasoup awaits (create router, transport, produce, pipe, consume, pause, resume). A slow operation in one
  community stalls every other community, and a returning user's `register` (bounded by `RETURN_WAIT`).
- `voice::Server.routing` (`server/src/voice/mod.rs:37`) is one `tokio::Mutex<()>` held for a whole `sync` pass,
  DB reads included, so every community's pass waits behind any other's. `Passes` only coalesces per community.
- Check-then-act windows: a permission is read, other awaits happen, then the action runs.
  1. `transmit start` reads `voice_states`, awaits `check`, then inserts: a whisper started before a move continues
     from the new channel.
  2. `create_transport`, `produce` and WHIP `publish` check `allowed` / `may_send`, then act: a kick in between
     leaves the new transport or producer alive up to 15 s (next reconcile).
  3. `reconcile_with` reads `joined_before` and `members`, awaits, then `take_out` removes a user who just
     connected.
  4. `sync` computes from a `senders` snapshot, then `route` locks again; a change in between is routed by the old
     audience until the queued pass.

## Goals

- Each community's voice state is owned by one task that handles one request at a time.
- Communities never wait on each other.
- The checks that guard an action run inside the community's task, right before the action.
- No change to the web client, the HTTP/WS API, the database schema, or private calls.

Non-goals: a different language or media server; changing routing rules; moving workers or rooms between hosts.

Anti-goals: actors that await each other (deadlock); behaviour changes hidden inside the refactor PRs.

## Approaches considered

1. **One handler (actor) per community — chosen.** A tokio task owns the community's `Room`, transmissions and
   pass state, fed by an `mpsc` channel; callers get answers over `oneshot`. Checks run inside the actor, so the
   windows close rather than narrow.
2. One `tokio::Mutex` per community. Smaller; stops cross-community waits, but checks still run outside the lock,
   so the windows stay.
3. One actor for the whole server. No windows, but every community waits on every other again.

## Design

**Per community actor** (`voice::community` module, name is the builder's call):
- Owns the community's `Room` (routers, peers, pipes), its transmissions, and its routing pass.
- Started on first use, from a registry `HashMap<community, Sender>` behind a short `std::Mutex` that is never
  held across an await. Stops when its room is empty and idle; a later request starts it again.
- Requests are an enum; each carries a `oneshot` for its answer. The actor awaits mediasoup and the DB while
  handling a request: that only delays this community.
- A pass request while a pass runs, or is queued, is merged into one follow-up pass (replaces `Passes`).
- A panicking request is caught: its caller gets an error, and the actor keeps its room and goes on (as the
  `tokio::Mutex` does today, which a panic does not poison). A caller that gives up does not cancel its request:
  the actor finishes it, so no request is left half done.

**Shared, kept small:**
- mediasoup workers, and a short lock to choose a worker for a new router (load counts).
- The id index, used to send id-only requests to the right actor: transport id → (community, member) for
  `connect`, `produce` and `close_transport`, and member → communities for `close_producer` and `set_layers`
  (which look in that member's rooms only). Updated by actors; each actor checks ownership again itself.
- Unchanged: realtime `Hub`, `Calls` (private calls, no mediasoup), HLS `Broadcasts`, the 15 s `rooms::run`
  timer (it fans out a reconcile request to each actor).

**Across communities:**
- A `join` that changes community: the caller asks the old actor to remove the user (ends transmissions, closes
  media) and waits, then asks the new actor to add them. Actors never call each other.
- `end_media_unless_back`: asks each of the user's community actors in turn, under the existing `Hold`.

**Tests:**
- Existing voice and media tests stay. `voice::sync(&state, community)` and `voice::reconcile_with` stay public
  and awaitable: they send a request and wait for its answer.
- New red-green-revert tests for windows 1–3 (move during whisper start, kick during transport create, reconcile
  versus a fresh connect) land with PR 3.

## Delivery: three PRs, one at a time

1. **State into the actor.** `Room` and the `Media` methods that take a community run inside the actor; the global
   `rooms` lock goes. Behaviour unchanged; all tests green.
2. **Routing into the actor.** `sync` / `resync` / `tell` run in the actor; the global `routing` mutex and
   `Passes` / `Running` go. Transmissions move into the actor.
3. **Checks into the actor.** Transmit start, transport create, produce, WHIP publish and reconcile's take-out run
   their checks inside the actor; tests for windows 1–3.

## Left to the builder

Module and type names; the request enum's shape; the idle timeout for stopping an actor; channel capacity
(bounded, with backpressure answered as a 503-style error rather than an unbounded queue).
