# Starter kinds for new communities: design

Date: 2026-12-12. Status: awaiting Ian's approval.

## Intent

When someone creates a community they pick what kind it is, and it starts
laid out for that kind instead of empty. This follows Guilded, which asked
what kind of server you were making and gave you one ready to use. Today a
new community has roles only: no categories and no channels. The only
shortcut is importing a Discord template.

## Decisions (Ian)

- People pick from a few kinds of community, rather than getting one fixed
  set or nothing.
- Built on the server: community creation takes the kind, and the server
  creates the starter channels in the same transaction (approach 1, below).
- The look is mockup C: one "Create a community" dialog. Name and tag sit at
  the top, the kind cards are in two columns on the left (each with a
  one-line summary), and on the right a live preview lists the categories
  and channels the selected kind starts with.

## Approaches considered

1. **Server side (chosen).** `POST /api/v1/communities` takes an optional
   `kind`, and the server creates the categories and channels in the same
   transaction as the community. Either everything is created or nothing
   is, and the admin web and any later client get the same kinds. The cost
   is that the kinds are fixed in server code.
2. **Client side.** The web client creates the community, then calls the
   channel endpoints once per channel. There's no server change, but a
   dropped connection leaves a half-made community, and only this client
   knows the kinds.

## The kinds

These are the lists I proposed and Ian broadly approved. Exact names,
topics and order are my call and easy to change later.

| Kind (`kind`) | Categories → channels (type) |
|---|---|
| Milsim unit (`milsim`) | **Information:** announcements (announcement), rules (rules), applications (application) · **Operations:** operations (calendar), briefings (documents), general (text) · **Voice:** command net (net), alpha squad (voice), bravo squad (voice) |
| Gaming clan (`clan`) | **Information:** announcements (announcement), rules (rules) · **Community:** general (text), looking for group (text), events (calendar), clips (media) · **Voice:** lounge (voice), squad up (voice) |
| Friends (`friends`) | **Hangout:** general (text), media (media), hangout (voice) |
| Community or creator (`creator`) | **Start here:** welcome (welcome), rules (rules), announcements (announcement) · **Community:** general (text), forum (forum), polls (poll) · **Live:** stream (stream), stage (voice) |
| Blank (`blank`) | nothing (today's behaviour) |

## Server

- `CommunityInput` gains `kind: Option<String>`. If it's missing or
  `blank`, the community is created exactly as today. An unknown value is
  `400 validation_failed` keyed `kind`.
- The kinds live in one Rust table, `communities/starter.rs`, as constant
  data: kind → categories → channels (type, name, topic). Nothing reads
  them from the database or a file.
- Creation inserts the categories, then the channels, in positions 0..n,
  in the same transaction. It doesn't go through the per-channel handler,
  the same way the Discord import doesn't.
- Starter channels sit at community level (no group).
- **Staff-only by default (Ian, 2026-12-13):** moderator and admin type
  channels start restricted.
  - Most are already restricted by their channel type:
    - posting in announcements needs `messages.manage` (Admin, Moderator);
    - editing a rules or welcome page needs `channels.manage` (Admin);
    - editing briefings needs `documents.edit` (Admin, Officer);
    - reviewing applications needs `applications.review` (Admin, Moderator,
      Officer).
  - Three starter channels are open to everyone by type, so they get
    channel overrides:

    | Channel | Restricted permission | Kept by |
    |---|---|---|
    | the milsim operations calendar | creating events (`messages.send`) | Admin, Moderator, Officer |
    | the milsim command net | transmitting (`net.transmit`); everyone can still monitor it | Admin, Moderator, Officer |
    | the creator polls | creating polls (`messages.send`) | Admin, Moderator |

  - Each one is a deny on the default role plus an allow on each role that
    keeps it. The allows are needed because a default-role deny also takes
    the permission from Admin; only the owner bypasses overrides.
  - The overrides name the preset roles created in the same transaction.
  - Every other starter channel has no overrides.
- Webhooks and audit stay as they are for community creation. The starter
  channels are part of the creation, not separate `channel.create` audit
  entries.
- `GET /api/v1/communities/kinds` returns the kinds and their layouts, so
  the client's preview shows what the server will make without keeping a
  second copy that could drift. It is public to signed-in users.
- API.md documents both.

## Web client

- The create-community dialog becomes mockup C: name and tag, the kind
  cards (with an icon and the one-line summary), and the preview fed by
  `GET /communities/kinds`. Milsim unit is selected by default. Mock mode
  serves the same five kinds.
- Live and mock services gain `listKinds()`, and `createCommunity` takes
  `kind`.
- If the kinds can't be loaded, the dialog still works: Blank only, with
  a note.

## Non-goals

- Community-made custom kinds, or saving an existing community as a
  template.
- Starter roles beyond today's defaults.
- Changing the Discord import.

## Left to the builder

- The icon for each card, the summary copy, and the preview styling,
  within the app's existing tokens.
- Test shape: a server integration test per kind (the right categories and
  channels in order), unknown kind → 400, blank → none; client tests for
  the dialog's preview and submit.
