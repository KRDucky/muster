# Muster client UI: design brief for Claude Design

Date: 2026-12-09. Source revision: `muster-media-video` checkout, branch `feat/web-root`
(latest merge: PR #102). Authority, in this order:

1. `docs/backend/API.md` (the wire contract). Section names are cited in **bold quotes**, e.g. **"Voice"**.
2. `docs/backend/MEDIA.md` (voice, video, streaming design; cited as MEDIA §n).
3. `docs/FEATURES.md`, `app/docs/FEATURES.md`, `app/docs/ARCHITECTURE.md`, `app/README.md` (what the current client has).
4. `app/src` (screens, `types/models.ts`, `services/types.ts`, `mocks/`) and `server/src` (checked where the docs were unclear).

The rule for this brief: **design exactly what the server supports, no more and no less.** Anything listed under
"Gaps: remove or mark" or "Not yet available" must not look like it works.

---

## 1. Purpose and constraints

### What Muster is

A self-hosted community workspace for gaming groups: text chat, voice (including tactical voice for milsim), video and
screen share, streaming, calendar, documents, forums, polls, forms, tasks and administration. Each **server (instance)
is independent**. It has its own accounts, communities and data. Muster does not federate (**"Frontend alignment"**,
first row).

### Constraints the design must keep

| Constraint | Detail |
| --- | --- |
| **One origin web client first** | The server serves the built web client from `MUSTER_WEB_ROOT` on the same origin as the API (`server/src/web.rs`). There is one reverse-proxy route and no CORS. Any path that is not an API route and has no file extension returns `index.html`, so client-side routes such as `/c/<community>/<channel>` work. This web client is the first target, for testing with friends. |
| **Desktop later (Tauri 2)** | The same React app runs in a Tauri shell later. Some features are **desktop-only by protocol**. **Steam sign-in** needs a loopback listener (`returnTo` must be `http://127.0.0.1:<port>/…` or `http://[::1]:<port>/…`; `server/src/steam/mod.rs`), so the web client cannot offer it. Global push-to-talk hotkeys, the tray and native windows also wait for the desktop. Design these as "desktop app" affordances that the web build hides or explains. |
| **Multi-server client concept stays** | From the existing design (`app/README.md`): the client connects to several servers at once, with a **separate account on each**. No identity crosses servers. Keep the per-server connection list, the per-server sign-in and the server switcher. In the web build, the origin server is the primary connection. Whether the web build may also add other servers is an open question (section 8). |
| **Capability-driven UI** | `GET /api/capabilities` (**"Discovery and versioning"**) lists `features`. A feature that is absent is unsupported, and its UI must be hidden or explained. Use the real feature names (Appendix C), not the prototype's `modules`/`limits`/`profile` model (see section 5). |
| **Design tokens and docking stay** | Keep `app/src/styles/tokens.css` (dark, light, OLED and high-contrast themes; five accents; colorblind-safe statuses), `app/docs/DESIGN-TOKENS.md` and the Dockview workspace (presets, module library, command palette, edit/lock modes, floating and popout panels). Change them only where a backend fact requires it, for example adding modules or removing ones the backend cannot feed. |
| **Accessibility** | Keep the current bar: every icon button has an accessible name and tooltip (`IconButton`), keyboard panel moves, reduced motion, scale, density, colorblind-safe statuses, screen-reader text for speaking indicators, and focus management in dialogs (Radix). New flows (2FA enrolment, recovery codes, hold-to-talk, call ringing) need the same treatment. "Speaking" and "transmitting" must never be shown by colour alone. |
| **Dark and light** | Every new screen needs both themes plus OLED and high contrast. LIVE, TX (transmitting), RX whisper/net (receiving) and "server-muted" indicators must stay distinguishable in colorblind-safe mode. |
| **Untrusted text** | Instance name, description and accent colour, directory entries, usernames, display names, webhook names and automation names are untrusted. Render them as text, never as HTML (**"Discovery and versioning"**, **"Discovery indexer"**). Wherever a directory shows a server name, it must also show that server's URL. |
| **Never show IP addresses** | Calls and media must never show a peer or relay address. The client shows the *path* (direct / relayed), not addresses (MEDIA §14). See the open question on the session list's `ipAddress` (section 8). |
| **No avatars or profile images** | The server has no avatar upload, banner or profile endpoint. Use initials or generated identicons. A user is `username` (3–32 characters: lowercase letters, digits, `_`) plus `displayName` (1–80 characters), plus a per-community `nickname` (up to 32 characters). |

### Global behaviours every screen inherits

- **Errors** (**"Errors"**): branch on `code`. Map `fields` onto form inputs, including nested keys such as
  `answers.<fieldId>` and `rewards.<n>.roleId`. Show `message` as plain text.
- **`404` means "no access" too.** A resource the caller may not see answers `404`, never `403`. The UI shows one
  "Not found or no access" state and never tells the two apart.
- **`429 rate_limited`**: show the message and let the user retry. Never retry automatically. Disable the action
  briefly.
- **`503 unavailable` / `media_unavailable` / `voice_unavailable`**: show a degraded-service state with retry and
  backoff.
- **Community states**: `409 community_deleting` (the deletion grace period is running: read and leave only, and the
  owner sees "Restore") and `403 community_suspended` (read and leave only). Show a persistent banner for the community
  and disable every write action.
- **Archived channels**: read-only. Every write answers `409`. Show an "Archived" badge and disable the composer and
  editors.
- **Pagination** (**"Pagination"**): cursor-based `{ items, nextCursor }`, `limit` 1–100. Use infinite scroll or
  "Load more". Never show page numbers.
- **Realtime** (**"Realtime events (Backend 05)"**): one WebSocket per server. Design the connection states online,
  reconnecting and offline, plus session ended (close code `4001`), which leads to sign-in again. There is no replay:
  after a reconnect the client refetches everything, so a brief "Resyncing…" state is honest.
- **No realtime for many objects.** Channels, roles, members, events, polls, tasks, documents, forms, streams and the
  audit log have **no push events**. The UI refreshes them on focus or open, or polls (streams). Do not design
  "live-updating" affordances for these, such as a live vote bar or live task ticks from others.

---

## 2. Permission model (needed by every gate below)

Source: **"Communities"** (Permissions, Preset roles, Roles, Group roles, Overrides).

- The **owner** holds every permission everywhere.
- **Roles** are ordered by `position`. Position 0 is the default role, held by everyone. It can be edited, but not
  moved, assigned or deleted. Members can manage only roles below their own highest role, and only grant permissions
  they hold themselves.
- **Group roles** apply inside one game group and may hold only channel-scoped permissions.
- **Overrides** (allow/deny per role or per member) apply in this order: group, then category, then channel.
- The client receives the caller's effective set as `permissions` on `GET /api/v1/communities/{id}`. It uses this set
  to show or hide controls. The server enforces regardless.
- `GET /api/v1/permissions` returns every permission name with a description and `channelScoped`. **The role editor
  must build its permission list from this endpoint**, not from a hard-coded list.

Every permission that exists today (exact names):

| Permission | Scope | On default role | Preset holding it |
| --- | --- | --- | --- |
| `community.manage` | community | no | Admin |
| `roles.manage` | community | no | Admin |
| `members.invite` | community | **yes** | Admin |
| `members.kick` | community | no | Admin, Moderator |
| `members.ban` | community | no | Admin, Moderator |
| `members.nick` | community | no | Admin, Moderator |
| `applications.review` | community | no | Admin, Moderator, Officer |
| `audit.view` | community | no | Admin, Moderator |
| `emotes.manage` | community | no | Admin |
| `voice.connect` | community | **yes** | Admin |
| `channels.view` | channel | **yes** | Admin |
| `channels.manage` | channel | no | Admin |
| `messages.send` | channel | **yes** | Admin |
| `messages.react` | channel | **yes** | Admin |
| `messages.manage` | channel | no | Admin, Moderator |
| `documents.edit` | channel | no | Admin, Officer |
| `events.manage` | channel | no | Admin, Officer |
| `voice.speak` | channel | **yes** | Admin |
| `voice.whisper` | channel | no | Admin |
| `voice.broadcast` | channel | no | Admin |
| `voice.video` | channel | **yes** | Admin |
| `voice.share` | channel | **yes** | Admin |
| `voice.moderate` | channel | no | Admin, Moderator |
| `stream.live` | channel | no | Admin |
| `net.monitor` | channel | **yes** | Admin |
| `net.transmit` | channel | **yes** | Admin |

Preset roles, created with a new community (nobody holds them until assigned; all are editable): Admin (4, every
permission), Moderator (3), Officer (2), Member (1, nothing beyond the default role).

---

## 3. Feature inventory by area

Each area gives: **Can do**, **Screens**, **States**, **Gates** (permissions, exact names), **Realtime**, and **Limits**
(the client must enforce them). It cites API.md sections throughout.

### 3.1 Server connection and capabilities

- **Can do:** connect to a server URL. Read `GET /api/capabilities` to get `software`, `version`, `apiVersions`,
  `features`, `instance { name, description, accentColor }`, `registration` and `signIn { steam, keys }`
  (**"Discovery and versioning"**). Brand the sign-in screen with the instance's name, description and accent colour.
- **Screens:** server picker / "add server" (URL entry with validation); per-server connection card; capability view
  (rename the "Server capabilities" panel to show real feature names grouped by area).
- **States:** probing; unreachable; not a Muster server (`software` ≠ `muster`); incompatible (no `v1` in
  `apiVersions`); connected; signed out; awaiting approval (`account_pending`); disconnected; reconnecting.
- **Limits:** none client-side, beyond URL validation (`https://` only, except on localhost in development).

### 3.2 Accounts and sessions

Source: **"Authentication"**, **"Session lifecycle"**, **"Two-factor authentication"**, **"Registration"**,
**"Identity keys"**, **"Steam sign-in"**.

**Sign in with password.** `POST /api/v1/auth/login { username, password }` returns a bearer token, valid for 7 days
and not sliding.
- States: invalid credentials (`401 invalid_credentials`: never say which field was wrong); `401
  second_factor_required`, which switches to a code step, after which the client repeats the **same** request with
  `twoFactorCode` (no intermediate token); `401 invalid_second_factor`; `403 account_pending` ("awaiting administrator
  approval"); `403 account_unavailable`; `429` (10 attempts a minute per client, or 20 failures per account in 15
  minutes).
- The code step accepts a 6-digit TOTP code **or** a recovery code (`xxxxx-xxxxx-xxxxx-xxxxx`; spaces, dashes and case
  are ignored). Give it a "Use a recovery code" toggle.
- **There is no "forgot password" / email reset.** Recovery paths are: an instance admin resets the password
  (`POST /api/v1/admin/users/{id}/password`), or Steam recovery on desktop (`POST /api/v1/auth/steam/password`). Replace
  the prototype's "Forgot password" link with "Ask your server administrator" help text. On desktop with Steam linked,
  add "Recover with Steam".

**Register.** `POST /api/v1/auth/register { username, displayName, email?, password, inviteCode?, message? }` returns
`{ id, status }`. Registering never signs the user in: on `active`, the client calls login next. On `pending`, show a
"waiting for approval" screen.
- The policy (`registration` in capabilities) decides the form:

  | Policy | UI |
  | --- | --- |
  | `closed` | No sign-up button. Show "Accounts are created by the administrator." |
  | `invite` | Invite code field, required. |
  | `application` | Message to the administrators (optional text). Invite code optional: a valid invite makes the account active at once. |
  | `open` | Plain form, with an optional invite code. |
- Limits: username 3–32 characters (`a-z`, `0-9`, `_`); display name 1–80; password **at least 15 characters**, at most
  1024 bytes, no composition rules (show a length meter, not a "strength" meter); email optional. Instance invite codes
  are 32 hex characters. 5 registration attempts per client per hour.
- **Two kinds of invite code exist.** An **instance invite** (registration) and a **community invite** (joining a
  community) are separate codes in the same 32-hex format (`server/src/invite_code.rs`). A friend joining an
  invite-only server may need both. Design a "Join with invite" flow that asks for the server invite only when the
  policy needs one, then accepts the community invite.

**Sessions (device list).** `GET /api/v1/auth/sessions` returns `id`, `createdAt`, `lastUsedAt`, `expiresAt`,
`userAgent` (untrusted, ≤256 characters), `ipAddress` and `current`.
- Actions: sign out one device (`DELETE …/sessions/{id}`); "Sign out everywhere else"
  (`POST …/sessions/revoke-others`); sign out (`POST /api/v1/auth/logout`).
- At most 50 sessions per account; the oldest is revoked beyond that.
- Show the user-agent as a parsed device name, with the raw text in a tooltip.

**Change password.** `POST /api/v1/auth/password { currentPassword, newPassword }`. This signs out every other
session, so tell the user. A wrong current password comes back as a field error, not as `401`.

**Two-factor authentication (TOTP).**
- Status: `GET /api/v1/auth/2fa` returns `{ totpEnabled, recoveryCodesRemaining }`. Show remaining codes and warn when
  they are low.
- Enrolment wizard:
  1. `POST …/2fa/totp/setup` returns `{ secret, otpauthUri }`. Show a QR code plus the base32 secret for manual entry.
  2. `POST …/totp/enable { currentPassword, code }` returns `{ recoveryCodes }` (10 codes), **shown once**, with
     copy, download and "I have saved them" confirmation. Enabling signs out every other session.
- Regenerate recovery codes (`currentPassword` + `code`; the old codes stop working). Disable 2FA (`currentPassword` +
  `code`).
- States: `409 conflict` (wrong state); field errors on `currentPassword` or `code`.
- Passkeys/WebAuthn: **not implemented** (section 6).

**Identity keys (Ed25519) and key login.** Available when `signIn.keys` is true; otherwise the routes answer
`403 key_sign_in_unavailable`.
- Sign in: `POST /api/v1/auth/key/challenge`, sign it, then `POST …/key/login` (with `twoFactorCode` if needed). A
  `404 key_not_registered` answer offers "Create an account with this key" (`POST …/key/register`, under the
  registration policy).
- Manage keys (Account › Sign-in methods): `GET /api/v1/account/keys` returns `{ id, publicKey, label, createdAt,
  lastUsedAt }`. Add a key (`POST`, at most 10). Remove a key (`POST …/keys/{id}/remove`; `409` when it is the last
  way to sign in).
- Every add, remove, link or unlink needs a **confirmation**: the current password **or** a fresh key proof. Design
  one reusable "Confirm it's you" dialog.
- Design note: the desktop app keeps keys per profile on disk. In the web build, keys can only live in browser storage.
  Treat key login as **desktop-first**; the web build offers it only if Ian agrees (section 8).

**Steam (desktop only).** Shown when `signIn.steam` is true and the app runs on desktop.
- Actions: sign in; create an account with Steam (username of the user's choice); link Steam to the current account;
  unlink (`409` while it is the only sign-in method); set a password from Steam (recovery); add a new key from Steam
  (key recovery).
- Steam reveals only the SteamID: there are **no Steam friends, presence or game joins on the server**.
- The flow opens the system browser and waits on loopback. Design a "Waiting for Steam in your browser…" state, a
  "ticket expired" state (10 minutes), and the error codes `steam_not_linked`, `steam_sign_in_disabled`, `409`.

**Direct-message and call privacy settings** (Account › Privacy):
- `GET/PUT /api/v1/account/direct-messages { acceptNew }`: allow new conversations from others. On by default.
- `GET/PUT /api/v1/account/calls { relayOnly }`: hide my address in calls. **On by default.** Explain that relaying
  costs a little latency.

**Presence.** See 3.10.

### 3.3 Communities

Source: **"Communities"**.

- **Can do:** list my communities; create a community (any active account, at most 10 owned); view and edit
  (`community.manage`); leave (anyone but the owner); transfer ownership (owner, to an active member); delete (owner;
  7-day grace period, then restore); join by invite code; discover and apply to recruiting communities on this server.
- **Community object:** `id`, `name`, `tag`, `description`, `ownerId`, `status`, `memberCount`, `createdAt`,
  `deletesAt`, and on single reads `isOwner` and `permissions`. There is **no** `onlineCount`, games list, language,
  region, featured flag or affiliations on the community itself. Games live on **groups**.
- **Screens:** community switcher; create-community dialog; community settings (name, tag, description; recruitment
  and application questions); "Join with code" dialog; in-server discovery list (`GET /api/v1/communities/discover?q=`)
  with an apply dialog that renders the community's questions; "My applications" (`GET /api/v1/applications`,
  withdraw a pending one); danger zone (transfer, delete, restore).
- **States:** pending deletion (banner, countdown to `deletesAt`, Restore for the owner); suspended (banner); banned
  (`403 banned` on join or apply); already a member (`409`); application pending; denied (cannot reapply for 24 hours,
  `409`).
- **Gates:** `community.manage` (settings, recruitment, outgoing webhooks, automations, levels, adding bots); owner
  (delete, restore, transfer).
- **Limits:** name 1–80 characters, one line; `tag` 1–4 letters or digits, stored uppercase; description ≤500
  characters; at most 10 application questions of 1–200 characters; each answer 1–2000 characters, one per question.
- **Recruitment values:** `closed` (default: invite only, invisible to non-members), `application`, `open`.

**Game groups, categories, channels.**
- Groups have `{ name, game, position }`. Categories have `{ groupId, name, position }`.
- Channels belong to a group or are community-wide (`groupId: null`). A channel's type and group are **fixed at
  creation**. Editable channel fields: `name`, `topic`, `categoryId`, `position`, `archived`.
- Clone a channel or a role. Import a Discord template.
- Limits: 50 groups; 200 categories; 500 channels; 250 roles. Group name and game ≤80 characters; category name ≤40;
  channel name 1–80; topic ≤1024 (multi-line).
- Rules: deleting a group is refused (`409`) while roles still use it; deleting a category keeps its channels.
- **Navigator:** group, then category, then channel. Each channel shows `unreadCount` (show "999+" at the cap of
  1000) and `mentionCount` badges, plus an archived state.
- **Gate:** `channels.manage` where the object lives (in the group for group objects, community-wide otherwise, and in
  the channel for a channel).

**Channel types the server supports** (exact `type` values). Design one view per type:

| `type` | View | Primary actions | Section |
| --- | --- | --- | --- |
| `text` | Chat | post, react, reply, pin, search, attach | **"Messages"** |
| `announcement` | Chat, read-mostly | post needs `messages.manage` | **"Messages"** |
| `forum` | Thread list and thread detail | new thread, reply, tags, pin/lock | **"Forums"** |
| `voice` | Voice channel (one room = one channel) | join, leave, talk, video, share | **"Voice"** |
| `stream` | Stream stage and viewers | watch, go live (`stream.live`), external embed, HLS | **"Voice"** (Stream channels, What is live, HLS broadcast) |
| `net` | Radio net (nobody joins it) | monitor, transmit | **"Voice"** (Radio nets) |
| `welcome` | One Markdown page | edit (`channels.manage`) | **"Channel pages"** |
| `rules` | One Markdown page with accept | accept the current revision | **"Channel pages"** |
| `calendar` | Calendar of the channel | events, RSVP, attendance | **"Calendar"** |
| `scheduling` | Availability grid | mark the hours you are free | **"Availability"** |
| `form` | One form, one response per member | respond; manage responses | **"Forms"** |
| `application` | One form with approve/deny | respond; review | **"Forms"** |
| `poll` | Poll list | create, vote, close | **"Polls"** |
| `blog` | Post list and post detail | write posts (`documents.edit`) | **"Blogs"** |
| `media` | Gallery | post images and videos | **"Media channels"** |
| `list` | Task list | add, assign, complete | **"Task lists"** |
| `documents` | Wiki tree and editor | edit, publish, revisions, comments | **"Documents"** |
| `dm` | Direct conversation (not a community channel) | chat, call | **"Direct messages"** |

**There is no `group-dm` type.** The prototype's group DMs must go (section 4).

**Members.**
- `GET …/members` is paginated by username and returns `{ userId, username, displayName, bot, nickname, roleIds,
  joinedAt }`.
- Actions: kick (`members.kick`, only members you outrank); ban (`members.ban`, with a reason of ≤200 characters;
  pre-emptive bans of non-members are allowed); ban list with lift (`GET/DELETE …/bans`); assign and remove roles
  (`roles.manage` plus rank rules); set a nickname (yourself, or others with `members.nick`; ≤32 characters, blank
  clears it).
- There is no member profile endpoint, no "activity"/"playing" status and no join source.
- A ban is **per account**: correct the prototype copy "cannot rejoin from any account".

**Invites (community).**
- Create with `{ maxUses 1–1000, expiresInHours 1–720 }` (defaults 1 use and 168 hours). The code is shown **once**.
- List invites with uses, expiry and revoked state. Revoke: your own while you hold `members.invite`, or any with
  `community.manage`.
- Join: `POST /api/v1/communities/join { code }`. Every failure is `404` ("invalid or expired invite").
- Gate: `members.invite`.

**Applications (membership).**
- Reviewers (`applications.review`): `GET …/applications?status=` and approve or deny (`409` if already decided).
- Each application carries `questions[]`, `answers[]`, `username`, `displayName`, `status` and `decidedAt`.
- There is no free-text reason on a decision.

**Audit log.**
- `GET …/audit` (`audit.view`), newest first, paginated: `{ id, actorId, actorKind (user | bot | automation),
  action, targetId, createdAt }`.
- **There is no reason or details field.** The prototype's "reason" column must go.
- Render `action` names as human labels. Full list: **"Communities"**, Audit log, plus `webhook.*`,
  `outgoing_webhook.*`, `automation.*`, `emote.*`, `event.delete`, `poll.delete`, `task.delete`, `form.approve`,
  `form.deny`, `levels.update`, `member.level.reward`, `member.nickname`, `role.clone`, `channel.clone`,
  `community.import`, `community.delete`, `community.undelete`, and `voice.mute`/`unmute`/`deafen`/`undeafen`/`move`/
  `disconnect`.

**Discord template import.**
- Paste a `discord.new` or `discord.com/template` link, or the template JSON (≤1 MiB).
- Result: counts of categories, channels and roles.
- Error states: `400` on `url` or `template`; `409` when imports from links are turned off (pasting still works);
  `409` when the import would exceed the limits; `503` when Discord is unreachable.
- Gate: `roles.manage` plus community-wide `channels.manage`.
- There is **no export**.

### 3.4 Messaging

Source: **"Messages"**.

**Message object.** `id`, `channelId`, `authorId` (null for a deleted account or a webhook), `webhook { id, name }`,
`automation { id, name }`, `body`, `markup` (`markdown` | `bbcode`), `createdAt`, `editedAt`, `replyToId`, `threadId`,
`threadReplyCount`, `pinned`, `reactions[{ emoji, count, byMe }]`, `attachments[]`, `embeds` (**always empty for now**).

**Author rendering.** Show these as distinct authors:
- a person, with a "BOT" badge when `bot` is true;
- a webhook, showing the webhook's `name` with a "WEBHOOK" badge;
- an automation, showing the automation's `name` with an "AUTOMATION" badge;
- a deleted account ("Deleted user").

Webhook and automation posts cannot be edited. People with `messages.manage` can delete them.

**Can do:**
- Read history, newest first with infinite scroll upward.
- Send, with optional reply-to and an `Idempotency-Key` per message, so a retried send never duplicates. Show
  pending, sent and failed states with retry.
- Edit your own message (author only, while you may still post there). Delete your own, or any with
  `messages.manage`; replies stay, with the reply link cleared.
- Pin and unpin (`messages.manage`, at most 50 per channel), with a pinned list.
- React with **Unicode emoji only**: one emoji per reaction, at most 20 different emoji per message, toggled by
  `byMe`.
- Search within one channel (`q`: 1–200 characters, one line; web-search syntax with `"phrase"`, `-exclude`, `or`).
  There is **no global search**.
- Mark read: automatically, at the newest visible message.
- Mentions: `@username` notifies up to 20 members who can view the channel; edits do not notify. Highlight mentions
  of me.
- Typing: send `POST …/typing` about every 3 s while typing. Show "X is typing" for about 10 s after the last event,
  and clear it when that member's message arrives.
- Custom emotes `:name:` render inline (see 3.6).

**Gates:**
- Read: `channels.view`.
- Post: `messages.send` in `text`, `media` and DM channels; `messages.manage` in `announcement` channels.
- React: `messages.react`. Removing your own reaction needs only `channels.view`.
- Moderate: `messages.manage`.
- Posting in the other channel types answers `409`, as does posting in an archived channel.

**Realtime:** `message.created`, `message.updated` (also for reactions), `message.deleted`, `typing.started`,
`channel.read` (clears the badge on my other devices). Events may arrive out of order; the latest read wins.

**Limits:**
- Body 1–4000 characters, not only whitespace, no control characters except line breaks and tabs. The body may be
  empty when attachments are present.
- At most 10 attachments per message.
- 20 messages per 10 s; 30 reaction changes per 10 s; 20 typing calls per 10 s.

**States:**
- empty channel;
- no permission to post: composer replaced by "You can read but not post here";
- archived;
- announcement channel without `messages.manage`: composer hidden;
- unread divider and "jump to first unread";
- offline send failure.

### 3.5 Files and attachments

Source: **"Files and attachments"**, **"Media channels"**.

- **Flow:** first upload the raw bytes to the channel (`POST …/files?name=`), which returns an attachment
  `{ id, name, sizeBytes, kind (image | video | file), url }`; then send the message with `attachmentIds`. Design the
  composer tray to show upload progress, remove and retry before sending. Unsent uploads expire after a day.
- **Kinds:** `kind` comes from the file's bytes.
  - PNG, JPEG, GIF and WebP are images; MP4 and WebM are videos. Both are shown inline, and video supports seeking.
  - Everything else, **including SVG and HTML**, is a download-only file card.
- **Limits:**
  - per file: 25 MiB by default, separately for community channels and DMs; the instance may change both. Read the
    real value from `GET /api/v1/communities/{id}/storage` → `maxUploadBytes`.
  - per community: a shared storage budget, 5 GiB by default (`usedBytes` / `quotaBytes`); show a usage meter in
    community settings.
  - 30 uploads per 10 minutes per account.
- **Errors:** `413 file_too_large`, `409 storage_full`, `429`.
- **Media channel (gallery):** every post needs at least one image or video; the body is an optional caption.
  `GET …/media?kind=image|video` gives a grid, newest first, with an image/video filter.

### 3.6 Emotes

Source: **"Emotes"**.

- **Can do:** list a community's emotes (an emote picker in the composer, and inline `:name:` rendering). Manage them
  (`emotes.manage`): upload, rename, delete.
- **Limits:**
  - name 2–32 characters (letters, digits, `_`), unique ignoring case;
  - PNG, JPEG, GIF or WebP (`animated` is true for GIFs), ≤256 KiB;
  - ≤200 emotes per community; the bytes count against storage;
  - 30 uploads per 10 minutes.
- **Not available:** emotes as reactions. Reactions are Unicode only.

### 3.7 Webhooks, bots and automations (management UI; no prototype UI exists)

**Bots** (**"Bot accounts"**).
- My bots: list; create (`{ username, displayName }`) → token **shown once**; rename the display name; regenerate the
  token (old sockets close); delete.
- Add a bot to a community where I hold `community.manage`. The bot joins with the default role and gets roles like
  anyone.
- At most 10 bots per person. A bot never signs in, owns a community or manages bots.
- Show `bot: true` badges in member lists and messages.

**Incoming webhooks** (**"Incoming webhooks"**). Per `text` or `announcement` channel, gate `channels.manage`.
- List; create `{ name 1–80 }` → token and `path` **shown once** (show the full URL: server origin + `path`, with
  copy); rename; regenerate the token; delete.
- At most 10 per channel.
- Help text: Discord-compatible (`content`/`username` are accepted), 30 posts a minute per webhook.

**Outgoing webhooks** (**"Outgoing webhooks"**). Gate `community.manage`, at most 10 per community.
- Create `{ url (https, public, ≤500), events ⊆ [member.joined, member.left] }` → `secret` (`whsec_…`) **shown once**.
- Edit the address or events; rotate the secret; delete; "Send test" (`202`).
- Deliveries list (latest 50): `status pending | delivered | failed`, `attempts`, `lastStatus`, `lastError`,
  `nextAttemptAt`.

**Automations** (**"Automations"**). Gate `community.manage`, at most 20 per community.
- Builder: one trigger plus one action, with a name.
- Triggers:
  - `member.joined`;
  - `rules.accepted`, with an optional rules channel;
  - `message.created`, with 1–20 words or phrases and an optional channel.
- Actions:
  - `role.assign`, a community-wide role;
  - `message.post`, to a text or announcement channel; the body is 1–2000 characters and supports a `{member}`
    placeholder;
  - `webhook.send`, to one of the community's outgoing webhooks.
- List with an enabled toggle and **paused state with `pausedReason`**. Turning a paused automation back on makes the
  person who does it the new acting creator: say so.
- Runs list (latest 50): `pending | done | skipped | failed` with `error`.
- Field errors to map: `name`, `trigger.words`, `trigger.channelId`, `action.roleId`, `action.channelId`,
  `action.body`, `action.webhookId`. A `403` means the action is not one the creator may take.

### 3.8 Notifications

Source: **"Notifications"**.

- **Kinds that exist:** only `mention`, `event` (a place opened up for you from the waitlist) and `task` (you were
  assigned a task).
- **Targets:** `{ channelId, messageId }`, `{ channelId, eventId, occurrence }`, `{ channelId, taskId }`. Clicking
  opens the target.
- **Can do:** list (paginated; snoozed ones included, which the client hides until `snoozedUntil`); mark read or unread
  (1–100 ids per call); snooze (up to 30 days ahead) or unsnooze.
- **Realtime:** `notification.created`.
- **States:** empty ("All caught up"); a page holding fewer than `limit` items while `nextCursor` says more exist
  (notifications from channels you can no longer view are hidden).
- **Rules:** a channel's `mentionCount` clears on reading the channel, but the notification's `read` flag does not.
  Notifications are deleted after 90 days.

### 3.9 Direct messages

Source: **"Direct messages"**.

- **Can do:** start or open a 1:1 conversation with someone who **shares an active community** with me; list my
  conversations (newest first); chat with the usual message features **except pins and moderation**; delete my own
  messages.
- **States:**
  - `403 no_shared_community`;
  - `403 direct_messages_closed` (the other person turned off new conversations);
  - read-only conversation, once the two no longer share a community or the other account is inactive (it stays
    readable, but nobody can post or react).
- **Limits:** 10 new conversations per 10 minutes.
- **Realtime:** a new conversation first appears as a `message.created` for an unknown channel; the client refetches
  the list. `mentionCount` equals `unreadCount` in DMs.
- **Not available:** group DMs, message requests, blocking (section 6).

### 3.10 Presence

Source: **"Presence"**.

- Set my presence: `online`, `idle`, `dnd` or `invisible` (`offline` is refused: it is what others see). Others see
  `offline` when I am disconnected or invisible. I always see my own choice.
- Community member list: `GET …/presence` gives the non-offline members.
- **Realtime:** `presence.changed`, only between people who share a community.
- **Not available:** custom status text, "Playing X" activity, rich presence.

### 3.11 Voice channels

Source: **"Voice"**, **"Media"**, MEDIA §10–§11.

**Model.** One `voice` channel is one room. Rooms inside a channel, temporary rooms, user limits, required roles and
priority speakers do not exist. An account is in **one voice channel at a time, across all communities**; joining
another moves it.

**Connect sequence**, which the UI hides behind one "Join" button:
1. `POST /api/v1/media/capabilities`.
2. Create send and receive transports. **Create and connect the receiving transport on voice join**, not when the
   first video opens (MEDIA §11): this keeps the first picture fast.
3. Produce the microphone.
4. `POST /api/v1/voice/channels/{id}/join`. The server removes from voice anyone who has no transport 30 s after
   joining, so the order does not matter.

**Can do:**
- Join, switch and leave (`POST /api/v1/voice/leave`).
- See who is in each voice channel I can view: `GET …/voice/communities/{id}/states` returns `{ userId, channelId,
  joinedAt, muted, deafened }`.
- Talk, by push-to-talk or voice activation. Both are client-side modes: the client pauses or resumes its own
  microphone.
- Self-mute and self-deafen (client-side; **not visible to others**: no server field exists for self-mute).
- Per-person volume (client-side).
- Speaking indicators, computed **locally** from received audio levels. There is no server "speaking" event.
- Connection quality (client WebRTC stats); show the media path as "Server-forwarded", never an address.

**Who hears whom (design the explanation):**
- Everyone in the channel hears members who hold `voice.speak` there.
- Members without it are **listen-only**. Show a "Listen only" badge and disable PTT.

**States:**
- `media.webrtc` absent: voice is unavailable on this server; hide voice channels, or show them disabled with an
  explanation;
- `503 voice_unavailable`;
- no `voice.connect` (`403`): "You can't join voice in this community";
- archived channel (`409`);
- connecting; connected; reconnecting;
- server-muted (`muted: true`): "Muted by a moderator", which also blocks transmissions;
- server-deafened: "Deafened by a moderator";
- moved by a moderator: toast, and the voice bar follows to the new channel;
- disconnected by a moderator: removed from the channel, transports kept, can rejoin;
- transports closed because I was kicked or banned, or the community was suspended or deleted.

**Realtime:**
- `voice.joined`, `voice.updated` (server mute/deafen), `voice.left`;
- `media.consumer.created` and `media.consumer.closed` (who is audible or visible to me);
- `media.producer.closed` (my camera or screen was taken down).

**Limits:** 20 joins or leaves per account per minute.

**Persistent voice bar** (keep from the prototype): current channel and community, mute, deafen, camera, share,
disconnect, a quality readout, and the active transmission (TX) and its target.

### 3.12 Tactical voice: transmissions, whispers, commander broadcast, radio nets

Source: **"Voice"** (Whispers and commander broadcast; Radio nets), MEDIA §1.

**Transmit on a held key.** `POST /api/v1/voice/transmit { target }` on press and `DELETE` on release. Re-post every
few minutes while the key is held: a transmission ends after 10 minutes without renewal.

| Target | Who hears | Gate (in **the speaker's** channel unless noted) |
| --- | --- | --- |
| `user` | that person, in whichever voice channel of the community they are | `voice.whisper` |
| `channel` | everyone in that voice channel | `voice.whisper` |
| `channels` (1–20) | everyone in those voice channels | `voice.whisper` |
| `role` | everyone in voice holding the role | `voice.whisper` |
| `broadcast` (`groupId`) | every voice channel of that game group ("commander broadcast") | `voice.broadcast` |
| `net` (`netId`) | everyone monitoring the net | `net.transmit` **on the net** |

- **Never in stream channels.** Transmitting from a stream channel answers `409`, and nobody in a stream channel hears
  a transmission. Hide transmit targets while the user is in a stream channel, and never offer a stream channel as a
  target.
- While transmitting, **my own channel does not hear me**. Show "TX → target" prominently. Listeners still hear their
  own channel.
- **Errors:** `409` (not in a voice channel, or server-muted), `403` (no permission), `404` (the target is gone or out
  of sight), `400`, and `429` (240 starts or stops a minute).
- A transmission also ends when the right or the target is lost. The UI then shows "Transmission ended". The server
  sends **no event** for this, so the client learns it from its next renew request or `DELETE`.
- **Saved transmit targets** (keep the prototype's panel): label, target, hotkey, and a hold-to-talk button. Change the
  target kinds to the server's set: `user`, `channel`, `channels`, `role`, `broadcast` (choose a **game group**, not
  "every room in a channel"), and `net`.
- **Receiving a whisper or net transmission:** the server sends no "whisper from X" event. A listener only receives
  the speaker's audio, by consumer `userId`. The client can show "Hearing <name> (not in your channel)" when it hears
  someone outside its channel, but **cannot tell whisper, broadcast and net apart**. Drop the prototype's
  "Whisper/Broadcast from X" badge, or reduce it to this honest version.

**Radio nets** (`net` channels). Nobody joins a net.
- Monitor or stop monitoring: `PUT/DELETE /api/v1/voice/nets/{id}/monitor`, gate `net.monitor`.
- List what I monitor: `GET /api/v1/voice/nets/monitoring`.
- Transmit with `{ type: "net", netId }`, gate `net.transmit` on the net.
- Monitoring persists while I am out of voice, but I hear a net **only while in a voice channel of its community**.
  Show "monitoring (not audible: join voice)".
- Screens: a net channel view (monitor toggle, transmit button with hotkey, who is monitoring is **not** available),
  and a "Radio" panel listing monitored nets with per-net PTT keys.

### 3.13 Voice moderation

Source: **"Voice"** (Moderation).

- **Actions** (on a member's context menu in the voice list):
  - server mute or unmute, and server deafen or undeafen (`PATCH …/members/{userId}`);
  - move to another voice or stream channel (`POST …/move`; needs `voice.moderate` in the destination too, and the
    member must be allowed to join it);
  - disconnect from voice (`POST …/disconnect`).
- **Gate:** `voice.moderate` in the channel the member is in, plus a rank above theirs. Nobody outranks the owner.
  Hide the actions for members I do not outrank.
- **Persistence:** server mute and deafen **belong to the membership**. They outlast leaving and rejoining voice, and
  end only when unset or when the member leaves the community. Show them in the voice list with clear icons distinct
  from self-mute.
- **Realtime:** `voice.updated`; `voice.left` + `voice.joined` on a move.
- **Audit:** `voice.mute`, `voice.unmute`, `voice.deafen`, `voice.undeafen`, `voice.move`, `voice.disconnect`.

### 3.14 Camera and screen share (in voice channels)

Source: **"Media"**, MEDIA §9–§12.

- **Can do:**
  - turn the camera on or off (`voice.video` in my voice channel);
  - share a screen, window or tab, with optional screen audio (`voice.share`);
  - stop either;
  - watch others' cameras and screens;
  - pick a quality per tile (`POST /api/v1/media/consumers/{id}/layers`: ask for lower layers for small tiles).
- **Who sees:** cameras, screens and screen audio go **only to the others in the sender's voice channel**. Never to
  whisper targets or nets. Not to deafened members (screen audio).
- **Codecs:**
  - The server forwards what it receives and never re-encodes.
  - VP8, H.264 and AV1 are accepted. **Simulcast is VP8 only**; H.264 is one stream. The server refuses H.264 with
    several encodings.
  - Preferred order for screens: **AV1, then H.264, then VP8** (MEDIA §11).
  - The prototype's codec picker may stay as an "Advanced" option. Its default is automatic.
- **Remove from the share dialog:**
  - the "server allows up to Xp" clamp: the server publishes **no resolution, fps or bitrate limits**;
  - the 4K/"25 Mbps" claims tied to server limits.
- **Keep from the share dialog:** the source picker, system audio, and "everyone here can see it" acknowledgement.
- **One producer per source:** a second camera or a second screen answers `409`.
- **States:**
  - taken down (`media.producer.closed`: permission lost or left voice): toast "Your screen share was stopped";
  - `403` without `voice.video`/`voice.share`; `409` outside voice;
  - **OBS ingest running**: a share from the app is refused (`409`), and vice versa.
- **Call surface:** keep the tile grid, focus/spotlight, picture-in-picture and the "sessions outlive panels" rule. The
  prototype's "Start a test call" group call becomes "voice channel video". Group calls outside voice channels do not
  exist.

### 3.15 Stream channels, live status, external embeds, HLS, OBS

Source: **"Voice"** (Stream channels; What is live; HLS broadcast), **"Media"** (OBS ingest (WHIP)), MEDIA §12, §13,
§15, §17.

**Stream channel model.**
- Members join a `stream` channel like a voice channel, **to watch**.
- Members with `stream.live` there (not on the default role) are **streamers**: they are heard, and only they may send
  a camera, screen or screen audio.
- Everyone else is a **viewer**: not heard, sending nothing.
- The viewer list is the channel's voice states.
- **No whispers or nets here** (see 3.12).

**What is live.** `GET /api/v1/communities/{id}/streams` (`streams` feature) lists, newest first:
`{ id, title, broadcasterId, communityId, channelId, method, provider, publicOnProvider, embedUrl, hlsUrl,
viewerCount, startedAt }`.
- **Relay streams** (`method` = `provider` = `relay`): a member live through the server. `title` is the channel name;
  `viewerCount` is the others in the channel; `hlsUrl` is set while a broadcast runs.
- **External streams** (`method: external`; provider `twitch`, `youtube`, `kick` or `owncast`): shown through the
  platform's player at `embedUrl`. `viewerCount` is null (unknown). `publicOnProvider` is true, so show **"Public on
  <platform>: embedding it here does not make it private."**
- **No realtime events for streams: poll.** A "Live now" refresh every 15–30 s is honest.
- **No `game` field, no thumbnails, no stream chat object.** For stream chat, use a text channel: there is no
  per-stream chat on the server. Pair the stream channel with a text channel by convention, or leave chat out.

**Go live from the app.** Join the stream channel, then turn on the camera or screen (gate `stream.live`).

**External stream.**
- `PUT /api/v1/channels/{id}/external-stream { embedUrl, title }`, gate `stream.live`.
- `embedUrl` must be `https://`, on an allowed origin (`GET /api/v1/streams/embed-origins`: Twitch player, YouTube
  nocookie, Kick player, and the owner's Owncast origins), without credentials, ≤2048 bytes. `title` is 1–100
  characters.
- End my stream: `DELETE …/external-stream`. Remove someone else's: `DELETE …/external-streams/{userId}`, gate
  `channels.manage`.
- The client re-checks the origin before rendering an iframe and sets Twitch's `parent` parameter to its own host.

**HLS broadcast** (`streams.hls` feature).
- Per stream channel: `GET/PUT/DELETE /api/v1/channels/{id}/broadcast`, which returns `{ broadcast, available }`.
  Turning it on needs `channels.manage` and a server with MediaMTX (`409` otherwise).
- While on, each streamer in the channel also gets an `hlsUrl`. Show a "Copy watch link" control with the warning:
  **"Anyone with this link can watch until the broadcast ends."**
- In a broadcast channel, **cameras and screens must be H.264**. Other codecs are refused with `400`. The client must
  force H.264 there, and the share dialog says so.
- When a broadcast's sources change, its address changes too: always take the current one from the listing.
- An in-app HLS player (hls.js) for viewers outside voice is a design option. Watching inside Muster normally uses
  WebRTC by joining the channel.

**OBS stream keys (WHIP)** (`media.whip` feature; off by default).
- Create or replace my key for the community: `POST /api/v1/media/communities/{id}/ingest` → `{ url, streamKey }`.
  The key is shown **once**; give it copy and reveal controls. Replacing it ends a stream sent with the old key.
- Delete the key: `DELETE …/ingest`.
- OBS instructions: **Settings › Stream › Service "WHIP"**, Server = `url`, Bearer Token = `streamKey`. Then join a
  voice channel (lands as my screen share; needs `voice.share`) or a stream channel (goes live; needs `stream.live`),
  then Start Streaming.
- States: `403 ingest_disabled`; OBS refused (`409` not in voice/stream, or already sharing from the app; `403` no
  permission); the stream ends when I leave voice or lose the permission.
- The server sends **no "OBS connected" event**. The client sees the stream as my `screen` producer appearing for
  others. Do not design a live OBS health meter.
- Help text: an FFmpeg 8.1 built with GnuTLS cannot connect (MEDIA §12). OBS itself is untested.

**Replace the prototype's Broadcast panel** (Method: External / Peer-to-peer / Server relay; provider "Server URL +
Stream key" for Twitch and others; "Start broadcast" toggle) with:
1. "Go live in this channel" (app camera or screen);
2. "Stream from OBS" (WHIP key);
3. "Show my Twitch, YouTube, Kick or Owncast stream" (external embed URL + title);
4. for managers, "Broadcast to the web (HLS)".

There is **no peer-to-peer streaming** and **no ingest key for third-party platforms**.

### 3.16 Private calls (1:1 in DMs)

Source: **"Private calls (Backend 13)"**, MEDIA §14.

- **Can do:**
  - call the other participant of a DM (voice or video: both sides decide which tracks to send);
  - ring, then accept or decline;
  - hang up or cancel;
  - one call per conversation (a new call replaces the old one).
- Who may call is who may message (3.9).
- `calls` is always present. `calls.turn` is present only when the instance has a TURN relay.
- **Peer to peer.** The server only rings, relays signalling and hands out ICE servers.
- **Privacy (must design):**
  - `relayOnly` is **on by default** (Account › Privacy). With TURN, my address stays hidden from the other person.
  - **Without `calls.turn`, calls are direct whatever the setting.** Before the call starts, warn: "This server has no
    relay: the other person will be able to see your IP address." Give it Continue/Cancel.
  - Show the path ("Relayed" or "Direct"), **never addresses**.
- **Screens:**
  - incoming call toast or modal (ringing, 30 s timeout);
  - outgoing "Calling…";
  - in-call surface (tiles, mute, camera, hang up, picture-in-picture);
  - call-ended reasons: `declined`, `cancelled`, `ended`, `missed`, `replaced`, `disconnected`.
- **Realtime:** `call.ringing`, `call.accepted`, `call.signal`, `call.ended`. Use `GET /api/v1/calls` to catch up
  after a reconnect.
- **Limits:** 10 calls a minute; signalling ≤16 KiB, 600 a minute.
- Calls live in server memory, so a **server restart ends calls**. Show "Call ended (connection lost)".
- **Not available:** group calls, screen share in DM calls (no server rule forbids a P2P screen track, but nothing is
  specified; treat it as out of scope unless Ian agrees), call history.

### 3.17 Calendar, events, RSVP, attendance, ICS

Source: **"Calendar"**, **"RSVPs"**, **"Attendance"**, **"Export"**.

**Event model.**
- An event is a series. It belongs to a `calendar` channel, or is **personal** (`channelId: null`, visible only to its
  owner).
- Fields: `title`, `description`, `location`, `start`, `durationMinutes`, `timeZone` (IANA), `recurrence`,
  `participantLimit`, `hostId`.
- `recurrence` is `{ frequency daily | weekly | monthly, interval 1–99, until | count 1–1000 }` (not both) or null.

**Can do:**
- Read occurrences: `GET /api/v1/events?from&to[&channel]`, a window of at most 100 days. Each item carries
  `occurrenceStart`, `occurrenceEnd`, `goingCount`, `maybeCount`, `waitlistCount`, `myRsvp` (`going`, `waitlisted`,
  `maybe`, `declined` or null) and `myWaitlistPosition`. When `truncated` is true, show "Too many events: narrow the
  range".
- Create in a channel (`messages.send`) or personal. Edit or delete (host, `events.manage`, or the personal event's
  owner).
- RSVP **per occurrence** (`going`, `maybe`, `declined`, or null to withdraw). Past the limit, `going` becomes
  **waitlisted with a position**. Being promoted from the waitlist sends an `event` notification. RSVPs close once an
  occurrence has ended (`409`).
- See the RSVP lists per occurrence (account ids for going, waitlist in order, maybe, declined).
- Mark attendance after an occurrence starts (host or `events.manage`; earns XP when levels are on). Show who
  attended.
- Export: `GET /api/v1/events.ics?ids=` (≤100 events) as a download.

**Screens:**
- month, week and day views and agenda (keep);
- event editor: recurrence builder with the interval, the until/count choice, a time-zone picker, and the participant
  limit;
- event details: per-occurrence RSVP, waitlist position, attendance tab for hosts;
- calendar filter by channel (calendar name = channel name), plus "Personal".

**Limits:** title 1–200 characters, one line; description ≤4000; location ≤200, one line; duration 1–10080 minutes;
participant limit 1–10000 or none; ≤1000 personal events.

**Not available:**
- event invitations (the prototype says "invitations queued": remove it);
- reminders;
- linking an event to a voice channel. `location` is free text.

### 3.18 Availability (scheduling channels)

Source: **"Availability"**.

- **Can do:** see, for each UTC hour in a window (≤31 days), how many members are free (`availableCount` of
  `memberCount`) and whether I am (`mine`); mark 1–168 of my hours free or not in one request (from a day ago up to 90
  days ahead).
- The grid is shown in local time but stored per UTC hour.
- **Who is free is never shown**, only counts. "Suggested times" may be computed client-side from the counts, and
  "Create event from slot" may open the event editor.
- **States:** archived (read-only grid).

### 3.19 Documents (wiki), blogs, channel pages

Source: **"Documents"**, **"Blogs"**, **"Channel pages"**.

**Documents** (`documents` channels).
- The tree is built from `parentId`, at most 1000 documents per channel. Each document is a `draft` or `published`.
- Readers (`channels.view`) see only published documents. Drafts are visible only to `documents.edit`.
- **Can do:**
  - create a document (title 1–120 characters, Markdown ≤100 000 characters);
  - move it (`parentId`, never below itself);
  - publish it or set it back to draft;
  - delete it (deletes its subtree; confirm with a count).
- **Saving:** `PUT …/content { markdown, baseRevision, note? }`, with the note ≤200 characters.
  - `409 revision_conflict` → **conflict banner**: show both versions, merge, then save again. The prototype already
    has a conflict banner: keep it.
- **Revisions:** list (paginated), view, and **restore**, which creates a new revision ("Restored revision N"; history
  is never rewritten).
- **Comments:** list and add with an optional `anchor` (≤200, client-defined), body 1–2000 characters, 20 a minute.
  Edit your own; delete your own, or any with `documents.edit`. Commenting needs `messages.send`.
- **Content is Markdown.** The Tiptap rich editor may stay, as long as it round-trips Markdown. **No real-time
  co-editing.** Hide any co-editing UI, and keep `collaborativeEditing` false.
- **Not available:** templates, backlinks or "related" (no server data; a client-side scan of `doc:` links within the
  loaded tree is possible), document search, attachments inside documents (images by URL only, which
  `Content-Security-Policy` and sanitising govern).

**Blogs** (`blog` channels).
- Posts are documents, not nested. Readers get `GET …/posts`: published posts, newest first by `publishedAt`. Writers
  (`documents.edit`) see their drafts through the documents list.

**Welcome and rules pages.**
- One Markdown page per channel, ≤100 000 characters. Editing needs `channels.manage` and `baseRevision`; conflicts
  are `409 revision_conflict`.
- **Rules accept:** the "I accept" button records the current revision. When the rules change, `acceptedRevision <
  revision`, so show "Rules updated: review and accept again". Acceptance blocks nothing.
- Managers see the acceptance list (`GET …/page/acceptances`).
- An automation can trigger on `rules.accepted`, for example to grant a role.

### 3.20 Forums

Source: **"Forums"**.

- **Thread object:** `id`, `channelId`, `title`, `tags[]`, `authorId`, `replyCount`, `createdAt`, `lastActivityAt`,
  `pinned`, `locked`.
- **Can do:**
  - list threads (pinned first, then by activity);
  - create a thread (title 1–120 characters; ≤5 tags of 1–24 characters, distinct ignoring case; an opening post as a
    message);
  - view posts (oldest first, opening post first) and reply, with optional reply-to;
  - edit the title or tags (author or `messages.manage`);
  - pin or lock (`messages.manage`);
  - delete a thread (author or `messages.manage`). The opening post is deleted only with its thread.
- **States:**
  - locked: replies closed, except for `messages.manage`;
  - archived forum: no new threads, replies or changes;
  - no threads yet.
- **Realtime:** `forum.thread.created`, `forum.thread.updated`, `forum.thread.deleted`; replies arrive as
  `message.created` with `threadId`.
- **Not available:** tag catalogue or tag management (tags are free text per thread), thread subscriptions.

### 3.21 Polls

Source: **"Polls"**.

- **Can do:**
  - list polls (newest first, paginated);
  - create a poll (`messages.send`): question 1–300 characters; 2–10 distinct options of 1–100 characters; optional
    `closesAt`, in the future and ≤1 year ahead;
  - vote on one option, change the vote or withdraw it;
  - close early (author or `messages.manage`);
  - delete (author or `messages.manage`).
- **Votes are secret.** Show the counts and my vote, **never who voted**.
- **No realtime:** refresh on focus.
- **Not available:** multiple choice, anonymous-off mode, poll inside a chat message (polls live only in `poll`
  channels).

### 3.22 Forms and applications (channel forms)

Source: **"Forms"**. These are separate from community membership applications (3.3).

- **One form per `form` or `application` channel.**
- **Fields:** 1–20 fields. Each field has:
  - an `id` (1–40 characters: lowercase letters, digits, `-`, `_`);
  - a `label` (1–200 characters);
  - a `kind`: `text` (≤200), `textarea` (≤4000) or `choice` (2–20 options);
  - `required`, an optional `help` (≤300) and an optional `minLength`.
- **Members** fill it in, one response each, replaceable. `myStatus` is `submitted`, or `pending`, `approved` or
  `denied` in application channels. Once an application response is decided, it can no longer be changed (`409`).
- **Managers** (`channels.manage`):
  - a form builder (create or replace the form);
  - a responses table (paginated, oldest first);
  - approve or deny application responses (recorded only; **grants nothing**). Combine with automations or a manual
    role assignment.
- **Errors:** each problem comes back as `answers.<fieldId>`; map it onto the field.
- **States:** no form yet (`404`, then "Not set up": managers get "Create form"); archived.

### 3.23 Task lists

Source: **"Task lists"**.

- **Task object:** `title` (1–200 characters), `assigneeId`, `due` (a date), `priority` (`high`, `medium` or `low`),
  `done`, `doneAt`, `creatorId`.
- **`list` channels:** anyone who may post (`messages.send`) adds, edits, assigns and completes any task. Delete needs
  the creator or `messages.manage`. The assignee must be able to view the list, and gets a `task` notification.
- **Personal to-dos** (`channelId: null`): private to their owner.
- **"My tasks"** (`GET /api/v1/tasks?done=`): my personal tasks plus those assigned to me.
- **Order:** open tasks first, then by due date, priority and age.
- **Limits:** 1000 tasks per list; 1000 personal tasks.

### 3.24 Levels (XP)

Source: **"Levels"**. Off until a community turns it on.

- **Members:** my XP, level and progress bar (`xp`, `level`, `levelXp`, `nextLevelXp`); a leaderboard (paginated, with
  shared ranks; `409` while levels are off).
- **Managers** (`community.manage`): an on/off switch; role rewards per level (≤50; levels 1–1000; not the default
  role; changing rewards also needs the rights to assign that role).
- **Earning:** 10 XP for activity, at most once a minute per community; 50 XP per attended event. Level `n` needs
  `100·n²` XP.

### 3.25 Discovery (indexer) and in-server discovery

Source: **"Discovery indexer"**, **"Instance settings and public listing"**, **"Communities"** (Recruitment).

**Indexers** are separate, optional services; the client keeps its own list of indexer hosts (keep the prototype's
indexer management).
- **Instances:** `GET /api/v1/directory/instances`, with filters `q`, `language`, `tag`, `registration` and `game`.
  Each entry has `url`, `name`, `description`, `language`, `tags`, `registration`, `memberCount` (may be null),
  `version`, `verifiedAt`, `recruitingCommunities` and `games`.
- **Communities:** `GET /api/v1/directory/communities`, with filters `q`, `recruitment`, `game`, `language` and `tag`.
- **Submit a server:** `POST …/directory/instances { url }`. Errors: `validation_failed`, `host_blocked`,
  `not_published`, `verification_failed`, `429`.
- **Always show `url` next to the name.** Names are self-claimed and not unique.
- To join or apply, connect to `instanceUrl`, then use that server's apply or join endpoints with `communityId`.

**Remove from the prototype:** the region filter, latency, online/offline status, the "featured" flag, and per-entry
"trusted" or "verified listing" claims beyond "verified at <time>". The indexer has none of these. A **local**
"trusted by me" mark may stay, clearly labelled as local.

**In-server discovery** (no indexer): `GET /api/v1/communities/discover?q=` for recruiting communities on the
connected server.

### 3.26 Instance administration

Source: **"Instance settings and public listing"**, **"Registration"**, **"Steam sign-in"**, **"Files and
attachments"** (limits), **"Interconnect instance key"**, **"Communities"** (instance administrators), endpoint index.

- **Where it lives today:** an embedded admin WebUI at `/admin` (`server/admin/app.js`). It covers the overview,
  users, instance settings, instance invites, registration policy, the audit log and the admin's own 2FA.
- **Decision for the design:** the Muster client may **link** to `/admin` (show an "Instance admin" entry when
  `/auth/me` has `isInstanceAdmin: true`) rather than duplicate it. If Ian wants it in the client, the full API set is
  below.
- **Overview:** `GET /api/v1/admin/overview` returns `instanceId`, `version`, `accounts`, `activeAccounts`,
  `pendingAccounts`, `administrators`.
- **Users:**
  - list (paginated, by username; filter by `status`, including `pending` with `applicationMessage`);
  - create an account (username, display name, email, password);
  - edit the display name, email and status (`active`, `suspended`, `disabled`; approve a `pending` account by setting
    `active`, refuse it with `disabled`);
  - revoke a user's sessions; reset a password; reset 2FA.
  - `admin_protected` blocks these on administrators.
- **Registration policy:** `GET/PUT /api/v1/admin/registration`.
- **Instance invites:** create `{ note?, maxUses 1–1000, expiresInHours 1–720 }` → code **shown once**; list; revoke.
- **Instance settings:** `name` (1–80), `description` (≤500), `accentColor` (`#rrggbb` or null), `language`, `tags`
  (≤10 of 1–24 lowercase characters), `publicListing` (default off), `showMemberCount` (default off).
- **Sign-in methods:** `PUT /api/v1/admin/sign-in { steam }` (needs `MUSTER_PUBLIC_URL`).
- **Storage limits:** `GET/PUT /api/v1/admin/storage` with `maxUploadBytes`, `maxDirectUploadBytes`,
  `communityStorageBytes`.
- **Communities:** list (name, tag, owner, member count, status); suspend; restore; delete immediately; transfer the
  owner.
- **Audit:** `GET /api/v1/admin/audit`.
- **Interconnect identity:** policy `disabled` or `approved`; key list; rotate (scheduled or compromised). Peers do
  nothing yet (section 6).
- **Not available in the admin API:** instance-level ban lists, IP bans, voice server configuration (environment
  variables only), and the embed allowlist (environment variable `MUSTER_EMBED_ORIGINS`; read-only via
  `GET /api/v1/streams/embed-origins`).

### 3.27 Rate limits and errors the UI must surface

| Action | Limit | UI |
| --- | --- | --- |
| Login, password change | 10 a minute per client; 20 failures per account in 15 minutes | Message, manual retry |
| Registration | 5 an hour per client | Same |
| Messages (incl. forum posts) | 20 per 10 s | Composer cooldown |
| Reaction changes | 30 per 10 s | Ignore further taps briefly |
| Typing | 20 per 10 s | Throttle silently |
| Uploads (files and emotes) | 30 per 10 minutes | Message |
| New DM conversations | 10 per 10 minutes | Message |
| Voice join/leave | 20 a minute | Disable the switch button briefly |
| Transmit start/stop | 240 a minute | Silent; no visible error unless sustained |
| Calls | 10 a minute; signalling 600 a minute | Message |
| Document comments | 20 a minute | Message |
| Webhook posts | 30 a minute per webhook | Help text only |
| Realtime | 10 sockets per account; 30 opens a minute per client; >60 frames per 30 s or a frame over 16 KiB closes it (`4008`) | Connection banner |
| Indexer submit | 10 an hour | Message |

---

## 4. Gaps

### 4.1 Prototype UI to remove, or mark "not available" (the backend lacks it)

| Prototype element (where) | Backend reality | Action |
| --- | --- | --- |
| **Rooms inside a voice channel**, "Temporary room" button, room `limit`/"Full", `requiredRole` lock, **priority speaker** star (`VoicePanels.tsx`, `VoiceRoom` model, `VoiceDirectoryService`) | One voice channel = one room. No limits, temporary rooms, required roles or priority speakers. | Remove. Voice list = channels. |
| Permission catalogue `voice.priority`, `voice.move` (`AdministrationPanel.tsx`) | Do not exist. Real list: section 2, from `GET /api/v1/permissions`. | Replace with the server list. |
| Whisper target kinds `room`/`group`/`current`; "Commander broadcast" toggle as a sticky mode; broadcast = "every room in the channel" (`TransmitTargetsPanel.tsx`, `VoicePanels.tsx`) | Targets are `user`, `channel`, `channels`, `role`, `broadcast` (by **game group**) and `net`, **held**, not toggled. | Rework the target editor; broadcast is hold-to-talk too. |
| "Whisper/Broadcast from X" receiving badge (`TransmitTargetsPanel.tsx`) | No server event; the listener cannot tell whisper, broadcast and net apart. | Remove, or show "Hearing X (outside your channel)". |
| **Group DMs** (`group-dm` channel type) and "Private and group conversations" | 1:1 DMs only. | Remove. |
| **Group video call** outside voice ("Start a test call" with several people, `CallPanel`) | Private calls are 1:1 in DMs; group video happens in voice channels. | Re-scope `call` as the DM call, and video in voice channels. |
| **Peer-to-peer streaming** method, provider `p2p` (`StreamingPanels.tsx`, `LiveStream.method`) | Only `relay` and `external`. | Remove. |
| Broadcast panel "Server URL + Stream key" for Twitch, YouTube and others; "Start broadcast" toggle; "Real status comes from the provider webhook" | No third-party ingest keys and no provider webhooks. OBS uses WHIP to Muster; external streams are an embed URL. | Replace (3.15). |
| Stream `game`, stream quality picker ("1080p60/720p/Audio"), "Viewers on external platforms are counted", provider filter chips incl. P2P | No `game`; quality comes from layers (auto); external `viewerCount` is null. | Remove `game` and the counts claim; quality = Auto / Low for relay only; chips = relay plus the external providers present. |
| **Stream chat** tied to a stream (`StreamChatPanel` defaults to `general`) | No per-stream chat. | Mark as "Pair a text channel", or remove. |
| Share dialog "This server allows up to Xp/fps" clamp; `CapabilityLimits` (`maxAudioKbps`, `maxVideoHeight`, `maxFps`, `streamKbps`, `screenShareViewers`, `voiceRoomCapacity`, `sfuGroupVideo`); capability `profile` and `modules` | `/api/capabilities` has only `features`, `instance`, `registration` and `signIn`. No media limits are published. | Remove the clamp text; drive gates from feature names (Appendix C). Opus profile choice stays a client setting with no server cap. |
| **Friends** panel, "friend-request" notifications, "Invitations" panel (community, event and friend invites) | No friends, no friend requests, no addressed invitations; invites are codes. | Remove (friends are planned later, client-side, in Interconnect phase 2). |
| **Steam friends**, "Join game", "Invite" through Steam (`SteamService`) | The server only does Steam sign-in, link and recovery. | Remove friends, join and invite; keep the sign-in/link UI (desktop only). |
| User `activity` ("Playing Star Citizen") | No activity or rich presence. | Remove. |
| **Activity** feed panel ("Recent happenings") | No activity endpoint. | Remove, or build only from local unread data. |
| **Operation** and **Objectives** panels (`OperationPanels.tsx`) | No backend ("OperationsService not yet specified"). | Mark "Not available" or hide from the module library. |
| Notification kinds `dm`, `event-invite`, `approval`, `announcement`, `live`, `document`, `friend-request`, `community-invite` | Only `mention`, `event` (waitlist promotion) and `task`. | Remove the filters for the absent kinds. |
| "Forgot password" / email reset (`AccountService.requestPasswordReset`) | No email or self-service reset. | Replace with admin and Steam recovery help. |
| Community `onlineCount`, `games`, `language`, `region`, `featured`, `affiliatedCommunityIds`, `myRole` | Not on the community object. Games are on groups; the online count can be derived from presence. | Remove region, featured and affiliations; derive the online count from `GET …/presence`; derive games from groups. |
| Instance `region`, `latencyMs`, `userCount`, `communityCount` (in lists) | Not served. | Remove (latency may be measured client-side if wanted). |
| Directory region filter, online/offline status, "verified listing" as a domain-control claim, "featured" | The indexer has language, tag, registration, game and `verifiedAt`. | Remove or relabel. |
| Moderation log `reason` and `moderatorId` columns, a `target` string | Audit has `actorId`, `actorKind`, `action`, `targetId`, `createdAt`, and no reason. | Rework the columns. |
| Ban dialog copy "cannot rejoin from any account on this instance" | Bans are per account and per community. | Fix the copy. |
| Discord template **export** | Import only. | Remove export. |
| Document **templates**, **Related/backlinks** panel, real-time co-editing | Not served. | Remove or mark; backlinks may be computed client-side within a channel. |
| Message `embeds` (link previews, `LinkEmbed`) | Always empty. | Do not design link preview cards as live. |
| Emote reactions | Reactions are Unicode only. | The reaction picker shows Unicode emoji only. |
| Calendar "invitations queued"; `calendar` as a free name; client-side `expandOccurrences`; series-wide RSVP | No invitations; the calendar is a channel; the server expands occurrences; RSVP is per occurrence with a waitlist. | Rework (3.17). |
| Availability per **group** and week; "who is free" | Per scheduling channel, by UTC hour; counts only. | Rework (3.18). |
| Media path label "Direct P2P / TURN relayed" on **voice** | Voice and video are always server-forwarded; P2P exists only for DM calls. | Voice shows "Server-forwarded"; DM calls show "Relayed" or "Direct". |
| "Game mode" notification suppression (`VoiceBar`) | Client-only (fine), with no server rules. | Keep as a local setting. |
| Self-mute visible to others | No server field for self-mute. | Self-mute shows only to me; server mute shows to all. |

### 4.2 Backend features with no prototype UI (must be designed)

| Feature | API.md section | Notes |
| --- | --- | --- |
| Registration per policy, **two invite types**, pending-approval screen | **"Registration"** | Today it is a form mock only. |
| 2FA enrolment (QR, confirm), **recovery codes** (show once, regenerate), disable | **"Two-factor authentication"** | Today: the sign-in code step only. |
| Sessions/devices list, revoke, sign out others, change password | **"Session lifecycle"** | The `AccountService` contract exists; no real screen. |
| Identity keys (key login, key list, add/remove) and the "Confirm it's you" dialog | **"Identity keys"** | Desktop-first. |
| Steam sign-in, link, unlink, recovery (password, key) | **"Steam sign-in"** | Desktop-only (loopback). |
| Privacy settings: accept new DMs, relay-only calls | **"Direct messages"**, **"Private calls"** | New Account › Privacy page. |
| Presence picker (online, idle, dnd, invisible) | **"Presence"** | The title bar has an avatar; make it a real picker. |
| Create community; community settings; recruitment and questions; in-server discover/apply; my applications | **"Communities"** | |
| Groups, categories and channel CRUD; channel clone; **permission overrides editor** (group, category, channel; role or member) | **"Communities"** | Today: archive/restore only. |
| Roles: create, delete, move, assign to members, **group roles**, clone (server-side), permission list from the server | **"Communities"** | Today: rename, clone and toggle against a wrong list. |
| Community invites (create, list, revoke) and "Join with code" | **"Communities"** | |
| Ban list and unban; nicknames | **"Communities"** | |
| Deletion grace period with **restore**; suspended banner | **"Communities"** | Today: a typed-name confirm only. |
| Message typing indicators; read positions; `Idempotency-Key` retry states | **"Messages"** | |
| Real uploads with progress; storage meter; gallery posting | **"Files and attachments"** | Today: toast "not mocked yet". |
| Emote management (upload, rename, delete) and picker | **"Emotes"** | Prototype-only in the old HTML. |
| **Bots** management | **"Bot accounts"** | |
| **Incoming webhooks** per channel | **"Incoming webhooks"** | |
| **Outgoing webhooks** with deliveries | **"Outgoing webhooks"** | |
| **Automations** builder, runs, paused state | **"Automations"** | |
| Webhook, automation and bot author badges in chat | **"Messages"** | |
| **Radio nets** (`net` channel type, monitor, net PTT) | **"Voice"** (Radio nets) | The `net` type is missing from the client's `CHANNEL_TYPES`. |
| **Voice moderation** (server mute, deafen, move, disconnect) | **"Voice"** (Moderation) | |
| "Listen only" (no `voice.speak`) and server-muted/deafened states | **"Voice"** | |
| **OBS WHIP stream key** | **"Media"** (OBS ingest) | |
| **External stream embed** setup and removal by managers | **"Voice"** (What is live) | |
| **HLS broadcast** toggle and watch link | **"Voice"** (HLS broadcast) | |
| **Private call** ringing, accept/decline, relay warning, end reasons | **"Private calls"** | |
| Event recurrence builder (daily, interval, until/count), IANA time zone, **waitlist**, per-occurrence RSVP, **attendance** | **"Calendar"** | |
| Document create, move and delete; draft/published; conflict merge | **"Documents"** | |
| Blog post list and editor | **"Blogs"** | List-level only today. |
| Welcome/rules page editing; **rules acceptance** and the acceptance list | **"Channel pages"** | |
| Form builder; responses table; approve/deny | **"Forms"** | Today: filling in only. |
| Poll creation; close; delete | **"Polls"** | Today: voting only. |
| Task create, assign, delete; personal to-dos | **"Task lists"** | Today: toggling only. |
| **Levels** (XP bar, leaderboard, rewards settings) | **"Levels"** | |
| Indexer **community** directory and submitting a server | **"Discovery indexer"** | |
| Instance admin (or a link to `/admin`) | **"Instance settings and public listing"** and others | |
| Discord import result counts and error states | **"Communities"** (Importing a Discord template) | Today: validation only. |

---

## 5. Model differences the designer should know

These affect what each screen can display:

- **Users:** the account has `username` (the "handle"). The server it lives on is the connection, not a field. There
  is no user-by-id lookup endpoint: names come from the member list, DM channel names, voice states (ids) and message
  authors (ids). Design for a "loading name…" placeholder.
- **Capabilities:** gate on `features` strings (Appendix C), not on the prototype's `modules` map. Example mapping:
  `voice` → `media.webrtc`; `streaming` → `streams` (plus `media.webrtc` for relay); `video` → `media.webrtc`;
  `forums` → `forums`; `lists` → `tasks`; `welcome`/`rules` → `pages`; `blog` → `blogs`; `media` → `files`;
  `scheduling` → `availability`.
- **API.md wording mismatch:** "Discovery and versioning" says `voice.connect` appears in `features` when voice is set
  up. In code (`server/src/capabilities.rs`) the feature is **`media.webrtc`** (plus `media.whip`, `streams.hls` and
  `calls.turn` when configured). Gate on `media.webrtc`.

---

## 6. Not yet available (do not design as working)

| Item | Source | Design guidance |
| --- | --- | --- |
| **Optimistic concurrency, as a general rule** (**"Concurrency — Planned"**) | API.md | Implemented only where documented (documents, channel pages via `baseRevision`). Do not add revision conflicts elsewhere. |
| **Interconnect peering** (approved peers, restricted/public policies, signed server requests: 1.3, 1.4) | **"Interconnect instance key"**, INTERCONNECT.md §9 | Instance admin may see the key and policy only. Design nothing cross-server. |
| **Interconnect phases 2–4**: guest accounts, **friends lists**, friend requests, cross-instance DMs, presence sharing, **blocking**, shared/linked channels, cross-instance voice/video/streaming | INTERCONNECT.md §8–§9 (not approved) | Do not design. A "Coming later" note at most. |
| **Link embeds / previews** | **"Messages"** ("embeds is always empty for now") | Not live. |
| **Passkeys (WebAuthn)** | **"Two-factor authentication"** | Not implemented. Leave room in the sign-in-methods page; show as disabled at most. |
| **Realtime events for streams** (live start/stop), platform viewer counts, viewers outside the community | **"Voice"** (What is live), MEDIA §13, §15 | Poll; no live counters for external streams; no public watch page except an HLS link. |
| **HLS recording**; checks with CDNs and browser players | MEDIA §17 | No "recordings" or VOD UI. |
| **Shared `WebRtcServer` port**; audiences beyond one machine except HLS | MEDIA §16 | Nothing to design; capacity is server-side. |
| **Native audio path** (Tauri core, PipeWire/WASAPI, per-profile echo cancellation/noise suppression/AGC) | MEDIA §4 (Audio quality) | Desktop later. The web build uses browser WebRTC; show processing toggles as browser constraints only. |
| **Global PTT hotkeys, tray, detached native windows, OS keychain** | `app/docs/FEATURES.md` (Simulated) | Desktop app later; the web build shows "available in the desktop app". |
| **Operations/objectives** | `app/docs/FEATURES.md` ("OperationsService not yet specified") | "Coming later" or hidden. |
| **Email** (verification, reset, notifications) | No route exists | Do not design. |
| **Custom emote reactions** | `server/src/messages/emoji.rs` | Not available. |
| **Message threads in text channels** (beyond reply-to) | **"Messages"** (`threadId` is forum-only) | Do not design. |
| **Global search** (across channels or communities) | **"Messages"** (search is per channel) | Do not design. |
| **Group DMs and group calls** | **"Direct messages"**, **"Private calls"** | Do not design. |
| **Stream channels: viewers from outside the community** | MEDIA §13 | Do not design. |

---

## 7. Priority order for design work (first web-client tests with friends)

Each step lists the screens to deliver, in order. Everything is web-first. Desktop-only items are noted.

1. **Sign-in, registration, invite join**
   - Server landing branded from capabilities; sign-in with the 2FA step and recovery codes; registration per policy
     (closed, invite, application, open) and the pending-approval screen.
   - "Join with invite": server invite if needed, then community invite code.
   - Error, rate-limit and account-pending states.
   - Account basics: sessions list, change password, 2FA enrolment with recovery codes.
   - (Key and Steam login: desktop, later in this step.)
2. **Communities, channels and text chat**
   - Community switcher and create community; navigator (groups, categories, channels) with unread and mention badges.
   - Chat view: composer with uploads, reply, edit, delete, reactions (Unicode), pins, search, typing, read position.
   - Bot, webhook and automation author badges; emotes picker.
   - DMs (1:1) with privacy states; notifications centre (mention, event, task); presence picker; member list with
     presence.
   - Banners for archived, suspended and deleting states; connection banner.
3. **Voice channels**
   - Join, leave and switch; the voice list per channel with server-muted/deafened icons; mute, deafen, PTT/VAD;
     speaking rings (local); "Listen only"; the persistent voice bar.
   - Transmit targets with hold-to-talk (user, channel(s), role, group broadcast, net).
   - Radio nets view and monitoring; "Hearing X (outside your channel)".
   - Voice moderation menu (server mute, deafen, move, disconnect) with rank gating.
4. **Screen share and camera**
   - Camera toggle and share picker (source, system audio, acknowledgement, auto codec); tile grid with spotlight and
     per-tile quality.
   - Take-down toasts; picture-in-picture; "sessions outlive panels".
5. **Stream channels and OBS**
   - Stream channel stage (streamers versus viewers; viewer list = voice states); "Go live" options panel (app, OBS
     WHIP key, external embed); Live-now list (polled).
   - External player with the public-on-platform notice; HLS broadcast toggle and watch link with its warning.
   - The H.264 requirement in broadcast channels.
6. **DM calls**
   - Ringing (incoming and outgoing); accept or decline; in-call surface; end reasons.
   - The relay-only setting and the **no-TURN warning**; path label (no addresses).
7. **The rest**, suggested order:
   - community admin: roles with the server permission list, overrides editor, members (kick, ban, nick, role
     assignment), ban list, invites, applications, audit log, channel and category CRUD, Discord import, deletion and
     restore;
   - calendar (recurrence, waitlist, attendance, ICS);
   - documents and blogs (conflicts, revisions, comments);
   - welcome and rules (acceptance);
   - forums; polls; forms (builder and review); tasks; availability; levels;
   - bots, webhooks and automations admin;
   - indexer discovery;
   - instance admin (or a link to `/admin`);
   - desktop-only extras (Steam, keys, global hotkeys).

---

## 8. Open questions for Ian (the designer should not decide these alone)

1. **Session list `ipAddress`.** The API returns the sign-in IP for the user's own sessions. Should the client show
   it (it is the user's own address), hide it entirely, or reveal it on demand? This brief assumes **hidden**, per
   "never show IP addresses".
2. **Multi-server in the web build.** The web client is served by one server. Should it also connect to other servers
   (cross-origin, which needs CORS the server does not set), or is multi-server a desktop-only feature?
3. **Key login in the browser.** Is storing an Ed25519 key in browser storage acceptable, or are keys desktop-only?
4. **Instance admin in the client**, or a link to the embedded `/admin`?
5. **Stream chat.** Should a stream channel have a paired text channel by convention (for example the same category),
   or should there be no chat on the stream view?
6. **Screen share in DM calls.** The server neither forbids nor specifies it. In scope?
7. **Operations/objectives panels.** Hide them until specified, or show them as "coming later"?

---

## Appendix A: realtime event types (exact)

| Event | Payload | Update |
| --- | --- | --- |
| `ready` | `userId`, `presence` | Session confirmed |
| `presence.changed` | `userId`, `presence` | Member lists, avatars |
| `message.created` / `message.updated` | `message` | Chat, unread, reactions |
| `message.deleted` | `messageId`, `channelId` | Chat |
| `channel.read` | `channelId`, `lastReadId` | Badges on other devices |
| `typing.started` | `channelId`, `userId` | Typing line |
| `notification.created` | `notification` | Bell, centre |
| `forum.thread.created` / `forum.thread.updated` | `thread` | Thread list |
| `forum.thread.deleted` | `threadId`, `channelId` | Thread list |
| `voice.joined` / `voice.updated` | `communityId`, `channelId`, `userId`, `muted`, `deafened` | Voice lists |
| `voice.left` | `communityId`, `channelId`, `userId` | Voice lists |
| `media.consumer.created` | `communityId`, `userId`, `source`, `consumer` | Audio, video tiles |
| `media.consumer.closed` | `communityId`, `consumerId` | Tiles |
| `media.producer.closed` | `communityId`, `producerId`, `source` | "Your share was stopped" |
| `call.ringing` / `call.accepted` | `call` | Call UI |
| `call.signal` | `callId`, `from`, `data` | (client internal) |
| `call.ended` | `callId`, `channelId`, `reason` | Call UI |

Close codes: `4001` (session ended), `4008` (too many or too large frames), `4009` (idle), `4029` (too many sockets).
There are **no** events for channels, roles, members, communities, events, polls, tasks, documents, forms, streams,
emotes or the audit log.

## Appendix B: limits quick reference

| Item | Limit |
| --- | --- |
| Username | 3–32 characters, `a-z 0-9 _` |
| Display name | 1–80 characters |
| Nickname | ≤32 characters, one line |
| Password | ≥15 characters, ≤1024 bytes |
| Community name, tag, description | 1–80; 1–4 alphanumeric; ≤500 |
| Communities owned | 10 |
| Groups, categories, channels, roles | 50, 200, 500, 250 |
| Group name, game; category; channel name; topic | ≤80, ≤80; ≤40; 1–80; ≤1024 |
| Role name | ≤40 |
| Application questions; answers | ≤10 of 1–200; 1–2000 |
| Invites (community and instance) | 1–1000 uses; 1–720 hours |
| Ban reason | ≤200 |
| Message body; attachments | 1–4000 characters; ≤10 |
| Reactions per message | 20 distinct |
| Pins per channel | 50 |
| Search `q` | 1–200 characters |
| Upload per file (default) | 25 MiB (read `maxUploadBytes`) |
| Community storage (default) | 5 GiB |
| Emote | 2–32 character name, ≤256 KiB, ≤200 per community |
| Webhook name | 1–80; ≤10 per channel |
| Outgoing webhooks; automations; bots | 10 per community; 20 per community; 10 per person |
| Automation words; body | 1–20; 1–2000 |
| Thread title; tags | 1–120; ≤5 of 1–24 |
| Document title; Markdown; note; comment | 1–120; ≤100 000; ≤200; 1–2000 |
| Page Markdown | ≤100 000 |
| Event title, description, location, duration, limit | 1–200; ≤4000; ≤200; 1–10080 minutes; 1–10000 |
| Recurrence interval; count | 1–99; 1–1000 |
| Events query window; ICS ids | ≤100 days; ≤100 |
| Availability window; hours per update | ≤31 days; 1–168 |
| Poll question; options | 1–300; 2–10 of 1–100; closes ≤1 year ahead |
| Form fields; text; textarea; choices; help | 1–20; ≤200; ≤4000; 2–20; ≤300 |
| Task title; tasks per list; personal | 1–200; 1000; 1000 |
| Level rewards | ≤50; levels 1–1000 |
| Transmit `channels` target | 1–20 channels |
| External stream URL; title | ≤2048 bytes; 1–100 |
| Call signal payload | ≤16 KiB |
| Instance name; description; tags | 1–80; ≤500; ≤10 of 1–24 |

## Appendix C: capability feature names (gate UI on these)

Always present (in this build): `auth.keys`, `auth.password`, `auth.password.change`, `auth.register`,
`auth.sessions`, `auth.steam`, `auth.totp`, `admin.web`, `automations`, `availability`, `blogs`, `bots`, `calls`,
`calendar`, `communities`, `documents`, `emotes`, `files`, `forms`, `forums`, `import.discord`,
`interconnect.identity`, `levels`, `media`, `messages`, `messages.direct`, `messages.reactions`, `messages.search`,
`messages.typing`, `messages.unread`, `notifications`, `pages`, `polls`, `streams`, `tasks`, `webhooks.incoming`,
`webhooks.outgoing`.

Present only when configured:
- `media.webrtc`: voice, video, screen share, stream channels;
- `media.whip`: OBS ingest;
- `streams.hls`: HLS broadcast;
- `calls.turn`: TURN relay for private calls.

Whether a sign-in method is actually usable comes from `signIn.steam` and `signIn.keys`, not from the feature list.
Note that `media` is always listed, so it does not mean the media engine is running: gate voice and video on
`media.webrtc`. `media` most likely stands for media channels (galleries, Backend 07), but the source has no comment
saying so; confirm before relying on it.
