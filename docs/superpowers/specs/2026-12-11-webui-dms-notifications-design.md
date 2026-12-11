# Web client: direct messages and notifications (PR 3) — design

Scope approved by Ian 2026-12-11 ("continue working on it" on the five-part proposal). Part of
`2026-12-11-webui-live-wiring-design.md` §7 item 3.

## Intent

Testers on the alpha server can talk one-to-one and see when they are mentioned, live, from the
web client, across every server they are signed in to.

## Goals

1. **DM list across servers.** `listDirectChannels()` merges `GET /direct-channels` of every
   signed-in server (newest first per server, server order kept), left-out servers reported
   (`onLeftOut('dms', …)`). DM channels are tagged, `communityId: null`, `participantIds` tagged;
   participants go into the user directory with the channel `name` as the other's display name.
2. **Start a DM.** New `communities.openDirect(serverId, userId): Promise<Channel>` →
   `POST /direct-channels {userId}` (200 or 201). The Members panel shows the active community's
   real members (`communities.listMembers(communityId): Promise<User[]>`, from
   `GET …/members`, me excluded from the Message button) with a **Message** button that opens
   the conversation and selects it in the Direct messages panel. Refusals in plain words:
   `no_shared_community`, `direct_messages_closed`, `429` — shown on the panel.
3. **Live.** Every `message.created` also refreshes the DM list (unread counts, and new
   conversations started by others). `getChannel` finds DM channels (falls back to the DM list
   of that server), so notification and unread links open DMs too.
4. **Notifications across servers.** `notifications.list()` merges every signed-in server's
   `GET /notifications` (all pages, max 20), newest first, left-out reported. One mapper
   (`toNotification`) serves REST and `notification.created`: ids and `target` ids tagged;
   unknown kinds dropped; `target` may carry `messageId`, `eventId`, `occurrence`, `taskId`.
   `markRead(ids, read)` groups ids by server, ≤100 per call. `snooze(id, until)` →
   `PUT /notifications/{id}/snooze`. Snoozed ones stay hidden until `snoozedUntil` passes
   (already the panel's behaviour). `notification.created` invalidates the list (already).
5. **Setting.** Preferences gets "Direct messages: accept new conversations" per signed-in
   server (`accounts.directMessages(serverId)` / `setDirectMessages(serverId, acceptNew)` over
   `GET`/`PUT /account/direct-messages`).
6. The DM panel no longer defaults to the mock `dm-rook`; with no conversations it says
   "No conversations yet — message someone from the Members panel."

## Non-goals

DM calls (PR 10), group DMs, a friends list (no server feature; Friends panel unchanged),
notification kinds beyond what the server sends.

## Approaches

- **Always refresh the DM list on `message.created` (chosen)** — the list carries unread counts,
  so it must refresh for DM messages anyway; cost one list call per server per message.
  Rejected: tracking known DM ids to refresh only on unknown channels (more state, same result).
- **Members from `GET …/members` (chosen)**; no batch user route exists (backend gap).

## Left to the builder

Layout of the Members panel and the preferences section; exact error copy beyond the codes.
