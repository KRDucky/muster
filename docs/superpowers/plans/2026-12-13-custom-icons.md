# Custom Icons Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Community owners and admins can upload a custom icon for the community and for each game group. The server rail shows the community's icon, and the group strip (next PR) will show group icons.

**Architecture:** One `icons` table stores the image metadata. Its bytes live in object storage the way emotes do, counted against the community's storage quota, and deleting a row queues its object for cleanup by the existing trigger. Communities and groups expose `iconId`. Images are served by id to members, and the client fetches them with the session and shows them from a blob URL, exactly like emotes.

**Tech Stack:** Rust (axum, sqlx, PostgreSQL 19, opendal storage via `files::store`); React 19, TanStack Query, vitest.

**Spec:** `docs/superpowers/specs/2026-12-12-group-strip-icons-design.md` (the "Server" section, and the "Setting icons" and "Server rail" parts of "Web client"). The strip itself is the next plan.

## Global Constraints

- **Who may change icons:** the community icon needs `community.manage`; a group icon needs `channels.manage`, the permission that edits groups today. Any member who can view the community may fetch an icon.
- **What counts as an image:** the server detects the type from the bytes, using `files::store` with `stored.kind == "image"`; anything else is a 400 keyed `body`. The size cap is the emote cap, `MAX_EMOTE_BYTES` (256 KiB), capped further by the server's `max_upload_bytes`.
- **Storage:** icons count in `files::used`, against the community's storage quota.
- **Replacing:** setting a new icon replaces the old one; the old row is deleted, and its object is queued for deletion by the trigger.
- **Audit entries:** `community.icon.update` and `community.icon.remove`; `group.icon.update` and `group.icon.remove`, each with the group as the target.
- **Commits and checks:**
  - Commits use `--no-gpg-sign` and end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
  - Server tests run only against `muster_test`, and every test calls `h.cleanup().await`.
  - Web checks: typecheck, vitest and build. Server checks: clippy on all targets.

## Review Focus

1. **Replacing an icon twice quickly:** only one icon row per community or group may survive. A unique index with NULLS NOT DISTINCT enforces this; a lost race is a 409, not a 500.
2. **A deleted group:** its icon row cascades away, and its object is queued for deletion.
3. **A non-image upload** (a text file renamed `.png`): a 400 keyed `body`, and the stored object is abandoned, not leaked.
4. **A member without the permission:** gets 403 before any bytes are stored. The permission is checked first, as `emotes::admit` does.
5. **The client after the icon is removed:** the rail falls back to initials with no broken image. If the image fetch fails, the client shows initials too.

---

### Task 1: Server — `icons` table, set, remove, serve; `iconId` on community and group

**Files:**
- Create:
  - `server/migrations/0058_icons.sql`
  - `server/src/communities/icons.rs`
- Modify:
  - `server/src/communities/mod.rs`: `mod icons;`, the routes, and `icon_id` in `community_columns!` and `Community`.
  - `server/src/communities/groups.rs`: `icon_id` on `Group` and in its SELECTs.
  - `server/src/files.rs`: `used()` adds `icons`.
  - `docs/backend/API.md`
- Test: `server/tests/http.rs` (append `community_and_group_icons`)

**Interfaces:**
- **Migration:** `icons (id uuid PK, community_id uuid NOT NULL REFERENCES communities ON DELETE CASCADE, group_id uuid NULL, size_bytes bigint NOT NULL CHECK > 0, sha256 bytea NOT NULL CHECK length 32, content_type text NOT NULL, created_at timestamptz NOT NULL DEFAULT now(), FOREIGN KEY (community_id, group_id) REFERENCES community_groups (community_id, id) ON DELETE CASCADE)`.
  - `CREATE UNIQUE INDEX icons_owner_idx ON icons (community_id, group_id) NULLS NOT DISTINCT`.
  - Trigger `muster_queue_icon_deletion AFTER DELETE ... EXECUTE FUNCTION muster_queue_file_deletion()`.
- **Routes:**
  - `PUT` / `DELETE /api/v1/communities/{id}/icon`: the body is the image. `PUT` answers `200 { iconId }`; `DELETE` answers `204`, and `404` when there is no icon.
  - `PUT` / `DELETE /api/v1/communities/{id}/groups/{group_id}/icon`: the same.
  - `GET /api/v1/icons/{id}`: the image, for anyone who can view its community, served with `files::serve`.
- **JSON:** communities (list, detail, discover is not needed) and groups gain `iconId: uuid | null`.

