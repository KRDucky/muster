# Muster Interconnect — proposed architecture

**Status: Phase 1 in progress.** Only what is marked **Implemented** (or
**Exists today**, for what predates Interconnect) exists; the rest is the
approved direction. Muster has no live server-to-server activity delivery; see
[ARCHITECTURE.md](ARCHITECTURE.md). The separately approved optional public
ActivityPub capability is tracked in [ACTIVITYPUB.md](ACTIVITYPUB.md). Each phase starts only with explicit
approval, recorded in Weft. The exact API is in [API.md](API.md).

Interconnect is the working name for optional, selective interoperability
between independently hosted Muster instances. It is deliberately small: one
authoritative owner per resource, no replicated state, no consensus, no
mandatory central service.

## 1. Goals, non-goals and anti-goals

**Goals**

- Let people use communities, channels and media hosted on other instances,
  and let instances link up (alliances, shared channels, cross-instance
  friends and DMs), **without** changing how a standalone instance works.
- Every resource has exactly one authoritative owning instance, which decides
  its history, order, permissions, moderation, retention, media and deletion.
- Use established standards and maintained, permissively licensed libraries
  (see [LICENSING.md](LICENSING.md)). No custom cryptography or signature
  formats.
- Each capability can be turned on separately, per peer, by the local
  administrator, who keeps final authority.

**Non-goals**

- Matrix- or XMPP-style full federation. Optional public ActivityPub
  interoperability is a separate capability, not a replacement for native
  Interconnect or a way to access private communities.
- Replicating a resource's state to other instances, or merging histories.
- Ownership failover. If the owner is down, remote access to its resources is
  down.
- A global user directory, global usernames or a global ban list.

**Anti-goals** (failure even if it works)

- Any Muster-operated service becoming required: the indexer must never become
  a relay, an identity provider or a trust anchor.
- A standalone instance paying for Interconnect: new tables, background
  tasks, routes or configuration it must understand when Interconnect is off.
- A remote instance's claim (a SteamID, a username, membership, a ban) being
  acted on without the local instance verifying it or the local admin choosing
  to trust that peer for that capability.
- A broker, cache server or second database added for Interconnect alone.

## 2. Current architecture assessment

Reviewed at `main` `f68c4bd` (Backends 01–08 and 11 merged, 09 in progress).

| Area | Exists today | Interconnect readiness |
| --- | --- | --- |
| Instance identity | `instance_identity.id`: a UUIDv7 created on first start, stored in PostgreSQL, published in `/api/capabilities` and `/.well-known/muster`. | **Good base.** Stable, globally unique, survives an address change and a database backup/restore because it lives in the database. **Gaps at review time:** self-asserted (no key, so nothing proves it); no rotation (both closed by 1.1); restoring one backup onto two hosts clones the identity. |
| Instance address | `MUSTER_PUBLIC_URL`, optional; key sign-in and Steam need it. | Interconnect would require it. The address is a locator, not the identity, which is already how the code treats it. |
| Discovery | Opt-in manifest `GET /.well-known/muster` (404 unless `publicListing`); `muster-indexer` keyed by origin, treats `instanceId` as an untrusted claim; SSRF-controlled fetcher in `discovery::fetch`. | **Good.** The well-known endpoint already exists and the indexer already distrusts self-asserted data. **Gap:** "discoverable for peering" and "listed in directories" are one switch. |
| Capabilities | `/api/capabilities`: unversioned, additive-only, `apiVersions` plus `area.capability` feature names. | **Good.** The same pattern serves capability advertisement and version negotiation for peers. |
| User identity | `users.id` UUIDv7, immutable and internal. Authentication methods are separate tables: passwords, `user_keys` (client-held Ed25519 public keys, ≤10 per account), `user_steam_identities` (SteamID64 verified by this instance through Steam OpenID). | **Good.** Identity, authentication and authorization are already separate, and Steam is already a linked provider, not the identity. SteamIDs never leave the instance except to their owner. |
| Proof of key possession | Challenge signing over `muster-key-auth-v1\n<origin>\n<challenge>`, `verify_strict`, origin-bound so a server cannot relay another's challenge. | **Strong asset.** A user can already prove the same key to any instance without trusting any other instance. |
| Remote user references | None. Every author, member, role holder and DM participant is a foreign key to the local `users` table. | Remote people need a local row on the owning instance. The model in §5 gives them one (a guest account proven by their key), so no schema change is needed now. |
| Authorization | `permissions::check` is the single path; resources are community-scoped. | **Good.** Remote access becomes "a local (guest) account with a role", decided by the same function. |
| Ordering | Message ids are per-process UUIDv7 and define channel order. | **Matches** "the owner orders its resources". |
| Realtime events | JSON frames `{ "type": … }`, sent in memory after commit, best effort, no event ids; clients resync over REST. | Enough for clients talking to the owner directly. Not a server-to-server delivery mechanism (no ids, versions or durability). |
| Deletion | Hard deletes (`DELETE`, `ON DELETE CASCADE`). Community deletion gets a 7-day grace period (Backend 09). | Fine when nobody else holds copies. Replication would need tombstones; §5 avoids replication. |
| Media | Control plane only: the server issues short-lived room tokens and a descriptor `{ provider, url, token, expiresAt, … }` (Backends 12–13, planned). | **Good.** A remote user gets a token from the owning instance like anyone else; media never touches the indexer or another instance. |
| Outbound HTTP | Only the indexer's manifest fetcher (with SSRF controls). Backend 10 plans outgoing webhooks with HMAC-SHA256, retries and SSRF controls. | **Overlap** with future server-to-server delivery; see §3. |
| Dependencies | `ed25519-dalek`, `sha2`, `reqwest` (rustls) and `uuid` v7 are already in the tree. Licence policy requires narrow exceptions for copyleft dependencies. | Most primitives are present. The ActivityPub crate exception was separately approved after AGPL relicensing; XMPP (MPL-2.0) remains outside the policy. |

