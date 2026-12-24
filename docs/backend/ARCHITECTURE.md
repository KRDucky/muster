# Muster server architecture

Muster is an independently self-hosted server. Each instance owns its accounts,
communities and content, and works on its own. There is **no live federation** yet: no federated identities, cross-instance
message delivery or content synchronization. The optional discovery indexer (Backend 11) only lists public
metadata that an instance chooses to publish, and clients can always connect to
a server directly by URL. Optional interoperability between instances
("Interconnect") is in progress, in [INTERCONNECT.md](INTERCONNECT.md).
The opt-in read-only ActivityPub discovery preview and future public federation
capability are tracked separately in [ACTIVITYPUB.md](ACTIVITYPUB.md).

The design target is a small VPS: about 1 GB RAM and one vCPU for the core
server and PostgreSQL. That is a benchmark goal, not a measured result.

API conventions live in [API.md](API.md); TLS and reverse proxies in
[DEPLOYMENT.md](DEPLOYMENT.md); dependency licensing in
[LICENSING.md](LICENSING.md).

## Shape: a modular monolith

One Rust binary (`server/`) serves the HTTP API, the realtime WebSocket and the
embedded admin WebUI. PostgreSQL is the only required service. There is no
message broker, cache server or search engine: PostgreSQL provides storage,
transactions, full-text search and (if ever needed) `LISTEN/NOTIFY`. Presence and
realtime fan-out are in memory, because the initial architecture is a single
server process.

Separately deployable components exist only where independence is the point:

| Component | Required | Why separate |
| --- | --- | --- |
| `server/` | yes | The instance. |
| PostgreSQL | yes | System of record. |
| Object storage (filesystem or S3-compatible, via OpenDAL) | yes (filesystem by default) | Large binary objects stay out of the database. |
| `muster-indexer` (Backend 11) | no | A second binary built from `server/`, with its own process and its own PostgreSQL database. Run by whoever operates a directory; instances work without it and call it only when their operator lists it in `MUSTER_DISCOVERY_INDEXERS`. It shares the `api` conventions, so it is not a separate crate. |
| coturn | no, only for private P2P calls behind restrictive networks | Relays P2P calls (Backend 13). Voice and video channels go through the media engine inside `server/` (mediasoup, below). |
| MediaMTX | no | Not needed for OBS: the server takes OBS over WHIP itself (`MEDIA.md` §12). Still a candidate for RTMP ingest or a large-audience tier. |

## Module boundaries

`main.rs` only parses the command line, loads configuration, connects
PostgreSQL and storage, and calls `muster_server::app(state)`;
`bin/muster-indexer.rs` does the same for `discovery::app(state)`. Everything else
is in the library crate, so every route can be tested in-process
(`server/tests/http.rs`).

| Module | Owns | May depend on |
| --- | --- | --- |
| `api` | HTTP conventions only: error type, `Json`/`Query`/`Path` wrappers, client address, pagination, default headers | — |
| `auth` | Credentials, password hashing, sessions, the `Authenticated`/`InstanceAdmin` extractors, login rate limiting, auth routes | `api` |
| `users` | Account records and account field validation | — |
| `audit` | The administrative audit log, written in the same transaction as each change | — |
| `registration` | Registration policy, invites, applications, `POST /auth/register` | `api`, `auth`, `users`, `audit`, `invite_code` |
| `keys` | Client-held Ed25519 identity keys: challenges, sign-in, registration, an account's keys, and the owner confirmation (password or key signature) for sign-in changes | `api`, `auth`, `registration`, `invite_code`, `metadata` |
| `steam` | Steam sign-in (OpenID 2.0 with a loopback return address): sign in, register, link, password and key recovery, and the administrator's sign-in methods | `api`, `auth`, `audit`, `keys`, `registration`, `invite_code` |
| `instance` | Instance identity settings, their admin API and the opt-in public manifest `/.well-known/muster`, including recruiting communities | `api`, `auth`, `audit`, `registration`, `metadata`, `communities` |
| `capabilities` | `GET /api/capabilities`: reports what feature modules are mounted and how they are configured | `api`, feature modules |
| `admin_web` | Embedded instance-admin WebUI and its API | `api`, `auth` |
| `config`, `db`, `storage`, `health`, `bootstrap` | Process setup, migrations, OpenDAL operator, probes, first-admin CLI | — |
| `rate_limit` | The in-memory fixed-window limiter and client address bucketing | — |
| `metadata` | Rules for public instance and community metadata (name, tag, description, language, tags, registration policy, recruitment), shared by `instance`, `communities` and `discovery` | — |
| `permissions` | The community permission catalog and `check`, the only community authorization path | `api`, `auth` |
| `communities` | Communities, roles (including group roles), membership, community invites, bans, recruitment and applications, game groups, channel categories, channels, permission overrides, the community audit log, and the instance-admin community actions | `api`, `auth`, `audit`, `metadata`, `invite_code`, `outbound`, `permissions` |
| `invite_code` | Random invite codes and their stored hashes, for instance and community invites | `api` |
| `realtime` | The WebSocket hub (`GET /api/v1/realtime`): first-frame authentication, bounded per-connection queues, closing sockets when sessions end (via a PostgreSQL `LISTEN` on a trigger), and presence | `api`, `auth`, `permissions` |
| `messages` | Channel messages: send, list, edit, delete, pin, idempotent sends, incoming webhooks, and their realtime events | `api`, `auth`, `communities`, `invite_code`, `metadata`, `permissions`, `rate_limit`, `realtime` |
| `discovery` | The `muster-indexer` application: directory API (instances and their recruiting communities), manifest fetching, refresh, blocklist. Not mounted by `app()` | `api`, `config`, `rate_limit`, `metadata`, `outbound` |
| `bots` | Bot accounts: their management API, tokens, and adding them to communities | `api`, `auth`, `communities`, `permissions`, `users` |
| `automations` | Automations: their management API, trigger matching for the outbox, and running them on their creator's authority | `api`, `auth`, `communities`, `messages`, `permissions`, `webhooks` |
| `webhooks` | Outgoing webhooks: their management API, the transactional outbox and event envelope, Standard Webhooks signatures, and the delivery task | `api`, `auth`, `communities`, `outbound`, `permissions` |
| `outbound` | The HTTP client for addresses others chose (manifests, Discord templates, later webhooks), with the SSRF controls: public addresses only, checked when names resolve and for IP literals; no proxies or redirects; timeouts | — |