- [ ] **Step 1: Write the failing test** `community_and_group_icons`, with `Harness::new([127, 0, 9, 82])`, an owner, a member, and a community with one group created through the API.
  - A PNG body: use the smallest valid PNG bytes. The emote tests already have a PNG fixture; reuse it.
  - The member `PUT`s the community icon and gets 403.
  - The owner `PUT`s the community icon and gets 200. `GET /api/v1/communities/{id}` then has `iconId` equal to the reply's id, and `GET /api/v1/icons/{iconId}` as the member returns 200 with `content-type` `image/png`.
  - `PUT` again returns a new iconId; the `icons` table holds 1 row for the community, and `file_deletions` contains the old id.
  - Text bytes give 400 `validation_failed` keyed `body`.
  - The owner `PUT`s the group icon and gets 200, and `GET {base}/groups` shows that group's `iconId`.
  - `DELETE` the group returns 204, and the `icons` row for the group is gone.
  - `DELETE` the community icon returns 204, after which `iconId` is null. A second `DELETE` returns 404.
  - Audit actions include `community.icon.update`, `community.icon.remove` and `group.icon.update`.
- [ ] **Step 2: Run it.**
  - `cargo test -q --test http community_and_group_icons -- --ignored` on `muster_test`.
  - Expected: FAIL (404 on the route).
- [ ] **Step 3: Implement** `icons.rs`, modelled on `emotes::create` / `record` / `image`:
  - Check the permission and quota before storing, using the declared length.
  - Store the bytes; anything that isn't an image is abandoned and refused.
  - Then, in one transaction: lock the quota, re-check the permission and quota, delete the old row for the same owner, insert the new row, write the audit entry, and commit.
  - On a unique violation, abandon the upload and return a 409.
- [ ] **Step 4: Update API.md,** in the community section and the route table.
- [ ] **Step 5: Run the test, then the full suite.**
  - Expected: PASS. `cargo clippy --all-targets -q` is clean, and `cargo test -q -- --include-ignored` passes everything.
- [ ] **Step 6: Commit** `feat(server): custom icons for communities and groups`.

### Task 2: Web — icon services, `CommunityIcon`, icon pickers

**Files:**
- Modify:
  - `app/src/types/models.ts`: `Community.iconId: Id | null`, `GameGroup.iconId: Id | null`.
  - `app/src/services/types.ts` (`FilesService`): `iconImage(iconId: Id): Promise<Blob>`, `setIcon(target: { communityId: Id; groupId?: Id }, image: File): Promise<Id>`, `removeIcon(target: { communityId: Id; groupId?: Id }): Promise<void>`.
  - `app/src/services/http/files.ts` and `communities.ts`: map `iconId` with `tagOrNull`.
  - `app/src/mocks/mockServices.ts`
- Create:
  - `app/src/components/ui/CommunityIcon.tsx`: `<CommunityIcon name iconId size />`. It loads the blob through `useQuery(['icon', iconId])` plus `useObjectUrl`, falls back to `<Avatar name>`, and treats an `img` `onError` as the fallback too.
  - `app/src/features/communities/IconPicker.tsx`: `<IconPicker target label iconId name onChanged />`. It has a preview, **Upload icon** (a file input accepting `image/png,image/jpeg,image/gif,image/webp`), and **Remove icon**. Errors show as `Problem`.
- Modify:
  - `CommunityRail.tsx`: use `CommunityIcon` in place of `Avatar` (both places).
  - `StructureDialogs.tsx` `GroupSettingsDialog`: add an `IconPicker` for the group, except for the community-wide pseudo-group.
  - `AdministrationPanel.tsx`: a first tab, "Community", with an `IconPicker` for the community, shown when the caller has `community.manage`.
- Test: `app/src/components/ui/CommunityIcon.test.tsx`, `app/src/features/communities/IconPicker.test.tsx`, plus additions to `services/http/files.test.ts` and `communities.test.ts`.

**Interfaces:**
- Consumes: the Task 1 routes, `iconId`, and `GET /icons/{id}`.

- [ ] **Step 1: Write failing tests.**
  - **Mapping:** `iconId` maps to a tagged id, or null.
  - **`setIcon`:** `PUT`s to `/communities/k1/icon` (or `/groups/g1/icon`) with the file as the body, and returns the tagged id.
  - **`CommunityIcon`:** shows initials when `iconId` is null; shows an `img` with alt `""` and the community name as `aria-label` once the blob loads; and falls back to initials when `iconImage` rejects.
  - **`IconPicker`:** uploading calls `setIcon` and then `onChanged`; **Remove icon** calls `removeIcon`; a server 400 shows its message.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.** After a set or remove, invalidate `qk.communities` and the groups query.
- [ ] **Step 4: Run the full web checks,** then check in the browser in mock mode: upload an icon in Administration › Community, and see it in the rail.
- [ ] **Step 5: Commit** `feat(web): custom icons for communities and groups`.
