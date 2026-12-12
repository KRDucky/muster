# Documents, blogs and channel pages: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The web client's documents, blog, welcome and rules screens use the real server.

**Architecture:**
- A live `DocumentService` and a new `PagesService` live in `services/http/documents.ts`, wired through `createHttpServices`.
- The existing editor, tree and draft store are kept and fed the server's shapes.
- Edit controls are gated by the community's permissions (`CommunityService.getMyPermissions`).

**Tech Stack:** React 19, TanStack Query, Tiptap, vitest with Testing Library.

**Spec:** `docs/superpowers/specs/2026-12-12-webui-documents-design.md`

## Global Constraints

- **Ids:** server-tagged `<origin>|<id>`. Every call goes to the id's server; a foreign id is rejected `invalid_id` before any request is made.
- **Limits:**
  - Title: 1–120 characters, one line.
  - Markdown: at most 100 000 characters.
  - Save note: at most 200 characters.
  - Comment body: 1–2000 characters; anchor at most 200.
- **Refusals:** shown with `problemOf(e)`.
- **Mock mode:** keeps working.
- **Desktop:** when there is no binary transport, behaviour is unchanged.

## Review Focus

1. **A reader** sees no drafts and no edit controls. A published page whose parent they can't see (`parentId: null` from the server, or a parent missing from the list) shows at the top level.
2. **A save refused with `409 revision_conflict`** keeps the edit as a draft, and the conflict banner offers Keep my draft or Load latest.
3. **Move** offers only valid parents: never the page itself or anything below it.
4. **Rules** that changed after I accepted them ask me again. Accepting sends the revision I am reading.
5. **Drafts are keyed by the tagged document id,** so two servers' documents with the same raw id never share a draft.

## Interfaces (all tasks)

`types/models.ts`:
- `DocumentNode`: `{ id, spaceId, parentId, title, status, revision, updatedAt, publishedAt: IsoDateTime | null }`.
- `DocumentRevision`: `authorId: Id | null`.
- `DocumentRevisionContent = DocumentRevision & { markdown }`.
- `DocumentComment`: `authorId: Id | null`.
- `ChannelPage { channelId, markdown, revision, updatedAt: IsoDateTime | null, acceptedRevision?: number | null }`.
- `RulesAcceptance { userId, revision, acceptedAt }`.

`services/types.ts` `DocumentService`:
- **Reading:**
  - `listTree(channelId)`
  - `listPosts(channelId)` (published, newest first)
  - `getContent(id)`
- **Creating and changing:**
  - `createDocument(channelId, { title, parentId?, markdown? })`
  - `updateDocument(id, { title?, parentId?, status? })`
  - `publish(id)`
  - `deleteDocument(id)`
  - `save(id, markdown, baseRevision, note?)`
- **Revisions:**
  - `listRevisions(id)`
  - `getRevision(id, revision)`
  - `restoreRevision(id, revision)`
- **Comments:**
  - `listComments(id)`
  - `addComment(id, anchor, body)`
  - `editComment(commentId, body)`
  - `deleteComment(commentId)`

`PagesService`:
- `getPage(channelId)`
- `savePage(channelId, markdown, baseRevision)`
- `acceptRules(channelId, revision)`
- `listAcceptances(channelId)`

`CommunityService.getMyPermissions(communityId): Promise<string[]>`: the owner gets `['*']`.

`lib/permissions.ts`: `can(perms: string[] | undefined, name: string): boolean`.

`hooks/queries.ts`:
- `useMyPermissions(communityId)`
- `useDocTree(channelId)`
- `usePosts(channelId)`
- `useChannelPage(channelId)`
- `useRevision(id, revision)`

All of these refetch every 60 s. The tree, posts and page are the queries that change with other people's edits.

---

### Task 1: services

- [ ] Write the tests in `services/http/documents.test.ts` (`fakeApi`):
  - the tree is fetched from the channel's server, with tagged ids and `parentId`;
  - the content save sends `{ markdown, baseRevision, note }`;
  - a 409 save rejects with the `ApiError`;
  - revisions are paged with `readAllPages`, and authors are tagged or null;
  - restore, comment create, edit and delete use the right paths;
  - posts are paged;
  - pages: `GET` / `PUT /channels/{id}/page`, accept `{ revision }`, acceptances;
  - `getMyPermissions` returns `['*']` for the owner;
  - a foreign id is rejected `invalid_id`.
- [ ] Watch them fail.
- [ ] Implement `createDocuments(api)` and `createPages(api)`, plus `getMyPermissions` in `communities.ts`. Wire them in `createHttpServices`, and update the mocks and model types.
- [ ] Port the screens until typecheck is clean.
- [ ] Gate: `cd app && npm run -s typecheck && npx vitest run`.
- [ ] Commit: "feat(web): documents, blogs and channel pages from the server".

### Task 2: documents channel

