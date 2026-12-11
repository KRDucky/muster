# Direct messages and notifications (PR 3) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** DMs (list, start, live) and notifications (list, read, snooze, live) work against real servers in the web client, plus the "accept new conversations" setting.

**Architecture:** DM methods join `createCommunities` (shares `channelCache`, directory); notifications get `services/http/notifications.ts` with one `toNotification` mapper used by REST and `tagEvent`; the DM setting joins `accounts` in `serverAccess.ts`. UI: Members panel goes live with a Message button; DM panel drops its mock default; Preferences › Accounts gets the switch.

**Tech Stack:** React 19, TanStack Query, vitest + Testing Library.

**Spec:** `docs/superpowers/specs/2026-12-11-webui-dms-notifications-design.md`

## Global Constraints

- Lists with no id merge every signed-in server via `acrossServers`; left-out servers reported through `onLeftOut('dms' | 'notifications', origins)`, already-unreachable servers included (as `listMyCommunities` does).
- Every id the client holds is tagged `<origin>|<id>`, including `participantIds` and notification `target` ids.
- Notification kinds kept: `mention`, `event`, `task`; others dropped.
- `markRead`: ids grouped by server, at most 100 per request.
- Error copy: `no_shared_community` → "You can only message people who share a community with you."; `direct_messages_closed` → "<name> isn't accepting new conversations."; `429` → "You've started a lot of conversations recently. Try again in a few minutes."
- Gates: `npm run typecheck`, `npx vitest run`, `npm run build` in `app/`.

## Review Focus

1. A DM from someone new arrives while the DM panel is open → it appears without reload (Task 4 test: `message.created` invalidates `qk.dms`).
2. Clicking a mention notification for a DM or a channel opens it (`getChannel` finds DMs; Task 1 test).
3. `markRead` with ids from two servers sends each server only its own ids (Task 2 test).
4. A notification with an unknown kind or malformed target is dropped, not crashing the panel (Task 2 test).
5. The Message button is not offered for myself (Task 4 test).

---

### Task 1: DMs and members in the communities adapter

**Files:** Modify `app/src/services/types.ts`, `app/src/services/http/communities.ts`, `app/src/mocks/mockServices.ts`; Test `app/src/services/http/communities.test.ts`.

**Produces (CommunityService):** `listDirectChannels(): Promise<Channel[]>` (live), `openDirect(serverId: Id, userId: Id): Promise<Channel>`, `listMembers(communityId: Id): Promise<User[]>`; `getChannel` also finds DMs.

- [ ] **Step 1: Failing tests:** `merges direct channels from every server, newest first per server, tagging participants`; `reports a server whose DM list failed`; `opens a conversation by wire user id and caches it` (`POST /direct-channels {userId:'u2'}` on the user's origin); `finds a DM channel by id from that server's DM list`; `lists members as users and fills the directory`; `refuses opening a DM with a user of another server` (`invalid_id`).
- [ ] **Step 2: Run** `npx vitest run src/services/http/communities.test.ts` — FAIL.
- [ ] **Step 3: Implement** (`toDirectChannel(origin, wire)`: type `dm`, communityId null, participantIds tagged; directory gets the other participant with `displayName = name`).
- [ ] **Step 4: Run** test + typecheck — PASS. **Step 5: Commit** `feat(web): direct channels and members from the server`.

### Task 2: Notifications adapter

**Files:** Create `app/src/services/http/notifications.ts` + test; modify `realtime.ts` (`tagEvent` uses `toNotification`, drop on `null`), `createHttpServices.ts`, `types.ts` (`AppNotification.target` gains `messageId?`, `taskId?`, `occurrence?`).

**Produces:** `toNotification(origin: string, wire: unknown): AppNotification | null`; `createNotifications(api, onLeftOut): NotificationService`.

- [ ] **Step 1: Failing tests:** `merges notifications from every server, newest first`; `tags ids and target ids`; `drops unknown kinds and malformed items`; `marks read per server, at most 100 ids per request` (150 ids on A + 1 on B → 3 POSTs); `snoozes on the notification's server`; realtime: `tags a live notification with the same mapper`.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS. **Step 5: Commit** `feat(web): notifications from every server`.

### Task 3: Accept-new-conversations setting

**Files:** `types.ts` (AccountService `directMessages(serverId): Promise<{ acceptNew: boolean }>`, `setDirectMessages(serverId, acceptNew: boolean): Promise<void>`), `serverAccess.ts`, mock, `PreferencesDialog.tsx` (Accounts tab: one switch per signed-in server, label "Accept new direct messages on <host>"); tests in `serverAccess.test.ts` and a small component test.

- [ ] Steps: failing tests (`GET`/`PUT /account/direct-messages` on that server; switch toggles and calls `setDirectMessages(A, false)`), run FAIL, implement, run PASS, commit `feat(web): choose who may start a conversation`.

### Task 4: Screens and live updates

**Files:** `features/overview/OverviewPanels.tsx` (MembersPanel live; NotificationsPanel unchanged except openTarget for DMs), `features/messaging/DirectMessagesPanel.tsx`, `app/realtime.ts`, `hooks/queries.ts` (`useMembers(communityId)`, `qk.members`), tests `MembersPanel.test.tsx`, `DirectMessagesPanel.test.tsx`, `app/realtime.test.ts` (or existing).

- [ ] **Step 1: Failing tests:** `lists the active community's members with a Message button, not for me`; `Message opens the conversation and selects it in Direct messages` (`openDirect(A, u2)`, `openModule('direct-messages', { channelId })`); `says why a conversation can't start` (`direct_messages_closed` → copy); DM panel `selects the first conversation, not a mock one`, `says there are no conversations yet`; realtime `message.created refreshes the DM list`.
- [ ] **Step 2–4:** run FAIL, implement, full gates PASS.
- [ ] **Step 5: Live walkthrough** (alice browser, bob via API): alice messages bob from Members; bob replies (appears live; DM unread updates); bob DMs alice first (new conversation appears live); bob @-mentions alice in #general → bell count and Notifications live; mark read, snooze; bob turns off new conversations → alice sees the refusal copy. Screenshots to `/mnt/tank/claude-vms/artifacts/muster-webui-dms/`.
- [ ] **Step 6: Commit** `feat(web): message members and see notifications live`.