**Overall:** nothing in the current backend blocks Interconnect, and several
earlier decisions (client-held keys, origin-bound signatures, Steam as a
linked provider, the opt-in manifest, single-path authorization, UUIDv7
everywhere) are exactly what it needs.

## 3. Risks and what to do about them now

| # | Risk | When it bites | Recommendation |
| --- | --- | --- | --- |
| R1 | Backend 10 builds outgoing webhooks as one-off delivery code (in-memory retries, unversioned payloads, its own HTTP client). Interconnect would then need a second, incompatible delivery path. | Backend 10 (current sprint) | **Change now, at no extra scope** — see "Recommended during current development". |
| R2 | `/.well-known/muster` answers 404 unless the instance is publicly listed, so an instance cannot be peerable without appearing in directories. | Phase 1 | Defer. Add a separate, opt-in `interconnect` section or switch when Phase 1 is approved. Additive. |
| R3 | Instance identity is unproven; a restored backup on a second host clones it. | Phase 1 | Defer the key (additive migration). The backup rule is documented now in [DEPLOYMENT.md](DEPLOYMENT.md#backups), since the identity is already published. |
| R4 | Content tables reference local users only. | Phase 2 if remote users were mirrored by peers | Avoided by design (§5: remote people sign in to the owner with their own key as guests). Revisit only if server-side mirroring is ever chosen. |
| R5 | Hard deletes leave nothing to tell a copy to delete. | Only with replication | Avoided by design (no replication). |
| R6 | The same client key used on several instances links a person's accounts across them. | Already true for profiles used on several servers | Client concern: offer a per-instance key option. Decision D7 for the desktop client, not a backend change. |
| R7 | DMs require a shared community on one instance. | Phase 2 | Defer. Cross-instance DMs need their own policy (D-list below). |
| R8 | The leading RFC 9421 crate (`httpsig`, MIT) is still 0.0.x and labelled work in progress. | Phase 1 | Defer the choice to a Phase 1 spike; do not write our own. |

### Recommended during current development (needs approval: D2)

All of these are inside Backend 10's planned scope, so they change its shape,
not its size:

1. **Transactional outbox in PostgreSQL** for outgoing webhooks: the event row
   is written in the same transaction as the change; one background task
   claims due rows (`FOR UPDATE SKIP LOCKED`), delivers, and retries with
   exponential backoff and jitter up to a limit, then marks the delivery
   failed. No broker. The same table and worker can later carry signed peer
   notifications. Done: `webhooks::outbox` and `webhooks::deliver`
   (Backend 10).
2. **One versioned event envelope** for everything that leaves the server:
   `{ id (UUIDv7), type, version, occurredAt, instanceId, communityId?, resource: { kind, id }, data }`.
   Receivers deduplicate on `id`. This is what webhooks emit now and what
   Interconnect would emit later. Done: `webhooks::outbox::Envelope`.
3. **Webhook signatures per the Standard Webhooks specification**
   (HMAC-SHA256 over `id.timestamp.body`, headers `webhook-id`,
   `webhook-timestamp`, `webhook-signature`, a replay window). This is still
   the HMAC-SHA256 the card asks for, with a documented, widely supported
   header format instead of an ad-hoc one. Candidate crate: `standardwebhooks`
   (MIT), or `hmac` with the existing `sha2`. Done: `webhooks::signing`, with
   `hmac` (already in the tree through sqlx) and `sha2`.
4. **One SSRF-controlled outbound client**: move the resolver and address
   checks out of `discovery::fetch` into a shared module used by the indexer,
   webhooks, the Discord template fetch (Backend 09) and later Interconnect.
   Done: `outbound` (Backend 10).
5. **Extensible audit actor kind** (Backend 10 step 0): a text column with a
   `CHECK` list (`user`, `bot`, `webhook`, `automation`), so a later `peer`
   kind is one migration line.

Nothing else should change in current backend work for Interconnect's sake.

### Deferred (no work until the phase is approved)

Instance keys and rotation; signed server-to-server requests; a peer table and
trust policies; guest accounts for remote people; membership attestations;
linked channels; cross-instance friends, presence and DMs; cross-instance media
tokens; WebFinger; OpenAPI generation; tombstones and any replication.

## 4. Protocols and reusable components

### Existing federation protocols

| | Matrix | XMPP | ActivityPub | Thin Muster HTTPS (proposed) |
| --- | --- | --- | --- | --- |
| State model | Every participating server holds a full copy of the room; event graph plus state resolution. | A chat room (MUC) lives on one host; others relay to it. | Actors push activities to inboxes; eventual consistency. | One owner; clients talk to it directly; servers exchange small signed messages. |
| Fit with "one authoritative owner" | Poor — designed to avoid exactly that. | Good in concept (MUC is owner-hosted). | Poor for chat, voice and permissions. | Exact. |
| Rust library | `ruma` (MIT): types and signatures for the whole spec. | `xmpp-rs` / `tokio-xmpp`: **MPL-2.0, not allowed** in the server. | `activitypub_federation` (Lemmy): **AGPL-3.0, exception approved subject to verification**. | Existing crates: `ed25519-dalek`, `reqwest`, `serde_json`; candidate `httpsig` for RFC 9421. |
| Cost | Very high (state resolution, backfill, auth chains). | High (XML streams, s2s TLS/dialback, many XEPs). | Medium-high (JSON-LD, inbox/outbox, legacy signature drafts). | Low; grows per capability. |
| Reusable parts | Ideas only: server key publication with validity periods. | Ideas only: owner-hosted rooms. | Ideas only: inbox delivery with retries. | — |

Bridges to those networks stay possible later as separate processes, like
the media server, without shaping Muster's core.

### Candidate building blocks

| Function | Candidate | Library and licence | Assessment |
| --- | --- | --- | --- |
| Transport | HTTPS | `reqwest` + rustls (in tree) | Use as is, through the shared SSRF-controlled client. |
| Serialization | JSON | `serde_json` (in tree) | Use. |
| Server request authentication | RFC 9421 HTTP Message Signatures, Ed25519 | `httpsig` (MIT, 0.0.x, work in progress) | Preferred standard. Phase 1 spike decides whether the crate is mature enough; if not, re-evaluate alternatives rather than implement the RFC ourselves. |
| Body integrity | RFC 9530 `Content-Digest` (sha-256) | `httpsig` includes digest helpers; `sha2` in tree | Use with RFC 9421 (the digest is a covered component). |
| Cryptographic identity | Ed25519 | `ed25519-dalek` (in tree, `verify_strict`) | Use for instance keys too. |
| Signed statements carried by clients (membership attestations, key continuity) | JWS with EdDSA (RFC 7515, RFC 8037) | candidates `jsonwebtoken` (MIT) or `jose`-family crates | Decide in Phase 1/3 (D5). Alternative: reuse the existing plain-text signing format with a new domain line. |
| Discovery | `/.well-known/muster` (exists) | — | Extend additively. WebFinger only if `user@host` addressing is wanted (D8); the direct-client model does not need it. |
| Realtime | Existing WebSocket | — | Clients connect to the owner directly; no server relay. |
| Durable delivery | PostgreSQL transactional outbox | plain SQL | Build once in Backend 10 (R1). |
| Webhook signing | Standard Webhooks | `standardwebhooks` (MIT) | Backend 10 (D2). Not used between instances: peers use RFC 9421 with asymmetric keys so no shared secrets exist. |
| Media | WebRTC via the Backend 12 media server | — | Owner issues tokens; unchanged. |
| API description | OpenAPI / JSON Schema | e.g. `utoipa` (MIT/Apache-2.0) | Defer. Publish a JSON Schema for the event envelope and peer messages when Phase 1 starts; API.md stays the client contract. |

## 5. Proposed architecture: direct client access first

### The options

| Approach | How a shared channel works | Backend cost | Data duplication | When the owner is down |
| --- | --- | --- | --- | --- |
| **A. Direct client → owner** | The desktop client keeps a session with the owning instance and reads/writes the channel there; the other community's UI just shows it in place. | Lowest: the owner already has every needed route. | None. | Channel unavailable. |
| B. Server-to-server proxy | Server B forwards each request and realtime event between its users and server A. | High: a second API surface, relay traffic, B sees everything. | Transient. | Unavailable. |
| C. Selective replication | A pushes events to B, which stores a copy and serves it. | Highest: ordering, edits, deletes, tombstones, backfill. | Full. | Read-only copy (stale). |
| **D. Hybrid (A + small signed server messages)** | As A; servers exchange only trust data and small content-free notifications ("you have a friend request on instance X"). | Low. | None. | Unavailable; notifications queue in the sender's outbox. |

**Recommendation: D.** Clients talk to the owning instance for all content,
realtime and media. Server-to-server traffic is limited to what needs a
server: peer trust, capability negotiation, membership attestations and
notification pointers for people who are not connected. The desktop client is
already designed for several simultaneous server sessions (Client 02,
Frontend HTTP 02), and accounts already live in the client (decided
2026-12-03), so this follows the existing direction instead of adding a
second one.

### Resource ownership model

- The owning instance is the one whose database holds the resource. There is
  no other kind of ownership and no transfer between instances.
- A remote reference is `{ "instanceId", "origin", "kind", "id" }`. `instanceId`
  identifies; `origin` is a hint for where to reach it now. The `id` is never
  trusted to be unique across instances on its own.
- Remote instances may hold **references** (a linked-channel entry, a friend
  entry) and short-lived caches marked as caches, never authoritative copies.
- Deletion, moderation, retention and media are the owner's alone; a remote
  instance can only remove its own reference or stop trusting the owner.

### Identity and trust model

Approaches considered for proving who a remote person is:

| Option | Mechanism | Trust required | Assessment |
| --- | --- | --- | --- |
| 1. User key proof to the owner | The person signs the owner's challenge with their client key (exists today). The owner creates or finds a **guest account** bound to that key. | None in any other server. | **Recommended base.** Already implemented and origin-bound. |
| 2. Home-instance assertion | The person's home instance signs "user U on instance H". | Trust in H. | Use only for server-to-server notifications (friend requests, DM pointers), where the receiving instance has chosen to trust H for that capability. |
| 3. Membership attestation | Community B's instance signs a short-lived statement "the holder of key K is a member of community C with roles R", bound to the owner's origin; the client carries it to the owner of a shared channel. | Trust in B for that link only. | **Recommended** for shared channels: the owner learns membership without a server call per user, and the statement expires in minutes. |
| 4. Steam as a cross-instance anchor | Each instance verifies Steam itself through OpenID (exists today). | Steam only. | Allowed, always verified locally. An owner that requires Steam asks the guest to do Steam sign-in there. |
| 5. Central Muster identity provider | — | A Muster operator. | **Rejected** (anti-goal). |

Rules:

- **A SteamID64 from another instance is never accepted** for sign-in,
  linking, bans or recovery. At most it is display data, labelled unverified.
- Guest accounts are ordinary rows in `users` with a new kind (proposed for
  Phase 2): no password, sign-in only by key, always shown as guests with
  their home instance, and subject to the same bans, rate limits and
  `permissions::check` as anyone else.
- The local administrator can disable guests, restrict them to approved peers,
  and remove any guest at any time.

### Instance identity (Phase 1)

- **Implemented (1.1):** an Ed25519 **instance key** in `instance_keys`,
  created the first time an administrator turns Interconnect on, published with
  its id and status at `/.well-known/muster-interconnect` — a separate
  document from the directory manifest, so peering never lists an instance
  (D4). `instanceId` stays the identity; the key proves it; the origin locates
  it.
- **Pinning:** a peer is stored as (`instanceId`, pinned key, current origin,
  policy, per-capability permissions). The first contact is approved by an
  administrator (or accepted automatically under the public policy).
- **Rotation — implemented (1.1):** a scheduled rotation keeps the old key
  published for 7 days and has it sign a plain-text continuity statement
  naming the new key; peers move their pin when they verify it. A rotation
  marked compromised revokes the active and any retiring keys at once and signs nothing, so peers'
  administrators must approve again.
- **Address change:** same `instanceId`, valid signature from the pinned key,
  new origin → peers update the origin. A different key for a known
  `instanceId` is a hard stop that an administrator resolves (covers cloned
  backups and impersonation).
- **Backups — implemented (1.1):** the key travels with the database backup
  like `instance_identity` (see DEPLOYMENT.md, Backups).

### Server-to-server messages (Phase 1+)

- HTTPS `POST` to a fixed path under `/api/interconnect/v1/`, signed with RFC
  9421 over method, target URI, `content-digest`, `content-type`, a `created`
  timestamp and a nonce; key id = the instance key id.
- Bodies are the versioned event envelope from §3. Receivers reject unknown
  versions explicitly (no silent downgrade), deduplicate on `id`, and refuse
  messages outside a short time window.
- Outbound messages go through the outbox (retries, backoff, give-up) and the
  shared SSRF-controlled client; inbound routes are rate-limited per peer.
- Version negotiation: peers read each other's capability document and use
  the newest common `interconnect` version and the intersection of
  capabilities each side's administrator allows.

### How each future capability maps

| Capability | Mechanism |
| --- | --- |
| Manual linking, alliances, trusted peers | Peer table + administrator approval + per-capability permissions (Phase 1). |
| Remote community discovery, cross-server invites | Already possible today: an invite is a link to the owning instance; the client connects there. Indexers stay optional. |
| Friends and friends lists | Kept in the desktop client (it already holds profiles); each entry is (`instanceId`, user id, key). Friend requests to someone not currently connected travel as a signed notification pointer. |
| Presence and game activity | Clients read presence from instances they are connected to; sharing presence with remote friends is opt-in per user and per peer. |
| Direct messages | The conversation lives on one participant's instance (the initiator's, by default); the other joins as a guest. Needs its own eligibility policy (D-list). |
| Blocking | Local per account and per instance; a block of a remote person is stored against their key and `instanceId`. No global lists. |
| Shared channels (all channel types) | One mechanism for every type: the owning community creates a link for a remote community, backed by an ordinary role whose channel overrides decide what the link can see and do. People from the remote community join as guests carrying a membership attestation and receive that role. Everything else is the existing permission model; no per-type federation code. |
| Voice, video, streaming | The owner's media token endpoint serves guests like members; tokens stay short-lived and room-scoped. |

