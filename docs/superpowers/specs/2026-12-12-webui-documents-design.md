# Web client PR 6: documents, blogs and channel pages

## Intent

The web client must let a member use the server's documents (API.md "Documents", "Blogs",
"Channel pages") the way they would for real, so the backend can be tested end to end. Today these
screens show mock data only: in live mode `documents` rejects `not_available`, and welcome and rules
pages read a mock document.

## Goals

- **Wiki (documents channel).**
  - **Tree:** the channel lists its documents as a tree. Readers see published pages only. Editors also see drafts, marked "Draft".
  - **Managing documents:** an editor creates a page at the top or under another page, renames it, moves it (to the top or under another page, never below itself), publishes it, makes it a draft again, and deletes it. Deleting asks first and says the pages below go too.
  - **Editing:** an editor works on the Markdown content (rich text, Markdown, or split) and saves it with an optional note. A save based on an older revision is refused by the server (`409 revision_conflict`). The existing conflict banner then shows, and the edit is kept as a draft: nothing is lost.
  - **Reading:** a reader sees the rendered page, with no editor.
- **Revisions.** The history is listed newest first, with author names, date and note. Any revision can be opened read-only. An editor restores one with confirmation; the server saves it as a new revision.
- **Comments.**
  - Anyone who may send messages comments on a document, optionally quoting the text it refers to; that quote is the anchor.
  - An author edits their own comment. The author or an editor deletes one.
  - The server's refusal reasons are shown, such as the limit of 20 comments a minute.
- **Blog channel.**
  - Published posts are listed newest first by publish date, and a post opens to read with its comments.
  - Editors also see drafts. They write a new post, then edit, publish or unpublish it, using the same editor as wiki pages.
- **Welcome and rules pages.**
  - The page is shown from the server. A page never written says so.
  - A member who may manage the channel edits it, with the same conflict refusal.
  - In a rules channel, a member accepts the current revision. After the rules change, they are asked again ("The rules changed since you accepted them").
  - Managers see who accepted which revision.
- **Who may do what.** Edit controls show only to members whose community permissions include
  `documents.edit` (pages: `channels.manage`), or who own the community. The server has the last
  word, and its refusal reason is shown.

## Non-goals

- **Real-time co-editing.** The server has none; the 60-second refresh plus the revision conflict covers it.
- **Document search across servers.** A workspace documents panel works inside one chosen documents channel.
- **The Outline and Related panels.** They keep working off the selected document's content as they do now.

## Anti-goals

- Never lose an unsaved edit: not on conflict, refusal, switching document, or reload. The persisted draft store stays the guard.
- Never show a draft to a reader, or an edit control that can only fail.

## Constraints

- **Ids.** Ids are server-tagged (`<origin>|<id>`). Every call goes to the id's server.
- **Lists.** Lists are per channel, so there is no fan-out.
- **Limits.**
  - Title: 1–120 characters on one line.
  - Markdown: at most 100 000 characters.
  - Note: at most 200 characters.
  - Comment body: 1–2000 characters; anchor at most 200.
  - The client checks these before sending, with the same wording as the server's limits.
- **Archived channels.** They refuse changes (`409`), and the reason is shown.
- **Desktop.** The desktop build keeps its existing behaviour: `not_available` where there is no binary transport, as before.
- **Dependencies.** None added.

## Approaches

1. **Wire the existing screens** (chosen). Keep `DocumentEditor`, the tree, and the draft store. Replace the mock-shaped `DocumentService` with the server's operations, and add `PagesService`. This keeps the conflict-safe draft logic that already exists and is tested.
2. Build a new reader/editor split from scratch. Rejected: it duplicates working editor code.
3. Treat welcome and rules pages as documents. Rejected: they are a different resource (`/channels/{id}/page`), with their own permission and acceptance.

## Decided

- **Permissions.** `CommunityService.getMyPermissions(communityId)` reads `GET /communities/{id}` and returns `permissions`. It returns every permission when `isOwner` is set. Channel overrides may differ from the community set; the server's refusal covers that.
- **Workspace documents panel.** It offers a picker of documents channels, like the Availability panel.

## Left to the builder

- Layout details, and the wording of empty states.