Planned modules follow the same pattern, one module per feature area, each
exposing a `router()` that `app()` merges:

| Planned module | Milestone | Depends on |
| --- | --- | --- |
| `messages`, continued (DMs, forums, reactions, search, unread, typing, notifications) | 06 | `communities`, `permissions`, `realtime` |
| `files` and `content` (uploads, emotes, documents, blogs) | 07 | `storage`, `permissions` |
| `planning` (calendar, polls, forms, tasks, XP) | 08 | `communities`, `permissions` |
| `voice` (rooms, tokens, routing rules; see MEDIA.md) | 12–13 | `permissions`, `realtime` |
| `streams` (what is live in stream channels; external players from an origin allowlist; MEDIA.md §15) | 13 | `permissions`, `media` |
| `hls` (HLS broadcast: live members of broadcast channels published to MediaMTX over RTSP; MEDIA.md §17) | 13 | `media`, `voice`, `permissions` |
| `calls` (private 1:1 calls, peer to peer: ringing, signalling relay, TURN credentials; MEDIA.md §14) | 13 | `messages`, `realtime` |

Rules:

1. Dependencies point downward in the tables above. No cycles. A feature module
   never reaches into another feature module's tables; it calls that module's
   public functions.
2. `api` contains no domain logic.
3. Every route that takes `State<AppState>` and touches private data takes
   `Authenticated` or `InstanceAdmin`, and calls `permissions` for anything
   scoped to a community. Authorization is never done in the client and never
   reimplemented inline in a handler.
4. Modules expose a `router()` and add their feature name to
   `capabilities::FEATURES` in the same change, never before.
5. A module disabled by instance configuration (Backend 04) mounts no routes
   and starts no background tasks.

## Permission model (implemented in Backend 03)

This is the contract Backend 03 implements. It matches the frontend's
`Role.permissions: string[]`.

- **Two scopes, kept separate.** *Instance administration* is the
  `is_instance_admin` flag: accounts, instance settings, the admin WebUI. It
  grants **no** community permissions: an instance administrator cannot read a
  community's channels, join it silently, or manage its roles, members or
  channels unless the community gives them a role like anyone else.
  *Community permissions* come only from membership and roles.
- **The instance administrator's community actions** are the minimum needed
  to run an instance (decided 2026-12-03): list every community with metadata
  only, suspend and restore a community, delete a community, and transfer its
  ownership to any active account (for orphaned communities or abuse). Each is
  a separate route under `/api/v1/admin/communities`, recorded in the instance
  audit log and in the community's own audit log, so members see what the
  instance did. A suspended community can be viewed and left by its members;
  nothing in it can be changed and nobody can join.
- **Permissions are named strings**, `area.action` (`messages.send`,
  `messages.manage`, `members.kick`, `roles.manage`, `channels.manage`,
  `voice.speak`, `voice.whisper`, `voice.broadcast` …). The server owns the
  list; unknown names are rejected. Storage format is Backend 03's choice.
