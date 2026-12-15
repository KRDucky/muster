# Doc tree order Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Editors set the order of pages at every level of a documents channel with Move up and Move down, and everyone sees that order.

**Architecture:** `documents` gets a `position` among siblings (same channel, same parent), backfilled from today's alphabetical order. The list endpoint orders by it. `create`, and a parent change, put a page at the bottom of its level. `PATCH` accepts `position`. The web client renumbers siblings with `reorderPositions`, as the forum board does.

**Tech Stack:** Rust/axum/sqlx/Postgres (server); React + TanStack Query + Vitest (app).

**Spec:** docs/superpowers/specs/2026-12-15-doc-tree-order-design.md

## Global Constraints

- Positions are `0..=MAX_POSITION` (`communities::groups::MAX_POSITION`, the same range as channel positions); out of range → validation error on `position`.
- Only editors may reorder (the same check as rename/move: `space.ensure_editor()`, `ensure_open`).
- Readers never see drafts. The order is applied with the drafts present, and readers just don't receive them.
- No drag and drop. No change to who may edit.
- Server DB tests run only against muster_voice_test via testdb.sh. Commits `--no-gpg-sign` with the Co-Authored-By line. App CI gates: typecheck, vitest, build.

## Review Focus

1. Two editors reorder at once: each request is a set of independent `PATCH`es, so the final order may interleave. Positions must stay valid (no error), and the list must still be deterministic (ties broken by title, id).
2. A page moved to a new parent without a position lands at the bottom of that level, not at its old index.
3. The upgrade backfill keeps today's visible order per (channel, parent), including the top level (`parent_id IS NULL`).
4. A reader whose page's parent is a hidden draft sees it at the top level. Its order there falls back to position, then title, and nothing errors.
5. The buttons are disabled while a move is in flight, so a second click can't compute from a stale order.

---

### Task 1: Server position (migration, list order, create, PATCH)

**Files:**
- Create: `server/migrations/0062_document_positions.sql`
- Modify: `server/src/documents.rs` (`Node`, `node_columns!`, `list`, `create`, `DocumentChange`, `update`)
- Test: `server/tests/http.rs` (new `document_order` test beside `channel_documents`)

**Interfaces — Produces:** `Node.position: i32` (JSON `position`). `PATCH /api/v1/documents/{id}` accepts `position?: number`. The list is ordered by `position, lower(title), id`.

- [ ] Write `document_order` (http test, DB). In one documents channel, as an editor:
  - Create "Zeta", "Alpha" and "Mid" at the top level. The list order is Zeta, Alpha, Mid (creation order, positions 0, 1, 2).
  - Create "Child" under Alpha; its position is 0.
  - PATCH Mid `{position: 0}`, Zeta `{position: 1}`, Alpha `{position: 2}`. The list order is Mid, Zeta, Alpha.
  - PATCH Child `{parentId: null}`. It lands at position 3, last at the top level.
  - PATCH `{position: -1}` → 422 with a `position` field problem.
  - A non-editor member's PATCH `{position: 0}` → 403.
  - A reader sees only published pages, in the same relative order.
- [ ] Run: `testdb.sh cargo test --test http document_order -- --ignored`. Expected: FAIL (no `position` in the JSON).
- [ ] Migration `0062_document_positions.sql`:
  - Add `position integer NOT NULL DEFAULT 0 CHECK (position >= 0)`.
  - Backfill with `row_number() OVER (PARTITION BY channel_id, parent_id ORDER BY lower(title), id) - 1`.
  - Add the index `documents_siblings_idx ON documents (channel_id, parent_id, position)`.
- [ ] Code changes in `documents.rs`:
  - `position` in `Node` and `node_columns!`.
  - `list` orders by `d.position, lower(d.title), d.id`.
  - `create` inserts `coalesce(max(position)+1, 0)` over siblings (`parent_id IS NOT DISTINCT FROM $parent`), after `lock_tree`.
  - `DocumentChange.position: Option<i32>`, validated with the `0..=MAX_POSITION` check.
  - `update` takes `lock_tree` when parent or position changes. A parent change without a position sets the new level's `max+1`. A position sets it.
- [ ] Run the test: PASS. Also run `channel_documents` and the other document http tests: PASS.
- [ ] Commit.

### Task 2: Client model, service, mocks

**Files:** `app/src/types/models.ts` (`DocumentNode.position: number`), `app/src/services/types.ts` (`updateDocument` patch gains `position?: number`), `app/src/services/http/documents.ts` (`toNode` passes `position`), `app/src/mocks/mockServices.ts` + `app/src/mocks/data.ts` (positions on fixtures; `createDocument` puts the page at the bottom of its level; `listTree` sorts by position then title; `updateDocument` with a new parent and no position puts it at the bottom), `app/src/services/http/documents.test.ts`, `app/src/mocks/mockDocuments.test.ts`.

- [ ] Tests:
  - The http test: `toNode` keeps `position`, and `updateDocument(id, {position: 2})` sends `{position: 2}`.
  - The mock test: create A, B and C, then update C `{position: 0}` and A `{position: 1}`, B `{position: 2}`. `listTree` order is C, A, B.
  - Run `npm test -- documents` in app/: FAIL.
- [ ] Implement, then run typecheck (`npm run typecheck`) and the tests: PASS. Fix every test fixture that builds a `DocumentNode` (add `position`).
- [ ] Commit.

### Task 3: Move up / Move down in the tree

**Files:** `app/src/features/documents/DocumentTree.tsx` (`PageActions`), `app/src/features/documents/DocumentChannelView.test.tsx`.

**Interfaces — Consumes:** `reorderPositions(ids, from, to)` from `app/src/lib/reorder.ts`, and `updateDocument(id, { position })`.

- [ ] Test `it('moves a page up and down among its siblings')`, using the existing tree fixture plus a second top-level page "Zeta" after "Handbook":
  - An editor selects Zeta, then clicks "Move up". `updateDocument` is called with `{ position: 0 }` for Zeta and `{ position: 1 }` for Handbook.
  - Handbook (first) shows no "Move up". Zeta (last) shows no "Move down".
  - A reader sees neither button.
  - Run: FAIL.
- [ ] Implement in `PageActions`:
  - Siblings are `nodes` with the same `parentId` (null for top level), in list order.
  - "Move up" and "Move down" are `Button variant="ghost"` beside Move, shown when there is a previous or next sibling.
  - On click, `reorderPositions(siblingIds, i, i∓1)`. Send a PATCH only for each sibling whose position changed, sequentially, through `run` (which refreshes the tree).
  - A `busy` state disables both buttons until the refresh is done.
- [ ] Run the app tests, typecheck and build: PASS.
- [ ] Commit.

### Task 4: Final checks

- [ ] Server: `testdb.sh cargo test -- --include-ignored --test-threads=1` (full), clippy `-D warnings`.
- [ ] App: `npm run typecheck && npm test && npm run build`.
- [ ] Postgres review: EXPLAIN the list query and the sibling `max(position)` query on the dev DB. Confirm `documents_siblings_idx` is used (or drop it if not).
- [ ] Fresh Opus review of the branch. One fix pass. PR. Merge when Graphify leaves only minor quibbles.
