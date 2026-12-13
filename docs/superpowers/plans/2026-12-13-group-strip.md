# Group Strip Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The navigator shows one game group's channels at a time. A strip of group icons sits beside the channel list on wide screens and becomes a dropdown on narrow ones, so a community with many groups no longer shows one huge list.

**Architecture:** Web-client only.
- The shell store remembers the selected group for each community (`lastGroup`), next to `lastText`.
- `openChannel` records the opened channel's group, so search, links and notifications switch the strip to it.
- `NavigatorPanel` renders `GroupStrip` (wide) or `GroupPicker` (narrow) and filters the list to the selected group. The strip is hidden while the community has only its base group.

**Tech Stack:** React 19, zustand (persisted shell store), TanStack Query, Radix, vitest + Testing Library.

**Spec:** `docs/superpowers/specs/2026-12-12-group-strip-icons-design.md` ("Web client", "Strip", "Remembering the group", "Opening a channel from elsewhere").

**Depends on:** PR #142, merged first. It provides `GameGroup.iconId` and `CommunityIcon`. Branch from main after it merges.

## Global Constraints

- **The base group:** the group whose channels are community-wide.
  - In live mode it is the pseudo-group with id `${communityId}#community`.
  - In mock mode it is the group with `game: null` that comes first.
  - In both, it is `groups[0]`.
  - The strip labels it **Server home**, as Guilded did.
- **Which group a channel belongs to:** `channel.groupId ?? \`${channel.communityId}#community\``. This is right in both modes, because mock channels carry their real group id and live community-wide channels carry `null`.
- **When the strip shows:** only when the community has at least 2 groups.
- **Breakpoint:** the existing `NARROW_QUERY` (`useNarrow`, max-width 719px). Narrow screens get the dropdown, wide screens the strip.
- **Strip width:** 56px; icons are 36px circles, using `CommunityIcon` (initials when there's no image).
- **Badges:**
  - A group with a mention in any visible, non-muted channel shows the accent "@" badge.
  - Otherwise, any unread shows a red dot.
  - The selected group is outlined.
- **Labels:** each strip button's accessible name and `title` are the group name. The add button is "New game group"; it shows for owners only (`canManageStructure`) and opens `NewGroupDialog`.
- **Filtering:**
  - The filter box still searches every group. While a query is typed, the list shows matches from all groups, each under its group heading.
  - Without a query, the list shows only the selected group: its settings row (for owners), then its categories.
- **Commits:** commits use `--no-gpg-sign` and end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Web checks: typecheck, vitest and build.

## Review Focus

1. **A remembered group that was deleted, or belongs to another community:** fall back to the base group. No empty list, no crash.
2. **Opening a channel in another community** records that community's group only.
3. **A persisted `lastGroup` with junk values** (not an object, or non-string values) is dropped on load, as `lastText` is.
4. **Muted channels:** they add no dot and no badge to their group.
5. **A community going from 1 to 2 groups** (the first group is created): the strip appears without a reload, because the groups query is invalidated by `NewGroupDialog`.

---

### Task 1: Remember the selected group; opening a channel selects its group

**Files:**
- Modify: `app/src/stores/shellStore.ts`: add `lastGroup: Record<Id, Id>` and `rememberGroup(communityId, groupId)`; persist and validate it like `lastText`.
- Modify: `app/src/features/workspaces/actions.ts` `openChannel`: for a community channel, call `rememberGroup(channel.communityId, groupOfChannel(channel))`.
- Create: `app/src/features/communities/groups.ts`, exporting:
  - `groupOfChannel(c: Channel): Id`;
  - `selectedGroup(groups: GameGroup[], remembered: Id | undefined): GameGroup | undefined`, which returns the remembered group if it is still in `groups`, else `groups[0]`.
- Test: `app/src/stores/shellStore.test.ts` (extend), `app/src/features/communities/groups.test.ts`.

- [ ] **Step 1: Write failing tests.**
  - `rememberGroup` keeps one group per community and persists. A stored `lastGroup` of `5`, or `{ k: 3 }`, loads as `{}`.
  - `groupOfChannel`: `{ groupId: 'a|g1' }` gives `'a|g1'`; `{ groupId: null, communityId: 'a|k1' }` gives `'a|k1#community'`.
  - `selectedGroup` returns the remembered group when present, falls back to the first when the remembered one is gone, and gives `undefined` for `[]`.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement,** including the `openChannel` call.
- [ ] **Step 4: Run.**
  - `npx vitest run src/stores src/features/communities/groups.test.ts`. Expected: PASS.
  - Then run the full suite. Expected: green.
- [ ] **Step 5: Commit** `feat(web): remember each community's game group`.

### Task 2: Group strip, narrow dropdown, filtered navigator

**Files:**
- Create: `app/src/features/communities/GroupStrip.tsx`, exporting:
  - `GroupStrip({ community, groups, channels, selectedId, onSelect, canAdd })`, a `nav aria-label="Game groups"`;
  - `GroupPicker({ groups, selectedId, onSelect })`, a `select aria-label="Game group"`;
  - `groupActivity(group, channels, muted): 'mention' | 'unread' | null`.
- Modify:
  - `app/src/features/communities/CommunityPanels.tsx` `NavigatorPanel`: lay out as a row, with the strip (wide, 2+ groups) beside the existing column; in the column, the picker (narrow, 2+ groups) above the filter; then the filtered list.
  - `app/src/styles/global.css`: `.mu-group-strip`, `.mu-group-item` (36px circle, `[aria-pressed=true]` outline), `.mu-group-dot`.
- Test: `app/src/features/communities/GroupStrip.test.tsx`, plus a navigator test in `app/src/features/communities/NavigatorPanel.test.tsx` (create it if it doesn't exist; mock services as `CommunityRail.test.tsx` does).

- [ ] **Step 1: Write failing tests.**
  - The strip lists "Server home", then the group names in order. The selected group has `aria-pressed=true`. Clicking a group calls `onSelect(id)`. "New game group" shows only when `canAdd`.
  - `groupActivity`:
    - a mention in a muted channel gives `null`;
    - a mention anywhere wins over unread;
    - unread only gives `'unread'`.
  - **Navigator, wide:**
    - with groups Community (general) and Star Citizen (sc-chat), only `general` is listed;
    - clicking "Star Citizen" lists `sc-chat` and not `general`;
    - with one group, there is no `nav[aria-label="Game groups"]`.
  - **Navigator, narrow** (stub `matchMedia`): a "Game group" select replaces the strip, and changing it switches the list.
  - **Filter:** typing `sc` shows `sc-chat` even while Server home is selected.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.**
  - The navigator reads `lastGroup[active]` through `selectedGroup` and selects with `rememberGroup`.
  - Mutes come from the same source `ChannelRow` uses.
- [ ] **Step 4: Run the full web checks,** then check in the browser in mock mode:
  - Vanguard Collective shows the strip with Server home, Star Citizen and Helldivers 2. Switching groups changes the list.
  - A narrow window shows the dropdown.
  - Opening `sc-chat` from search selects Star Citizen.
- [ ] **Step 5: Commit** `feat(web): game group strip in the navigator`.
