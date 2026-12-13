-- Custom icons (design 2026-12-12 "Group strip and custom icons"): one image
-- for a community (group_id NULL) and one for each of its groups. The bytes
-- are stored like files and count against the community's storage.
CREATE TABLE icons (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    group_id uuid,
    size_bytes bigint NOT NULL CHECK (size_bytes > 0),
    sha256 bytea NOT NULL CHECK (length(sha256) = 32),
    -- Detected by the server from the bytes; always an image type.
    content_type text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (community_id, group_id) REFERENCES community_groups (community_id, id)
        ON DELETE CASCADE
);
-- One icon per community and per group.
CREATE UNIQUE INDEX icons_owner_idx ON icons (community_id, group_id) NULLS NOT DISTINCT;

CREATE TRIGGER muster_queue_icon_deletion AFTER DELETE ON icons
    FOR EACH ROW EXECUTE FUNCTION muster_queue_file_deletion();
