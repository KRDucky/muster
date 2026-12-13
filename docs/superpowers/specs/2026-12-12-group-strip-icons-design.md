# Group strip and custom icons: design

Date: 2026-12-12. Status: approved by Ian in conversation. It follows the
starter-kinds work (`2026-12-12-starter-kinds-design.md`).

## Intent

Ian wants to avoid one massive channel list. A community's game groups each
hold their own channels. Today the navigator stacks every group in one
long, collapsible list. Guilded (the model for everything) showed a strip
of group icons inside the server's sidebar, with the base group labelled
"Server home". Picking a group showed only that group's channels.

## Decisions (Ian)

- **Mockup A, as Guilded did it:** a narrow strip of group icons sits
  between the server rail and the channel list. Server home is at the top,
  then the game groups in order, then `+` for people allowed to add
  groups. The channel list shows only the selected group's channels.
- **Narrow screens:** the strip folds into a dropdown at the top of the
  channel list (mockup B).
- **No game groups yet:** the strip is hidden until the community has its
  first game group.
- **Custom icons are a condition of the approval:** community owners and
  admins can set their own icon for each group and for the community. With
  one community per server, the community's icon is what the server rail
  shows.

## Server

- **Image storage:** communities and groups each gain an optional icon,
  stored the way emotes are. The server detects the image type from the
  bytes, refuses anything that isn't an image, applies a size cap, and
  counts the icon against the community's storage quota.
- **Routes:**
  - `PUT` / `DELETE /api/v1/communities/{id}/icon` needs `community.manage`.
  - `PUT` / `DELETE /api/v1/communities/{id}/groups/{group}/icon` needs
    `channels.manage`, the same permission that edits groups today.
  - A `GET` on each path serves the image to members.
- **Replies:** community and group responses gain `iconUrl` (null when no
  icon is set).
- **Records:** each change writes an audit entry, and `community.update` /
  group update events go out as they already do.

## Web client

- **Strip:** circular group icons, showing the custom image if set and
  otherwise the initials. Hovering shows the name. A red dot marks unread
  inside the group, and the mention badge wins over the dot. The selected
  group is outlined.
- **Remembering the group:** the selected group is kept per community, in
  the shell's state alongside `lastText`.
- **Opening a channel from elsewhere** (search, a link, a notification)
  selects that channel's group.
- **Server rail:** shows the community's icon when one is set.
- **Setting icons:** an "Icon" picker in group settings and community
  settings, with upload, preview and remove.
- **Mock mode:** mirrors all of this.

## Non-goals

- Restricting groups to roles; that's a later piece.
- Animated icons.
- An instance-level icon separate from the community's.

## Left to the builder

- The size cap: reuse the emote limit.
- The strip width, and the breakpoint for the dropdown, within the existing
  tokens.
- Whether icons are their own PR before the strip, or part of it.
