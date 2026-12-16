# Classic forums: design

Date: 2026-12-16. Decided with Ian in conversation; mockups in
`/mnt/tank/claude-vms/artifacts/muster-forums-classic/` (forum-index-v2.html, topic-list.html,
topic-page.html).

## Intent

Ian, testing v0.3.1: the forums "still act like facebook Threads or Discord forums instead of
Guilded forums or the classic phpbb forums… It should be like having a classic web forum embedded
in the chat client for the community… just without using phpbb."

The forum is a community's long-form side: a place people browse, read and come back to, not
chat with subject lines. Success is that a member who used phpBB or Guilded's forums recognises it
at once: a board index, topic lists with pages, numbered posts with an author block, quoting,
unread markers.

## Decisions (Ian's)

- **One forum per community, plus one per gaming group** (groups are separate from the main
  community). Each opens its own board. (Option A over "keep forums as channels with a classic
  inside".)
- **Look**, from side-by-side mockups:
  - Board index: the **hybrid**. Category header bars with column headings (Topics, Posts, Last
    post); one card per forum lined up under them; unread dot; subforum links under the name
    (when subforums exist); a footer line (reading now, totals, newest member). In a narrow
    panel the cards re-flow: numbers under the name, no columns.
  - Topic list: **topic cards**. Author avatar, title (unread dot), tags, first line of the
    opening post, avatars and names of who replied, replies and last post at the right, page
    links for long topics. Pinned topics in their own block on top. Tag filter chips,
    "+ New topic", page numbers at the bottom. Breadcrumb Forum › category › forum.
  - Topic page: **header strip**. Each post has a strip across its top: avatar, name, role
    badge, "N posts · joined Mon YYYY", time, and the post number `#n` as a permalink. Quote and
    Reply on each post; quotes render as "X wrote:" blocks. Page links at top and bottom. Reply
    box at the bottom with a toolbar (Bold, Italic, Quote, Link, Code, Spoiler).
- **First version (now):** board index, topic list with pages, the author strip, quote, post
  permalinks, unread markers, pinned topics and locks.
- **Later:** signatures, view counts (no Views column until then), subforums, moving /
  splitting / merging topics.
- **How it's built: forums stay forum channels behind a new front door** (option 1 over a
  separate forum system with its own tables and permissions).
- **Post numbers are fixed.** A post keeps its number for good; deleting #14 leaves a gap
  ("post removed") and #15 stays #15, so "#15" and its permalink always mean the same post. The
  number is stored per post (assigned safely when replies arrive together); existing posts are
  numbered once in the migration.
- **Forum activity leaves the chat badges.** New forum posts no longer count toward the
  channel / group / community unread badges; the board's **Forum** entry marker covers them.
  @mentions in forum posts still notify like any mention, and the notification opens the post.
  On upgrade, each member's topic read markers start from their existing read position in that
  forum channel, so long-time members don't see every old topic as new.
- **Markdown, plus a few tags (the Discourse model).** Ian: "markdown is better than bbcode these
  days anyway… bbcode should only be available for specific things." New posts are GitHub-flavoured
  Markdown only; no format switch. Code stays Markdown fences. Three BBCode-style tags cover what
  Markdown can't:
  - `[quote="name, post:N"]…[/quote]`: renders as an "name wrote:" block linking to post #N. The
    Quote button writes it.
  - `[spoiler]…[/spoiler]`: hidden until clicked; has a toolbar button.
  - `[details="Summary"]…[/details]`: a collapsible section.
  Existing BBCode posts (`markup = bbcode`) keep rendering as they are; new posts can't choose it.

## How it works

### Where forums live

- A community's sidebar gets one **Forum** entry for the community-wide part, and each gaming
  group gets a **Forum** entry inside that group. Each shows only when the community or group
  has a forum channel the member can see, and carries an unread marker.