## 6. Security considerations

| Threat | Control |
| --- | --- |
| Instance impersonation | Pinned instance keys; RFC 9421 signatures on every server request; a different key for a known `instanceId` stops the peer. Index listings are never trust. |
| User impersonation | Users prove their own key to the owner; no instance can sign in "as" a user elsewhere. Home-instance assertions only for low-impact notifications. |
| Signature verification | Library verification only (`verify_strict` for Ed25519); covered components fixed by Muster; requests without the required components are refused. |
| Replay | `created` + nonce window on server requests; single-use challenges (exists); attestations expire in minutes and are bound to the owner's origin; event ids deduplicated. |
| Compromised peer | Per-capability permissions limit what it can do; revoke the pin; attestations expire; guests from that peer can be removed in bulk. |
| SSRF through discovery and peer addresses | One shared outbound client with the indexer's controls: public addresses only, no redirects, size and time limits, resolve-then-connect checks. |
| Rate limiting, spam, abuse | Per-peer and per-guest limits on top of existing per-user limits; guests capped per peer; administrators can block a peer or a key. |
| Remote content validation | Owners validate guest input with the same rules as local input; peers validate the envelope against its schema and never render remote text as HTML. |
| Cross-instance blocking | Local only; the blocked party is identified by key and `instanceId`. |
| Privacy and presence | Off by default; per-user and per-peer opt-in; per-instance keys offered by the client (D7); SteamIDs never shared. |
| Revocation | Removing a guest, the peer link or a role takes effect at the owner immediately; attestations are short-lived so revocation at the attester takes minutes at most. |
| Key rotation | §5 rotation statement; audited. |
| Protocol downgrade | Versions are negotiated from signed capability data; a peer that offers only an older version than local policy allows is refused, not downgraded silently. |
| Remote media and attachments | Served only by the owner through its authorized download routes; no hotlinking through other instances; media tokens room-scoped and short-lived. |
| Audit | Peer approvals, key changes, guest creation and removal, and attestation-based joins go into the instance and community audit logs (actor kind `peer`). |
| Partitions, unavailable peers | Owner unavailable means unavailable; outbox retries with backoff then gives up; clients show the owner as offline. No queued writes on behalf of users. |

