# Doc tree order: design (short)

Approved by Ian on 2026-12-15 ("sounds fine"). Roadmap item 3.

## Why

A documents channel reads like a guide (Getting started, then Rules, then the FAQ), not A to Z. Editors need to set the order of pages at every level of the tree, and everyone should see that order, as in Guilded's docs.

## Today

- The server keeps no order. `GET /channels/{id}/documents` sorts by `lower(title), id` (`server/src/documents.rs` `list`).
- Pages already nest (`parent_id`). Editors move a page under another, or to the top level, with `PATCH /documents/{id} { parentId }` from the "Move under" select in `PageActions` (`app/src/features/documents/DocumentTree.tsx`).
- The tree renders pages in the order the server sends them.
- The forum board already reorders with ↑/↓ buttons and per-item positions (`app/src/lib/reorder.ts` `reorderPositions`; `ForumBoard.tsx`).

## Goals

- Each page has a position among its siblings (same channel, same parent). The list is ordered by it.
- Editors reorder with "Move up" and "Move down" buttons in each page's actions, within its level.
- New pages go to the bottom of their level. A page moved under another parent (or to the top level) goes to the bottom of that level.
- On upgrade, existing pages keep their current alphabetical order as their starting positions, so nothing jumps.

## Non-goals and anti-goals

- No drag and drop yet; it could later be a second way to make the same moves.
- No change to who may edit: the same editors who may rename and move.
- Readers must never learn about drafts from the order. A gap left by a hidden draft is invisible, because readers only see the order, not the numbers.

## Approaches

1. **↑/↓ buttons, with the client renumbering every sibling (chosen).** Same pattern as the forum board. Keyboard and screen-reader friendly. The client sends `PATCH { position }` for each sibling whose index changed. Clunky for long moves.
2. **Drag and drop in the tree.** Closer to Guilded, and one gesture can reorder and re-nest. More work, and it still needs a keyboard fallback. Deferred.
3. **A server "move before X" call.** One request per move, and the server renumbers. Unlike the forum board, but atomic. Not chosen, to stay consistent; the forum pattern is proven.

## Design

- Migration: `documents.position integer NOT NULL DEFAULT 0 CHECK (position >= 0)`, backfilled per (channel, parent) with `row_number() - 1` over `lower(title), id`. Add an index on `(channel_id, parent_id, position)` if EXPLAIN shows it helps.
- API:
  - `Node` gains `position`.
  - `list` orders by `position, lower(title), id`.
  - `create` sets position to the bottom of its level (`max + 1`), under the existing tree lock.
  - `PATCH` accepts `position` (editors, the same range check as channel positions). A parent change without a position puts the page at the bottom of its new level.
- Client:
  - `DocumentNode.position`.
  - `updateDocument` patch accepts `position`.
  - `PageActions` gets Move up and Move down (as the forum board does) among its siblings in tree order, using `reorderPositions`.
  - Buttons are disabled while a move is in flight, and the tree refreshes after.
  - The mock services do the same.

## Left to the builder

Exact button placement within `PageActions`, the test names, and whether the index is needed.