- Forum channels no longer appear in the sidebar's channel lists. They are reached only through
  their board. (Administration and channel settings still list them, so they can be created,
  edited and ordered.)
- A board is the forum channels of one area: the community-wide channels (no group) or one
  group's. Sections are that area's channel categories (forum channels outside a category go
  under "Other forums", as today); forums are the forum channels. This is what
  `buildBoard` (app/src/features/forums/ForumBoard.tsx) already does across all areas; it becomes
  one board per area. The existing "Forums: every forum, by group and category" sidebar row is
  replaced by these entries.
- Permissions are the channels' own, unchanged: seeing a forum is seeing its channel;
  `messages.send` starts topics and replies; `messages.manage` pins, locks and moderates. Group
  roles therefore moderate their group's forum with no new permission system.
- Existing forum channels, threads and posts carry over as they are. The only data migration is
  numbering existing posts and seeding topic read markers (see Decisions).

### Server additions

- **Read markers per member per topic**: the newest post a member has read in each topic. Drives
  the unread dot on topics, the forum's unread dot on the board, the board entry's unread marker,
  and "jump to first unread" when opening a topic. Opening a page of a topic marks the posts on
  it read. "Mark all read" on a board marks every topic in it read. Channel-level read state
  (0020_channel_reads) stays as it is for chat.
- **Post numbers and pages**: each post's number in its topic (#1 is the opening post), and
  fetching a topic's posts by page number. Topic lists also page by number. Page size: 20 posts,
  25 topics (builder's call if a better default emerges; same for every board).
- **Author block data**: each author's post count in that community's forums and their join date
  in the community (`community_members.joined_at`), returned with posts.
- **Card data**: each topic's opening-post first line (plain text, trimmed), and the most recent
  few distinct repliers for the avatar stack and "X, Y and N others".
- **Board footer data**: totals for the board (topics, posts), newest community member, and
  members reading now (members currently viewing this board, from presence; omit the count if
  presence can't give it cheaply).
- **Permalinks**: a post link opens its topic at the right page, scrolled to the post.

### Client

- A board panel (the community's or a group's), a forum panel (topic list), and a topic panel,
  all opened in the dock like other panels, with the breadcrumb linking back up.
- Quote inserts `[quote="name, post:N"]` with the quoted text into the reply box. The three tags
  render through the existing sanitiser, in forum posts (whether they also work in chat is the
  builder's call; default: forum posts only).
- The existing `ForumView` and `ThreadView` (app/src/features/channels/ChannelViews.tsx) are
  replaced by the new panels. Opening a forum channel any other way (a link, search, a
  notification) opens the new forum or topic panel.

## Goals, non-goals, anti-goals

- Goals: the classic forum structure and reading experience above, in the community and in each
  group, working in wide and narrow dock panels.
- Non-goals (later): signatures, view counts, subforums, move/split/merge, announcements shown
  across every forum, polls in topics, per-forum descriptions beyond the channel topic.
- Anti-goals: anything that makes a forum feel like a chat feed (posts as chat rows, infinite
  scroll without pages, no post numbers); a second permission system; losing or reshuffling
  existing threads.

## Constraints

- Web client first; the desktop app gets it through the same web code.
- Server DB tests only against `muster_voice_test`; Postgres review on the DB side.
- Mockups are the reference for layout; colours and type come from the app's own tokens.

## Approaches considered

1. **Forums stay forum channels behind a new front door** (chosen): reuses channel permissions
   and existing data; subforums later need a parent forum on a channel.
2. **A separate forum system with its own tables** (rejected): cleanest model and natural
   subforums, but about double the server work, a data migration, and a second permission system
   that must agree with channels and roles.

## Left to the builder

- Exact API shapes and pagination mechanics (offset by page number is acceptable at forum
  sizes; index for it).
- Page sizes (defaults above), how presence feeds "reading now".
- The narrow-panel breakpoint.
- How nested quotes render, within the existing sanitiser.
