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
  "features": ["auth.keys", "auth.password", "auth.password.change", "auth.register", "auth.sessions", "auth.steam", "auth.totp", "admin.address-bans", "admin.addresses", "admin.web", "availability", "blogs", "calendar", "communities", "documents", "emotes", "files", "forms", "import.discord", "levels", "messages", "messages.direct", "messages.reactions", "messages.search", "messages.typing", "messages.unread", "forums", "media", "notifications", "pages", "polls", "tasks", "webhooks.incoming", "webhooks.outgoing", "bots", "automations"],
  "instance": { "name": "Muster", "description": "", "accentColor": null },
  "registration": "invite",
  "signIn": { "steam": false, "keys": true },
  "singleCommunity": true,
  "hasCommunity": false,
  "limits": { "maxAudioKbps": 256 },
  "license": "AGPL-3.0-or-later",
  "sourceUrl": "https://github.com/KRDucky/muster"
}
```

- `sourceUrl`: where users get the source of the build this server runs
  (`MUSTER_SOURCE_URL`), which AGPL-3.0 section 13 requires of modified
  versions. Clients must show it to signed-in users, and follow it only if it
  is an `http(s)` address. `GET /source` redirects a browser there. Servers
  before this field send neither it nor `license`.

- `limits.maxAudioKbps`: the highest voice bitrate any community or channel on
  this server may allow (`MUSTER_MAX_AUDIO_KBPS`). Servers before 0.3.1 send no
  `limits`; clients assume 128.

- `singleCommunity`: the server holds one community, created by an instance
  administrator (see Communities); `hasCommunity` says whether one exists yet,
  so a client can offer "Create community" only when it can succeed.

- A client connects to a server URL, reads this document, and picks the newest
  API version it understands. All other routes live under `/api/<version>/`.
- `features` lists only functionality whose routes are mounted in this build.
  Clients **must** treat an absent feature as unsupported and **must** ignore
  unknown fields and unknown feature names.
- `instance` carries the name, description and optional accent colour an
  administrator set, for branding the sign-in screen. Clients must treat them
  as untrusted text (escape them, never render them as HTML).
- Some features appear only when the administrator configured what they
  need: `voice.connect` is listed only when a voice server is set up.
- Feature names are `area.capability`, lowercase, and never reused with a
  different meaning. Backend 04 extends this document with instance metadata,
  registration policy, enabled modules and limits; fields are only ever added.
- Within a version, changes are additive only: new endpoints, new optional
  request fields, new response fields, new error codes, new event types.
  Removing or changing the meaning of anything requires a new API version, and
  the previous version keeps working for at least one release.

## Instance settings and public listing — Implemented

`GET /api/v1/admin/instance` returns, and `PUT` replaces (send the whole
object), the instance settings:

| Field | Rule |
| --- | --- |
| `name` | 1–80 characters, trimmed, no control characters. Default `Muster`. |
| `description` | Up to 500 characters; line breaks allowed. |
| `accentColor` | `#rrggbb` or `null`; stored lowercase. |
| `language` | Language tag such as `en` or `pt-BR`. Default `en`. |
| `tags` | Up to 10 distinct tags of 1–24 lowercase letters, digits or dashes; stored lowercase. |
| `publicListing` | Publish `/.well-known/muster`. **Default `false`.** Turning it on or off submits the instance to the indexers in `MUSTER_DISCOVERY_INDEXERS`, if any. |
| `showMemberCount` | Include the active-account count in that manifest. Default `false`. |

Changes are audited as `instance.settings.update`. The registration policy has
its own endpoint (below).

`GET /.well-known/muster` is the public manifest that discovery indexers
(Backend 11) read. It returns `404` unless `publicListing` is on, and then only
`software`, `version`, `instanceId`, `name`, `description`, `language`, `tags`,
`registration`, `capabilities` (the path of the capability document),
`communities` and, when opted in, `memberCount`. It never contains accounts or
content. It is served with `Cache-Control: public, max-age=300`.

`communities` lists the active communities whose recruitment is `application`
or `open` (at most 50); a community appears by opening
recruitment and disappears by closing it or being suspended. Each item is
`{ "id", "name", "tag", "description", "recruitment", "memberCount", "games",
"createdAt" }`, where `games` are the distinct games of its groups (at most
10). `memberCount` follows the instance's `showMemberCount`: with it on,
communities are listed largest first with their counts; with it off, counts
are `null` and communities are listed oldest first, so the order does not
reveal size either. Owners, members, roles and application questions are never
published.

## Interconnect instance key — Implemented (Interconnect 1.1)

Optional, and off by default; see [INTERCONNECT.md](INTERCONNECT.md). It gives
the instance an Ed25519 key that proves its `instanceId` to other instances.
Nothing talks to peers yet: peer approval comes in Interconnect 1.3 and signed
server requests in 1.4. The feature name is `interconnect.identity`.

`GET /api/v1/admin/interconnect` (instance administrators) returns
`{ "policy", "publicUrl", "keys" }`:

- `policy`: `disabled` (default) or `approved` (only peers an administrator
  approves; 1.3 adds `restricted` and `public`).
- `publicUrl`: `MUSTER_PUBLIC_URL`, or `null`.
- `keys`: the published keys, newest first, each
  `{ "id", "algorithm": "ed25519", "publicKey", "status", "createdAt",
  "retiresAt", "continuity" }`. `publicKey` is 32 bytes as unpadded base64url.
  `status` is `active` or `retiring`; a retiring key is listed until
  `retiresAt`. `continuity` is `null` or `{ "previousKeyId", "signature" }`
  (64 bytes, unpadded base64url). Private keys are never returned.

`PUT /api/v1/admin/interconnect` with `{ "policy" }` sets the policy and returns
the same object. Turning Interconnect on creates the instance key the first
time and reuses it afterwards; turning it off keeps the key.
`400 validation_failed` (`fields.policy`) for any other value;
`409 public_url_required` when turning it on without `MUSTER_PUBLIC_URL`.
Audited as `interconnect.policy.update`.

`POST /api/v1/admin/interconnect/keys/rotate` with `{ "compromised": bool }`
replaces the active key and returns the same object; `409 interconnect_disabled`
while the policy is `disabled`. Audited as `interconnect.key.rotate`.

- `compromised: false` (scheduled): the old key becomes `retiring` for 7 days,
  and signs, with Ed25519, this text (UTF-8, `\n` line breaks, no trailing
  newline) naming the new key, published as the new key's `continuity`:

  ```
  muster-interconnect-key-rotation-v1
  <instanceId>
  <previousKeyId>
  <newKeyId>
  <new publicKey, unpadded base64url>
  ```

- `compromised: true`: the active key and any retiring keys are revoked at
  once and disappear from `keys`; the new key has no `continuity`. Peers must approve the instance
  again.

`GET /.well-known/muster-interconnect` is public. It returns `404` while the
policy is `disabled` (or `MUSTER_PUBLIC_URL` is unset); otherwise
`{ "software": "muster", "interconnect": { "versions": ["1"] }, "instanceId",
"origin", "policy", "keys" }`, with `keys` as above, served with
`Cache-Control: no-store`, so a revoked key stops being served at once. It is
separate from `/.well-known/muster`:
turning Interconnect on never lists the instance in directories.

## Discovery indexer — Implemented (Backend 11)

A discovery indexer is a separate service (`muster-indexer`) that lists
instances publishing `/.well-known/muster`. An instance calls it only when its
operator lists it in `MUSTER_DISCOVERY_INDEXERS` (see DEPLOYMENT.md); anyone
may run one. It does not federate: clients use it to find a server's address,
then connect to that server directly. It follows every convention in this
document (errors, pagination, JSON). `GET /api/capabilities` on an indexer
returns `{ "software": "muster-indexer", "version", "apiVersions": ["v1"],
"features": ["directory", "directory.communities"], "contact", "license",
"sourceUrl" }`; `contact` is where the operator takes
abuse reports, or `null`.

**`POST /api/v1/directory/instances`** with `{ "url": "https://muster.example.org" }`
verifies and lists an instance. Anyone may submit any address; only instances
whose administrator turned on public listing can be listed.

- The address must be `https://` with a host and optional port, and nothing
  else (no path, query, fragment or credentials). It is stored as its origin,
  lowercase, with internationalized names in punycode.
- The indexer fetches `<url>/.well-known/muster` at once and answers `201` with
  the new entry, or `200` when the address was already listed. A resubmission
  within a minute of the last verification returns the entry without
  fetching.
- `400 validation_failed` (`fields.url`): unacceptable address, including
  private, loopback and other reserved IP addresses.
- `403 host_blocked`: the operator blocked the host or a parent domain.
- `422 not_published`: the manifest returned `404`/`410`. An existing entry is
  removed. This is how an instance leaves a directory at once.
- `422 verification_failed`: anything else (unreachable, a name with no public
  address, timeout, redirect, non-200, over 256 KiB, invalid manifest). The
  message says which, in the indexer's words; nothing from the remote server
  is echoed.
- `429 rate_limited`: 10 submissions per client per hour. `503 unavailable`:
  all four fetch slots busy.

**`GET /api/v1/directory/instances`** lists entries verified in the last three
days, ordered by name, paginated. Optional filters, each at most 100
characters: `q` (case-insensitive substring of name or description),
`language` (`en` matches `en` and `en-GB`), `tag`, `registration`, `game`
(case-insensitive; a game of one of its recruiting communities). Each item:

```json
{ "url": "https://muster.example.org", "instanceId": "01a2…",
  "name": "Heresy", "description": "", "language": "en", "tags": ["fps"],
  "registration": "application", "memberCount": null, "version": "0.1.0",
  "firstSeenAt": "2026-12-03T05:40:00Z", "verifiedAt": "2026-12-03T05:40:00Z",
  "recruitingCommunities": 2, "games": ["Arma 3", "DCS World"] }
```

`recruitingCommunities` counts the communities the instance published;
`games` is the distinct union of their games (at most 20).

**`GET /api/v1/directory/communities`** lists the recruiting communities of
those same entries, ordered by name, paginated. Optional filters, each at most
100 characters: `q` (name or description), `recruitment` (`application` or
`open`), `game`, and the hosting instance's `language` and `tag`. Each item:

```json
{ "instanceUrl": "https://muster.example.org", "instanceName": "Heresy",
  "communityId": "01a2…", "name": "Arma Unit", "tag": "AU",
  "description": "", "recruitment": "application", "memberCount": 12,
  "games": ["Arma 3"] }
```

To join or apply, a client connects to `instanceUrl` and uses that instance's
recruitment endpoints with `communityId`. A manifest with an invalid
`communities` list (over 50, a duplicate id, a closed or malformed entry) is
refused whole as `verification_failed`. Communities are replaced at every
verification and hidden with their entry.

`url` is the entry's identity. `name`, `description`, `tags` and `instanceId`
are what the instance claims about itself; they are not unique and anyone can
copy them, so clients must show `url` wherever they show a name and treat all
text as untrusted.

The indexer refetches every entry every 6 hours. Failures are retried after
10 minutes, doubling up to 6 hours; an entry unverified for 3 days is hidden
and after 30 days deleted. A `404`/`410` deletes it at once.

## JSON — Implemented

| Rule | Detail |
| --- | --- |
| Field names | `camelCase`, matching `app/src/types/models.ts`. |
| Identifiers | UUIDv7, as lowercase hyphenated strings. Clients treat them as opaque. |
| Timestamps | RFC 3339 / ISO 8601 in UTC, e.g. `2026-12-02T09:58:44.063746Z`. |
| Absent values | `null`, never an empty string. |
| Request bodies | `Content-Type: application/json`, at most 8 KiB unless an endpoint says otherwise (uploads: see Files). |
| Created resources | `201 Created` with the resource, or `{ "id": "…" }` where the client must refetch. |
| No body | `204 No Content`. |

Responses carry `Cache-Control: no-store` and `X-Content-Type-Options: nosniff`.

**Cross-origin access.** Paths under `/api/` answer CORS requests from any
origin, on the instance and on indexers, so a web client served elsewhere can
use them. Allowed request headers: `Authorization`, `Content-Type`, `Range`,
`Idempotency-Key`; exposed response headers: `Retry-After`, `Location`,
`Content-Disposition`, `Content-Range`, `Accept-Ranges`; preflights are cached
for 10 minutes. Credentials are never allowed (the API uses bearer tokens, no
cookies), and `Access-Control-Allow-Private-Network` is never sent. Other paths
(`/admin`, `/.well-known`, the bundled web client) stay same-origin.

## Authentication — Implemented

`POST /api/v1/auth/login` with `{ "username", "password" }` returns
`{ "accessToken", "tokenType": "Bearer", "expiresIn" }`. Send the token as
`Authorization: Bearer <accessToken>` on every request.

- Tokens are opaque: 32 random bytes, hex encoded. The server stores only
  their SHA-256 hash. Clients must not parse them.
- A session stops working the moment it expires, is revoked (logout, admin
  revocation, account status change), or its account stops being `active`.
- `POST /api/v1/auth/logout` revokes the presented token and is idempotent.

### Session lifecycle

| Rule | Detail |
| --- | --- |
| Lifetime | 7 days from sign-in, fixed (not sliding). `expiresIn` in the login response says so. |
| Per-account cap | 50 unexpired sessions. Signing in beyond that revokes the oldest. |
| Device list | `GET /api/v1/auth/sessions` returns the caller's active sessions with `id`, `createdAt`, `lastUsedAt` (refreshed at most every 5 minutes), `expiresAt`, `userAgent` (as sent at sign-in, untrusted, ≤256 chars), `ipAddress` (client address at sign-in, after trusted-proxy resolution; may be `null`) and `current`. Always one page. |
| Sign out a device | `DELETE /api/v1/auth/sessions/{id}`. Another account's session id returns `404`, like a missing one. |
| Sign out everywhere else | `POST /api/v1/auth/sessions/revoke-others`. |
| Password change | `POST /api/v1/auth/password` with `{ currentPassword, newPassword }`. Signs out every other session; the current one stays valid. A wrong current password, or none on an account without one (Steam or keys only: "This account has no password"), is `validation_failed` on `currentPassword` (not `401`, which would make clients sign out). Shares login's rate limits, including the per-account failure budget. |
| Admin password reset | `POST /api/v1/admin/users/{id}/password` with `{ password }`. Signs out every session of the account and is audited. Refused with `admin_protected` for administrator accounts, including the caller's own: administrators change their password with the current one. |
| Account status change | Suspending or disabling an account revokes all of its sessions immediately. |
| Cleanup | Sessions that expired or were revoked more than a day ago are deleted hourly. |

### Address tags (instance administrators)

Administrators never see sign-in addresses. The server turns each one into
a tag, a keyed hash (HMAC-SHA256, first 8 bytes, written `7f3a-91c2-4be7-0a19`)
whose key the server makes on first use and no API returns. The same address
always gives the same tag, so administrators can see which accounts share an
address and sign them out, but cannot recover the address. Each session also
has a network tag for its /24 (IPv4) or /64 (IPv6). IPv4-mapped IPv6
addresses count as IPv4. Tags are kept with the session and deleted with it by
the hourly cleanup, so matching covers about the last eight days. The address
itself stays in the database for the member's own device list; anyone who can
read the database can still see it. Capability: `admin.addresses`.

| Route | Detail |
| --- | --- |
| `GET /api/v1/admin/users/{id}/sessions` | `{ sessions, addresses }`. `sessions`: the account's active sessions with `id`, `createdAt`, `lastUsedAt`, `expiresAt`, `userAgent`, `addressTag`, `networkTag` and `family` (`IPv4`/`IPv6`; the three are `null` for a session without an address). `addresses`: one entry per address tag in use, with `tag`, `networkTag`, `family`, `sessions` (this account's active sessions on it), `lastUsedAt` and `otherAccounts` (`[{ id, username }]`, up to 100, any session still on record). `404` for an unknown account. |
| `GET /api/v1/admin/addresses` | Address tags more than one account signed in from: `[{ tag, networkTag, family, activeSessions, lastUsedAt, accounts }]`, most recently used first, at most 100. |
| `GET /api/v1/admin/addresses/{tag}` | An address or network tag (dashes and case optional): `{ tag, kind, family, activeSessions, accountCount, accounts: [{ id, username, activeSessions, lastUsedAt }] }`. `kind` is `address` or `network`. `activeSessions` and `accountCount` count every matching account; `accounts` lists the 100 most recently active. `400 invalid_request` for a malformed tag, `404` when no session on record has it. |
| `POST /api/v1/admin/addresses/{tag}/sessions/revoke` | Signs out every active session on the address or network, except the caller's own session, and returns `{ revoked }`. Audited as `address.sessions.revoke` once per account signed out. |

**Address bans.** A ban names an address or network tag, never an address.
While it is active, signing in (password, key or Steam) and registering from
that address or network return `403 address_banned`, and each refusal is
counted on the ban. Setting a ban signs out the tag's active sessions. Sessions
already signed in elsewhere are not refused when they later connect from a
banned address. Capability: `admin.address-bans`.

