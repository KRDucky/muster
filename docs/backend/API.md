# Muster server API conventions (v1)

This is the contract between the Muster server and every client: the desktop
app, the embedded admin WebUI and third-party tools. The rules marked
**Implemented** are enforced by shared code in `server/src/api/` and covered by
`server/tests/http.rs`. Rules marked **Planned** are agreed shapes for
milestones that have not landed yet; they may be refined by the milestone that
implements them, through a recorded Weft decision.

## Discovery and versioning — Implemented

`GET /api/capabilities` needs no authentication and is never versioned:

```json
{
  "software": "muster",
  "version": "0.1.0",
  "instanceId": "01a23631-…",
  "apiVersions": ["v1"],
  "features": ["auth.password", "admin.web"]
}
```

- A client connects to a server URL, reads this document, and picks the newest
  API version it understands. All other routes live under `/api/<version>/`.
- `features` lists only functionality whose routes are mounted in this build.
  Clients **must** treat an absent feature as unsupported and **must** ignore
  unknown fields and unknown feature names.
- Feature names are `area.capability`, lowercase, and never reused with a
  different meaning. Backend 04 extends this document with instance metadata,
  registration policy, enabled modules and limits; fields are only ever added.
- Within a version, changes are additive only: new endpoints, new optional
  request fields, new response fields, new error codes, new event types.
  Removing or changing the meaning of anything requires a new API version, and
  the previous version keeps working for at least one release.

## JSON — Implemented

| Rule | Detail |
| --- | --- |
| Field names | `camelCase`, matching `app/src/types/models.ts`. |
| Identifiers | UUIDv7, as lowercase hyphenated strings. Clients treat them as opaque. |
| Timestamps | RFC 3339 / ISO 8601 in UTC, e.g. `2026-12-02T09:58:44.063746Z`. |
| Absent values | `null`, never an empty string. |
| Request bodies | `Content-Type: application/json`, at most 8 KiB unless an endpoint says otherwise (uploads will). |
| Created resources | `201 Created` with the resource, or `{ "id": "…" }` where the client must refetch. |
| No body | `204 No Content`. |

Responses carry `Cache-Control: no-store` and `X-Content-Type-Options: nosniff`.

## Authentication — Implemented

`POST /api/v1/auth/login` with `{ "username", "password" }` returns
`{ "accessToken", "tokenType": "Bearer", "expiresIn" }`. Send the token as
`Authorization: Bearer <accessToken>` on every request.

- Tokens are opaque: 32 random bytes, hex encoded. The server stores only
  their SHA-256 hash. Clients must not parse them.
- A session stops working the moment it expires, is revoked (logout, admin
  revocation, account status change), or its account stops being `active`.
- `POST /api/v1/auth/logout` revokes the presented token and is idempotent.
- Handlers obtain the caller through the `Authenticated` or `InstanceAdmin`
  extractor. A route without one of them is public by construction, so
  reviewers can see access rules in function signatures.

## Errors — Implemented

Every error response, including malformed JSON, unknown routes and wrong
methods, has the same body:

```json
{ "code": "validation_failed", "message": "One or more fields are invalid",
  "fields": { "email": "Must be a valid email address" } }
```

`code` is stable and machine-readable; branch on it. `message` is
human-readable English and may change. `fields` is present only for
`validation_failed` and maps request field names to problems. Internal errors
never reveal their cause; it is logged server-side.

| Status | `code` | Meaning |
| --- | --- | --- |
| 400 | `invalid_request` | Body, query or path could not be parsed (bad JSON, missing field, bad UUID, bad cursor). |
| 400 | `validation_failed` | Parsed, but values break rules. See `fields`. |
| 401 | `unauthorized` | No session, or the session is invalid, expired or revoked. Sign in again. |
| 401 | `invalid_credentials` | Login failed. Deliberately does not say which part was wrong. |
| 403 | `forbidden` | Signed in, but not allowed. |
| 403 | `admin_protected` | The target is an administrator and the action would lock them out. |
| 404 | `not_found` | No such route or resource, or the caller may not know it exists. |
| 405 | `method_not_allowed` | |
| 409 | `conflict` | Uniqueness or revision conflict. |
| 413 | `payload_too_large` | |
| 415 | `unsupported_media_type` | Expected `application/json`. |
| 429 | `rate_limited` | Slow down. |
| 503 | `unavailable` | Temporarily overloaded; retry with backoff. |
| 500 | `internal` | Server fault; details are in the server log only. |