- **Resolution** for a member, a permission and a channel:
  1. The community owner has every permission. Ownership changes only through
     an explicit, audited transfer.
  2. Start from the union of the member's community roles, including the
     implicit everyone role.
  3. Add the member's roles in the channel's game group, if any. Group roles
     apply only inside their group and hold only channel-scoped permissions.
  4. Apply group overrides, then category overrides (for a channel in a
     category; Backend 09), then channel overrides. Each level has three
     steps, each applying its allows and then its denies: the default role's
     override; then the overrides of the member's other roles active here
     (between two of them, deny beats allow); then the member's own override.
     A later step beats an earlier one and a more specific level beats a less
     specific one, so "hidden from everyone, shown to Squad" is a default-role
     deny plus a Squad allow. (Refined from "role overrides first, deny beats
     allow within a level" during increment 2: with the default role inside the
     role step, that common setup was impossible.)
  5. In a channel, without `channels.view` the channel does not exist for the
     member (`404`), whatever else they hold. Only channel-scoped permissions
     (`channels.view`, `channels.manage`, and later message and voice
     permissions) can appear in group roles and overrides; community-wide
     permissions cannot be changed per group or channel.
- **Hierarchy.** Roles are ordered. A member can only assign, edit or remove
  roles positioned below their own highest role, and can only moderate members
  whose highest role is below theirs. Nobody can grant a permission they do not
  hold, and nobody can switch off a permission they do not hold. Assigning,
  removing or deleting a role counts as granting or revoking its permissions. The owner
  cannot be kicked, banned or demoted, and must transfer ownership before
  leaving. Role 0 is the default role every member holds; members with only
  that role outrank nobody.
- **One function decides.** `permissions::check(conn, community, user, need)`
  is the only authorization path, used by REST handlers, realtime subscriptions
  and media token issuance alike. Its tests cover escalation, inheritance,
  conflicting overrides and ownership transfer.
- **Non-members see nothing private.** Private community resources return
  `404` to non-members (see API.md).

## Storage contract (Backend 07; `files`, `messages::attachments`)

- Files go through the OpenDAL `Operator` in `AppState`: the filesystem by
  default, S3-compatible when configured. Code never assumes which.
- Object keys are generated by the server (`objects/<uuidv7>`). Uploaded file
  names are display metadata only and never touch a path. This rules out path
  traversal and name collisions by construction.
- Metadata lives in PostgreSQL: owner, scope (community, channel, message),
  size, SHA-256, server-detected content type, the client-supplied name and
  type (kept for display, never trusted), and timestamps.
- Private by default. Downloads go through an authorized API route that checks
  the object's scope with `permissions`; there are no public bucket URLs unless
  an instance explicitly opts in for public assets such as branding.
- Uploads and downloads stream with bounded memory, enforce size limits and
  quotas before accepting bytes, and support HTTP range requests for media.

## Media engine (Backends 12–13)

Media runs **inside the Muster server**: mediasoup's C++ workers, controlled
in-process through the `mediasoup` Rust crate (`server/src/media`). Ian
decided this on 2026-12-07 from the Backend 12 benchmarks (`MEDIA.md` §9),
replacing the first design, in which Muster was only the control plane for
a separate LiveKit server that it drove with tokens, its RoomService API
and webhooks. That design shipped in PRs #72–#80 and was removed in
Backend 13.

- `media` owns the workers, one router per community, every member's
  transports, producers and consumers, and the signalling API. The engine
  holds every handle, so closing a transport closes what runs on it.
- `voice` decides who may connect, who is in which channel and who hears
  whom, using `permissions`; that logic never depended on the engine. It
  applies the result through `media::Media::route`: every listener has a
  paused consumer of every microphone in a channel they can view (and of
  anyone they have heard by whisper or net), and routing resumes exactly
  the ones they may hear, pausing before resuming. Clients never create
  consumers, so client-side selection is never authorization.
- `voice::rooms::run` closes the transports of members who may no longer
  connect, every 15 seconds and at once when nudged.
- `media::whip` takes OBS and other WHIP clients, when the owner turns it
  on: a member's stream key starts their screen share on a transport of
  its own, which their API calls cannot reach, routed like one from the
  app (`MEDIA.md` §12).
- Media health is in `/health/ready` (`media`) and the `media.webrtc`
  capability (`media.whip` with OBS ingest).

Native capture, audio processing (Opus in-band FEC and the jitter buffer
included) and hotkeys belong to the clients, not the server. Private 1:1
calls go peer to peer with TURN (Backend 13).

## Milestone dependencies

```
01 contracts ──┬─> 02 accounts & auth hardening
               ├─> 03 communities & permissions ─┬─> 05 realtime ──> 06 messaging & forums
               │                                 ├─> 07 files & content
               │                                 ├─> 08 calendar & productivity
               │                                 └─> 09 community administration
               ├─> 04 instance config & capabilities ──> 10 discovery indexer
               └─> 11 media proof of concept ──> 12 media orchestration (also needs 03, 05)
```

02, 03, 04 and 11 can proceed independently once 01 is merged. 11 needs real
hardware and network conditions for credible measurements.
