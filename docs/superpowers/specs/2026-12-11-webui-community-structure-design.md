# Web client: build your community (PR 3a) — design

Approved by Ian 2026-12-11 ("yes"). Inserted before PR 3 (DMs and notifications) of
`2026-12-11-webui-live-wiring-design.md`.

## Intent

Ian deployed v0.2.0 and found the web client unusable: a new community has no channels
(the server creates none) and the client has no screen to create channels, categories
or game groups. Chat (PR 2) is wired but there is nowhere to use it. This PR makes a
community buildable from the web client so weekend testers can chat.

## Goals

1. A "+" menu at the top of the navigator (community owner only): New channel, New
   category, New game group, Import a Discord template.
2. New channel: name, type, place (community-wide or a game group), optional category.
   Types the web client can open live are offered (Text, Announcements); the others are
   listed disabled with "coming to the web client"; types of disabled server modules are
   hidden.
3. Channel settings from a "…" on each channel row: rename, topic, move category,
   archive/restore, delete (confirmed). Categories and groups: rename, delete (confirmed).
4. Create community: "Start with a #general channel" checkbox, on by default.
5. Administration › Channels (archive toggle) and › Templates (Discord import) go live.
6. Server refusals in plain words (limits, `409` deleting a group that still has roles,
   field errors on the form fields).

## Non-goals

Roles, overrides, permissions UI (PR 7); channel reordering by drag; clone; channel
types other than Text and Announcements becoming usable (their PRs).

## Approaches

- **Owner-only controls (chosen).** The server has no "my permissions" route and roles
  cannot be assigned from the web client until PR 7, so only the owner can hold
  `channels.manage` in practice. Cost if wrong: a member given the right through the API
  sees no controls until PR 7; the server enforces either way.
- Show to everyone and let `403` explain — rejected: members would meet refusals.
- Server-side default channel on community creation — rejected: backend change for what
  the client can do with one extra call, and the checkbox lets the owner opt out.

## Decided

- `PUT …/channels/{id}` replaces name, topic, categoryId, position, archived: the adapter
  reads the channel (`GET …/channels/{id}`) and sends the merged whole.
- New channels and categories go last in their place (position = max + 1).
- The navigator's pseudo-group "Community" (`<communityId>#community`) means `groupId: null`.

## Left to the builder

Dialog layout, menu component, copy beyond the strings above.