- [ ] Write the tests in `features/documents/DocumentChannelView.test.tsx`:
  - **Reader:** sees the rendered page and the tree, with no "New page", Save, Publish, rename or move controls. Their tree has no drafts. A page whose parent is missing shows at the top.
  - **Editor:**
    - "New page" with "Title" and "Under" (top or a page) calls `createDocument` and selects the new page.
    - The page menu offers rename, move, publish/unpublish and delete:
      - **Move:** the "Move under" options exclude the page itself and its children.
      - **Unpublish:** calls `updateDocument(id, { status: 'draft' })`.
      - **Delete:** confirms "…and the pages below it", then calls `deleteDocument`.
    - A title of 121 characters is refused before it is sent.
- [ ] Watch them fail.
- [ ] Implement in `DocumentPanels.tsx`:
  - `DocumentChannelView({ channel })` uses `useMyPermissions(channel.communityId)` and `can(…, 'documents.edit')`;
  - a reader view (`Prose`);
  - a `DocumentActions` menu;
  - the workspace `DocumentTreePanel` with a "Documents channel" picker, using `useChannelsOfType('documents')`.
- [ ] Gate, then commit: "feat(web): wiki pages: create, move, publish and delete".

### Task 3: editor

- [ ] Write the tests in `DocumentEditor.test.tsx`:
  - Save sends the source and base revision, plus an optional note from "Note for this revision" (over 200 characters is refused before sending), then clears the draft.
  - A 409 save shows the conflict banner and keeps the draft.
  - Publish saves, then publishes.
  - More than 100 000 characters disables Save with "Too long: at most 100 000 characters".
  - The `doc:` link prompt no longer mentions mock ids.
- [ ] Watch them fail.
- [ ] Implement in `DocumentEditor`:
  - errors go through `problemOf`;
  - the mock toast text goes.
- [ ] Gate, then commit: "feat(web): save documents with notes and safe conflicts".

### Task 4: revisions and comments

- [ ] Write the tests:
  - **Revisions** show author names (`useUsers`), date and note. "View" opens the revision read-only. "Restore" (editors only) confirms, calls `restoreRevision`, and refreshes the content and revisions.
  - **Comments:**
    - Adding a comment with text selected in the reader view sends that quote as the anchor, cut to 200 characters. With no selection the anchor is empty.
    - My comment offers Edit and Delete; an editor sees Delete on others' comments.
    - A body of 2001 characters is refused before sending.
    - A refusal shows the server's reason.
- [ ] Watch them fail.
- [ ] Implement `DocumentRevisionsPanel` and `DocumentCommentsPanel` for the selected document. Show them in the channel view as tabs beside the page: Page / History / Comments.
- [ ] Gate, then commit: "feat(web): document history and comments".

### Task 5: blog

- [ ] Write the tests in `BlogView.test.tsx`:
  - **Readers** see published posts, newest first, with their publish date.
  - **Opening a post** shows it rendered with its comments.
  - **Editors** also see drafts, marked "Draft".
  - **"New post"** (title) calls `createDocument` and opens the post in the editor.
  - **Editing a post** has Publish and Unpublish.
- [ ] Watch them fail.
- [ ] Implement `BlogView({ channel })`. Wire it in `ChannelPanel` for `blog`.
- [ ] Gate, then commit: "feat(web): blog posts".

### Task 6: welcome and rules pages

- [ ] Write the tests in `PageView.test.tsx`:
  - **The page** shows the server's markdown. Revision 0 says "Nothing here yet".
  - **Managers** (`channels.manage`) get "Edit page", which saves with `baseRevision`. A 409 shows "Someone changed this page; your text is kept" and keeps the text.
  - **Accepting the rules:** "I have read and accept the rules" sends the shown revision and then shows "Accepted".
  - **Rules changed since:** when `acceptedRevision` is lower than `revision`, the page says "The rules changed since you accepted them" and offers accept again.
  - **Who accepted:** managers see a "Who accepted" list with names and revisions.
- [ ] Watch them fail.
- [ ] Implement `PageView` with `useChannelPage`. `OPENABLE` gains `welcome`, `rules`, `documents` and `blog`.
- [ ] Gate, then commit: "feat(web): welcome and rules pages".

### Task 7: live walkthrough

Run as alice in the browser, with bob via `bob.py`:
1. **Wiki:**
   - Create pages, nest them, publish one and keep one as a draft. Bob (a reader, via API) sees only the published one.
   - Concurrent edit: bob gets editor rights via a role, saves, and alice's stale save shows the conflict banner and keeps her draft.
   - Restore a revision.
   - Comment, with an anchor, from both alice and bob.
2. **Blog:** write and publish a post; bob lists it.
3. **Rules:** write them, bob accepts, alice changes them, and bob's `acceptedRevision` is now older.

Save the evidence to `/mnt/tank/claude-vms/artifacts/muster-webui-documents/`. Fix what is found test-first, then ledger it.
