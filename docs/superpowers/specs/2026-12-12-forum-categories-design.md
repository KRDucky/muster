# Forum boards: Guilded-style sections and sub-forums

## Intent

Admins should be able to build a comprehensive forum: sections, sub-sections, then threads.

The user asked for "categories, sub-categories, and then threads". The user also said:
- "Guilded is our Spiritual Ancestor for everything", so channel types and features follow how
  Guilded worked;
- Muster keeps any behaviour that already goes further than Guilded.

## How Guilded did it, and how Muster maps it

In Guilded, a forum channel was a flat list of topics. A large forum was built from the server's
own structure: **group → category → forum channels → topics**.

Muster already has the same skeleton (`server/migrations/0011_groups_channels.sql`):
- game groups, channel categories, then channels;
- permission overrides on groups, categories and channels;
- a `topic` line on each channel.

| Forum level | Muster | Arranged with |
|---|---|---|
| Area | a group, or the community-wide part | existing group tools |
| Section | a channel category | existing category tools |
| Sub-forum | a `forum` channel; its `topic` is the description | existing channel tools |
| Threads | forum threads, as today | unchanged |

## Approaches

- **A. Categories inside one forum channel.** This needs new tables, endpoints and an
  "Arrange board" screen. The user picked it first, then switched to Guilded's model.
- **B. Guilded style (chosen).**
  - Structure, ordering and permissions come from what already exists.
  - A hidden section is a category override; a sub-forum where only officers post is a
    channel override.
  - The new work is a board view and a small summary endpoint.

## Goals

- **Forums board.** One view per community, organised by area and then by section. Forum
  channels without a category go under "Other forums". Each section lists its forum channels in
  channel order, each showing:
  - name and topic;
  - thread count and post count;
  - the latest active thread: its title, who started it, and when it was last active.
- **Browsing.**
  - Clicking a sub-forum opens its thread list (today's forum view). The channel's existing
    breadcrumb already shows Area › Section; an "All forums" button goes back to the board.
  - An area or section with no forum channel the member can see is left out.
- **Building.**
  - Members with `channels.manage` get "Manage forums" on the board.
  - Each section and sub-forum gets Move up / Move down (the web client had no reordering), and
    "New section", "New sub-forum" and "Edit" open the existing community structure dialogs, where they can add, rename, reorder, move
    and delete sections (categories) and sub-forums (forum channels with a description).
  - Any missing piece found while building goes into those dialogs, not into a new screen.
- **Live counts.** The board refreshes on `forum.thread.*` events and on `message.created` events
  that carry a `threadId`, and at least every 60 s.

## Non-goals

- Categories inside a forum channel (approach A).
- Moving a thread between sub-forums (Guilded did not; it may come later).
- New kinds of permission: the existing overrides already cover private sections.

## Anti-goals

- The board never shows a forum channel, its counts or its latest thread title to a member who
  cannot view that channel.
- Existing forum channels and threads behave exactly as before.

## Server

New endpoint: `GET /api/v1/communities/{id}/forums`, for members.

- **Which channels:** one entry per `forum` channel the caller can view (`channels.view` after
  overrides). Archived channels are included.
- **Each entry:**
  `{ channelId, archived, threadCount, postCount, lastActivityAt|null, latestThread: { id, title, authorId|null, lastActivityAt } | null }`.
  - `postCount` counts the posts in the channel's threads, opening posts included.
  - `latestThread` is the thread with the most recent activity.
- **Efficiency:** one grouped query, not one query per channel.
- **Docs:** added to `docs/backend/API.md` "Forums" and to the route table.
- **Tests:**
  - a hidden channel is left out;
  - the counts are right;
  - `latestThread` is `null` for an empty forum;
  - a non-member gets `404`.

## Web client

- **Service:** `CollaborationService.getForumSummaries(communityId)` returns `ForumSummary[]`,
  with tagged ids.
- **`ForumBoard` view:**
  - reached from a "Forums" entry in the navigator, shown when the community has a forum
    channel; also available as a workspace panel module;
  - built from the groups, categories and channels the client already loads, plus the summaries.
- **Forum channel view:** a breadcrumb back to the board.
- **"Manage forums"** (for `channels.manage`) opens the existing structure dialogs.

## Left to the builder

The board's layout and wording, and where the navigator entry sits.
