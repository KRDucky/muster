# Invite links that let people in; one community per server

Status: draft for Ian's approval (2026-12-12).

## Why

Muster is self-hosted: a server is one group's home. Today a friend sent a community invite link
cannot use it until they have an active account, and getting one means registering under the
server's policy. Under `application` that leaves the account *pending* until the operator finds
them in the admin page and edits a status dropdown. There is no approve button. Ian: "joining a
muster server should be automated while joining communities would be different. Though really,
there should be one community per server since this is self hosted."

Success: a new person opens an invite link, picks a name and password, and is in the community.
Nobody had to approve anything. People who arrive without an invite still go through approval, and
approving them takes one click.

## Goals

1. **Invite links make the account.** A community invite code is accepted at registration. One
   request creates the account `active`, makes them a member of that community, and uses one use of
   the invite.
2. **The invite is the approval (Ian: option A).** An invitee is a member at once, whatever the
   community's recruitment setting. Community approval (`recruitment = application`) applies to
   people who apply without an invite, e.g. from discovery.
3. **One community per server**, enforced by the server, made at setup by a server admin.
4. **Approve and Deny** buttons for pending accounts in the admin page (`/admin`). One approval:
   approving a pending account also makes them a member of the server's community.
5. **Invite links are trusted.** Only members trusted with invites can make them, so a link that
   skips approval always comes from someone the owner chose.
6. **Community applications can be decided in the web client on a live server.** The client's
   Applications tab exists but its service calls reject `not_available` in live mode.
7. **The invite link works for a newcomer.** Opening `<server>/invite/<code>` shows which community
   it is for and leads to sign-up with the code filled in, or (signed in) straight to joining.

## Non-goals

- Merging server invites and community invites into one kind (approach 2, not chosen).
- Moving or deleting communities that already exist on servers with more than one.
- Email or push notices about approvals.
- Changing who may create invites (`members.invite`) or how codes are stored.

## Anti-goals

- An invite link must never get someone past `closed` registration: closed means no new accounts.
- Approval must not silently disappear for people without an invite.
- No second way to become a member that skips the existing checks (bans, suspended or deleting
  communities, used-up or expired codes, bots).

## Constraints

- Server: Rust, sqlx, migrations in `server/migrations/NNNN_name.sql` (latest `0055`). Tests in
  `server/tests/http.rs`, against `muster_test`, ending with `h.cleanup().await` (CI's smoke test
  expects an empty instance).
- The admin page is static `server/admin/{index.html,app.js,style.css}`, embedded in the binary.
- Web client: `app/`; live adapters in `app/src/services/http/`; ids are server-tagged
  `<origin>|<id>`.
- `docs/backend/API.md` is the contract; every behaviour change updates it.
- Default port 8781; dev DB `muster-postgres-dev` stays running.

## Approaches considered

1. **Community invite codes accepted at registration (chosen).** Registration's `inviteCode`
   already exists for server invites; it also accepts a community invite code. Smallest change,
   reuses the tested join path, server invites keep working.
2. **One kind of invite.** Drop server invites in favour of community invites, since a server has
   one community. Tidier eventually; bigger, and removes what the admin page uses today.
3. **Client chains register then join.** Impossible: the link carries a community code, and server
   invites are admin-only.

## Design

### Registration with a community invite

- `POST /api/v1/auth/register` (and the key and Steam register paths, which share
  `create_account`): `inviteCode` is looked up as a server invite first, then as a community invite.
- Policy:
  | policy | no code | server invite | community invite |
  |---|---|---|---|
  | `closed` | 403 `registration_closed` | 403 | 403 |
  | `invite` | validation error | active | active + member |
  | `application` | pending + application | active | active + member |
  | `open` | active | active | active + member |
- A community invite is usable when the code is unexpired, has uses left, and its community is
  `active` (not suspended, not deleting). Otherwise: the same error as a bad server invite
  ("Invalid, expired or already used up").
- Account creation, membership, the invite's use count, the `member.join` audit entry and the
  `member.joined` webhook (`via: invite`) happen in **one transaction**, using the existing join
  path's lock order (community, then invite) so concurrent sign-ups never overuse a code.