## 7. Failure modes

| Failure | Behaviour |
| --- | --- |
| Owner instance down | Linked channels show as unavailable; nothing is served stale; other instances are unaffected. |
| Attesting instance down | Existing guest sessions on the owner continue until they expire; new joins through that link wait. |
| Indexer down or malicious | No effect on Interconnect: it is never in the path. |
| Peer key lost | That peer must be re-approved by each administrator. |
| Database restored onto a second host | Two hosts claim one `instanceId`; peers see a key or origin conflict and stop until an administrator resolves it. |
| Clock skew | Server requests use a tolerance window; ordering never depends on another instance's clock (the owner orders its own resources). |

## 8. Migration considerations

- **Standalone instances:** Interconnect is off by default. Its routes are not
  mounted and its tasks not started when disabled, per ARCHITECTURE.md rule 5.
  Its tables can exist empty.
- **Additive migrations only**, one per phase: instance keys (Phase 1); peers
  and per-capability permissions (Phase 1); a user kind for guests and their
  key-to-peer binding (Phase 2); linked channels (Phase 3). No existing column
  changes meaning; no backfill is needed.
- **Client contract:** API v1 stays as it is. New client-facing routes (guest
  join, attestations) are additive and advertised as features, e.g.
  `interconnect.guests`. Frontend changes are coordinated through Weft.
