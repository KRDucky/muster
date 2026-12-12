# Tidy shell: fixed presets, floating cards

Date: 2026-12-12 · Status: approved by Ian 2026-12-12

## Why

Ian: the web client looks "kinda complicated", "too busy", "convoluted", like "an early 2000's
Ventrilo". It should be "slick, tight and intuitive". Being modular is good; free-range panels are
not. Guilded is the model for everything (see memory: Guilded is our spiritual ancestor).

Success: a member opens the app and sees one obvious layout (communities on the left, channels,
the open channel, members), never arranges anything, and can reach every feature they could reach
before.

**Rule of thumb (Ian, on approval):** when in doubt about navigation, do what Guilded did.

## Decisions Ian made (from side-by-side mockups)

1. **Approach A: keep the panel engine (dockview), lock it.** No dragging, splitting, adding,
   closing or floating panels; no per-panel tab strips or expand/maximise buttons.
2. **A few fixed presets** instead of free layouts: **Community** (default), **Operations**,
   **Events**, **Streaming**, plus **Home** at the top of the community rail (Guilded's home:
   DMs, friends, an overview across communities). Contents as in
   `.superpowers/brainstorm/597958-1797059130/content/presets.html`:
   - Community: channel list · open channel · members (toggle).
   - Operations: channel list · voice rooms (who's speaking) over command chat · transmit
     targets over objectives.
   - Events: channel list · calendar · selected event (RSVPs) over find-a-time.
   - Streaming: big player · stream chat; broadcast controls only while you are streaming.
   - Home: DMs + friends list · the open DM, or an overview (unread, upcoming events, who's live).
3. **Style: floating cards.** Each area is a rounded card (radius ~12px) with a small gap (~8px)
   and a soft shadow on a darker backdrop. (`shell-style.html`, option B.)
4. **Preset switcher: tabs in the top bar**, all four always visible, one click.
5. **Channel rows: actions appear on hover** (small icons, e.g. mute and settings), and
   **right-click must still work**: a context menu with the full set (mark as read, mute, copy
   link, then edit/delete for those allowed). No always-visible "…" buttons. The right-click menu
   is new; today the "…" button opens settings directly.
6. **Messages: cozy + compact blend.** Default: small (24px) avatar, name and time above, the
   run of messages packed tight beneath (`messages-v2.html` A). A "Compact" setting gives the
   inline form (16px avatar and coloured name on the first line, time on the right; B).

7. **Server admin dashboard in a menu (Ian, later request).** Instance administrators get a
   "Server admin dashboard" item in the avatar menu (and in the community name menu when the
   community is on a server they administer). It opens that server's `/admin` page. Today the
   only link is buried in Account settings (`AccountSettings.tsx`, shown when `isInstanceAdmin`
   and the server has `admin.web`); the same conditions apply.

8. **Clicking a channel outside Community (lens 6, A; Ian asked which is more intuitive and
   took the recommendation).** If the current preset has a card for that kind of channel, the
   channel opens there and you stay: Operations (text → chat card, voice → voice card), Events
   (calendar → calendar card), Streaming (stream → player). Any other kind (forum, document,
   media, …) switches to Community and opens there. The same rule applies to things opened
   from elsewhere (Live now → Streaming; a notification about an event → Events; a call →
   content card in whatever preset you are on).

## Calls I made (Ian can overrule)

- **Layout around the cards:** top bar (wordmark, preset tabs, search, notifications, avatar);
  a community **rail** of icons down the left (Home, separator, one icon per community across
  all signed-in servers, then "+" to create/join/discover); the cards; the existing voice bar at
  the bottom. The rail replaces the top-bar community dropdown and the navigator's community chips.
- **The channel-list card is the navigator**, restyled: community name with a menu (settings,
  invite, leave) at the top; groups as pill tabs; category headers with "+" for those allowed;
  rows per decision 5. The board/Forums row stays.
- **The content card follows the selection.** Clicking a channel (or DM, or event) replaces what
  the content card shows; nothing opens a second tab. Back/forward stays in the browser history
  sense only if it already works; no new history work.
- **The other six presets go away as presets**, their content moves where a member would look:
  Personal Overview → Home's overview; Community Admin → "Community settings" from the community
  name menu (opens the administration view in the content card); Documentation → a document
  channel opens the editor in the content card with outline/comments as a side card; Server
  Discovery and Connections → the rail's "+"; Compact Gaming → Operations; Minimal → hiding the
  members card in Community. Every module stays reachable; none is deleted in this work.
- **Saved custom layouts are dropped.** On first load after the change, any stored dockview layout
  is ignored and the preset layout is used. The active preset is remembered per device.
- **Removed chrome:** the "Live: servers…/Mock workspace" strip (kept only in mock mode, as a small
  badge in the top bar), the edit bar and "Customize" button, the module library, per-group
  expand buttons and tab strips, empty placeholder panels ("Nothing to show here" panels are
  never part of a preset).
- **Narrow screens** keep today's one-card-at-a-time behaviour, with the rail collapsing into a
  menu button.
- **Look:** reuse the existing theme tokens (accent, density, light/dark); cards and spacing are
  new tokens on top, so the theme and accent settings keep working.

### Settled after the builder check (my calls)

- **State model:** one active community (picked on the rail) and one active preset, both
  remembered per device. The presets show that community. **Home** is a separate mode, not a
  fifth preset: while on Home the preset tabs are hidden; clicking a community on the rail
  returns to the preset last used.
- **What each card shows when nothing is picked (never an empty panel):**
  - Operations: the voice card shows the voice channel you are connected to, or else the
    community's voice channels as a list to join; command chat is the text channel last opened
    in this community (first text channel if none); the right column is the operation card
    (phase, squads, readiness) over objectives.
  - Events: the event card shows the next upcoming event; "find a time" follows it.
  - Streaming: with nothing being watched, the player card shows the stream browser (who is
    live); viewers is a toggle in the player header.
  - Presets become functions of the active community's channels, not static ids.
- **Where the remaining modules go:**
  - Video `call`: takes the content card while active, with a "back to #channel" bar; ending
    the call restores what was there.
  - Home's overview has sections for unread, upcoming events, who's live, activity,
    announcements, my tasks and invitations (each hidden when empty); Steam friends are a
    section of the friends list; `communities` is the rail.
  - `notifications` stays the bell popover; `capabilities` opens as a dialog from where
    `ServerGates` links to it today.
  - Documents: outline, comments, revisions and related are four buttons in the document
    header that switch the one side card.
- **Compact** reuses the existing `compactConversations` setting.

## Goals / non-goals / anti-goals

- Goals: one calm default; fewer frames than content; every feature still reachable in two clicks;
  Guilded-like feel.
- Non-goals: new features; server changes; the Tauri/desktop window chrome; the starter-channel
  templates for new communities (a separate design, next).
- Anti-goals: anything a member has to arrange; a feature that only the old free layout reached;
  a mock-only screen shown as real in live mode.

## Approaches considered

- **A. Lock dockview, curated presets, restyle (chosen).** Reuses the engine, persistence and the
  40 modules; fastest to a calm UI.
- B. Replace dockview with hand-built page layouts: cleaner code, but a rewrite, and the
  multi-card Operations screen would be rebuilt by hand.
- (Rejected early) keep free panels and only trim clutter: still feels like a dashboard.

## Constraints

- Web client only (`app/`); CI gates typecheck, vitest, build, npm audit.
- Existing tests that drive workspaces (opening modules, `openForumBoard`, `openModule`) must keep
  working or be rewritten to the new "content card follows selection" behaviour.
- Server-tagged ids and multi-server fan-out are unchanged.

## Left to the builder

- How to lock dockview (its locked/disable-DnD options and hidden group headers versus a thin
  custom wrapper), and how card styling is applied.
- Exact icon choices (lucide, as now), spacing values within the stated ranges, the hover icons'
  exact set, and the context menu component (Radix, as elsewhere).
- Splitting the work into PRs; a sensible split is (1) lock + presets + rail + chrome removal,
  (2) cards style + channel rows + context menu, (3) message blend + Compact setting.
