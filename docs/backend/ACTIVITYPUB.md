# Optional ActivityPub federation

**Status:** read-only discovery preview; no federated activities accepted or
delivered yet. Do not enable the preview on a public production deployment.

Approved in Weft decision a2b0ca65-f886-4fcd-a7dc-c9275e7230f4 (2026-12-24).
Muster's native Interconnect remains owner-authoritative and independent;
ActivityPub is an optional public-content capability. PostgreSQL is the
source of truth, with existing REST, WebSocket and mediasoup media paths
unchanged.

## Preview

This increment uses current dependencies only. On an isolated test instance:

1. Configure an HTTPS origin in MUSTER_PUBLIC_URL.
2. Enable Public listing in instance settings and set the community to
   open or application recruitment.
3. Set MUSTER_ACTIVITYPUB_PREVIEW_COMMUNITY to that community UUID and
   restart. Unset it to disable the preview.
4. Fetch the actor and the WebFinger document:

```sh
ORIGIN=https://muster.example.org
ID=01930000-0000-7000-8000-000000000001
curl -H 'Accept: application/activity+json' \
  "$ORIGIN/activitypub/communities/$ID"
curl -G "$ORIGIN/.well-known/webfinger" \
  --data-urlencode "resource=acct:community-$ID@muster.example.org"
```

The WebFinger account is deliberately UUID-based to avoid name collisions or
identity changes when a guild renames itself. The configured origin, not request
Host or forwarded headers, determines all object IDs. Keep the eventual
public hostname stable for federated object identity. The actor only exposes the
already-public community name and escaped description.

| Route | Behavior |
| --- | --- |
| GET /.well-known/webfinger?resource=acct:community-UUID@host | JRD with self link |
| GET /activitypub/communities/{uuid} | ActivityStreams Group actor |
| GET /activitypub/communities/{uuid}/outbox | Empty OrderedCollection |
| POST /activitypub/communities/{uuid}/inbox | 501; no delivery accepted |

Disabled, unknown, suspended, deleting, closed-recruitment or non-listed
communities return 404. Private accounts, Steam IDs, member counts, channel
content, memberships and permissions are not serialized. No federation worker,
remote fetch or activity mutation is present. The actor intentionally has no
signing key and must not be advertised as a fully federating actor.

## Next increments (not implemented)

- Evaluate a pinned release of LemmyNet/activitypub-federation-rust with Axum
  support, update Cargo.lock, record the crate-specific AGPL exception in
  deny.toml, verify cargo audit and cargo deny. Inspect library HTTP clients and
  signature verification; do not let the library bypass outbound SSRF
  protections, limits, or actor/key binding.
- Add durable actor-owned signing keys and explicit public publication
  settings. Do not reuse personal Ed25519 login keys or represent an instance
  key as an actor key. Support interoperable HTTP signature profiles using a
  maintained library, with digest and freshness verification.
- Implement Follow/Accept/Undo with verified actor ownership, normalized
  blocking policy, persistent activity ID deduplication, recipient validation,
  bounded requests, and a transactional delivery queue. No private channel
  access or guest account is granted by following an actor.
- Publish only explicitly opted-in public announcements; persist stable
  object IDs and deletion tombstones. Keep ActivityPub delivery separate from
  existing webhook HMAC signing and never require a webhook subscriber.
- Test two isolated Muster instances and at least one external Fediverse
  server. Exercise blocked domains, private-IP/redirect fetches, invalid
  signatures, replay, delivery failure/retry, disabling publication, and
  private content non-disclosure. Only then advertise federation capability.
- Extend public forums, blogs, events and polls separately, after testing
  the actual interoperability of each type. Preserve native permission
  checks for interactive private community access.

Run server formatting, clippy, locked tests (including dedicated PostgreSQL
integration tests), cargo deny, cargo audit, and licensing CI before merging.