- Record the community invite on the account (new nullable `users.community_invite_id`, like
  `users.invite_id`) for the admin page and audit.
- The registration response is unchanged except it may name the community joined
  (`joinedCommunityId`), so the client can open it.

### Invite preview

- `GET /api/v1/invites/{code}`, unauthenticated: `{ communityName, communityIconUrl?, serverName,
  registration: <policy>, usable: bool }`. Unknown codes answer 404. Rate-limited like login.
- Used by the invite page to say "You're invited to Weekend Wing on muster.example".

### Who may make invites

- `members.invite` leaves the default (everyone) role: `DEFAULT_ROLE_PERMISSIONS` no longer
  includes it, and a migration removes it from every existing community's default role. Owners
  (and admins, who hold every permission) keep it and can grant it to roles.
- API.md and the client's role editor describe it as "Invite people (their links skip approval)".

### One community per server

- Only server (instance) admins may create a community: `POST /api/v1/communities` answers 403
  `forbidden` for anyone else. "Made at setup": the first admin creates it from the web client.
- It answers 409 `community_exists` when the server already has a community, counting suspended
  ones and ones in the 7-day deletion grace period. Once a community is fully deleted, an admin can
  create a new one. Race-safe (two simultaneous creates make one community).
- Servers with more than one community today keep them; the rule only stops new ones.
  The admin page's communities list is unchanged.
- `/api/capabilities` advertises it (e.g. `communities: "single"`), so the client hides "Create
  community" once the server has one and explains why if asked.
- `MAX_OWNED` stays (harmless) or goes; builder's call.

### Admin page: Approve and Deny

- In the users list, a pending account's row shows its application message and two buttons:
  **Approve** and **Deny** (after a confirm).
- One approval (Ian: vetting happens at community join): Approve makes the account `active` **and**
  a member of the server's community (when there is exactly one that is active; otherwise the
  account is only activated). Deny sets `disabled`. A new endpoint pair
  `POST /api/v1/admin/users/{id}/approve|deny` does this in one transaction, with the same audit and
  `member.joined` webhook (`via: approval`) as other joins; the PATCH status edit stays for other
  changes.
- The overview's pending count links to the users list filtered to "Awaiting approval".
- After a decision the row updates in place and the pending count drops.

### Web client

- **Invite page.** The SPA handles `/invite/<code>` on the server's own origin, and the client
  accepts the same links pasted into "Join with invite":
  - signed out: preview card ("You're invited to <community>") → sign-up form with the code
    filled in (or sign in, for people who have an account; then join);
  - signed in, active: join and open the community;
  - code unusable: say so plainly.
- **Sign-up** accepts a community code in the invite field (today it accepts 32-hex server codes;
  check the community code format matches or relax the field).
- **Applications tab** works live: wire `administration.listApplications` and
  `decideApplication` to the existing `/communities/{id}/applications…` endpoints.
- **Create community** is hidden on a server that already has one (capability), with the rail's
  "+" offering Join with invite and Discover only.

## Decided by Ian

- One community per server, enforced by the server, made at setup (option A, 2026-12-12).
- Invite links create the account; the invite is the approval (option A, 2026-12-12).
- Approach 1 (2026-12-12).
- Only members trusted with invites can make them; the default role loses `members.invite`
  (option A, 2026-12-12).
- Vetting happens at community join (2026-12-12).

## Calls I made

- `closed` beats an invite link (anti-goal: closed means no new accounts).
- Existing extra communities are left alone; only creation is blocked.
- Deny = `disabled`, matching API.md's documented refusal.
- Only server admins create the community; suspended or deleting communities still count.
- Admin Approve also adds the account to the community (one approval), via new approve/deny
  endpoints so it is one transaction.
- The existing "Server admin dashboard" avatar-menu item (instance admins) is the owners' way to
  the admin page; on a self-hosted server the owner is the admin.
- The invite preview is public and returns only what the invite page needs.

## Left to the builder

- How the community-invite lookup slots into `consume_invite`/`create_account`.
- Exact capability field name and error copy.
- Whether `MAX_OWNED` is removed.
