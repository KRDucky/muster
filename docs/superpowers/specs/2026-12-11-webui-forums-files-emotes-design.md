# Web client: forums, files and emotes (PR 4) — design

Part of the live-wiring series (`2026-12-11-webui-live-wiring-design.md`): server-tagged ids
`<origin>|<id>`, unwired services reject `not_available`, every id routes to its server.

## Why

Testers on the alpha server need the community basics beyond chat: forum threads for long-form
posts, sharing screenshots and files in chat, DMs and media galleries, and the community's own
emotes. The forum screens and the media gallery exist on mock data; files and emotes have no
client code at all.

## Goals

- **Forums** (API.md "Forums"): list threads (pinned first, then most recently active), open a
  thread with its posts (opening post first), start threads with tags, reply (optionally to a
  post). The thread's author or the community owner can edit the title and tags and delete it;
  the owner can pin and lock. Thread list and open threads update live
  (`forum.thread.created/updated/deleted`, `message.created` with `threadId`). Authors show by name.
- **Files** (API.md "Files and attachments"): attach up to 10 files to a chat or DM message
  (upload first, then send with `attachmentIds`); a message with files may have an empty body.
  Messages show images inline, videos with a player, other files as a download. Media channels
  show the gallery from `GET /channels/{id}/media` with an Images/Videos filter, and Upload posts
  a message with the files (images and videos only).
- **Emotes** (API.md "Emotes"): `:name:` renders the community's real emote images in chat and
  forum posts; a composer picker inserts `:name:`; Administration gets an Emotes tab to add
  (name + image), rename and delete, with the community's storage use.

## Non-goals

- Attachments on forum posts, drag-and-drop and paste upload, upload progress bars.
- Emotes as reactions; emotes in DMs (they belong to a community).
- Streaming video with `Range`: a video is fetched whole (limits are 25 MiB by default).
- The desktop app: its Rust HTTP bridge carries text only, so binary uploads and downloads
  would be corrupted. On the desktop, files and emotes reject with a plain `not_available`
  message ("…in the web client for now").

## How

- **Binary over the HTTP client.** `RequestOptions` gains `raw?: Blob` (sent as the body with its
  own `Content-Type`) and `as?: 'blob'` (the response is returned as a `Blob`). Files are fetched
  with the session (`Authorization`), so they cannot be plain `<img src>` links: the client
  downloads them and shows object URLs (images, videos, downloads) or data URLs (emotes, which go
  through the message sanitiser and its URI rules).
- **`FilesService`** (new, `services().files`): `upload(channelId, file)`, `download(fileId)`,
  `storage(communityId)`, `listMedia(channelId, kind?)`, `listEmotes(communityId)`,
  `emoteImage(emoteId)`, `addEmote`, `renameEmote`, `deleteEmote`. Ids tagged like everything else.
- **Messages** map `attachments` and `threadId`; `send` takes `attachmentIds`.
- **Forums** become the live part of `CollaborationService` (`listThreads`, `getThread`, `reply`,
  `createThread`, plus `updateThread`, `deleteThread`); its polls, tasks and forms stay
  `not_available` until PR 5.
- Features gate UI: no Attach button without `files`, no picker or Emotes tab without `emotes`
  (mock mode, which has no feature list, shows everything).
- Refusals are shown in the server's words (`file_too_large`, `storage_full`, 429, locked
  thread `409`).

## Left to the builder

Layout of attachment chips and gallery tiles, picker shape, exact copy beyond the above.