| Route | Detail |
| --- | --- |
| `GET /api/v1/admin/address-bans` | Active bans first, then lifted and expired ones, most recent first, at most 200: `[{ id, tag, scope, family, reason, createdBy, createdAt, expiresAt, liftedAt, liftedBy, hits, lastHitAt, active }]`. `scope` is `address` or `network`; `createdBy` and `liftedBy` are `{ id, username }` or `null`; `expiresAt` is `null` for a ban until lifted. |
| `POST /api/v1/admin/address-bans` | `{ tag, reason, expiresInHours }`: `reason` 1 to 500 characters, `expiresInHours` 1 to 8760 or `null` for until lifted. The scope follows from the tag, which a session on record must have (`404` otherwise). Returns `201` with the ban and `revoked`, the sessions signed out (never the caller's own). `409 conflict` when the tag already has an active ban or covers the address the caller is using. Audited as `address.ban`, and `address.sessions.revoke` per account signed out. |
| `POST /api/v1/admin/address-bans/{id}/lift` | Ends the ban now and returns it. Lifting a lifted ban changes nothing. Audited as `address.unban`. |

**Rotation.** Tokens are always generated by the server at sign-in and never
accepted from the client, so session fixation is not possible. Changing the
password, an admin reset, and any account status change revoke the affected
sessions. Tokens are not rotated on a timer: a fixed seven-day lifetime with
explicit revocation is simpler and gives the same protection for an opaque
bearer token.

**Rate limits.** Login and password change return `429 rate_limited` after
10 attempts per minute from one client (an IPv4 address or IPv6 /64), or after
20 failed checks against one account in 15 minutes from any client. Clients
should show the message and let the user retry later; never retry
automatically. Values and reverse-proxy setup: [DEPLOYMENT.md](DEPLOYMENT.md).

### Two-factor authentication

TOTP (RFC 6238: SHA-1, 6 digits, 30-second steps, one step of clock skew),
compatible with common authenticator apps, plus 10 single-use recovery codes.

| Step | Request | Result |
| --- | --- | --- |
| Status | `GET /api/v1/auth/2fa` | `{ totpEnabled, recoveryCodesRemaining }` |
| Start enrolment | `POST /api/v1/auth/2fa/totp/setup` | `{ secret, otpauthUri }`: show the URI as a QR code and the base32 secret for manual entry. Repeating it replaces an unconfirmed secret. Sign-in is unchanged until enrolment is confirmed. |
| Confirm | `POST /api/v1/auth/2fa/totp/enable` with `{ currentPassword, code }` | `{ recoveryCodes }`, shown once. Every other session is signed out. |
| New recovery codes | `POST /api/v1/auth/2fa/recovery-codes` with `{ currentPassword, code }` | `{ recoveryCodes }`; all previous codes stop working. |
| Turn off | `POST /api/v1/auth/2fa/disable` with `{ currentPassword, code }` | `204` |
| Admin reset | `POST /api/v1/admin/users/{id}/2fa/reset` | `204`; for members who lost their device and codes. Signs out every session and is audited. Refused (`admin_protected`) for administrator accounts. |

**Signing in** stays one request. When 2FA is on, `POST /api/v1/auth/login`
with only `{ username, password }` returns `401 second_factor_required`; the
client asks for a code and repeats the request with `twoFactorCode` added.
There is no intermediate token to steal or expire.

- `code` and `twoFactorCode` accept either a TOTP code or a recovery code
  (`xxxxx-xxxxx-xxxxx-xxxxx`); spaces, dashes and case are ignored.
- Each TOTP code works once: a code from a time step already used is refused,
  so an observed code cannot be replayed.
- Wrong codes count against the account's failed-attempt budget, like wrong
  passwords. Enabling, disabling and regenerating also need the current
  password, so a stolen session cannot enrol an attacker's device.
- Wrong `currentPassword` or `code` on those routes is `validation_failed` on
  that field, as is `currentPassword` on an account without a password; doing them in the wrong state (enable twice, disable when off)
  is `409 conflict`.
- **Limitation:** TOTP secrets are stored unencrypted in PostgreSQL, as is
  common for self-hosted services; anyone with database access can generate
  codes. Recovery codes are stored only as SHA-256 hashes of 80-bit values.
  Protect database backups accordingly.
- Administrators who lose both their device and recovery codes have no
  in-app reset, by design. Another administrator cannot remove it; the server
  operator can delete the account's `user_totp` row directly in PostgreSQL.
- Passkeys (WebAuthn) are not implemented; they can be added alongside TOTP
  later without changing this contract.

### Registration

`POST /api/v1/auth/register` with `{ username, displayName, email?, password,
inviteCode?, message? }` returns `201 { id, status, joinedCommunityId? }`. A `status` of `active`
means the user can sign in now; `pending` means an administrator must approve
the account first. Registering never signs the user in; the client calls
login next.

A `username` is 3–32 ASCII letters, digits or `_`, kept in the case it was
chosen in (`KRDucky`). Usernames are unique ignoring case (`krducky` is then
taken, `409`), and sign-in and `@mentions` match them in any case.

The instance's policy is advertised as `registration` in `/api/capabilities`:

| Policy | Without an invite | With a server invite | With a community invite |
| --- | --- | --- | --- |
| `invite` (default) | `validation_failed` on `inviteCode` | active | active and a member |
| `application` | pending, with `message` shown to administrators | active | active and a member |
| `open` | active | active | active and a member |

There is no `closed` policy: a server is one community's home and its invites are how
people join, so a valid invite always gets in. Setting `closed` is `400 invalid_request`;
servers that were closed became `invite`. To stop newcomers, stop making invites or revoke them.

- `inviteCode` is looked up as a server invite first, then as a community
  invite. A community invite is the approval: the account is active and
  already a member of that community (`joinedCommunityId`), whatever the
  community's `recruitment`. Its use, the `member.join` audit entry and the
  `member.joined` webhook (`via: invite`) happen in the account's
  transaction. A community invite is unusable while its community is
  suspended or being deleted, and once its maker no longer holds
  `members.invite` there: an invite lets people in without approval, so it
  lasts only while its maker is trusted to invite.

- Invite codes are 32 hex characters, shown to the administrator once; only a
  hash is stored. An invite has 1–1000 uses and expires after 1–720 hours
  (defaults: 1 use, 7 days). Uses are counted in the same transaction as the
  account, so a registration that fails (taken username, say) does not use up
  the invite, and concurrent registrations cannot exceed it.
- An invalid, expired, revoked or used-up code is `validation_failed` on
  `inviteCode`.
- Registration is limited to 5 attempts per client per hour.
- Administrators review applications with `GET /api/v1/admin/users?status=pending`
  (each account carries `applicationMessage`) and decide with
  `POST /api/v1/admin/users/{id}/approve` or `/deny` (`409` unless the account
  is pending). Approve returns `{ status: "active", joinedCommunityId? }`: when
  the server has exactly one active community, the account also becomes a
  member of it (`member.joined` webhook `via: approval`), unless banned from it.
  Deny returns `{ status: "disabled" }`. The account update cannot decide:
  a `status` other than `pending` for a pending account is
  `validation_failed` on `status` ("Use Approve or Deny"), and an account
  cannot be moved back to `pending`.

### Identity keys

The usual way to have an account. The desktop client keeps an Ed25519 key
pair per profile on the user's machine and proves it holds the private key by
signing a one-time challenge. The server stores only public keys, so it holds
no secret it could lose or leak and has no password to recover: backing up
the profile is the client's job, and an account with Steam linked can recover
with a new key (below). Key sign-in is available whenever `MUSTER_PUBLIC_URL`
is set (`signIn.keys` in `/api/capabilities`); otherwise the routes answer
`403 key_sign_in_unavailable`.

**Signing.** `POST /api/v1/auth/key/challenge` answers
`201 { "challenge", "expiresIn": 120 }`. The client signs exactly these bytes
(UTF-8, `\n` between lines, no trailing newline):

```text
muster-key-auth-v1
<origin of the server the client is talking to, e.g. https://muster.example.org>
<challenge>
```

**The client must put the origin of the server it is connected to there**,
never one a server tells it: that is what stops a malicious server from
relaying another server's challenge. A signature is sent as
`{ "publicKey", "challenge", "signature" }`: the raw 32-byte public key and the
64-byte signature, both unpadded base64url. The server verifies with
`verify_strict` (weak keys and non-canonical signatures are refused). Each
challenge works once, for two minutes; a request that fails before it is
spent leaves it usable.

- `POST /api/v1/auth/key/login` `{ publicKey, challenge, signature,
  twoFactorCode? }`: the same response as password login.
  `404 key_not_registered` when no account uses the key (the challenge is not
  spent, so the same signature can register); `401 invalid_key_signature`,
  `401 invalid_key_challenge`; `403 account_pending`/`account_unavailable`.
- `POST /api/v1/auth/key/register` `{ publicKey, challenge, signature,
  username, displayName, email?, inviteCode?, message?, label? }`: an
  account whose only credential is the key, under the registration policy.
  `201 { id, status }`, plus `accessToken`, `tokenType` and `expiresIn` when
  `status` is `active`. `409` if the key is already registered.

**An account's keys** (at most 10, e.g. one per device or profile):

- `GET /api/v1/account/keys`: `[{ id, publicKey, label, createdAt,
  lastUsedAt }]`.
- `POST /api/v1/account/keys` `{ key: { publicKey, challenge, signature },
  label?, currentPassword? | keyProof? }`: adds a key. `key` is signed by the
  new key; the confirmation (below) proves the caller owns the account.
  `201` with the key.
- `POST /api/v1/account/keys/{id}/remove` `{ currentPassword? | keyProof? }`:
  `204`; `409` when it is the account's only way to sign in.

**Confirmation.** Changes to how an account signs in (keys, Steam links) need
more than a session: either `currentPassword`, or `keyProof`, a fresh
signature (own challenge) by one of the account's keys. With neither, the
answer is `400` naming `currentPassword`; a `keyProof` by another account's
key is `403`.

### Steam sign-in

When an instance administrator turns it on (`PUT /api/v1/admin/sign-in`
`{ "steam": true }`, which needs `MUSTER_PUBLIC_URL`), `signIn.steam` in
`/api/capabilities` is `true` and people can create, sign in to, link and
recover accounts with Steam. Otherwise every route below answers
`403 steam_sign_in_disabled`. Steam reveals only the 64-bit SteamID; no Steam
Web API key is used, so the user picks their own username.

The desktop client signs in through the user's browser and a one-shot
loopback listener (RFC 8252):

1. Listen on `http://127.0.0.1:<port>/<path>` (or `[::1]`), then
   `POST /api/v1/auth/steam/start` with `{ "returnTo": "<that address>" }`.
   The answer is `201 { "url", "expiresIn": 600 }`.
2. **Before opening `url`, check that its `openid.return_to` parameter carries
   `muster_server` equal to the origin of the server you sent the request
   to, and refuse it otherwise.** This stops a malicious server from relaying
   another server's sign-in and signing in there as the user.
3. Open `url` in the browser. Steam redirects back to the loopback address
   with a query string; pass it unchanged as
   `POST /api/v1/auth/steam/verify` `{ "assertion": "<query>" }`. The server
   checks it and asks Steam to confirm it, and answers
   `{ "ticket", "linked", "expiresIn" }`. Each sign-in is checked once,
   successful or not; start again after any error.
4. Use the ticket once, within the ten minutes, for one of:
   - `POST /api/v1/auth/steam/login` `{ ticket, twoFactorCode? }`: the same
     response as password login. `404 steam_not_linked` when no account is
     linked (`linked: false`); `403 account_pending` or
     `403 account_unavailable` for accounts that cannot sign in.
   - `POST /api/v1/auth/steam/register` `{ ticket, username, displayName,
     email?, inviteCode?, message? }`: an account with no password, under the
     registration policy above. `201 { id, status }`, plus
     `accessToken`, `tokenType` and `expiresIn` when `status` is `active`, so
     joining takes one call. `409` if the Steam account is already linked.
   - `POST /api/v1/auth/steam/password` `{ ticket, newPassword,
     twoFactorCode? }`: sets the linked account's password (account recovery,
     or a first password for a Steam-only account) and signs out every
     session. `204`.
   - `POST /api/v1/auth/steam/key` `{ ticket, key: { publicKey, challenge,
     signature }, label?, twoFactorCode? }`: **key recovery**. Adds a new key
     to the account linked to the Steam identity and signs in (the same
     response as login), for someone who lost the key on their old machine.
   - `POST /api/v1/account/steam` (signed in) `{ ticket, currentPassword? |
     keyProof? }`: links Steam to the current account, with a confirmation
     (see Identity keys). `201 { steamId, linkedAt }`; `409` when either side
     is already linked.

A request that fails leaves the ticket unused. Two-factor authentication
applies to Steam sign-in exactly as to passwords.

`GET /api/v1/account/steam` returns `{ steamId, linkedAt }` or `404`.
`steamId` is a decimal string, because SteamIDs exceed what JSON numbers hold
exactly. `POST /api/v1/account/steam/unlink` `{ currentPassword? | keyProof? }`
removes the link; it is refused with `409` while Steam is the account's only
way to sign in (no password and no keys). Linking and unlinking always need a
confirmation, so a stolen session alone cannot add or remove a way into the
account.

**Passwords.** One rule for every route that sets a password: at least 15
characters, at most 1024 bytes, no composition rules (NIST SP 800-63B).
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
| 401 | `second_factor_required` | Correct password; repeat the login with `twoFactorCode`. Only returned after the password is verified. |
| 401 | `invalid_second_factor` | The two-factor code was wrong or already used. |
| 403 | `forbidden` | Signed in, but not allowed. |
| 403 | `banned` | The account is banned from the community it tried to join. |
| 409 | `community_deleting` | The owner deleted the community and its grace period is running; members may only view it and leave, and the owner may restore it. |
| 403 | `community_suspended` | An instance administrator suspended the community; members may only view it and leave. |
| 403 | `registration_closed` | Only from servers before 2026-12-13, which had a `closed` policy. An invite now always lets someone register. |
| 403 | `account_pending` | Correct password, but the account awaits administrator approval. Only returned after the password is verified. |
| 403 | `host_blocked` | Indexer only: the operator does not list this host. |
| 403 | `admin_protected` | The target is an administrator; suspending, disabling or resetting them through the admin API is refused. |
| 404 | `not_found` | No such route or resource, or the caller may not know it exists. |
| 405 | `method_not_allowed` | |
| 409 | `conflict` | Uniqueness or revision conflict. |
| 422 | `not_published` | Indexer only: the instance does not publish `/.well-known/muster`. |
| 422 | `verification_failed` | Indexer only: the instance's manifest could not be fetched or is invalid; `message` says why. |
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

## Communities — Implemented (Backend 03)

A server holds one community. An instance administrator creates it
(`POST /api/v1/communities` with `{ "name", "tag", "description" }`) and
becomes its owner; anyone else gets `403 forbidden`. Once the server has a
community, including a suspended one or one in its deletion grace period,
creating another is `409 community_exists`; after the old one is deleted, an
administrator can create a new one. Servers that already held several keep
them. (An account owns at most 10.) `tag` is 1–4 letters or digits, stored uppercase.

**Voice quality limit** (design 2026-12-16). A community carries
`voiceQuality`, the most any member may send in its voice and stream
channels: one of `low` (24 kbps), `standard` (64), `high` (96), `broadcast`
(128, all mono) or `studio` (256, stereo). New communities start at
`standard`; communities made before 0.3.1 kept today's level, `broadcast`.
`PUT /api/v1/communities/{id}` (`community.manage`) takes it alongside
`name`, `tag` and `description`; left out, it is kept; any other value is
`400` keyed `voiceQuality`. Create ignores it. The effective limit is the
channel's own preset (see Channels), else the community's, capped by the
server's `limits.maxAudioKbps`; stereo only at `studio` with a ceiling of at
least 256. Phase 1 reports the limit and enforces nothing.

**Starter kinds** (design 2026-12-12). Create may also take `"kind"`:
`milsim`, `clan`, `friends`, `creator` or `blank`. A kind makes its
categories and channels in the same transaction as the community, with no
group and positions in order, and without `channel.create` audit entries
(the creation is the one entry). Channels left open by their type that
belong to staff start restricted: the default role is denied the permission
and the named preset roles are allowed it (milsim `operations`:
`messages.send` for Admin, Moderator, Officer; milsim `command net`:
`net.transmit` for the same; creator `polls`: `messages.send` for Admin,
Moderator). No `kind`, or `blank`, makes an empty community as before; an
unknown kind is `400` keyed `kind`. `GET /api/v1/communities/kinds` (any
session) lists them, `blank` included:

```json
{ "items": [ { "id": "milsim", "name": "Milsim unit",
  "summary": "Ops calendar, applications, squad voice",
  "categories": [ { "name": "Information",
    "channels": [ { "type": "announcement", "name": "announcements" }, … ] }, … ] }, … ] }
```

A community is returned as:

```json
{ "id": "…", "name": "Heresy Gaming", "tag": "HGN", "description": "",
  "ownerId": "…", "status": "active", "memberCount": 12,
  "createdAt": "…", "deletesAt": null, "isOwner": false, "permissions": ["members.invite"] }
```

`permissions` is the caller's effective set; `isOwner` and `permissions` are
present on single-community responses, not in lists. A non-member gets `404`
for every community route, whether or not the community exists.

**Permissions.** `GET /api/v1/permissions` lists every name with a
description and `channelScoped`: `community.manage`, `roles.manage`,
`members.invite`, `members.kick`, `members.ban`, `members.nick`, `applications.review`,
`audit.view`, `emotes.manage`, and the channel-scoped `channels.view`, `channels.manage`,
`messages.send`, `messages.react`, `messages.manage`, `documents.edit` and `events.manage`, and
`voice.connect` (community-wide), and `voice.speak`, `voice.whisper`,
`voice.broadcast`, `voice.video`, `voice.share`, `voice.moderate`, `stream.live`,
`net.monitor` and `net.transmit` (channel-scoped). Later increments add more. New communities give the default
role `channels.view`, `messages.send`, `messages.react`, `voice.connect`,
`voice.speak`, `voice.video`, `voice.share`, `net.monitor` and `net.transmit` (migrations
0017, 0018, 0044, 0046, 0047 and 0049 added the last eight to existing default roles). The
default role does not make invites: an invite link lets people in without
approval, so owners grant `members.invite` to the roles they trust (migration
0057 removed it from existing default roles). The
owner holds everything everywhere; for everyone else, see "Permission model"
in ARCHITECTURE.md: community-wide roles, plus group roles inside their group,
adjusted by group and channel overrides.