Resources the caller may not see return `404`, not `403`, so their existence
does not leak across communities or accounts.

## Pagination — Implemented

Every list that can grow without bound is paginated:

```
GET /api/v1/admin/audit?limit=50&cursor=<opaque>
→ { "items": [ … ], "nextCursor": "<opaque>" | null }
```

- `limit` defaults to 50 and is clamped to 1–100.
- `nextCursor` is `null` on the last page. Pass it back unchanged; never build
  or parse cursors. A cursor is only valid for the endpoint that issued it.
- Endpoints use keyset pagination over a stable, indexed order, so concurrent
  inserts never cause skipped or repeated rows. Each endpoint documents its order.
- This matches `Page<T>` in `app/src/services/types.ts`.

## Concurrency and idempotency — Planned

- **Optimistic concurrency** (documents, Backend 07): writes carry the
  `revision` they were based on; a stale revision returns `409 conflict` with the
  current revision, never a silent overwrite.
- **Idempotency** (messages, Backend 06): create requests that a client may retry
  carry `Idempotency-Key: <client UUID>`. A repeat with the same key and caller
  returns the original result instead of creating a duplicate.

## Realtime events — Planned (Backend 05)

One authenticated WebSocket per client at `GET /api/v1/realtime`.

- Browsers cannot set `Authorization` on a WebSocket, and tokens must not
  appear in URLs (they end up in logs). The client therefore sends
  `{ "type": "auth", "token": "…" }` as its first frame; the server closes the
  socket if that frame is missing, invalid or late (10 seconds).
- Server → client frames are JSON objects discriminated by `type`, using the
  names in `RealtimeEvent` (`app/src/services/types.ts`): `message.created`,
  `message.updated`, `presence.changed`, `voice.room.updated`,
  `notification.created`. Payload fields follow the JSON rules above. New event
  types are additive; clients ignore types they do not know.
- `connection.state` is produced by the client itself, not sent by the server.
- The server only sends an event to sessions that are authorized to read its
  subject at send time, using the same permission check as the REST API.
  Revoking a session or a permission ends delivery immediately.
- Per-connection send queues are bounded. A client that cannot keep up is
  disconnected and resynchronizes over REST after reconnecting, matching the
  frontend's invalidate-everything-on-reconnect behaviour. There is no replay
  log in the first version.

## Endpoint index

| Method and path | Auth | Since |
| --- | --- | --- |
| `GET /health/live`, `GET /health/ready` | none | foundation |
| `GET /api/capabilities` | none | Backend 01 |
| `POST /api/v1/auth/login` | none | foundation |
| `POST /api/v1/auth/logout` | session | foundation |
| `GET /api/v1/auth/me` | session | foundation |
| `GET /api/v1/admin/overview` | instance admin | foundation |
| `GET /api/v1/admin/users` (paginated, by username) | instance admin | foundation, paginated in Backend 01 |
| `POST /api/v1/admin/users` | instance admin | foundation |
| `PATCH /api/v1/admin/users/{id}` | instance admin | foundation |
| `POST /api/v1/admin/users/{id}/sessions/revoke` | instance admin | foundation |
| `GET /api/v1/admin/audit` (paginated, newest first) | instance admin | foundation, paginated in Backend 01 |

## Frontend alignment

`app/` was written against mock services before these decisions. Items that
differ, for Codex to reconcile when wiring `createHttpServices`:

| Frontend today | Server contract | Notes |
| --- | --- | --- |
| `FederationService`, `Instance.federation`, `Instance.trust`, "federated instances relay through the home instance" | Muster does not federate. | Accounts live on one instance. Cross-server discovery is the optional, independent indexer (Backend 10) plus direct connection by URL. Multi-server use means one session per server in the client. |
| `MediaService` implemented by Jitsi (`app/docs/INTEGRATION.md`) | Backend not yet selected. | LiveKit is the primary candidate, pending the Backend 11 benchmark. Keep `MediaService` backend-neutral. |
| HTTP adapter throws `Error(message)` | Errors carry `code` and optional `fields`. | Keep `message` for display, branch on `code`, and map `fields` onto form fields. |
| `User.handle`, `User.instanceHost` | Accounts have `username`; the host is the server the client connected to. | Map `handle = username` and take `instanceHost` from the connection, not from the payload. |
| `Page<T>` | Same shape. | No change. |
