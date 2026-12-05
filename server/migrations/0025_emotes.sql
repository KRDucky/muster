-- Custom emotes (Backend 07): a community's small images, used as :name: in
-- messages. Bytes live in object storage under `objects/<id>`, like files,
-- and count against the community's storage quota.

CREATE TABLE emotes (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    name text NOT NULL CHECK (name ~ '^[A-Za-z0-9_]{2,32}$'),
    creator_id uuid REFERENCES users(id) ON DELETE SET NULL,
    size_bytes bigint NOT NULL CHECK (size_bytes > 0),
    sha256 bytea NOT NULL CHECK (length(sha256) = 32),
    -- Detected by the server from the bytes; always an image type.
    content_type text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
-- :Salute: and :salute: are the same emote.
CREATE UNIQUE INDEX emotes_name_idx ON emotes (community_id, lower(name));

CREATE TRIGGER muster_queue_emote_deletion AFTER DELETE ON emotes
    FOR EACH ROW EXECUTE FUNCTION muster_queue_file_deletion();