**Preset roles.** A new community also starts with four ordinary roles above
the default role (Weft decision "Backend 09: preset editable roles"), which
nobody holds until assigned and which the owner can rename, change, move or
delete like any other: `Admin` (position 4, every permission), `Moderator` (3:
`members.kick`, `members.ban`, `members.nick`, `applications.review`,
`audit.view`, `messages.manage`, `voice.moderate`), `Officer` (2: `applications.review`, `documents.edit`,
`events.manage`) and `Member` (1, no permissions beyond the default role's).
Existing communities are not changed.

**Roles.** Ordered by `position`; 0 is the default role (`isDefault`), held by
every member, which can be edited but not moved, assigned or deleted. A new
role starts at position 1. With `roles.manage` you may create, edit, move
(`PUT` with `position`), assign, remove and delete only roles below your own
highest role, switch on or off only permissions you hold, and change only the
roles of members you outrank (or your own). Assigning, removing or deleting a
role gives or takes its permissions, so it also needs every permission the
role carries: nobody can raise their own permissions by assigning themselves a
lower role. Breaking these rules is `403`.

**Copying a role** (Backend 09). `POST …/roles/{roleId}/clone` `{ "name"? }`
creates a role at position 1 with the source's colour, permissions and group,
and copies of the source's group and channel overrides; nobody holds it.
`name` defaults to `<source name> copy`, shortened to fit 40 characters. It
needs what creating that role needs (`roles.manage`, a role above the default,
every permission it carries). Each override copied must be one the copier
could set there: `channels.manage` in that group or channel and every
permission it allows or denies (`403` otherwise). `201` with the role;
audited as `role.clone`.

**Group roles.** `POST …/roles` with `groupId` creates a role that applies only
inside that game group; it may hold only channel-scoped permissions, and its
group is fixed. Roles carry `groupId` (`null` when community-wide). Rank comes
from community-wide roles only.

**Nicknames** (Backend 09; Weft decision "Backend 09: Discord import,
deletion grace period, nicknames"). A member's `nickname` is their name in
this community (`null` when unset; members lists include it). `PUT
…/members/{userId}/nickname` `{ "nickname": "…" | null }` sets or clears it:
anyone for themselves, and with `members.nick` for members they outrank
(`403` otherwise; `404` for non-members). Up to 32 characters on one line,
trimmed; blank clears it. `204`; audited as `member.nickname`. Leaving the
community forgets it.

**Members.** `members.kick` removes a member you outrank; nobody outranks the
owner. Anyone but the owner may leave (`POST …/leave`); the owner must first
transfer ownership (`POST …/owner` with `{ "userId" }`) to an active member.

**Deletion** (Weft decision "Backend 09: Discord import, deletion grace
period, nicknames"). `DELETE /api/v1/communities/{id}` (owner) does not delete
at once: it returns the community with `deletesAt`, seven days ahead, and
audits `community.delete`. Until then members can still see it and leave,
but every other change is `409 community_deleting`, invites and applications
no longer let anyone in, and discovery leaves it out. `POST …/restore` (owner)
cancels the deletion and returns the community (`deletesAt: null`, audited as
`community.undelete`); `409` if no deletion is pending or the seven days have
passed. The server purges
communities whose grace has ended within the hour after. Instance
administrators' `DELETE /api/v1/admin/communities/{id}` still deletes at once.

**Bans.** `members.ban` bans an account with `POST …/bans` `{ "userId",
"reason" }` (reason at most 200 characters; banning again replaces it). A
member must be outranked, as for kicking; an account that is not a member can
be banned pre-emptively. Nobody can ban the owner or themselves. Banning
removes the member, and a banned account trying to join gets `403 banned`. An
instance administrator cannot transfer ownership to a banned account. `GET
…/bans` lists bans newest first (`{ userId, username, reason, bannedBy,
createdAt }`); `DELETE …/bans/{userId}` lifts one.

**Recruitment and applications.** Communities carry `recruitment` and
`applicationQuestions`. `recruitment` is `closed` (the default: invite only,
and invisible to non-members), `application` or `open`;
`community.manage` sets both with `PUT …/recruitment` `{ "recruitment",
"applicationQuestions" }` (at most 10 questions of 1–200 characters).
Recruiting, active communities are visible to every signed-in account:
`GET /api/v1/communities/discover?q=` (by name; `q` matches name or
description) and `GET /api/v1/communities/discover/{id}`, each item `{ id,
name, tag, description, recruitment, applicationQuestions, memberCount }`.
`POST …/apply` with `{ "answers": [] }` returns `{ "outcome": "joined",
"community" }` (200) for `open`, or `{ "outcome": "applied", "application" }`
(201) for `application`; there must be one answer of 1–2000 characters per
question. Non-recruiting or suspended communities are `404`, banned accounts
`403 banned`, members `409`. An account has at most one pending application
per community, and after a denial waits 24 hours to apply again (`409`).
Applications keep the questions as they were when submitted:

```json
{ "id": "…", "communityId": "…", "userId": "…", "username": "kestrel",
  "displayName": "Kestrel", "questions": ["Main game?"], "answers": ["Arma 3"],
  "status": "pending", "createdAt": "…", "decidedAt": null }
```

Applicants list their own with `GET /api/v1/applications` and withdraw a
pending one with `DELETE /api/v1/applications/{id}`. Reviewers with
`applications.review` list a community's with `GET …/applications?status=`
and decide with `POST …/applications/{applicationId}/approve` or `/deny`
(`409` if already decided, or when approving a banned applicant). Approval
makes the applicant a member.

**Invites.** `members.invite` creates invites (`{ "maxUses": 1–1000,
"expiresInHours": 1–720 }`, defaults 1 and 168). The `code` is in the creation
response only. `POST /api/v1/communities/join` with `{ "code" }` joins and
returns the community; an unknown, used-up, expired or revoked code, a
suspended community, or a code whose maker no longer holds `members.invite`
there (or has left), is `404`. Using a code for a community you are already in
returns it without using the invite, even when the code is used up (signing up
with a single-use invite uses it). Creators revoke their own invites while
they hold `members.invite`; `community.manage` revokes any.

`GET /api/v1/invites/{code}` needs no session: it answers what an invite page
shows, `{ "communityName", "communityTag", "serverName", "registration",
"usable" }`, where `registration` is the server's policy and `usable` is false
for a used-up, expired or revoked code, a suspended or deleting community, or
a maker who may no longer invite.
An unknown code is `404`. Limited to 10 requests per client per minute.

**Audit log.** `GET …/audit` (needs `audit.view`), newest first: `{ id,
actorId, actorKind, action, targetId, createdAt }`. `actorKind` is `user` or
`bot` (Backend 10), or `automation` for what an automation did on its
creator's authority (`actorId` is the creator; `webhook` is reserved). Actions: `community.create`,
`community.update`, `owner.transfer`, `group.create`, `group.update`,
`group.delete`, `category.create`, `category.update`, `category.delete`,
`channel.create`, `channel.update`, `channel.delete`, `override.set`,
`role.create`, `role.update`,
`role.delete`, `member.role.add`, `member.role.remove`, `member.join`,
`member.leave`, `member.kick`, `member.ban`, `member.unban`, `bot.add`,
`voice.mute`, `voice.unmute`, `voice.deafen`, `voice.undeafen`, `voice.move`,
`voice.disconnect` (target: the member),
`recruitment.update`, `application.approve`, `application.deny`,
`invite.create`,
`invite.revoke`, and the
instance actions `community.suspend` and `community.restore`.

**Groups, categories and channels.** A community is divided into game groups
(`GET`, `POST …/groups`, `PUT`, `DELETE …/groups/{groupId}`; `{ "name",
"game", "position" }`). Categories (`…/categories`; `{ "groupId", "name",
"position" }`) and channels belong to a group or are community-wide
(`groupId: null`). Channels (`…/channels`) are:

```json
{ "id": "…", "groupId": null, "categoryId": "…", "type": "text",
  "name": "lobby", "topic": "", "position": 0, "archived": false,
  "unreadCount": 3, "mentionCount": 0 }
```

`unreadCount` and `mentionCount` are the caller's (see "Unread" under
Messages, and Notifications).

`type` is one of `text`, `announcement`, `forum`, `voice`, `stream`, `welcome`,
`rules`, `calendar`, `scheduling`, `application`, `form`, `poll`, `blog`,
`media`, `list`, `documents`, `net` (a radio net, see Voice; direct messages are not community channels).
`type` and `groupId` are fixed at creation; `PUT …/channels/{channelId}`
replaces `name`, `topic`, `categoryId`, `position` and `archived`. Voice and
`stream` channels also carry `voiceQuality`: a preset (see "Voice quality
limit" under Communities) or `null` to use the community's, the default.
Create and `PUT` take it; a `PUT` without it keeps it, and on any other channel
type it is `400` keyed `voiceQuality`. A channel's
category must be in the channel's group. `GET …/channels` lists only channels
the caller can view, by position, and `GET …/categories` only categories
they can view (`channels.view` there); a channel or category they cannot view
is `404`, like a missing one, for anything addressed to it. While the
community is suspended or being deleted, a change answers with that state
first, whether the place is visible, hidden or missing. Creating, editing and deleting needs
`channels.manage` where the object lives: in the group for groups,
community-wide (or in the group) for a new category or channel, in the
category for a category, and in the channel for a channel. A new or copied
channel in a category also needs `channels.manage` in that category. An
existing channel moving into or out of a category (`categoryId`), and
deleting a category, also need that the caller could clear each of the
category's overrides (see Overrides; `403` otherwise), since its channels
gain or lose them. Deleting a category keeps its channels; deleting a group
deletes its categories and channels, so it needs `channels.manage` in each
of them (`404` for one the caller cannot see), and is refused (`409`) while
it still has roles, or if a category or channel joined it meanwhile.
Limits: 50 groups, 200 categories, 500 channels.

**Icons.** A community and each of its groups may have a custom icon:
`PUT …/icon` or `PUT …/groups/{groupId}/icon` with the image as the request
body (PNG, JPEG, GIF or WebP, detected from the bytes; at most 256 KiB, and
within the server's upload limit) answers `200 { "iconId" }`, replacing any
icon there was. `DELETE` the same path removes it (`204`; `404` if there is
none). The community icon needs `community.manage`; a group icon needs
`channels.manage` in the group. Communities and groups carry `iconId` (or
`null`); members fetch the image with their session at
`GET /api/v1/icons/{iconId}`. Icons count against the community's storage. A
bad image is a `400` keyed `body`. Audit: `community.icon.update`,
`community.icon.remove`, `group.icon.update`, `group.icon.remove` (target: the
group).

**Importing a Discord template** (Backend 09; Weft decision "Backend 09:
Discord import, deletion grace period, nicknames"). `POST …/import/discord`
with `{ "url": "https://discord.new/<code>" }` (or a
`https://discord.com/template/<code>` link) has the server fetch the template
from Discord; `{ "template": {…} }` takes the template JSON as Discord serves
it instead (up to 1 MiB), for instances that do not fetch. Exactly one of the
two (`400` keyed `url` otherwise). Operators set where templates come from with
`MUSTER_DISCORD_TEMPLATES`: unset means Discord's API, `off` refuses links
(`409`; pasting still works), and any other `http(s)` URL ending in `/` is used
as the endpoint. Unknown templates and bad links are `400` keyed `url`; a
template that does not parse is `400` keyed `template`; Discord not answering
is `503`.

Needs `roles.manage` and community-wide `channels.manage`, a role above the
default, and every permission the imported roles and overrides carry (`403`).
Returns `{ "categories", "channels", "roles" }` counts; audited as
`community.import`. What is converted:

- Roles (not `@everyone`, whose permissions stay the default role's) are added
  at the bottom of the hierarchy in the template's order, with their colour.
  Discord permissions map to `members.invite`, `members.kick`, `members.ban`,
  `channels.manage`, `community.manage`, `messages.react`, `audit.view`,
  `channels.view`, `messages.send`, `messages.manage`, `roles.manage`,
  `emotes.manage` and `events.manage`; Administrator becomes every permission.
- Categories become community-wide categories; text, voice, stage,
  announcement, forum and media channels become `text`, `voice`, `voice`,
  `announcement`, `forum` and `media` channels in them. Other channel types are
  skipped. Names, topics and positions are cut to Muster's limits.
- A category's or channel's role overwrites become category or channel
  overrides with the channel-scoped permissions (deny wins over allow).
  Several overwrites for one role in one place merge into one override. Member
  overwrites are skipped.
- Members, messages, emoji and settings are not imported. The whole import is
  refused (`409`) if it would pass 250 roles, 200 categories or 500 channels;
  nothing is created.

**Copying a channel** (Backend 09). `POST …/channels/{channelId}/clone`
`{ "name"? }` creates a channel with the source's type, group, category,
topic and position, unarchived, with copies of its overrides. Its content
(messages, events, documents, forms and the rest) is not copied. `name`
defaults to `<source name> copy`, shortened to fit 80 characters. Needs
`channels.manage` where the source is, and each copied override must be one
the copier could set (a role below theirs or a member they outrank, and every
permission it touches; `403` otherwise), and `channels.manage` in its
category; a channel or category you cannot see is `404`.
`201` with the channel; audited as `channel.clone`.

**Overrides.** `GET`, `PUT …/groups/{groupId}/overrides`,
`…/categories/{categoryId}/overrides` and `…/channels/{channelId}/overrides`
with `{ "roleId" | "userId", "allow": [], "deny": [] }` set (or, with both
lists empty, remove) one role's or one member's override there. A category's
overrides (Backend 09) apply to every channel in it: after the group's and
before the channel's own, so a channel can still re-allow or deny what its
category set, and moving a channel to another category changes which apply.
Deleting a category deletes its overrides. Needs `channels.manage` in that
group, category or channel; the
subject must be a role below you or a member you outrank (or yourself); only
channel-scoped permissions may appear, never in both lists; and every
permission the change adds or removes must be one you hold there.

**Suspension.** When an instance administrator suspends a community, its
members can still read it and leave, but every other action returns `403
community_suspended`, and nobody can join.

**Instance administrators** have only these community routes: `GET
/api/v1/admin/communities` (metadata: name, tag, owner, member count, status),
`POST …/{id}/suspend`, `POST …/{id}/restore`, `DELETE …/{id}`, and `POST
…/{id}/owner` with `{ "userId" }` (any active account; it joins if needed).
Each is recorded in the instance audit log and the community's audit log.

## Messages — Implemented (Backend 06)

Chat in `text` and `announcement` channels, in direct channels (see
Direct messages), and posts in forum threads (see Forums). A message is:

```json
{ "id": "…", "channelId": "…", "authorId": "…", "webhook": null, "automation": null,
  "body": "Hello **unit**",
  "markup": "markdown", "createdAt": "…", "editedAt": null, "replyToId": null,
  "threadId": null, "threadReplyCount": 0, "pinned": false,
  "reactions": [{ "emoji": "🔥", "count": 2, "byMe": true }],
  "attachments": [], "embeds": [] }
```

`authorId` is `null` once the author's account is deleted, and for webhook
posts. `webhook` is `{ id, name }` for a message an incoming webhook posted
(see Incoming webhooks): show `name` as its author; `id` is `null` once the
webhook is deleted. It is `null` for messages people wrote. `automation` is
the same for a message an automation posted (see Automations). `threadId` is the
forum thread of a forum post, `null` otherwise; a forum post also has
`postNumber`, its number in the thread (see Forums). `reactions` lists
each emoji in the order it was first added; `byMe` is whether the account
reading it reacted with it. `attachments` lists the files sent with it
(see Files); `embeds` is always empty for now (link embeds come later).

- `GET /api/v1/channels/{id}/messages?cursor&limit`: newest first; pass the
  previous page's `nextCursor` for older messages. Needs `channels.view`
  (`404` otherwise, like a missing channel).
- `GET /api/v1/channels/{id}/messages/search?q&cursor&limit`: the messages
  containing the words of `q`, newest first, paginated and permitted like
  the list. Words match whole and in any case, but not other spellings
  (`ops` finds "Ops" but not "op"; `cafe` does not find "café"); `q` uses web-search
  syntax: `"exact phrase"`, `-excluded`, `a or b`. `q` is 1–200 characters on
  one line (`400` otherwise); any such text is accepted, and text with no
  words finds nothing.
- `POST /api/v1/channels/{id}/messages` `{ body, markup?, replyToId? }`:
  `body` is 1–4000 characters, not only whitespace, without control
  characters other than line breaks and tabs; `markup` is `markdown`
  (default) or `bbcode`; `replyToId` must be a message in the same channel.
  Needs `messages.send` in text and media channels (see Media channels)
  and `messages.manage` in announcement channels; other channel types
  answer `409`, as do archived
  channels. `201` with the message. At most 20 messages per 10 seconds per
  account (`429`).
- `PATCH /api/v1/messages/{id}` `{ body }`: the author only, while they may
  still post there.
- `DELETE /api/v1/messages/{id}`: the author, or anyone with
  `messages.manage` in the channel. Replies stay, with `replyToId` cleared.
- `PUT /api/v1/messages/{id}/pin` `{ pinned }`: needs `messages.manage`; at
  most 50 pinned messages per channel.
- `PUT /api/v1/messages/{id}/reactions/{emoji}`: adds the caller's reaction
  and returns the message; adding it again changes nothing. Needs
  `messages.react`. `{emoji}` is one percent-encoded emoji: a pictograph
  with optional presentation selector or skin tone, joined sequences
  (`👨‍👩‍👧`), keycaps (`1️⃣`) and flags, at most 16 code points; text such as
  `o7` and several emoji side by side are `400`. Custom community emotes
  come with Backend 07. At most 20 different emoji per message (`409` for a
  new one beyond that).
- `DELETE /api/v1/messages/{id}/reactions/{emoji}`: removes the caller's
  reaction, if any, and returns the message; needs only `channels.view`.
  Adding and removing are refused in archived channels (`409`), and limited
  to 30 per 10 seconds per account (`429`). Clients toggle with `PUT` or
  `DELETE` according to `byMe`, so a retried request cannot undo itself.

**Unread.** Each member has a read position per channel: the newest message
they have read. `unreadCount` on channels counts the messages after it
written by others, up to 1000 (show "999+"). Only messages sent since the
member last joined the community ever count: without a position, counting
starts at the join; positions are only ever messages sent since joining;
and leaving (or being removed from) the community forgets its positions.
Sending a message moves the sender's position to it. Forum channels always
report `unreadCount` and `mentionCount` 0: their topics have read markers
of their own (see Forums). Mentions in forum posts still notify.

- `POST /api/v1/channels/{id}/read` `{ messageId? }`: moves the caller's
  position to `messageId` (a message in this channel, `400` otherwise), or to
  the channel's newest message without it. Positions only move forward; an
  older `messageId`, or one sent before the caller joined, changes nothing.
  Needs `channels.view`. `204`. When the
  position moves, the caller's connections receive
  `channel.read` `{ channelId, lastReadId }`, so other devices can clear the
  count.

**Mentions.** `@username` in a message's body, at the start or after
whitespace, mentions that account (any case; letters, digits and `_`), as
clients highlight it. Sending a message notifies each mentioned member who
can view the channel, except the author and suspended accounts; at most 20
accounts per message. Edits do not notify. See Notifications.

**Typing.** `POST /api/v1/channels/{id}/typing` (no body) says the caller is
writing there; it needs the same permission as posting, and archived channels
and channels without chat answer `409`. `204`. The connected members who can
view the channel, except the caller, receive `typing.started`
`{ channelId, userId }`, at most once per member and channel every 5
seconds; extra calls are accepted and dropped. Clients call it about every 3
seconds while the user types, show the indicator for about 10 seconds after
the last event, and clear it when that member's message arrives. Nothing is
stored. At most 20 calls per 10 seconds per account (`429`).

**Idempotency.** `POST …/messages` accepts `Idempotency-Key: <client UUID>`.
A repeat with the same key by the same account returns the original message
with `200` instead of creating a duplicate, also when two retries race (a
unique index decides). Reusing a key for another channel is `409`.

**Events.** `message.created` and `message.updated` `{ message }`, and
`message.deleted` `{ messageId, channelId }`, go to the connected members who
can view the channel when the event is sent, resolved with the same rules as
the API. A reaction that changes something sends `message.updated`; in every
`message` event, `byMe` is set for the member receiving it. Events from
concurrent requests can arrive out of order; the latest read of the message
wins.

## Concurrency — Planned

- **Optimistic concurrency** (documents, Backend 07): writes carry the
  `revision` they were based on; a stale revision returns `409 conflict` with the
  current revision, never a silent overwrite.

## Realtime events (Backend 05)

One authenticated WebSocket per client window at `GET /api/v1/realtime`.

**Connecting.** Browsers cannot set `Authorization` on a WebSocket, and tokens
must not appear in URLs (they end up in logs). The client sends
`{ "type": "auth", "token": "…" }` as its first frame, within 10 seconds. The
server answers `{ "type": "ready", "userId", "presence" }` (`presence` is the
status the user chose) and then sends events. An account may hold 10
connections at once, and one client address may open 30 a minute (more are
refused with `429` before the upgrade).

**Events** are JSON text frames discriminated by `type`, using the names in
`RealtimeEvent` (`app/src/services/types.ts`). New types are additive;
clients ignore types they do not know. `connection.state` is produced by the
client itself, not sent by the server. Implemented so far:

- `presence.changed` `{ userId, presence }` (below).
- `message.created`, `message.updated`, `message.deleted` (see Messages).
- `channel.read`, to the reader's own connections (see Messages, Unread).
- `notification.created` `{ notification }`, to the recipient's connections
  (see Notifications).
- `typing.started` (see Messages, Typing).
- `forum.thread.created` `{ thread }`, `forum.thread.updated` `{ thread }`,
  `forum.thread.deleted` `{ threadId, channelId }` (see Forums).

- `voice.joined`, `voice.updated` `{ communityId, channelId, userId, muted,
  deafened }` and `voice.left` `{ communityId, channelId, userId }`, to members
  who can view the channel (see Voice).

**Delivery** goes only to users allowed to see the event's subject, decided
when it is sent. Each connection has a bounded queue: a client that cannot
keep up is disconnected and resynchronizes over REST after reconnecting,
matching the frontend's invalidate-everything-on-reconnect behaviour. There is
no replay log. Fan-out is in memory, for a single server process.

**Keeping alive.** The server pings every 30 seconds and closes a connection
it has heard nothing from (not even a pong) for 75 seconds. Clients may send
pings; they need not send anything else, and unknown frames are ignored. More
than 60 frames in 30 seconds, or a frame over 16 KiB, closes the connection.

**Ending.** Revoking a session (logout, revocation, password change, an
administrator) or suspending the account closes its sockets at once: a
database trigger tells the server, whatever code path made the change. Each
socket also re-checks its session every 30 seconds, which covers expiry.

| Close code | Meaning | Client should |
| --- | --- | --- |
| `4001` | Authentication failed, or the session ended or was closed by the server (including a full queue) | Check its session (`GET /api/v1/auth/me`); sign in again or reconnect |
| `4008` | Too many or too large frames | Reconnect, and send less |
| `4009` | Nothing heard for 75 seconds | Reconnect |
| `4029` | 10 connections already open for this account | Close one |
| `1013` | The server was still ending this account's voice media from its last socket (sent only if that takes over 5 seconds) | Reconnect |

### Presence

A user's presence is the status they chose (`online`, `idle`, `dnd` or
`invisible`, kept across restarts) combined with whether they have a
connection open. Others see `offline` when the user is not connected or is
invisible; the user always sees their own choice.

- Only people who share a community with the user receive their
  `presence.changed` events, and only while connected. A user's own sockets
  receive their own status when they change it.
- `PUT /api/v1/presence` `{ "presence": "online" | "idle" | "dnd" |
  "invisible" }` sets it and announces the change. `offline` is refused: it is
  what others see, not a choice.
- `GET /api/v1/communities/{id}/presence` (members only, `404` otherwise)
  returns `{ "items": [{ userId, presence }] }`: the members who do not appear
  offline, for a client's initial view; events keep it current.

## Bot accounts — Implemented (Backend 10)

A bot is an account a person owns and runs as a program (Weft decision
"Backend 10: bot accounts"). It sends its token as `Authorization: Bearer`
and uses the same REST API and realtime socket as people, with the same
permission checks and rate limits. It has no password, key or Steam
identity, so nobody signs in as it.

- `GET /api/v1/bots`: the caller's bots, `{ items: [{ id, username,
  displayName, createdAt }] }`.
- `POST /api/v1/bots` `{ username, displayName }`: `201` with the bot plus
  `token`, shown only here and when it is replaced. Usernames share the
  people's namespace and rules. At most 10 bots per person (`409`).
- `PATCH /api/v1/bots/{id}` `{ displayName }`.
- `POST /api/v1/bots/{id}/token`: a new token; earlier ones stop working at
  once and the bot's sockets close (`4001`).
- `DELETE /api/v1/bots/{id}`: deletes the account; its messages stay without
  an author. Another person's bot is `404` on all three.
- `POST /api/v1/communities/{id}/bots` `{ botId }`: the bot's owner adds it to
  a community where they hold `community.manage` (`403` otherwise; `400`
  keyed `botId` for someone else's bot; `403 banned` for a banned bot). `204`,
  also when it is already a member. It joins with the default role; give it
  roles like anyone. Kicking or banning removes it.

A bot's token never expires. It stops working while the owner's account is
not active, and the bot is deleted with its owner.

**What bots cannot do** (`403 bot_not_allowed`): account and identity routes
(`/api/v1/auth/sessions…`, `/password`, `/2fa…`, `/api/v1/account/…`,
key and Steam sign-in, registration and instance invites), managing bots,
creating, joining or applying to communities, and adding bots. A bot never
owns a community: transferring ownership to one is `400`. `GET
/api/v1/auth/me` and the member list show `bot: true` for bots, and the
community audit log records `actorKind: "bot"` for what bots do.

## Incoming webhooks — Implemented (Backend 10)

A webhook is a secret address that posts messages into one `text` or
`announcement` channel: for game servers, alerts and scripts. Managing
webhooks needs `channels.manage` in the channel (`403` for members without
it, `404` for channels the caller cannot see).

- `GET /api/v1/channels/{id}/webhooks`: `{ items: [{ id, channelId, name,
  createdBy, createdAt }] }`, oldest first.
- `POST /api/v1/channels/{id}/webhooks` `{ name }` (1–80 characters on one
  line): `201` with the webhook plus `token` and `path`
  (`/api/v1/webhooks/{id}/{token}`, relative to the server's origin). The
  token is shown only here and when it is replaced; the server stores its
  SHA-256 hash. Other channel types are `409`, as are more than 10 webhooks
  in one channel.
- `PATCH /api/v1/webhooks/{id}` `{ name }`: renames it. Earlier posts keep
  the name they were posted under.
- `POST /api/v1/webhooks/{id}/token`: a new token and `path`; the old token
  stops working at once.
- `DELETE /api/v1/webhooks/{id}`: `204`. Its posts stay, with `webhook.id`
  `null`.

All four are recorded in the community audit log (`webhook.create`,
`webhook.update`, `webhook.token`, `webhook.delete`).

**Posting.** `POST /api/v1/webhooks/{id}/{token}` needs no session:
`{ body, name?, markup? }`. `body` follows the rules for messages; `name`
(1–80 characters on one line) replaces the webhook's name for this post;
`markup` is `markdown` (default) or `bbcode`. Discord's field names are
accepted too (`content` for `body`, `username` for `name`) and other fields
(embeds, avatars) are ignored, so tools that post to Discord webhooks work
by changing the address. `201` with the message, which reaches the channel's
viewers as `message.created`. An unknown webhook and a wrong token are both
`404`. Archived channels are `409`, as is a channel whose type no longer
takes webhooks; a community being deleted is `409 community_deleting`, a
suspended one `403 community_suspended`. At most 30 posts a minute per
webhook (`429`). Webhook posts have no author: nobody can edit them (people
with `messages.manage` can delete them), and they notify nobody of mentions.

## Outgoing webhooks — Implemented (Backend 10)

Community events delivered to addresses the community's managers chose, so
self-hosters can connect n8n, Node-RED or their own scripts. Managing them
needs `community.manage` (`403` otherwise). At most 10 per community.

- `GET /api/v1/communities/{id}/outgoing-webhooks`: `{ items: [{ id, url,
  events, createdBy, createdAt }] }`.
- `POST /api/v1/communities/{id}/outgoing-webhooks` `{ url, events }`: `201`
  with the webhook plus `secret` (`whsec_…`), shown only here and when it is
  replaced. `url` is an `https://` address of at most 500 characters on the
  public internet (`400` keyed `url` otherwise; see `MUSTER_OUTBOUND_ALLOW_LOCAL`
  in the deployment guide). `events` lists one or more of `member.joined`
  and `member.left`.
- `PATCH …/outgoing-webhooks/{webhookId}` `{ url?, events? }`. Deliveries not
  yet made go to the new address.
- `POST …/outgoing-webhooks/{webhookId}/secret`: a new secret; every later
  attempt, retries included, is signed with it.
- `DELETE …/outgoing-webhooks/{webhookId}`: `204`; undelivered events are
  dropped.
- `POST …/outgoing-webhooks/{webhookId}/test`: `202`; queues a `webhook.test`
  event for this webhook only.
- `GET …/outgoing-webhooks/{webhookId}/deliveries`: the latest 50 deliveries,
  newest event first: `{ eventId, type, status, attempts, lastStatus,
  lastError, nextAttemptAt, updatedAt }`, with `status` `pending`,
  `delivered` or `failed`. Kept a week after they finish.

A webhook of another community is `404` through this one. Changes are
recorded in the community audit log (`outgoing_webhook.create`, `.update`,
`.secret`, `.delete`).

**Events.** Each event is a `POST` of this envelope as JSON:

```json
{ "id": "…", "type": "member.joined", "version": 1, "occurredAt": "…",
  "instanceId": "…", "communityId": "…",
  "resource": { "kind": "member", "id": "…" },
  "data": { "userId": "…", "username": "kestrel", "via": "invite" } }
```

- `member.joined`: `data.via` is `invite`, `open` (open recruitment),
  `application`, `transfer` (an instance administrator handed the community
  to someone not yet a member) or `bot` (its owner added it).
- `member.left`: `data.reason` is `left`, `kicked` or `banned`.
- `webhook.test`: `resource` is the webhook; `data.requestedBy` the manager.

The event is written in the transaction that made the change, so it exists
exactly when the change does. Receivers deduplicate on `id`, which is the
same on every attempt.

**Signatures** follow the Standard Webhooks specification: headers
`webhook-id` (the envelope's `id`), `webhook-timestamp` (Unix seconds) and
`webhook-signature: v1,<base64 HMAC-SHA256 over "{id}.{timestamp}.{body}">`,
keyed with the base64 part of the secret after `whsec_`. Any Standard
Webhooks library verifies them; reject timestamps more than a few minutes
old.

**Delivery.** A `2xx` answer within 10 seconds is a success; redirects are
not followed. Anything else is retried after 30 s, doubling each time (at
most six hours, ±20%), for 8 attempts in all, and then marked `failed`.
Addresses are checked again at each attempt: one that resolves to a private
or reserved address is refused and retried like a failure.

## Automations — Implemented (Backend 10)

"When this happens, do that", set up by a community's managers
(`community.manage`; at most 20 per community). Each automation has one
trigger and one action (Weft decision "Backend 10: automations").

```json
{ "name": "Greeter",
  "trigger": { "type": "member.joined" },
  "action": { "type": "message.post", "channelId": "…", "body": "Welcome {member}!" } }
```

Triggers:

- `{ "type": "member.joined" }`: someone joins, however they join (bots included).
- `{ "type": "rules.accepted", "channelId"? }`: a member accepts the rules,
  in that rules channel if given.
- `{ "type": "message.created", "words": [...], "channelId"? }`: someone (a
  person or a bot) posts a message containing any of 1–20 words or phrases,
  matched as whole words and ignoring case and punctuation ("supply drop"
  matches "Supply-drop!" but not "resupply dropped"); in that chat channel if
  given. Webhook and automation posts never trigger anything.

Actions:

- `{ "type": "role.assign", "roleId" }`: gives a community-wide role to the
  member the event is about (who joined, accepted the rules or posted).
- `{ "type": "message.post", "channelId", "body" }`: posts in a text or
  announcement channel. `{member}` in `body` (1–2000 characters) becomes
  `@username`. The post has no author: `automation: { id, name }` names it,
  like `webhook` on webhook posts, and it notifies nobody of mentions.
- `{ "type": "webhook.send", "webhookId" }`: sends the triggering event's
  envelope (see Outgoing webhooks) to one of the community's outgoing
  webhooks, whatever that webhook subscribes to. This is how a manager
  forwards `message.created` or `rules.accepted`, which webhooks cannot
  subscribe to directly.

**Authority.** An automation acts with its creator's authority: saving it
checks that they may take the action now (assign that role, post there), and
every run checks again. If the check fails (they lost the permission or the
rank, left, or the role, channel or webhook was deleted), the automation
pauses: `enabled: false` with a `pausedReason`, and the run is `skipped`.
Turning it back on checks the action against the manager who does it, who
becomes the creator it acts for. A run that fails for this event only (the
member left meanwhile) is `failed` and the automation keeps running.

An automation never acts on what its creator cannot see: a message posted
or rules accepted in a channel they cannot view is `skipped` for it, whatever
the action, and only channels they can view can be chosen as the trigger's
`channelId` (`400` otherwise). If the creator is no longer a member, the
automation pauses.

Runs happen shortly after the event, in the background, on the same event
stream as outgoing webhooks; role changes they make are in the audit log
with `actorKind: "automation"` and the creator as `actorId`.

- `GET /api/v1/communities/{id}/automations`: `{ items: [{ id, name,
  trigger, action, createdBy, enabled, pausedReason, createdAt }] }`.
- `POST /api/v1/communities/{id}/automations` `{ name, trigger, action }`:
  `201`. Bad fields are `400` keyed `name`, `trigger.words`,
  `trigger.channelId`, `action.roleId`, `action.channelId`, `action.body` or
  `action.webhookId`; an action the caller may not take is `403`.
- `PATCH …/automations/{automationId}` `{ name?, enabled? }`.
- `DELETE …/automations/{automationId}`: its posts stay, under its name,
  with `automation.id` `null`.
- `GET …/automations/{automationId}/runs`: the latest 50 runs, newest first:
  `{ eventId, type, status, error, updatedAt }`, with `status` `pending`,
  `done`, `skipped` or `failed`.

Changes are recorded as `automation.create`, `automation.update` and
`automation.delete`.

## Media — In progress (Backend 13)

Muster's own media engine: mediasoup, run in-process (`docs/backend/MEDIA.md`
§9). It replaced LiveKit (Backend 12's first engine) on 2026-12-07.
Present when the `media.webrtc` capability is advertised; otherwise these
endpoints answer `503` `media_unavailable`. Clients use mediasoup's
parameter shapes (as mediasoup-client or a libwebrtc client speaking the
same parameters); every body uses camelCase.

- `POST /api/v1/media/capabilities` `{ communityId }` needs `voice.connect`
  and returns the community router's RTP capabilities. Opus asks for
  in-band FEC (`useinbandfec: 1`): a sender that enables it reaches every
  listener with it. Video is VP8, H.264 or AV1, forwarded as sent: the
  server never re-encodes, so the codec costs the server about the same
  whichever a client picks. Simulcast (VP8) and SVC (AV1) layers are
  passed through. H.264 is one stream: mediasoup cannot switch a viewer
  between H.264 simulcast streams once it forwards one.
- `POST /api/v1/media/transports` `{ communityId, direction, rtpCapabilities? }`
  needs `voice.connect` and returns `201`
  `{ id, direction, iceParameters, iceCandidates, dtlsParameters }`.
  `direction` is `send` or `recv`; a receiving transport needs the client's
  `rtpCapabilities` and a sending one takes none (`400` otherwise). A member
  has at most one of each per community: creating another replaces it, and
  closes what ran on the old one. A member's transports in every community
  are closed once they have had no realtime socket for 10 seconds (a
  client gone without leaving); a page reload keeps them, and so does an
  OBS stream (below).
- `POST /api/v1/media/transports/{id}/connect` `{ dtlsParameters }` → `204`.
  From then on the transport is closed if its ICE has not connected within
  15 seconds, or is lost and not regained within 15 seconds. One never
  connected is kept.
  Needs `voice.connect` again; `400` `media_rejected` when mediasoup refuses
  the parameters (for example a second connect).
- `POST /api/v1/media/transports/{id}/produce` `{ kind, source, rtpParameters }`
  → `201 { id }`, on a sending transport (`409` otherwise). `source` is
  `microphone` or `screenAudio` (`audio`), or `camera` or `screen`
  (`video`); a `kind` that does not match is `400`. One producer per source
  (`409` for a second). Needs `voice.connect` again; a camera also needs
  `voice.video`, and a screen or its sound `voice.share`, in the voice
  channel the member is in, and any of them `stream.live` in a stream
  channel (`403` without, `409` outside any voice or stream channel). Every routing pass checks again: a camera or screen whose
  sender lost the permission or left voice is closed, and the sender gets
  `media.producer.closed` `{ communityId, producerId, source }`. Screen
  sound is heard only from a sender who may speak there (`voice.speak`,
  or `stream.live` in a stream channel), as a microphone is. An empty
  RTCP CNAME is filled in. H.264 with more than one encoding is `400`
  `validation_failed`: simulcast is VP8.
- `DELETE /api/v1/media/producers/{id}` → `204`: stops one of the caller's
  producers (a camera or share turned off), closing every consumer of it.
  Someone else's, or one that is gone, is `404`.
- `POST /api/v1/media/consumers/{id}/layers` `{ spatialLayer, temporalLayer? }`
  → `204`: the highest simulcast or SVC layers the caller's consumer should
  receive, `0` the lowest; a client showing a stream small asks for less.
  A camera or screen consumer starts on its lowest layer, whose key frame
  arrives at once, and is raised to the best its sender offers as soon as
  it forwards, unless the viewer has asked for layers by then; the server
  also steps lower on its own while the listener's bandwidth is short. A
  consumer with one layer ignores it. Someone else's consumer is `404`.
- `DELETE /api/v1/media/transports/{id}` → `204`: closes the transport with
  its producers and consumers.

Another member's transport, or one that no longer exists, is `404`.
Strangers and unknown communities are `404` alike. A member who may no longer
connect (kicked, banned, left, lost `voice.connect`, community suspended or
being deleted) has their transports closed, with everything on them: at
once after a kick, ban, leave, suspension or deletion, and otherwise within
15 seconds.

**Consumers.** Clients never create consumers. Every member with a receiving
transport gets one, created paused, per microphone of a member in a voice
channel they can view (the members `voice.joined` already tells them of),
and one of anyone else the first time they hear them (a whisper or a net),
which they then keep. Routing (Voice, below) resumes exactly the ones they
may hear and pauses the rest, pausing before it resumes so nobody hears an
old and a new audience at once. A consumer that has never run closes when
its speaker moves out of the listener's sight, so consumers never reveal a
member in a channel the listener cannot see. Cameras, screens and screen
sound are only for the others in the sender's voice channel: a consumer is
made, running, when a member is there with the sender, and closed when
either leaves. Screen sound, like speech, is not sent to the deafened, nor
from the server-muted.

- `media.consumer.created`
  `{ communityId, userId, source, consumer: { id, producerId, kind, rtpParameters } }`
  is sent to the listener for each new consumer; `userId` and `source` say
  whose microphone, camera, screen or screen sound it carries. The client consumes it on its receiving transport
  as it is (mediasoup-client `transport.consume`). Paused consumers send
  nothing, so a client may keep every one running.
- `media.consumer.closed` `{ communityId, consumerId }` is sent when one
  goes (its producer or transport closed, its speaker moved out of sight
  before ever being heard, or the listener was cut off).
- `GET /api/v1/media/communities/{id}/consumers` lists the caller's
  consumers there, `{ items: [{ userId, source, consumer }] }`, for a client
  catching up after reconnecting. Needs `voice.connect`.

Producing, creating a transport and closing one route the community again
at once.

**OBS ingest (WHIP).** When the instance owner turns it on
(`MUSTER_MEDIA_OBS_INGEST`), `/api/capabilities` lists `media.whip`, and a
member can stream from OBS or any WHIP client (RFC 9725) as their screen
share, with its sound as the screen's sound, in the voice channel they are
in (MEDIA.md §12). It is routed and limited like a screen from the app.
Off, the key endpoint answers `403` `ingest_disabled`.

- `POST /api/v1/media/communities/{id}/ingest` → `201 { url, streamKey }`:
  a new stream key for the caller in the community, replacing their old
  one and ending a stream sent with it. `url` is where OBS sends it
  (Settings › Stream › Service WHIP, Server); `streamKey` is OBS's Bearer
  Token, shown once (only its hash is kept). Needs `voice.connect`.
- `DELETE /api/v1/media/communities/{id}/ingest` → `204`: removes the key
  and ends a stream sent with it; `404` without one.
- `POST /api/v1/media/whip` with `Content-Type: application/sdp`, the
  offer as body (at most 16 KiB) and `Authorization: Bearer <stream key>`
  → `201` with the SDP answer (`application/sdp`) and in `Location` the
  stream's resource. The key's owner must be in a voice channel with
  `voice.share` there, or a stream channel with `stream.live` (`403`
  without, `409` in neither), and not sharing a screen
  from the app (`409`); a stream they were sending is replaced once the
  new one is up, and kept when the new offer is refused. One audio
  and one video section at most, bundled and sending; Opus, and VP8, H.264
  (constrained baseline, baseline, main or high) or AV1, with RTX and
  simulcast by `rid` or SSRC passed through. Of H.264 simulcast only the
  largest stream is taken (and, by `rid`, answered). Anything else is `400`
  `offer_rejected` with the reason. An unknown key is `401`, another
  content type `415`.
- `DELETE /api/v1/media/whip/{id}` with the stream key → `200`: ends that
  stream; `404` when it is not running (ended or replaced).

A stream also ends when its member loses `voice.share` or leaves voice (on
the next routing pass), loses `voice.connect`, or its client vanishes
without `DELETE` (DTLS closed, or ICE consent lapsing after 30 seconds).
Closing the app does not end it.

## Voice — In progress (Backend 12)

Design and decisions: `docs/backend/MEDIA.md`. Media flows through Muster's
media engine (Media, above): a member is connected to a community's voice
while they have a media transport there. There is no separate connect
step and no token: the media API authenticates with the member's session.
(`POST /api/v1/voice/connect`, which issued LiveKit tokens, is gone with
LiveKit.)

**Voice channels.** After connecting, a member joins a voice channel with
`POST /api/v1/voice/channels/{id}/join` (needs `voice.connect` and a channel
they can view; `404` otherwise, `400` for a channel that is not `voice`
or `stream`,
`409` when archived, `503` without the media engine). It returns
`{ userId, communityId, channelId, joinedAt, muted, deafened, audio }`, where
`audio` is `{ maxKbps, stereo }`, what the member may send there (the
effective voice quality limit; only in the join response). An account is in one voice
channel at a time: joining another, in any community, moves it.
`POST /api/v1/voice/leave` leaves (`204`, also when not in one).
`GET /api/v1/voice/communities/{id}/states` lists `{ items: [...] }` in the
same shape for the channels the caller can view. Joins and leaves are sent as
`voice.joined` and `voice.left` events; at most 20 per account per minute.

**Connection test.** For recommending a voice quality, apps measure their
connection the way OBS does before picking a bitrate. `GET
/api/v1/voice/bandwidth-test` answers `204` (for round trips; 60 per account
per minute). `POST /api/v1/voice/bandwidth-test` with up to 256 KiB of raw
bytes answers `{ bytes, micros }`, how long the server spent receiving them
(`413` above 256 KiB; 40 per account per minute). Both need a session and
not the media engine. The web app sends three pings, then 256 KiB chunks one
after another until 5 seconds or 16 chunks (two whole tests fit in the limit).
It takes the slower of the server's time and its own (each upload less a
round trip), since a proxy that buffers request bodies, like nginx by
default, makes the server's time read near zero. It recommends the highest preset
using at most a quarter of the upload, one lower when the round trip is over
300 ms.
**Stream channels** are joined the same way, to watch: there only members
with `stream.live` (not in the default role) are heard, and they alone may
send a camera, screen or screen sound, which everyone in the channel
receives, as in a voice channel. Everyone else there is a viewer: not
heard, sending nothing to see. Losing `stream.live` takes a stream down on
the next routing pass. A streamer can go live from OBS (`media.whip`,
above) by joining the stream channel first. Watchers are the channel's
voice states, so the count is the same list.

**What is live** (`streams` capability). `GET
/api/v1/communities/{id}/streams` lists, newest first, what is live in the
stream channels the caller can view, in the shape
`{ id, title, broadcasterId, communityId, channelId, method, provider,
publicOnProvider, embedUrl, hlsUrl, viewerCount, startedAt }`:

- members live through the server (`method` and `provider` `relay`, `id`
  the streamer's account, `title` the channel's name, `viewerCount` the
  others in the channel, `embedUrl` null). In a channel that broadcasts
  over HLS, `hlsUrl` is the broadcast's playlist while it runs (below),
  otherwise `null`;
- external streams (`method` `external`), a member live on Twitch, YouTube,
  Kick or a self-hosted Owncast, shown through the platform's player at
  `embedUrl`. `publicOnProvider` is `true`: the stream is public on its
  platform whatever the channel's permissions, and clients say so.
  `viewerCount` is `null` (the platform's, not known here).

Clients poll it; there are no events for it yet.

- `GET /api/v1/streams/embed-origins` → `{ items: [{ origin, provider }] }`:
  where players may come from: `https://player.twitch.tv`,
  `https://www.youtube-nocookie.com`, `https://player.kick.com`, and the
  owner's Owncast origins (`MUSTER_EMBED_ORIGINS`, provider `owncast`).
- `PUT /api/v1/channels/{id}/external-stream` `{ embedUrl, title }` → `200`
  with the stream: the caller's external stream in that stream channel,
  replacing their earlier one there. Needs `stream.live` there (`403`),
  a channel they can view (`404`), a stream channel (`400`), not archived
  (`409`). `embedUrl` must be an `https://` address on one of those origins,
  without credentials, at most 2048 bytes; `title` 1 to 100 characters
  (`400` `validation_failed` otherwise). For Twitch the client sets the
  player's `parent` parameter to its own host, as Twitch requires.
- `DELETE /api/v1/channels/{id}/external-stream` → `204`: ends the
  caller's; `404` without one.
- `DELETE /api/v1/channels/{id}/external-streams/{userId}` → `204`: takes
  someone's off the channel; needs `channels.manage` there.

An external stream is listed only while its origin is still allowed and
its streamer still has `stream.live` there; it is deleted with the channel
or when its streamer leaves the community.

**HLS broadcast** (`streams.hls` capability, when the owner runs MediaMTX;
MEDIA.md §17). A stream channel set to broadcast hands each member live in
it to MediaMTX, and viewers anywhere watch the HLS playlist at the
stream's `hlsUrl`, as well as everyone in the channel over WebRTC. The
address is unguessable and new for each broadcast; Muster lists it only
to those who can view the channel, and it stops working when the
broadcast ends, but anyone it is passed to can watch until then.

- `GET /api/v1/channels/{id}/broadcast` → `{ broadcast, available }`:
  whether the channel broadcasts, and whether this server can.
- `PUT /api/v1/channels/{id}/broadcast` → `204`: turns it on. Needs
  `channels.manage` there; a stream channel (`400`); a server with
  MediaMTX (`409` otherwise).
- `DELETE /api/v1/channels/{id}/broadcast` → `204`: turns it off, ending
  its broadcasts.

HLS carries H.264 and MediaMTX does not re-encode, so in a broadcast
channel a camera or screen in any other codec is refused (`400`
`invalid_request`, from `produce` and from WHIP): clients send H.264 there
(OBS does by default). Its sound goes with it: the screen's sound, or else
the streamer's microphone when they are heard. A broadcast starts within
a routing pass of its streamer going live, and one that fails to start is
tried again after 30 s.

Someone in a voice channel without a media transport in the community is
taken out of it, 30 seconds after joining at the earliest, so clients may
connect and join in either order.

**Who hears whom.** Muster resumes, for each listener, the consumers of the
microphones they may hear (Media, Consumers): everyone in the same voice
channel who has `voice.speak` there (channel-scoped, so an override can take
it away). A member without it still hears the channel. Routing is worked out
again after every join, leave or move, after every role, member-role or
override change, when a transport or microphone appears or goes, and on
every check (every 15 seconds), which catches anything else.

**Whispers and commander broadcast.** While a key is held, a member can send
their microphone somewhere other than their channel:
`POST /api/v1/voice/transmit { "target": … }`, then `DELETE
/api/v1/voice/transmit` on release (both `204`). Posting again renews it; it
ends by itself after 10 minutes without renewal, and on a move or leave.
Transmissions are for voice channels (squads, radio nets), never stream
channels: from a stream channel `POST` answers `409`, and nobody in a stream
channel hears one (a whisper to someone there reaches nobody).
Targets:

| `target` | Who hears |
| --- | --- |
| `{ "type": "user", "userId" }` | that person, in whatever voice channel of the community they are |
| `{ "type": "channel", "channelId" }` | everyone in that voice channel |
| `{ "type": "channels", "channelIds": [...] }` | everyone in those voice channels (1–20) |
| `{ "type": "role", "roleId" }` | everyone in voice holding the role |
| `{ "type": "broadcast", "groupId" }` | everyone in the voice channels of that channel group |
| `{ "type": "net", "netId" }` | everyone monitoring that radio net (below) |

The first four need `voice.whisper`, a broadcast `voice.broadcast`, both in
the channel the speaker is in (so a Command channel can grant them and a
squad channel not); neither is on the default role. Target channels must be
voice channels the speaker can view. While transmitting, the speaker's own
channel does not hear them. Listeners keep hearing their own channel as
well. Everything is checked again whenever routing is worked out: losing the
right, or the target, ends the transmission and the speaker is heard in
their channel again. `409` when not in a voice channel, `403` without the
permission, `404` for a target that does not exist or is out of sight,
`400` for a malformed one; at most 240 starts and stops a minute.

**Radio nets.** A channel of type `net` is a radio net: nobody joins it.
Members monitor it to hear it, from whatever voice channel they are in, and
transmit on it with `{ "type": "net", "netId" }` as the transmit target.

- `PUT /api/v1/voice/nets/{id}/monitor` starts monitoring (needs
  `net.monitor` on the net; `404` for anything that is not a net the caller
  can view), `DELETE` stops; both `204` and idempotent. Monitoring is kept
  while out of voice, as a radio keeps its frequencies, and heard only while
  in a voice channel of the net's community.
- `GET /api/v1/voice/nets/monitoring` lists `{ items: [{ communityId, netId }] }`.
- Transmitting on a net needs `net.transmit` on the net (not on the
  speaker's channel). As with whispers, the speaker's own channel does not
  hear the transmission.
- `net.monitor` and `net.transmit` are on the default role (migration 0047
  adds them to existing ones); overrides on a net restrict them. Both are
  checked again whenever routing is worked out.

**Moderation** (Backend 13). Needs `voice.moderate` in the channel the
member is in (in the community when they are not in voice) and a rank above
theirs, as kicking does; nobody outranks the owner. Every action is in the
audit log.

- `PATCH /api/v1/voice/communities/{id}/members/{userId} { muted?, deafened? }`
  sets a server mute or deafen (at least one field; `400` otherwise) and
  returns `{ userId, muted, deafened }`. A muted member is heard by nobody,
  whispers and nets included (`POST /api/v1/voice/transmit` answers `409`); a
  deafened member hears nobody. Routing enforces both, not the client. They
  belong to the membership: they outlast leaving and rejoining voice, and go
  when the member leaves the community. Members in voice get `voice.updated`.
- `POST /api/v1/voice/communities/{id}/members/{userId}/move { channelId }`
  moves a member in voice to another voice or stream channel, ending any
  transmission. Also needs `voice.moderate` in the destination; `404` for
  one the caller cannot view, `400` when neither, `409` when archived, when the member
  could not join it themselves, or when they are not in voice. Returns their
  voice state; viewers get `voice.left` and `voice.joined`.
- `POST /api/v1/voice/communities/{id}/members/{userId}/disconnect` takes a
  member out of their voice channel (`204`, also when not in one). Their
  media transports stay, hearing nobody, and they may join again.
- Voice states (`join`, `GET …/states`) carry `muted` and `deafened`.

- Anyone who may no longer connect (kicked, banned, left, lost
  `voice.connect`, community suspended or being deleted, account gone) has
  their media transports closed, with everything on them: at once after a
  kick, ban, leave, suspension or deletion, and otherwise within 15
  seconds, when the server next checks every member with media.
- `503 voice_unavailable` when the server has no media engine configured
  (the `media.webrtc` feature is then absent from `/api/capabilities`);
  `404` for non-members and unknown communities; `403` without
  `voice.connect`.
- `GET /health/ready` reports `"media": "ok"`, `"unavailable"` or `"off"`.
  Voice is optional, so it never makes the server unready; a media worker
  that dies makes the server exit, for its service manager to restart it.

## Direct messages — Implemented (Backend 06)

One-to-one conversations without a community. A direct channel is a
`Channel` with `type: "dm"`, `communityId: null` and `participantIds`; its
`name` is the other participant's display name. Messages, search,
reactions, typing, unread and read positions use the usual channel and
message routes (see Messages).

**Who.** A member may start a conversation with someone who shares an
active community with them (`403 no_shared_community` otherwise), unless
that person has turned new conversations off (`403
direct_messages_closed`); an existing conversation always opens. Either
participant may post, react and type while they still share an active
community and the other account is active (`403` otherwise); the
conversation stays readable either way, and taking back one's own reaction
or deleting one's own message still works. Nobody else can see it (`404`).
There is no `messages.manage` in conversations: nobody deletes the other's
messages, and pins are not available. Mentions do not notify; a direct
message is already addressed to its reader, so a direct channel's
`mentionCount` equals its `unreadCount`. Deleting either account deletes
the conversation.

- `POST /api/v1/direct-channels` `{ userId }`: the conversation with that
  user: `200` if it exists, `201` if started now. At most 10 new
  conversations per 10 minutes per account (`429`).
- `GET /api/v1/direct-channels?cursor&limit`: the caller's, newest
  conversation first.
- `GET /api/v1/account/direct-messages` → `{ acceptNew }`; `PUT` with
  `{ acceptNew }` (`204`) turns new conversations from others on or off
  (on by default). Existing conversations are unaffected.

The other participant learns of a new conversation from its first
`message.created` event; clients that receive one for an unknown channel
fetch `GET /api/v1/direct-channels`.

### Private calls (Backend 13)

Voice and video calls in a direct conversation go **peer to peer**: the
server rings, relays the two clients' WebRTC signalling and hands out TURN
credentials, and never carries the call's audio or video (MEDIA.md §14).
Always available (`calls` in `/api/capabilities`; `calls.turn` when the
instance has a TURN relay). Either participant may call while they may
still message the other (as for posting, above): `403` otherwise, `404`
for anyone else and for other channels. Calls are kept in memory; a server
restart ends them.

- `POST /api/v1/direct-channels/{id}/call` → `201`
  `{ id, channelId, callerId, calleeId, state, startedAt }`, `state`
  `ringing`. A call already in the conversation is replaced (ended with
  reason `replaced`). At most 10 per account per minute.
- `POST /api/v1/calls/{id}/accept` → `200` with the call, now `active`;
  only by the person called (`409` for the caller or a second accept).
- `POST /api/v1/calls/{id}/signal` `{ data }` → `204`: relays `data`, a JSON
  object of at most 16 KiB (`400` otherwise; `413` for a body over 17 KiB),
  to the other participant as it is, typically an
  `RTCSessionDescriptionInit` or `RTCIceCandidateInit`. Only once accepted
  (`409` while ringing). At most 600 per account per minute.
- `GET /api/v1/calls/{id}/ice-servers` →
  `{ iceServers, iceTransportPolicy, expiresAt }`, the `RTCPeerConnection`
  configuration to use as it is: the instance's STUN addresses, its TURN
  addresses with a credential for the caller valid 12 hours, and `relay`
  when the caller's account is relay-only and the instance has TURN, `all`
  otherwise. Only for a call's participants, so the relay serves calls and
  nothing else.
- `GET /api/v1/account/calls` → `{ relayOnly }`; `PUT` with `{ relayOnly }`
  (`204`) changes it, from the next `ice-servers` request. On by default.
- `DELETE /api/v1/calls/{id}` → `204`: hangs up (or declines, or cancels).
- `GET /api/v1/calls` → `{ items }`: the caller's calls, for a client
  catching up after reconnecting.

Events, to both participants unless noted: `call.ringing { call }`,
`call.accepted { call }`, `call.signal { callId, from, data }` (to the
other one only) and `call.ended { callId, channelId, reason }`, `reason`
being `declined`, `cancelled`, `ended`, `missed` (unanswered for 30
seconds), `replaced` or `disconnected` (a participant without a realtime
connection at two checks 15 seconds apart).

**Privacy.** A direct connection shows each participant the other's IP
address. With `relayOnly` (the default) and a TURN relay on the instance,
`ice-servers` answers `iceTransportPolicy: "relay"`: the client offers only
relay addresses, so the other participant sees the relay's address, never
the account's. Each account's setting hides its own address; the relay's
operator (the instance) still sees both. Without TURN (`calls.turn` absent)
calls are direct whatever the setting, and clients should say so before
calling.

## Forums — Implemented (Backend 06)

Titled, tagged threads in `forum` channels. A thread is:

```json
{ "id": "…", "channelId": "…", "title": "C2 cargo loadouts", "tags": ["Guide"],
  "authorId": "…", "replyCount": 2, "createdAt": "…", "lastActivityAt": "…",
  "pinned": false, "locked": false }
```

A thread's posts are messages of its channel with `threadId` set; the
opening post has the thread's own id. Editing, deleting, reacting, pins,
mentions, search, unread counts and read positions work through the usual
message and channel routes (see Messages). A forum channel takes posts only
in threads: `POST /api/v1/channels/{id}/messages` there is `409`, as are the
thread routes on other channel types.

**Who.** `messages.send` starts threads and replies. A thread's author may
change its `title` and `tags` and delete it; `messages.manage` may do that
to any thread, and pin and lock threads. A locked thread takes no replies
(`409`), except from `messages.manage`; its posts stay editable. The opening
post is deleted only with its thread (`409` on `DELETE /api/v1/messages/{id}`);
deleting a thread deletes its posts. Archived forums take no new threads,
replies or thread changes (`409`). Starting threads and replying count
against the message rate limit.

- `GET /api/v1/channels/{id}/threads?cursor&limit`: pinned threads first,
  then the most recently active.
- `GET /api/v1/channels/{id}/threads?page=N&tag=T`: the same order in numbered
  pages of 25 (`N` from 1; anything else is `400` on `page`):
  `{ items, tags, page, pageCount, total }`. A page past the last has no
  `items`. With `tag`, only threads carrying that tag (ignoring case) are
  listed and counted; an empty `tag` is no filter, and `tag` without
  `page` is `400`. `tags` is every tag used in the forum, once
  whatever its case (in its most used spelling), sorted, whatever the filter
  (the filter's choices).
  Each item is a thread plus what its card shows: `preview` (the opening
  post's first line with text, without Markdown markers or forum tags: its
  own words before any it quotes, a details block's summary, a spoiler as
  "(spoiler)"; at most 140 characters, ending `…` when cut), `lastPostNumber`, `lastPosterId`,
  `recentRepliers` (up to three who replied, the latest first) and
  `replierCount` (everyone who replied, once each).
- `POST /api/v1/channels/{id}/threads` `{ title, tags?, body, markup? }` →
  `201` thread. `title` is 1–120 characters on one line; at most 5 `tags`,
  each 1–24 characters on one line and distinct ignoring case (both are
  trimmed). A tag the forum already uses in another case takes the forum's
  spelling (also when a thread's tags are changed). `body` and `markup` are as for messages. Takes an
  `Idempotency-Key` like sending a message: a retry returns the original
  thread with `200`.
- `GET`, `PATCH`, `DELETE /api/v1/threads/{id}`. `PATCH` takes any of
  `{ title, tags, pinned, locked }`.
- `GET /api/v1/threads/{id}/posts?cursor&limit`: oldest first, the opening
  post first.
- `GET /api/v1/threads/{id}/posts?page=N`: numbered pages of 20 posts by
  `postNumber`: `{ items, authors, previousNumber, page, pageCount, total }`.
  `authors` maps each author on the page to `{ postCount, joinedAt }`: their
  posts in this community's forums the caller can view, and when they joined
  it (`null` if they left). `previousNumber` is the last post before this
  page (`null` on the first), so a gap at the page's start can be shown.
- `GET /api/v1/forum-posts/{id}` → `{ threadId, channelId, postNumber,
  page }`: where a forum post is, for links and notifications. `404` for a
  chat message, or a post in a forum the caller can't view.

**Post numbers.** Each post in a thread has a `postNumber`: the opening post
is 1 and each reply takes the next. Numbers are fixed: deleting a post
leaves a gap, and the posts after it keep theirs, so a number always means
the same post.
- `POST /api/v1/threads/{id}/posts` `{ body, markup?, replyToId? }` → `201`
  message, as sending a message (`Idempotency-Key` included); `replyToId`
  must be a post in the same thread. Moves the thread's `lastActivityAt`.

- `GET /api/v1/communities/{id}/forums` (members): the forum board,
  `{ forums, newestMemberId }`. `forums` has one entry per `forum` channel
  the caller can view, archived ones included, in channel order; channels
  they cannot view are left out entirely:
  `{ "channelId", "archived", "threadCount", "postCount", "lastActivityAt",
  "latestThread": { "id", "title", "authorId", "lastActivityAt" }, "unread" }`.
  `postCount` includes opening posts; `lastActivityAt` and `latestThread`
  (the most recently active thread) are `null` for a forum with no threads;
  `unread` is whether any of its threads is unread to the caller.
  `newestMemberId` is the member who joined the community last. Clients
  show one board per area: the community-wide forums (no group) and each
  game group's, with the categories as sections.
- `POST /api/v1/threads/{id}/read` `{ number }` → `204`: the caller has read
  the thread up to post `number` (from 1). Markers only move forward and
  stop at the last post.
- `POST /api/v1/communities/{id}/forums/read` `{ groupId }` → `204`: marks
  every thread the caller can see in the community-wide forums
  (`groupId: null`) or one game group's read.

**Read markers.** Each member has a marker per thread: the highest post
number read. A thread is unread while it has posts after the marker,
written by others and sent since the member last joined the community; on
numbered pages each thread has `unread`, `firstUnreadNumber` and
`firstUnreadPage` (both `null` when nothing is unread; the page counts posts
by position, since removed posts leave gaps in the numbers). Leaving the community forgets its markers. When
markers arrived, each started from the member's read position in that
forum channel.

Events go to members who can view the channel: `forum.thread.created` and
then `message.created` for a new thread, `message.created` for replies,
`forum.thread.updated` for `PATCH`, and `forum.thread.deleted`. Clients
count a reply from its `message.created` (`threadId`) rather than expecting
a thread update.

## Files and attachments — Implemented (Backend 07)

A file is uploaded to a channel first, then sent with a message:

1. `POST /api/v1/channels/{id}/files?name=<display name>` with the file as
   the raw request body (any `Content-Type`; it is kept for reference only)
   → `201` attachment:
   `{ "id": "…", "name": "hangar shot.png", "sizeBytes": 108, "kind": "image", "url": "/api/v1/files/…" }`.
2. `POST /api/v1/channels/{id}/messages` (or a forum thread or reply) with
   `"attachmentIds": ["…"]`, at most 10. The body may then be empty. Each id
   must be the caller's unsent upload to that channel (`400` otherwise).

Messages list their files in `attachments`, in the order of `attachmentIds`.

**Who.** Uploading needs the right to post in the channel (including direct
channels and forums). Until it is sent, only the uploader can download a
file; unsent uploads expire after a day. After that, whoever can read the
channel can. Deleting the message deletes its files.

**Downloading.** `GET /api/v1/files/{id}` with the session, like any other
route. One `Range` (`bytes=a-b`, `a-`, `-n`) is honoured with `206`, for
seeking in videos; an unsatisfiable one is `416`. `kind` and the served
`Content-Type` come from the file's bytes, never from its name or the
uploader: PNG, JPEG, GIF and WebP are `image`; WebM and ISO media files
(an `ftyp` box: MP4, QuickTime, M4A, M4B, F4V, ...) are `video`
(`video/mp4`), served inline, except image and 3GP brands; everything else
is a `file`, including SVG, HTML, 3GP (`3g..`) and the image brands `heic`,
`heix`, `hevc`, `hevx`, `heim`, `heis`, `hevm`, `hevs`, `mif1`, `mif2`,
`msf1`, `avif`, `avis`, `avio`, `avci`, `avcs`, `crx ` and `jxl `. A `file` is
served as `application/octet-stream` with `Content-Disposition: attachment`.
Every download is `nosniff` with `Content-Security-Policy: default-src 'none'; sandbox`.

**Limits.** Set by the instance administrator; the defaults are starting
values only.
- Per file: 25 MiB in community channels and 25 MiB in direct messages,
  separately adjustable. Bigger uploads are `413 file_too_large`, before
  reading the body when `Content-Length` says so.
- Per community: its files and emotes share a storage budget (5 GiB by default; `0`
  stops uploads). An upload that does not fit is `409 storage_full`. Direct
  message files count against no community.
- 30 uploads per 10 minutes per account (`429`).
- `GET /api/v1/communities/{id}/storage` (members) →
  `{ "usedBytes": 0, "quotaBytes": 5368709120, "maxUploadBytes": 26214400 }`.
- `GET`, `PUT /api/v1/admin/storage` (instance administrators, audited) →
  `{ "maxUploadBytes": 26214400, "maxDirectUploadBytes": 26214400, "communityStorageBytes": 5368709120 }`.
  `PUT` replaces all three; per-file limits are 1 byte to 4 GiB. Lowering a
  limit keeps existing files.

### Media channels

`media` channels are galleries: every post (sent as a message, with
`messages.send`) carries at least one attachment, and only images and
videos (`400` otherwise); the body is an optional caption.

- `GET /api/v1/channels/{id}/media?kind=image|video&cursor&limit` (can view;
  media channels, `409` otherwise): sent images and videos, newest upload
  first, each `{ id, name, sizeBytes, kind, url, messageId, authorId,
  createdAt }`.

## Emotes — Implemented (Backend 07)

A community's custom emotes, written `:name:` in messages:

```json
{ "id": "…", "communityId": "…", "name": "o7", "url": "/api/v1/emotes/…",
  "animated": false, "createdAt": "…" }
```

- `GET /api/v1/communities/{id}/emotes` (members): every emote, by name.
- `POST /api/v1/communities/{id}/emotes?name=` (`emotes.manage`) with the
  image as the raw request body → `201` emote. Names are 2–32 letters,
  digits or underscores, unique in the community ignoring case (`409`).
  The image must be PNG, JPEG, GIF or WebP, detected from its bytes
  (`400` otherwise); `animated` is true for GIFs. At most 256 KiB (or the
  instance's per-file limit, if lower; `413`), at most 200 emotes per
  community (`409`), and the bytes count against the community's storage
  quota (`409 storage_full`). 30 uploads per 10 minutes per account.
- `GET /api/v1/emotes/{id}` (members): the image, served like files.
- `PATCH /api/v1/emotes/{id}` `{ name }`, `DELETE /api/v1/emotes/{id}`
  (`emotes.manage`).

Adding, renaming and deleting are recorded in the community audit log
(`emote.create`, `emote.rename`, `emote.delete`). `emotes.manage` is a
community permission, not in the default role.

## Documents — Implemented (Backend 07)

Wiki pages in `documents` channels (and posts in `blog` channels, see Blogs), nested by `parentId`, in Markdown:

```json
{ "id": "…", "spaceId": "…", "parentId": null, "title": "Handbook",
  "status": "published", "revision": 3, "updatedAt": "…", "publishedAt": "…" }
```

**Who.** `documents.edit` (a channel permission, not in the default role)
creates, edits, moves, publishes, restores and deletes documents, and is
the only way to see drafts. Readers (`channels.view`) see published
documents; a published page whose parent is a draft shows at the top level
(`parentId: null`) to them. Commenting needs `messages.send`; a comment's
author edits it while they may still comment; its author or an editor
deletes it. Archived channels are
read-only: every change, deleting included, is `409` until the channel is
unarchived. Other channel types answer `409`.

- `GET /api/v1/channels/{id}/documents`: every document the caller may see,
  by title, for building the tree (at most 1000 per channel).
- `POST /api/v1/channels/{id}/documents` `{ title, parentId?, markdown? }`
  → `201`, a draft at revision 1. `title` is 1–120 characters on one line;
  `markdown` at most 100 000 characters; `parentId` a document of the same
  channel.
- `GET /api/v1/documents/{id}`; `PATCH` `{ title?, parentId?, status? }`
  (`parentId: null` moves it to the top level; never below itself;
  `status` is `draft` or `published`); `POST /api/v1/documents/{id}/publish`;
  `DELETE` (deletes the documents below it too).
- `GET /api/v1/documents/{id}/content` → `{ id, markdown, revision }`.
- `PUT /api/v1/documents/{id}/content` `{ markdown, baseRevision, note? }`
  → the new content. `baseRevision` must be the current revision, or the
  save is refused with `409 revision_conflict`, so no edit is lost: fetch,
  merge and save again. `note` is at most 200 characters. Saving the
  current text stores no revision and returns the content as it is.
- Each account may store 30 revisions a minute, by saving or restoring
  (`429 rate_limited`). Only stored revisions count: saving or restoring
  the current text, `409` conflicts and refused requests do not.
- `GET /api/v1/documents/{id}/revisions?cursor&limit`: newest first,
  `{ revision, authorId, createdAt, note }`.
  `GET …/revisions/{revision}` adds its `markdown`.
- `POST …/revisions/{revision}/restore`: saves that revision's text as a new
  revision (noted "Restored revision N"); history is never rewritten.
  Restoring the current text stores nothing and returns the content.
- `GET`, `POST /api/v1/documents/{id}/comments` `{ anchor?, body }`: oldest
  first; `anchor` (at most 200 characters) marks where in the text it
  refers to, as the client chooses; `body` 1–2000 characters. 20 comments
  per minute per account.
- `PUT /api/v1/document-comments/{id}` `{ body }`, `DELETE …`.

## Blogs — Implemented (Backend 07)

A `blog` channel's posts are documents (see Documents): written, edited,
published and commented on the same way, with `documents.edit` to write
them. Posts are not nested (`parentId` is `400`). Every document carries
`publishedAt`: when it was first published, `null` before; publishing it
again after making it a draft keeps that date.

- `GET /api/v1/channels/{id}/posts?cursor&limit` (can view; blog channels):
  published posts, newest first by `publishedAt`. Editors find drafts in
  `GET /api/v1/channels/{id}/documents`. Other channel types answer `409`.

## Channel pages — Implemented (Backend 07)

`welcome` and `rules` channels each show one Markdown page:

```json
{ "id": "<channel id>", "markdown": "# Welcome aboard", "revision": 1,
  "updatedAt": "…", "acceptedRevision": null }
```

`acceptedRevision` appears in rules channels only: the revision the caller
last accepted, or `null`.

- `GET /api/v1/channels/{id}/page` (can view): a page never written is
  `""` at revision `0`, `updatedAt: null`.
- `PUT /api/v1/channels/{id}/page` `{ markdown, baseRevision }`
  (`channels.manage`): at most 100 000 characters. `baseRevision` must be
  the current revision (`0` before the first save), or the save is refused
  with `409 revision_conflict`. Archived channels refuse it (`409`).
- `POST /api/v1/channels/{id}/page/accept` `{ revision }` (rules channels,
  members): records that the caller accepted the rules at `revision`, which
  must be the current one (`409 revision_conflict` otherwise, so members
  accept what they read). After the rules change, `acceptedRevision` is
  older than `revision`, for clients to ask again. Accepting the revision
  already accepted changes nothing and emits no `rules.accepted` event.
  Acceptance is recorded only; it blocks nothing. Archived channels refuse it (`409`).
- `GET /api/v1/channels/{id}/page/acceptances?cursor&limit`
  (`channels.manage`, rules channels): current members' latest acceptances,
  `{ userId, revision, acceptedAt }`, by account id.

Other channel types answer `409`.

## Calendar — Implemented (Backend 08)

Community events live in `calendar` channels; personal events belong to one
account and nobody else sees them. An event is a series:

```json
{ "id": "…", "channelId": "…", "communityId": "…", "hostId": "…",
  "title": "CQB training", "description": "", "location": "Platoon Net",
  "start": "2026-10-24T00:00:00Z", "durationMinutes": 120,
  "timeZone": "America/Chicago",
  "recurrence": { "frequency": "weekly", "interval": 1, "until": null, "count": null },
  "participantLimit": 16, "createdAt": "…", "updatedAt": "…" }
```

- `start` is the first occurrence. `channelId` and `communityId` are `null`
  for personal events; `hostId` is `null` once the host's account is gone.
- `timeZone` is an IANA name. Occurrences repeat at the same local time in
  that zone, so a 19:00 Chicago event is 00:00 UTC in October and 01:00 UTC
  after daylight saving ends.
- `recurrence` is `null` or every `interval` (1–99) days, weeks or months
  (`daily`, `weekly`, `monthly`), ending at `until` (the last moment an
  occurrence may start) or after `count` (1–1000) occurrences, or never;
  not both. Monthly events on the 29th–31st fall on the last day of shorter
  months.
- Limits: title 1–200 characters on one line; description up to 4000;
  location up to 200, one line; `start` and `recurrence.until` between
  1900 and 2199 (checked when they are set or changed); `durationMinutes`
  1–10080;
  `participantLimit` 1–10000 or `null`.

Endpoints:

- `GET /api/v1/events?from&to[&channel]`: occurrences overlapping
  `[from, to)`, at most 100 days apart, in start order, from every calendar
  channel the caller can view plus their personal events, or from one
  calendar channel. Each item is the event with `occurrenceStart` and
  `occurrenceEnd` added. `{ items, truncated }`; `truncated` is `true` when
  more than 2000 occurrences matched (ask for a narrower window). Write
  times with `Z` or an encoded `+`.
- `POST /api/v1/channels/{id}/events` (`messages.send` in a calendar
  channel): the caller hosts it. `201`.
- `POST /api/v1/events`: a personal event. `201`; `409` past 1000.
- `GET /api/v1/events/{id}`: the series.
- `PATCH /api/v1/events/{id}` (host, `events.manage`, or the personal
  event's owner): any of the fields above; `recurrence: null` stops
  repetition and `participantLimit: null` removes the limit. The result is
  validated as a whole.
- `DELETE /api/v1/events/{id}` (as for changes): `204`. Deleting someone
  else's event records `event.delete` in the community audit log.

Archived calendar channels refuse creating, changing and deleting events
(`409`). Other channel types answer `409`.

### RSVPs

Members who can view a calendar channel answer each occurrence separately:
`going`, `maybe` or `declined`. Past an event's `participantLimit`, `going`
joins a waitlist: the first `participantLimit` members to choose `going` are
in, the rest wait in the order they chose it (Weft decision "Backend 08:
recurrence, RSVP limits and XP/levels"). When a place frees up (someone
changes their answer or leaves the community, or the limit is raised), the
next in line has it at once. A member promoted by an answer change or a
limit change gets an `event` notification if they can still view the
calendar: one per change, for the earliest occurrence they were promoted
at. Lowering the limit sends the
latest to answer back to wait; choosing `going` again keeps one's place,
choosing something else and then `going` goes to the back.

Occurrences in `GET /api/v1/events` carry `goingCount` (members with a
place), `maybeCount`, `waitlistCount`, and the caller's `myRsvp` (`going`,
`waitlisted`, `maybe`, `declined` or `null`) with `myWaitlistPosition` (1 =
next in line, else `null`).

- `PUT /api/v1/events/{id}/rsvp` `{ occurrence, status }` (can view the
  calendar): `status` is `going`, `maybe`, `declined`, or `null` to withdraw;
  `occurrence` is an occurrence's start. `{ occurrence, myRsvp,
  myWaitlistPosition }`. `400` if it is not an occurrence of the event,
  `409` once it has ended, for personal events, and in archived channels.
- `GET /api/v1/events/{id}/rsvps?occurrence` (can view the calendar):
  `{ occurrence, going, waitlist, maybe, declined }`, account ids, `going`
  and `waitlist` in line order. `409` for personal events.

Changing an event's schedule drops answers to occurrences it no longer has.

### Attendance

After an occurrence starts, its host (or a member with `events.manage`)
marks who attended. Attendance earns XP when levels are on (see Levels).

- `PUT /api/v1/events/{id}/attendance` `{ occurrence, userId, attended }`:
  `204`. `userId` must be a member who can view the calendar (`400`
  otherwise); marking twice changes nothing. Unmarking takes back the XP
  that marking earned. `400` if `occurrence` is not an occurrence of the
  event, `403` for anyone but the host and `events.manage`, `409` before
  the occurrence starts, for personal events, and in archived channels.
- `GET /api/v1/events/{id}/attendance?occurrence` (can view the calendar):
  `{ occurrence, userIds }`, in the order they were marked.

Leaving the community forgets a member's attendance.
### Export

- `GET /api/v1/events.ics?ids=a,b` (signed in): up to 100 events the caller
  can see as an iCalendar (RFC 5545) file, `text/calendar` with an
  attachment disposition. `404` if any id is not an event the caller can
  see, so an export cannot probe for hidden events; `400` for malformed or
  more than 100 ids. Duplicates are ignored.
- Each event is one `VEVENT` with `DTSTART;TZID=<zone>:<local time>`, a
  `DURATION`, and its repetition as an `RRULE`, so calendar apps keep repeats
  at the same local time across daylight saving. Monthly events on the
  29th–31st use `BYMONTHDAY=28,…,<day>;BYSETPOS=-1`, the last day of shorter
  months, as Muster expands them. Each zone used gets a `VTIMEZONE` with its
  offset changes from a day before its first event, from PostgreSQL's
  time-zone database. Where a zone's latest changes follow a yearly rule
  (such as the 2nd Sunday of March at 02:00), that rule is written as a
  repeating observance without end, so events repeating indefinitely keep
  their local time; earlier, irregular changes are listed one by one. Lines
  are folded at 75 octets.

## Polls — Implemented (Backend 08)

Single-choice polls in `poll` channels (`Poll` in the client):

```json
{ "id": "…", "channelId": "…", "authorId": "…", "question": "Next op map?",
  "options": [{ "label": "Everon", "votes": 3 }, { "label": "Arland", "votes": 1 }],
  "totalVotes": 4, "myVote": 0, "closesAt": null, "closed": false, "createdAt": "…" }
```

Votes are secret: members see the counts and their own vote (`myVote`, an
index into `options`), not who voted for what. A poll closes at `closesAt`
or when its author or `messages.manage` closes it early; then votes are
refused.

- `GET /api/v1/channels/{id}/polls?cursor&limit` (can view): newest first.
- `POST /api/v1/channels/{id}/polls` `{ question, options, closesAt? }`
  (`messages.send`): question 1–300 characters, 2–10 different options of
  1–100 characters (compared ignoring case), `closesAt` in the future and at
  most a year ahead. `201`.
- `GET /api/v1/polls/{id}` (can view).
- `PUT /api/v1/polls/{id}/vote` `{ option }` (can view): an index into
  `options`, replacing any earlier vote, or `null` to withdraw. `409` once
  closed.
- `POST /api/v1/polls/{id}/close` (author or `messages.manage`): closing a
  closed poll changes nothing.
- `DELETE /api/v1/polls/{id}` (author or `messages.manage`): `204`.
  Deleting someone else's poll records `poll.delete` in the community audit
  log.

Archived poll channels refuse creating, voting, closing and deleting
(`409`). Other channel types answer `409`.

## Task lists — Implemented (Backend 08)

Tasks in `list` channels, and personal to-dos (`TaskItem` in the client):

```json
{ "id": "…", "channelId": "…", "creatorId": "…", "assigneeId": "…",
  "title": "Restock ammo", "due": "2030-01-10", "priority": "high",
  "done": false, "doneAt": null, "createdAt": "…", "updatedAt": "…" }
```

`due` is a calendar day (`YYYY-MM-DD`) or `null`; `priority` is `high`,
`medium` (the default) or `low`. Lists are shared: whoever may post in a
list channel adds tasks and edits, assigns and completes any of them. A task
is assigned to a member who can view the list, who gets a `task`
notification (target `{ channelId, taskId }`) unless they assigned it to
themselves. Personal tasks (`channelId: null`) are their owner's alone and
are assigned to the owner or nobody. Lists are ordered open tasks first,
then by due day (none last), priority and age.

- `GET /api/v1/channels/{id}/tasks` (can view): `{ items }`, at most 1000.
- `POST /api/v1/channels/{id}/tasks` `{ title, assigneeId?, due?, priority? }`
  (`messages.send`): title 1–200 characters on one line. `201`; `409` once
  the list has 1000 tasks.
- `GET /api/v1/tasks?done`: the caller's personal tasks and the tasks
  assigned to them in list channels they can view; `done=true|false`
  filters.
- `POST /api/v1/tasks`: a personal task. `201`; `409` past 1000.
- `PATCH /api/v1/tasks/{id}` `{ title?, assigneeId?, due?, priority?, done? }`
  (`messages.send` in its list, or the personal task's owner):
  `assigneeId: null` unassigns, `due: null` clears the day, `done` sets or
  clears `doneAt`.
- `DELETE /api/v1/tasks/{id}` (creator or `messages.manage`, or the
  personal task's owner): `204`. Deleting someone else's task records
  `task.delete` in the community audit log.

Archived list channels refuse adding, changing and deleting tasks (`409`).
Leaving a community unassigns the member from its tasks.

## Levels — Implemented (Backend 08)

Experience points and levels, off until a community turns them on (Weft
decision "Backend 08: recurrence, RSVP limits and XP/levels"). Members earn:

- 10 XP for activity — a message, a forum thread or reply, a new or saved
  document, a document comment — at most once a minute per community;
- 50 XP for each event occurrence its host marks them as having attended.

Level `n` takes `100·n²` XP (level 1 at 100, 2 at 400, 10 at 10,000).
Reaching a level grants the roles set as its rewards. They stay if XP later
drops (attendance unmarked); a moderator who removes one removes it until the
member reaches that level again. While levels are off nothing is earned and
earned XP is kept. Leaving the community forgets a member's XP.

```json
{ "enabled": true,
  "rewards": [{ "level": 5, "roleId": "…" }],
  "me": { "xp": 450, "level": 2, "levelXp": 400, "nextLevelXp": 900 } }
```

- `GET /api/v1/communities/{id}/levels` (member): the settings and the
  caller's standing. `levelXp` is where the current level began.
- `PUT /api/v1/communities/{id}/levels` `{ enabled, rewards }`
  (`community.manage`): replaces the settings and returns them. At most 50
  rewards, levels 1–1000, each level–role pair once; the default role cannot
  be a reward (`400`, keyed `rewards.<n>.level`, `rewards.<n>.roleId` or
  `rewards.<n>`). Adding or removing a reward also needs what assigning its
  role needs — `roles.manage`, a higher role and every permission it carries
  (`403`); rewards left as they were need nothing. Audited as
  `levels.update`; rewards granted are audited as `member.level.reward`.
  Deleting a role drops its rewards.
- `GET /api/v1/communities/{id}/levels/members?cursor&limit` (member):
  members with XP, most first: `{ rank, userId, username, displayName, xp,
  level }`, members with equal XP sharing a rank. `409` while levels are off.
## Availability — Implemented (Backend 08)

Members of a `scheduling` channel mark the hours they are free, and see how
many members are free in each hour, to find a time that suits most of them
(the client's `AvailabilityPanel`). Each hour is the start of a UTC hour,
so members in different time zones line up; clients show it in local time.
Who is free is not shown, only how many. Only members who can view the
channel now are counted.

```json
{ "memberCount": 12,
  "slots": [{ "hour": "2026-12-08T01:00:00Z", "availableCount": 8, "mine": true }] }
```

- `GET /api/v1/channels/{id}/availability?from&to` (can view): hours in
  `[from, to)`, at most 31 days apart. `slots` lists, in order, only the
  hours with anyone free.
- `PUT /api/v1/channels/{id}/availability` `{ hours, available }` (can
  view): marks 1–168 of the caller's hours free (`true`) or not. Each is the
  start of a UTC hour, from a day ago to 90 days ahead. `204`. Marks older
  than 30 days are dropped when their owner next changes theirs.

Archived channels keep their grid but refuse changes (`409`). Leaving a
community drops the member's marks there. Other channel types answer `409`.
## Forms — Implemented (Backend 08)

A `form` or `application` channel holds one form (`FormDefinition` in the
client), and each member keeps one response (Weft decision "Backend 08
forms: engineering defaults"). These are separate from membership
applications (Communities), which outsiders send to join.

```json
{ "id": "<channel id>", "channelId": "…", "title": "Officer application",
  "description": "", "kind": "application",
  "fields": [
    { "id": "name", "label": "In-game name", "kind": "text", "required": true, "minLength": 2 },
    { "id": "mic", "label": "Microphone?", "kind": "choice", "required": true, "options": ["Yes", "No"] }
  ],
  "myResponse": { "name": "Kestrel", "mic": "Yes" }, "myStatus": "pending",
  "responseCount": 4, "updatedAt": "…" }
```

- Fields: 1–20, each with an `id` (1–40 lowercase letters, digits, `-` or
  `_`, unique), a `label` (1–200 characters, one line), a `kind` (`text`,
  one line up to 200 characters; `textarea`, up to 4000; `choice`, 2–20
  different options of 1–100 characters), `required`, optional `help` (up to
  300) and, for text kinds, `minLength`.
- Answers are checked on the server: each problem is named in `fields` as
  `answers.<field id>` (`Required`, too short or long, not one of the
  options, or no such field). Answers are trimmed; blank ones are dropped.
- `myStatus` is `submitted` in form channels, and `pending`, `approved` or
  `denied` in application channels. Approving or denying is recorded only;
  it grants nothing.

Endpoints:

- `GET /api/v1/channels/{id}/form` (can view): `404` until a form is saved.
- `PUT /api/v1/channels/{id}/form` `{ title, description, fields }`
  (`channels.manage`): creates or replaces it. Responses keep the fields
  they answered.
- `POST /api/v1/channels/{id}/form/responses` `{ answers }` (can view):
  saves the caller's response, replacing an earlier one; returns the form.
  `409` once an application was decided.
- `GET /api/v1/channels/{id}/form/responses?cursor&limit`
  (`channels.manage`): oldest first, `{ id, channelId, userId, fields,
  answers, status, reviewerId, reviewedAt, createdAt, updatedAt }`.
- `POST /api/v1/form-responses/{id}/approve`, `…/deny` (`channels.manage`,
  application channels): `409` unless pending. Recorded in the community
  audit log as `form.approve` or `form.deny`.

Archived channels refuse saving the form, responding and deciding (`409`).
Other channel types answer `409`.

## Notifications — Implemented (Backend 06)

Each account's notifications, newest first. Kinds so far: `mention` (see
Messages, Mentions), `event` (a place opened up for you; see Calendar,
RSVPs) and `task` (you were assigned a task; see Task lists). A notification (`AppNotification` in the client):

```json
{ "id": "…", "kind": "mention", "title": "Kestrel mentioned you in #ops",
  "body": "first 200 characters of the message", "createdAt": "…",
  "read": false, "snoozedUntil": null,
  "target": { "channelId": "…", "messageId": "…" } }
```

`event` notifications target `{ channelId, eventId, occurrence }`; `task`
notifications target `{ channelId, taskId }`.

- `GET /api/v1/notifications?cursor&limit`: the caller's, snoozed ones
  included (clients hide them until `snoozedUntil`). Notifications from
  channels the caller cannot view now are left out, since they quote those
  channels' messages, and come back if access returns; so a page can hold
  fewer than `limit` items while `nextCursor` says there are more.
- `POST /api/v1/notifications/read` `{ ids, read }`: marks 1–100 of the
  caller's notifications read or unread; ids that are not the caller's are
  ignored. `204`.
- `PUT /api/v1/notifications/{id}/snooze` `{ until }`: `until` is in the
  future and at most 30 days ahead, or `null` to unsnooze. `404` for others'
  notifications. `204`.

A channel's `mentionCount` counts the caller's mention notifications for
messages after their read position; reading the channel clears it, but not
the notifications' `read`. Deleting the message deletes its notifications,
leaving a community deletes the notifications from its channels, and
notifications are deleted after 90 days. A notification keeps the text it
was created with: editing the message does not change it.

## Endpoint index

| Method and path | Auth | Since |
| --- | --- | --- |
| `GET /health/live`, `GET /health/ready` | none | foundation |
| `GET /api/capabilities` | none | Backend 01; `instance` added in Backend 04 |
| `GET /.well-known/muster` (only when listing is on) | none | Backend 04 |
| Indexer: `GET`, `POST /api/v1/directory/instances` | none | Backend 11 |
| `POST /api/v1/auth/login` | none | foundation |
| `POST /api/v1/media/capabilities`, `POST /api/v1/media/transports` | `voice.connect` | Backend 13 |
| `POST /api/v1/media/transports/{id}/connect`, `POST …/produce` | own transport, `voice.connect` | Backend 13 |
| `DELETE /api/v1/media/transports/{id}` | own transport | Backend 13 |
| `DELETE /api/v1/media/producers/{id}` | own producer | Backend 13 |
| `POST /api/v1/media/consumers/{id}/layers` | own consumer | Backend 13 |
| `GET /api/v1/media/communities/{id}/consumers` | `voice.connect` | Backend 13 |
| `POST /api/v1/voice/channels/{id}/join` | `voice.connect`, can view the channel | Backend 12 |
| `POST /api/v1/voice/leave` | signed in | Backend 12 |
| `POST /api/v1/voice/transmit` | `voice.whisper` or `voice.broadcast` in the caller's voice channel | Backend 12 |
| `DELETE /api/v1/voice/transmit` | signed in | Backend 12 |
| `PUT/DELETE /api/v1/voice/nets/{id}/monitor` | `net.monitor` on the net | Backend 13 |
| `GET /api/v1/voice/nets/monitoring` | signed in | Backend 13 |
| `PATCH /api/v1/voice/communities/{id}/members/{userId}`, `POST …/move`, `POST …/disconnect` | `voice.moderate` where the member is (and in a move's destination), outranking them | Backend 13 |
| `GET /api/v1/voice/communities/{id}/states` | member (lists viewable channels) | Backend 12 |
| `POST /api/v1/auth/logout` | session | foundation |
| `GET /api/v1/auth/me` | session | foundation |
| `GET`, `POST /api/v1/bots`; `PATCH`, `DELETE /api/v1/bots/{id}`; `POST …/token` | person (not a bot); own bots | Backend 10 |
| `POST /api/v1/communities/{id}/bots` | the bot's owner, with `community.manage` | Backend 10 |
| `GET`, `POST /api/v1/communities/{id}/automations`; `PATCH`, `DELETE …/automations/{automationId}`; `GET …/runs` | `community.manage` | Backend 10 |
| `GET /api/v1/auth/sessions` | session | Backend 02 |
| `DELETE /api/v1/auth/sessions/{id}` | session | Backend 02 |
| `POST /api/v1/auth/sessions/revoke-others` | session | Backend 02 |
| `POST /api/v1/auth/password` | session | Backend 02 |
| `POST /api/v1/auth/register` | none | Backend 02 |
| `GET /api/v1/auth/2fa` | session | Backend 02 |
| `POST /api/v1/auth/2fa/totp/setup`, `.../totp/enable`, `/api/v1/auth/2fa/disable`, `/api/v1/auth/2fa/recovery-codes` | session | Backend 02 |
| `GET /api/v1/admin/overview` | instance admin | foundation |
| `GET /api/v1/admin/users` (paginated, by username; optional `status` filter) | instance admin | foundation, paginated in Backend 01 |
| `POST /api/v1/admin/users` | instance admin | foundation |
| `PATCH /api/v1/admin/users/{id}` | instance admin | foundation |
| `POST /api/v1/admin/users/{id}/sessions/revoke` | instance admin | foundation |
| `POST /api/v1/admin/users/{id}/approve`, `…/deny` | instance admin | invite joins |
| `POST /api/v1/admin/users/{id}/password` | instance admin | Backend 02 |
| `POST /api/v1/admin/users/{id}/2fa/reset` | instance admin | Backend 02 |
| `GET`, `PUT /api/v1/admin/registration` | instance admin | Backend 02 |
| `GET`, `PUT /api/v1/admin/instance` | instance admin | Backend 04 |
| `GET`, `PUT /api/v1/admin/sign-in` | instance admin | Backend 02 |
| `POST /api/v1/auth/steam/start`, `…/verify`, `…/login`, `…/register`, `…/password`, `…/key` | none (Steam ticket) | Backend 02 |
| `POST /api/v1/auth/key/challenge`, `…/login`, `…/register` | none (key signature) | Backend 02 |
| `GET`, `POST /api/v1/account/keys`; `POST /api/v1/account/keys/{id}/remove` | session + confirmation | Backend 02 |
| `GET`, `POST /api/v1/account/steam`; `POST /api/v1/account/steam/unlink` | session | Backend 02 |
| `GET`, `POST /api/v1/admin/invites` (paginated, newest first) | instance admin | Backend 02 |
| `DELETE /api/v1/admin/invites/{id}` | instance admin | Backend 02 |
| `GET /api/v1/permissions` | none | Backend 03 |
| `GET`, `POST /api/v1/communities`; `POST /api/v1/communities/join` | session | Backend 03 |
| `GET /api/v1/communities/kinds` | session | Starter kinds |
| `GET`, `PUT`, `DELETE /api/v1/communities/{id}`; `POST …/owner`, `POST …/leave`, `GET …/audit` | member (+ permission or owner) | Backend 03 |
| `POST /api/v1/communities/{id}/restore` | owner | Backend 09 |
| `GET`, `POST …/roles`; `PUT`, `DELETE …/roles/{roleId}` | member (+ `roles.manage`) | Backend 03 |
| `POST …/roles/{roleId}/clone` | `roles.manage` (+ `channels.manage` for overrides) | Backend 09 |
| `POST …/channels/{channelId}/clone` | `channels.manage` | Backend 09 |
| `POST …/import/discord` | `roles.manage` + `channels.manage` | Backend 09 |
| `GET …/members`; `DELETE …/members/{userId}`; `PUT`, `DELETE …/members/{userId}/roles/{roleId}` | member (+ `members.kick` / `roles.manage`) | Backend 03 |
| `PUT …/members/{userId}/nickname` | self, or `members.nick` | Backend 09 |
| `GET`, `POST …/invites`; `DELETE …/invites/{inviteId}` | member (+ `members.invite`) | Backend 03 |
| `GET /api/v1/invites/{code}` | public | Backend 03 |
| `GET`, `POST …/bans`; `DELETE …/bans/{userId}` | member (+ `members.ban`) | Backend 03 |
| `GET /api/v1/communities/discover`, `…/discover/{id}`; `POST …/{id}/apply`; `GET /api/v1/applications`; `DELETE /api/v1/applications/{id}` | session | Backend 03 |
| `PUT …/recruitment` | member (+ `community.manage`) | Backend 03 |
| `GET …/applications`; `POST …/applications/{applicationId}/approve`, `…/deny` | member (+ `applications.review`) | Backend 03 |
| `GET`, `POST …/groups`; `PUT`, `DELETE …/groups/{groupId}`; `GET`, `PUT …/groups/{groupId}/overrides` | member (+ `channels.manage`) | Backend 03 |
| `GET`, `POST …/categories`; `PUT`, `DELETE …/categories/{categoryId}` | member (+ `channels.manage`) | Backend 03 |
| `PUT`, `DELETE …/icon` | `community.manage` | Icons |
| `PUT`, `DELETE …/groups/{groupId}/icon` | `channels.manage` in the group | Icons |
| `GET /api/v1/icons/{id}` | member | Icons |
| `GET …/forums` | member (forums they can view) | Forum board |
| `GET`, `POST …/channels`; `GET`, `PUT`, `DELETE …/channels/{channelId}`; `GET`, `PUT …/channels/{channelId}/overrides` | member who can view (+ `channels.manage`) | Backend 03 |
| `GET`, `PUT …/categories/{categoryId}/overrides` | `channels.manage` there | Backend 09 |
| `GET /api/v1/admin/communities`; `DELETE …/{id}`; `POST …/{id}/suspend`, `…/restore`, `…/owner` | instance admin | Backend 03 |
| `GET /api/v1/admin/audit` (paginated, newest first) | instance admin | foundation, paginated in Backend 01 |
| `GET /api/v1/realtime` (WebSocket; `auth` frame) | session | Backend 05 |
| `GET`, `POST /api/v1/channels/{id}/messages` | member who can view (+ `messages.send` / `messages.manage`) | Backend 06 |
| `GET /api/v1/channels/{id}/messages/search` | member who can view | Backend 06 |
| `POST /api/v1/channels/{id}/read` | member who can view | Backend 06 |
| `POST /api/v1/channels/{id}/typing` | member who can post there | Backend 06 |
| `GET /api/v1/notifications`; `POST /api/v1/notifications/read`; `PUT /api/v1/notifications/{id}/snooze` | signed in (own notifications) | Backend 06 |
| `GET`, `POST /api/v1/direct-channels`; `GET`, `PUT /api/v1/account/direct-messages` | signed in | Backend 06 |
| `GET`, `PUT /api/v1/account/calls` | signed in | Backend 13 |
| `GET /api/v1/streams/embed-origins` | signed in | Backend 13 |
| `GET /api/v1/communities/{id}/streams` | member; lists stream channels they can view | Backend 13 |
| `PUT`, `DELETE /api/v1/channels/{id}/external-stream` | `stream.live` there (to set) | Backend 13 |
| `DELETE /api/v1/channels/{id}/external-streams/{userId}` | `channels.manage` there | Backend 13 |
| `GET /api/v1/channels/{id}/broadcast` | `channels.view` there | Backend 13 |
| `PUT`, `DELETE /api/v1/channels/{id}/broadcast` | `channels.manage` there | Backend 13 |
| `POST /api/v1/direct-channels/{id}/call`; `GET /api/v1/calls`; `POST /api/v1/calls/{id}/accept`, `…/signal`; `GET …/ice-servers`; `DELETE /api/v1/calls/{id}` | a participant who may still message the other | Backend 13 |
| `PATCH`, `DELETE /api/v1/messages/{id}`; `PUT /api/v1/messages/{id}/pin` | author, or `messages.manage` | Backend 06 |
| `GET`, `POST /api/v1/channels/{id}/threads`; `GET`, `PATCH`, `DELETE /api/v1/threads/{id}`; `GET`, `POST /api/v1/threads/{id}/posts` | member who can view (+ `messages.send`; author or `messages.manage` to change) | Backend 06 |
| `POST /api/v1/channels/{id}/files`; `GET /api/v1/files/{id}` | may post (upload); can read the channel, or the uploader before sending (download) | Backend 07 |
| `GET /api/v1/communities/{id}/storage` | member | Backend 07 |
| `GET /api/v1/channels/{id}/media` | can view (media channels) | Backend 07 |
| `GET /api/v1/communities/{id}/emotes`; `GET /api/v1/emotes/{id}` | member | Backend 07 |
| `GET /api/v1/channels/{id}/page`; `POST …/page/accept` | can view (accept: rules channels) | Backend 07 |
| `GET /api/v1/channels/{id}/posts` | can view (blog channels) | Backend 07 |
| `PUT /api/v1/channels/{id}/page`; `GET …/page/acceptances` | `channels.manage` | Backend 07 |
| `GET /api/v1/channels/{id}/documents`; `GET /api/v1/documents/{id}`, `…/content`, `…/revisions`, `…/comments` | can view the channel (drafts: `documents.edit`) | Backend 07 |
| `POST /api/v1/channels/{id}/documents`; `PATCH`, `DELETE /api/v1/documents/{id}`; `…/publish`; `PUT …/content`; `…/restore` | `documents.edit` | Backend 07 |
| `POST /api/v1/documents/{id}/comments`; `PUT`, `DELETE /api/v1/document-comments/{id}` | `messages.send` (edit: author; delete: author or `documents.edit`) | Backend 07 |
| `POST /api/v1/communities/{id}/emotes`; `PATCH`, `DELETE /api/v1/emotes/{id}` | `emotes.manage` | Backend 07 |
| `GET`, `PUT /api/v1/admin/storage` | instance administrator | Backend 07 |
| `GET`, `POST /api/v1/events`; `GET /api/v1/events/{id}` | signed in (community events: can view the calendar channel) | Backend 08 |
| `POST /api/v1/channels/{id}/events` | `messages.send` in a calendar channel | Backend 08 |
| `PATCH`, `DELETE /api/v1/events/{id}` | host, `events.manage`, or the personal event's owner | Backend 08 |
| `GET /api/v1/events.ics?ids` | signed in (events the caller can see) | Backend 08 |
| `PUT /api/v1/events/{id}/rsvp`; `GET /api/v1/events/{id}/rsvps` | can view the calendar channel | Backend 08 |
| `GET /api/v1/events/{id}/attendance` | can view the calendar channel | Backend 08 |
| `PUT /api/v1/events/{id}/attendance` | host or `events.manage` | Backend 08 |
| `GET /api/v1/communities/{id}/levels`, `…/levels/members` | member | Backend 08 |
| `PUT /api/v1/communities/{id}/levels` | `community.manage` (+ assigning rights for changed rewards) | Backend 08 |
| `GET`, `POST /api/v1/channels/{id}/polls`; `GET /api/v1/polls/{id}`; `PUT …/vote` | can view the poll channel (create: `messages.send`) | Backend 08 |
| `POST /api/v1/polls/{id}/close`; `DELETE /api/v1/polls/{id}` | author or `messages.manage` | Backend 08 |
| `GET /api/v1/channels/{id}/tasks` | can view the list channel | Backend 08 |
| `POST /api/v1/channels/{id}/tasks`; `PATCH /api/v1/tasks/{id}` | `messages.send` in the list channel (personal tasks: owner) | Backend 08 |
| `GET`, `POST /api/v1/tasks` | signed in (own and assigned tasks) | Backend 08 |
| `DELETE /api/v1/tasks/{id}` | creator or `messages.manage` (personal tasks: owner) | Backend 08 |
| `GET`, `PUT /api/v1/channels/{id}/availability` | can view the scheduling channel | Backend 08 |
| `GET /api/v1/channels/{id}/form`; `POST …/form/responses` | can view the form or application channel | Backend 08 |
| `PUT /api/v1/channels/{id}/form`; `GET …/form/responses`; `POST /api/v1/form-responses/{id}/approve`, `…/deny` | `channels.manage` | Backend 08 |
| `PUT`, `DELETE /api/v1/messages/{id}/reactions/{emoji}` | member who can view (+ `messages.react` to add) | Backend 06 |
| `GET`, `POST /api/v1/channels/{id}/webhooks` | `channels.manage` there | Backend 10 |
| `PATCH`, `DELETE /api/v1/webhooks/{id}`; `POST /api/v1/webhooks/{id}/token` | `channels.manage` in its channel | Backend 10 |
| `POST /api/v1/webhooks/{id}/{token}` | the webhook's token | Backend 10 |
| `GET`, `POST /api/v1/communities/{id}/outgoing-webhooks` | `community.manage` | Backend 10 |
| `PATCH`, `DELETE …/outgoing-webhooks/{webhookId}`; `POST …/secret`, `POST …/test`; `GET …/deliveries` | `community.manage` | Backend 10 |
| `PUT /api/v1/presence` | session | Backend 05 |
| `GET /api/v1/communities/{id}/presence` | member | Backend 05 |

## Frontend alignment

`app/` was written against mock services before these decisions. Items that
differ, for Codex to reconcile when wiring `createHttpServices`:

| Frontend today | Server contract | Notes |
| --- | --- | --- |
| `FederationService`, `Instance.federation`, `Instance.trust`, "federated instances relay through the home instance" | Muster does not federate. | Accounts live on one instance. Cross-server discovery is the optional, independent indexer (Backend 11) plus direct connection by URL. Multi-server use means one session per server in the client. |
| `MediaService` implemented by Jitsi (`app/docs/INTEGRATION.md`) | Superseded. | The media engine is mediasoup inside the Muster server (Backend 13; LiveKit replaced 2026-12-07). The client adapter speaks the media API. |
| `Rsvp` is `going`/`maybe`/`declined`/`null`; `setRsvp(eventId, rsvp)` answers the whole series | Answers are per occurrence (`PUT …/rsvp` with `occurrence`); `myRsvp` adds `waitlisted` with `myWaitlistPosition`; counts add `waitlistCount`. | Pass the occurrence start; show the waitlist position. |
| `CalendarEvent.recurrence` is `none`/`weekly`/`monthly`; the client expands occurrences; `calendar` is a name | Recurrence is an object (adds `daily`, `interval`, `until`, `count`) with an IANA `timeZone`; `GET /api/v1/events` returns expanded occurrences; events belong to a calendar channel or are personal (`channelId: null`). | Render the server's occurrences instead of `expandOccurrences`; use the channel name as the calendar label. |
| `listPolls(channelId)`, `vote(pollId, optionIndex)` with an index or `null` | `GET …/polls` is paginated (`{ items, nextCursor }`); `vote` returns the updated poll; polls add `authorId`, `totalVotes`, `createdAt`. | Read `items`; no change needed for voting. |
| `listTasks(channelId or null)`; `updateTask(id, patch)` | `GET /api/v1/channels/{id}/tasks` for a list, `GET /api/v1/tasks` for "my tasks" (null); responses are `{ items }`; tasks add `creatorId`, `doneAt`, `createdAt`, `updatedAt`. | Map `null` to `GET /api/v1/tasks`. |
| `getAvailability(groupId, weekStart)` returns `{ day, hour, availableCount, memberCount, mine }` per cell; `toggleMyAvailability(groupId, day, hour)` | Availability belongs to a scheduling channel: `GET …/availability?from&to` returns `memberCount` once and sparse `slots` keyed by UTC hour; `PUT` sets many hours at once (`{ hours, available }`). | Convert local day/hour cells to UTC hours; a toggle is a `PUT` of one hour with the opposite of `mine`. |
| `exportIcs(eventIds)` returns the file text | `GET /api/v1/events.ics?ids=a,b` returns `text/calendar`. | Read the body as text and hand it to `saveFile`. |
| `getForm(channelId)`; `submitForm(formId, answers)` | `formId` is the channel id (`POST /api/v1/channels/{id}/form/responses`); forms add `myStatus`, `updatedAt`; problems come back as `fields["answers.<id>"]`. | Map `answers.<id>` errors onto the form's fields. |
| HTTP adapter throws `Error(message)` | Errors carry `code` and optional `fields`. | Keep `message` for display, branch on `code`, and map `fields` onto form fields. |
| `User.handle`, `User.instanceHost` | Accounts have `username`; the host is the server the client connected to. | Map `handle = username` and take `instanceHost` from the connection, not from the payload. |
| `Page<T>` | Same shape. | No change. |
| `DocumentService` | `listTree`, `getContent`, `save` (with `baseRevision`), `publish`, `restoreRevision`, `addComment` map to the routes above; `listRevisions` and `listComments` are paginated `Page`s. | `DocumentNode` gains `revision`; creating, moving and deleting documents are new. |
| `CollaborationService.getThread` returns `{ thread, posts }`; `ForumPost` | `GET /api/v1/threads/{id}` and paginated `GET …/posts`; posts are `Message`s with `threadId`. | `ForumPost`'s fields are a subset of `Message`. `createThread` maps to `POST …/threads`, `reply` to `POST …/posts`. |
