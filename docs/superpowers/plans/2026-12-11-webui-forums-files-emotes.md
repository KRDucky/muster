# Web client: forums, files and emotes — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Forums, file attachments, media galleries and custom emotes work against the real server in the web client.

**Architecture:** Binary support in the HTTP client; a new `FilesService` (uploads, downloads, media, emotes, storage); forums as the live part of `CollaborationService`; UI in ChatView, ChannelViews and AdministrationPanel.

**Tech Stack:** React 19, TanStack Query, Radix, vitest + Testing Library.

**Spec:** `docs/superpowers/specs/2026-12-11-webui-forums-files-emotes-design.md`

## Global Constraints

- Ids are tagged `<origin>|<id>` (`tag`/`untag` in `services/http/scopedId.ts`); a call goes to the id's server only.
- At most 10 attachments per message; emote names 2–32 of `[A-Za-z0-9_]`; thread title 1–120 chars; at most 5 tags of 1–24 chars.
- Desktop (`createHttpServices` with `binary: false`): every `files` method rejects `ApiError('not_available', 'Files and emotes work in the web client for now; the desktop app gets them in a later update.')`.
- Commits `--no-gpg-sign`, ending `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Test command for every task: `cd app && npm run -s typecheck && npx vitest run`.

## Review Focus

1. An attachment from server B shown while signed in to A and B downloads from B (ids tagged per server).
2. A file over the limit or a full community shows the server's refusal and keeps the draft and other attachments.
3. Emote names with markup around them (`**:o7:**`, a link containing `:o7:`) never produce broken or unsafe HTML.
4. A forum `message.created` (with `threadId`) refreshes that thread and the thread list, not a chat channel's message list in a way that shows forum posts as chat.
5. Object URLs are revoked when an attachment unmounts (long sessions do not leak memory).

---

### Task 1: Binary HTTP and the files service

**Files:**
- Modify: `app/src/services/http/client.ts` (RequestOptions `raw?: Blob`, `as?: 'blob'`)
- Create: `app/src/services/http/files.ts`, `app/src/services/http/files.test.ts`
- Modify: `app/src/services/types.ts` (`FilesService`, `Services.files`, `MessagingService.send` opts `attachmentIds?: Id[]`), `app/src/types/models.ts` (`Emote`, `MediaItem`, `StorageUse`, `Message.threadId?: Id | null`)
- Modify: `app/src/services/http/messages.ts` (map `attachments`, `threadId`; send `attachmentIds`), `messages.test.ts`
- Modify: `app/src/services/http/createHttpServices.ts` (`binary?: boolean` option, `files`), `app/src/services/container.ts` (desktop passes `binary: false`)
- Modify: `app/src/mocks/mockServices.ts` (mock `files`)

**Interfaces — Produces:**
- `interface Emote { id: Id; communityId: Id; name: string; animated: boolean }`
- `interface MediaItem extends Attachment { messageId: Id; authorId: Id | null; createdAt: IsoDateTime }`
- `interface StorageUse { usedBytes: number; quotaBytes: number; maxUploadBytes: number }`
- `FilesService { upload(channelId, file: File): Promise<Attachment>; download(fileId): Promise<Blob>; storage(communityId): Promise<StorageUse>; listMedia(channelId, kind?: 'image'|'video'): Promise<MediaItem[]>; listEmotes(communityId): Promise<Emote[]>; emoteImage(emoteId): Promise<Blob>; addEmote(communityId, name, image: File): Promise<Emote>; renameEmote(emoteId, name): Promise<Emote>; deleteEmote(emoteId): Promise<void> }`
- `toAttachment(origin, wire): Attachment` (id tagged; `url` kept as the server path)

- [ ] Step 1: Tests (files.test.ts, messages.test.ts, client test): `upload` POSTs `/channels/{id}/files?name=` with `raw` = the file and returns a tagged attachment; `download` calls `/files/{id}` with `as: 'blob'` on the id's server; `listMedia` passes `kind` and reads all pages; emote routes (`GET /communities/{id}/emotes`, `POST …/emotes?name=` raw, `PATCH`/`DELETE /emotes/{id}`, image `/emotes/{id}` blob); `toMessage` maps attachments (tagged) and `threadId`; `send` sends `attachmentIds` untagged and rejects ids from another server with `invalid_id`; client sends a raw Blob with its type and returns a Blob for `as: 'blob'`; desktop (`binary: false`) rejects `not_available`.
- [ ] Step 2: Run, expect FAIL. Step 3: implement. Step 4: run, expect PASS.
- [ ] Step 5: Commit `feat(web): files and emotes from the server`.

### Task 2: Attachments in chat, DMs and media galleries

**Files:**
- Create: `app/src/features/messaging/Attachments.tsx` (+ test): `AttachmentList({ attachments })`, `useFileUrl(fileId)` (query `qk.file(id)` → Blob, object URL created in an effect and revoked on unmount)
- Modify: `app/src/features/messaging/ChatView.tsx`: Attach button (hidden input, multiple) uploads at once, chips with name and remove, Send allowed with files and an empty body, refusal shown in the server's words, chips cleared after send; hidden without the `files` feature (shown when the server lists no features, i.e. mocks)
- Modify: `app/src/features/channels/ChannelViews.tsx` `MediaView`: `useMedia(channelId, kind)` gallery tiles (image thumbnails, video tiles), Upload (images/videos only) → upload + `messaging.send(channel, '', { attachmentIds })`
- Modify: `app/src/hooks/queries.ts` (`qk.file`, `qk.media`, `useMedia`)

- [ ] Step 1: Tests: a message with an image attachment renders an `img` with the file's alt text from a downloaded blob; a file attachment renders a download button named "Download <name>"; attaching a file in the composer uploads it and Send posts `attachmentIds` with an empty body; a `413` upload shows the server message and keeps the draft; MediaView lists items and Upload posts a message with the uploaded ids; object URL revoked on unmount.
- [ ] Step 2–4: RED, implement, GREEN.
- [ ] Step 5: Commit `feat(web): attach files and browse media`.

### Task 3: Forums live

**Files:**
- Create: `app/src/services/http/forums.ts` (+ test): `createForums(api)`: `listThreads` (all pages), `getThread` (thread + all post pages, posts mapped from messages), `reply`, `createThread` (Idempotency-Key), `updateThread(threadId, patch: { title?; tags?; pinned?; locked? })`, `deleteThread`; `liveCollaboration(mock, live)`
- Modify: `app/src/services/types.ts` (`CollaborationService.updateThread`, `deleteThread`), `app/src/types/models.ts` (`ForumThread.authorId: Id | null`, `createdAt`; `ForumPost.authorId: Id | null`, `attachments`)
- Modify: `app/src/services/http/realtime.ts` + `app/src/app/realtime.ts`: `forum.thread.created|updated|deleted` (tagged) invalidate `qk.threads(channelId)` and `qk.thread(id)`; `message.created` with `threadId` invalidates `qk.thread(threadId)` and `qk.threads(channelId)`
- Modify: `ChannelViews.tsx` ForumView/ThreadView/NewThread: author names, thread actions (Edit title and tags, Delete with confirm — author or Owner; Pin/Unpin, Lock/Unlock — Owner), server refusals shown, deleted thread returns to the list
- Mocks: `updateThread`, `deleteThread`

- [ ] Step 1: Tests: list maps a thread with a null author; `getThread` merges post pages oldest first and tags `threadId`; `createThread` trims nothing client-side but sends tags as given and returns the tagged thread; `updateThread` PATCHes only given fields; realtime forum events tagged and invalidate the right keys; ThreadView shows Delete for the author, Pin/Lock only for an Owner.
- [ ] Step 2–4: RED, implement, GREEN.
- [ ] Step 5: Commit `feat(web): forums from the server`.

### Task 4: Emotes

**Files:**
- Create: `app/src/features/messaging/emotes.ts(x)`: `useEmoteImages(communityId): Map<string, string>` (name → data URL, from `listEmotes` + `emoteImage`), `EmotePicker({ communityId, onPick })`
- Modify: `markup.ts`: `renderMessage(..., { emotes: ReadonlyMap<string, string> })` renders `<img class="mu-emote" alt=":name:" title=":name:" src="data:…">` for known names (only in text, never inside attributes); `ChatView`, `ThreadView` pass the channel community's emotes; picker button "Insert emote" in the chat composer
- Create: `app/src/features/administration/EmotesTab.tsx` (+ test): list (image, name), Add (name + image file), Rename, Delete (confirm), storage use line; tab "Emotes" in AdministrationPanel when `emotes` is available

- [ ] Step 1: Tests: `:o7:` renders an img with the data URL; unknown names stay text; `[a](http://x/:o7:)` keeps its href intact; picker inserts `:name:` into the draft; EmotesTab adds (calls `addEmote` with the name and file), renames, deletes and shows server refusals.
- [ ] Step 2–4: RED, implement, GREEN.
- [ ] Step 5: Commit `feat(web): community emotes`.

### Task 5: Walkthrough

- [ ] Live (alice in the browser, bob via API): forum channel → new thread with tags → bob replies (appears live) → pin, lock (reply box closes) → edit, delete; chat: attach an image and a PDF → bob sees them; a file over the limit shows the refusal; media channel upload → gallery; Administration → Emotes add `o7` → `:o7:` renders in chat. Screenshots to `/mnt/tank/claude-vms/artifacts/muster-webui-forums/`.
