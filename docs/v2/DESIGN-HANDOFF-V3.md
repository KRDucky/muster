# Muster client design v3: handoff for building the web and desktop clients

Date: 2026-12-09. Base: `main` at 789b522 (after PR #104, address tags).

This handoff contains the approved interface design for the Muster client and the server admin. Build the
production frontend in `app/` (React, Vite, Tauri 2) from it. The design was built against
`docs/v2/CLIENT-DESIGN-BRIEF.md`; where the brief and this document disagree, this document wins, because it
records the decisions made after the brief.

## 1. What is in this package

| Path | What it is |
| --- | --- |
| `design-source/v2/Muster v2.dc.html` | The whole client: every workspace, module, channel type, modal, menu, onboarding and settings. About 540 KB: template, then all logic and mock data in one `<script data-dc-script>`. |
| `design-source/v2/Muster Admin.dc.html` | The server admin pages that the server serves at `/admin`. |
| `design-source/v2/support.js`, `mu-icon.js` | The design runtime (unchanged) and the icon shim (26 more Material-to-Lucide mappings, so no icon falls back to a circle). |
| `prototype-v3/` | **A runnable React + Vite port of both pages.** `npm install && npm run dev`. Start here to click through the design. |
| `docs/v2/CLIENT-DESIGN-BRIEF.md` | The brief: backend facts, endpoints, limits, realtime events, capability names. **The API reference for implementation.** |
| `docs/v2/DESIGN-HANDOFF-V3.md` | This document. |

### Running the designs

- **`prototype-v3/` (recommended):**
  - `npm install`, then `npm run dev`. The client is at `/` and the admin at `/admin.html`.
  - `npm run build:offline` makes two single-file pages that open from disk without a server.
  - Fonts and icons are bundled, so nothing loads from the network.
  - The JSX was generated from the design files with `prototype/tools/convert-dc.mjs` and is identical in
    behaviour. See `prototype-v3/README.md`.
- **The design files themselves:** serve `design-source/v2/` over HTTP (for example `python3 -m http.server`) and
  open `Muster%20v2.dc.html`. These load fonts and Lucide from the network.

Everything is mock data. Nothing is saved except preferences in `localStorage` (`muster.proto.v3`).

**Prototype-only controls:**
- Profile menu › "View as role": shows a community as owner, admin, moderator, officer or member.
- Settings › Appearance: switches between the **Desktop** and **Web** builds.
- Many screens have a "Prototype" row of buttons that simulate a server answer: errors, 404s, approval, OBS
  starting, network drops.

None of these ship.

### Converting to React

`prototype-v3/src` already holds the converted JSX (`MusterTemplate.jsx`, `AdminTemplate.jsx`). Lift markup and
inline styles from there. Do **not** port the logic class (`Muster.jsx`) as-is. It is one large
component holding mock state. The production app already splits this into stores, services and feature panels
(`app/src/features/*`, `app/src/services/types.ts`, `app/src/stores/*`), and the design should be implemented
inside that structure.

## 2. Decisions made after the brief (section 8, all resolved)

| Question | Decision | Effect on the build |
| --- | --- | --- |
| 1. Session `ipAddress` | **Members see their own addresses partly hidden** (`203.0.•••.•••`, `2001:db8:••••:••••`). **Nobody sees full addresses, administrators included.** Administrators see address tags only. | `maskIp()` in the client. Admin uses the PR #104 tag routes. Never render a raw `ipAddress`. |
| 2. Multi-server in the web build | **Allowed.** The origin server is the primary connection; other servers can be added. | The **server must send CORS headers** allowing the web client's origin (it sends none today). A server that refuses shows "Does not accept this web client" with a link to its own web client. |
| 3. Key sign-in in the browser | **Allowed in both builds**, following `server/src/keys`. The web build keeps the key in browser storage; desktop keeps it per profile on disk. | See section 5. |
| 4. Instance admin | **Separate page at `/admin`**, not inside the client. The client shows a "Server admin" link when `/auth/me` has `isInstanceAdmin`. | Admin is `Muster Admin.dc.html`, served by the Rust server. |
| 5. Operations workspace | Hidden (no backend). | Do not build it. |
| 6. Screen share in DM calls | **Allowed.** It is one more peer-to-peer track in the call; the server is not involved and sets no limits. | Client-only. See section 6. |
| Stream channel chat | A stream channel pairs with a text channel (example: `#vgc-live` ↔ `#vgc-live-chat`). | No backend change. |

## 3. Where each screen lives in `Muster v2.dc.html`

The logic class builds every screen in a `v_<module>(id, m, pi, v)` method. Modals are built in `modalData()`, and
settings tabs in `prefRows()`. Search the file for these names.

### Workspaces (data, not components)
`PRESETS`: Personal Overview, Community, Compact Gaming, Tactical Command, Streaming & Media, Productivity,
Documentation, Direct Messages, Community Admin, Server Discovery. Each preset is a dock layout of modules. The
layout engine is the existing one (`docs/LAYOUT-ENGINE.md`).

### Modules (`MODS`, 35)
| Area | Modules (method) |
| --- | --- |
| Navigation | `nav` (`v_nav`) |
| Communication | `channel` (`v_channel`, which dispatches by channel type), `dms`, `members` |
| Voice & video | `voice` (in `v_channel` → `voiceView`), `call` (`v_call`), `transmit` (`v_transmit`), `radio` (`v_radio`), `voiceNow` |
| Overview | `communities`, `unread`, `announce`, `events`, `tasks`, `notifications`, `pending`, `levels` |
| Streaming | `live`, `player`, `streamBrowser`, `viewers`, `broadcast` (Go live) |
| Planning | `calendar`, `availability`, `eventDetail` |
| Documents | `docTree`, `docEditor`, `toc`, `revisions`, `comments` |
| Management | `admin` (community admin; tabs below) |
| Servers | `discover`, `connections`, `capabilities`, `favServers` |

### Channel types (`CH`, rendered from `v_channel`)
text, announce, welcome, rules, apply (form), forum, poll, blog, media, list (tasks), calendar, schedule
(availability), docs, voice, stream, net (radio net), dm.

### Community admin tabs (`v_admin`, each gated by a permission)
settings, members, roles, overrides, channels, invites, apps (applications), bans (community bans), audit,
emotes, levels, bots, webhooks, automations, import, danger, instance (the link to `/admin`).

### Modals (`modalData`)
library, event, save, imp, confirm, share, auth (steps: server, signin, tfa, register, pending, steam, **key**,
**keyreg**), noturn, vmove, tfa, pw, reauth, join, newcomm, apply, poll, assign, ban, nick, mroles, newch,
chedit, invite, secret, bot, wh, owh, auto, docsave, docmove, emote, reward, prefs.

### Settings tabs (`prefRows`)
appearance, access, voice, video, notif, keys (shortcuts), accounts, profile, security (password, 2FA,
sessions), **signin** (identity keys, Steam, passkeys), privacy, bots.

### Other
Onboarding (7 steps), command palette, popovers (switcher, workspace, notifications, profile, connection,
reactions, emotes), picture-in-picture, voice bar, status footer.

### Admin pages (`Muster Admin.dc.html`)
Overview, Users, Communities, Audit log, **Addresses**, Instance & listing, Registration & invites, Sign-in
methods, Storage limits, Interconnect identity, Media (read-only), Your admin account.

## 4. Rules the whole client follows

These are summarised from the brief, section 1. Follow it for detail.

- **Capabilities gate everything.** Read `/api/capabilities` per server. A missing feature (Appendix C) hides or
  explains its UI, never errors. In the design, `feat(k, name)` and `FEATD` / `FEATG` drive this.
- **Permissions come from the server** (`PERMS`, with descriptions). Use `can()` / `cst()`. Rank matters for
  moderation: you can act only on people below you (`outranks()`).
- **One account per server.** Each server has its own sign-in, sessions and 2FA. No identity crosses servers.
- **No avatars.** Use initials on a colour from the name.
- **Never show an address**, whether a peer, a relay or a session. Calls show the path ("Relayed" or "Direct").
- **Cursor pagination:** "Load more", never page numbers.
- **Errors carry their code:** `429` rate limits show the wait time and do not retry automatically.
- **Untrusted text** (server names, descriptions, user agents) is plain text, never HTML.

### Web build compared with the desktop build
| Feature | Web | Desktop |
| --- | --- | --- |
| Multiple servers | Yes; each must allow the origin (CORS) | Yes |
| Key sign-in | Key in browser storage; create, import, back up, delete | Key per profile on disk |
| Steam sign-in, link and recovery | Hidden or explained (needs a loopback listener) | Yes |
| Global push-to-talk and transmit hotkeys | Only while the window has focus; mouse buttons are desktop-only | Global |
| Tray, native windows | Floating panels only | Yes |
| Audio processing | Browser constraints | Native per profile (later) |

## 5. Identity keys (from `server/src/keys`, `docs/backend/API.md`)

- **Challenge:** `POST /api/v1/auth/key/challenge` returns `{ challenge, expiresIn: 120 }`. A challenge works
  once, for two minutes.
- **What the key signs:** the exact bytes `muster-key-auth-v1\n<MUSTER_PUBLIC_URL origin>\n<challenge>`. UTF-8,
  no trailing newline, Ed25519. The origin makes the signature useless on any other server.
- **Login:** `POST /api/v1/auth/key/login { publicKey, challenge, signature, twoFactorCode? }`.
  - A `404 key_not_registered` answer does not spend the challenge. The design then offers "Create an account
    with this key" (`POST …/key/register`, under the registration policy) using the same signature.
  - `401 invalid_key_challenge` means the challenge expired or was used: fetch a new one.
  - `401 invalid_key_signature` means the server could not verify the signature.
- **Keys on an account:** at most 10. `POST /api/v1/account/keys` adds one, signed by the new key, plus a
  confirmation. Removing the last sign-in method answers `409`.
- **Confirmation** (the "Confirm it's you" dialog, `reauth`): `currentPassword` **or** a fresh `keyProof` from a
  key already registered on the account.
- **Client-side design decisions:**
  - **"A separate key for each server"** (off by default). One key used on several servers lets them link your
    accounts (INTERCONNECT R6/D7).
  - **Back up key file:** a client-defined format (`.musterkey`). The format is not specified yet; pick one and
    document it. Make sure the desktop app and the web build can import each other's files.
  - **Web warning:** clearing site data deletes the key, and the server cannot recover it.
- **Design methods:** `devKey`, `idKeyRows`, `newBrowserKey`, `backupKey`, the `authModal` key and keyreg steps,
  and the `signin` settings tab.

## 6. Media

- **Voice and video channels:** mediasoup, built into the server and server-forwarded. One voice channel is one
  room. Moderation (mute, deafen, move, disconnect, take down a share) needs the `voice.*` permissions and a
  higher rank.
- **Tactical voice:** hold-to-transmit targets (user, channel, channels, role, broadcast by game group, net) and
  radio nets (monitor or transmit). See brief 3.12, `v_transmit` and `v_radio`.
- **Screen share in voice:** needs `voice.share`. Codec automatic (AV1, then H.264, then VP8), and H.264 only
  when the channel broadcasts HLS. Ask for confirmation before sharing (`shareModal`).
- **Stream channels:** streamers and viewers; viewers send nothing.
  - "Go live" (`v_broadcast`) has four parts: app camera or screen; OBS over WHIP (the key is shown once); an
    external embed limited to the allowed origins; and HLS for managers, with its warning.
- **DM calls:** 1:1, peer to peer, `relayOnly` on by default.
  - Without `calls.turn`, warn before connecting ("the other person will be able to see your IP address").
  - **Screen share** after the other person answers (`dmShareModal`): one more P2P track, the path shown,
    an acknowledgement before sharing.
  - Ended reasons: declined, cancelled, ended, missed, replaced, disconnected. Ringing times out after 30 s.

Ignore the LiveKit and Mumble references in `docs/v2/HANDOFF-V2.md`; the engine is mediasoup.

## 7. Server admin (`/admin`)

Every route is under `/api/v1/admin/*` and needs `isInstanceAdmin`. Administrator accounts are
`admin_protected`: they cannot be edited, reset or suspended from here.

**Address tags (built in PR #104):**
- `GET /api/v1/admin/users/{id}/sessions` returns `{ sessions[{id, createdAt, lastUsedAt, expiresAt, userAgent,
  addressTag, networkTag, family}], addresses[{tag, networkTag, family, sessions, lastUsedAt,
  otherAccounts[{id, username}]}] }`. Users › screen icon.
- `GET /api/v1/admin/addresses` lists addresses more than one account used, at most 100. Addresses › "Shared".
- `GET /api/v1/admin/addresses/{tag}` takes an address or network tag and returns `{tag, kind, family,
  activeSessions, accountCount, accounts[]}`, or `404`. Addresses › "Look up a tag".
- `POST /api/v1/admin/addresses/{tag}/sessions/revoke` returns `{ revoked }`, skips the caller's own session, and
  audits `address.sessions.revoke` once per account. This is the "Sign out all" (kick) button.
- **Tag format:** 16 hex characters in 4 groups (`7f3a-91c2-4be7-0a19`). The parser accepts upper case and no
  dashes.

**Address bans: proposed, not in the server.** The design shows them as "Proposed". They need:
- an `address_bans` table (tag, scope address or network, reason, created_by, expires_at, hits);
- `GET` and `POST /api/v1/admin/address-bans`, and `POST /api/v1/admin/address-bans/{id}/lift`;
- a check on password, key and Steam sign-in and on registration;
- audit actions `address.ban` and `address.unban`.

Every other admin page maps one-to-one onto brief 3.26.

## 8. Backend work this design needs

| Need | Why | Status |
| --- | --- | --- |
| CORS for the web client's origin | Multi-server in the web build | **Missing** |
| Address bans (section 7) | Admin › Addresses › Ban | **Missing** (proposed) |
| A key backup file format | Moving a key between web and desktop | Client-side; **unspecified** |
| Admin sessions and address tags | Admin › Users, Addresses | Done (#104) |
| DM screen share | P2P track | No server change needed |

## 9. Suggested build order

This follows brief section 7: first web-client tests with friends.

1. **Shell and connection:** server connection, capabilities, password sign-in, 2FA, registration and pending
   approval, the session list with masked addresses. Then key sign-in.
2. **Communities and chat:** text, announcements, rules, welcome, DMs, notifications, members, invites, roles and
   permissions.
3. **Voice:** voice channels, moderation, camera and screen share, DM calls (with screen share).
4. **Events:** calendar, RSVP, attendance, ICS, availability.
5. **Streaming:** stream channels, Go live, OBS WHIP, embeds, HLS.
6. **Everything else:** documents, forums, polls, forms, tasks, levels, emotes, bots, webhooks, automations,
   discovery and indexers.
7. **Desktop extras (Tauri):** global hotkeys, tray, native windows, Steam, keys on disk.
8. **Admin pages** at `/admin`.