- **Backend 10** is the only current work affected (R1, D2).

## 9. Phased roadmap

| Phase | Scope | Status |
| --- | --- | --- |
| 0 — Readiness | This review, this document, Weft cards, the Backend 10 shape. | Done |
| 1 — Instance interoperability | Instance key, publication and rotation; peering advertisement and capability negotiation; peer table, trust policies (disabled, approved peers only, restricted, public) and admin UI/API; signed server requests (after the RFC 9421 library spike). | Approved; 1.1 implemented |
| 2 — Social | Guest accounts by key proof; friends lists in the client; friend requests and DM pointers; cross-instance DMs; presence sharing; blocking. | Not approved |
| 3 — Shared resources | Membership attestations; linked channels for every channel type; revocation and cross-instance moderation. | Not approved |
| 4 — Multimedia | Media tokens for guests; cross-instance voice, video, screen sharing and streaming. | Not approved |

## 10. Decisions

| # | Decision | Proposal or outcome |
| --- | --- | --- |
| D1 | Interconnect model | **Decided:** hybrid — direct client access to the owner for all content, realtime and media; small signed server messages only for trust and notifications (§5). |
| D2 | Backend 10 delivery shape | **Decided:** PostgreSQL outbox, versioned event envelope, Standard Webhooks signatures, shared SSRF-controlled client, extensible audit actor kind (§3). |
| D3 | Remote people on an owning instance | Guest accounts proven by the person's own key, rather than accounts created by peers. |
| D4 | Peering versus listing | **Decided:** a separate opt-in (the Interconnect policy) and a separate document, `/.well-known/muster-interconnect`, independent of `publicListing`. |
| D5 | Format for client-carried signed statements | JWS/EdDSA (RFC 7515/8037) versus the existing plain-text signing format with a new domain line. Instance key rotation uses the plain-text format (1.1); membership attestations (Phase 3) remain open. |
| D6 | RFC 9421 library | Decided by a Phase 1 spike (`httpsig` maturity); never a custom implementation. |
| D7 | Key privacy in the client | Offer one key per instance as an option, so accounts on different instances are not linkable by key. Desktop client decision. |
| D8 | `user@host` addressing / WebFinger | Not needed by the proposed model; add only if wanted for display or sharing. |
| D9 | Cross-instance DM eligibility | Which rule replaces "share a community" across instances (e.g. mutual friends only). |
| D10 | Default trust policy when Interconnect is turned on | **Decided:** "approved peers only" (`approved`) is the only policy besides `disabled` until 1.3. |
