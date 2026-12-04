-- Uploaded files (Backend 07). Bytes live in object storage under
-- `objects/<id>`; this table holds what the server knows about them.

-- Limits are the server owner's choice; these are only starting values.
ALTER TABLE instance_settings
    ADD COLUMN max_upload_bytes bigint NOT NULL DEFAULT 26214400
        CHECK (max_upload_bytes > 0),
    ADD COLUMN max_direct_upload_bytes bigint NOT NULL DEFAULT 26214400
        CHECK (max_direct_upload_bytes > 0),
    -- What each community's uploads may use together.
    ADD COLUMN community_storage_bytes bigint NOT NULL DEFAULT 5368709120
        CHECK (community_storage_bytes >= 0);

CREATE TABLE files (
    id uuid PRIMARY KEY,
    channel_id uuid NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    -- The channel's community, whose quota the file counts against; NULL in
    -- direct channels.
    community_id uuid REFERENCES communities(id) ON DELETE CASCADE,
    uploader_id uuid REFERENCES users(id) ON DELETE SET NULL,
    -- NULL until a message is sent with it; unattached files expire.
    message_id uuid REFERENCES messages(id) ON DELETE CASCADE,
    -- Its place among the message's attachments, as the sender listed them.
    position smallint,
    -- Display only: never part of a storage path.
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 255),
    size_bytes bigint NOT NULL CHECK (size_bytes > 0),
    sha256 bytea NOT NULL CHECK (length(sha256) = 32),
    -- Detected by the server from the bytes.
    content_type text NOT NULL,
    -- What the uploader's client said; kept, never trusted.
    claimed_type text,
    kind text NOT NULL CHECK (kind IN ('image', 'video', 'file')),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX files_message_idx ON files (message_id) WHERE message_id IS NOT NULL;
CREATE INDEX files_community_idx ON files (community_id) WHERE community_id IS NOT NULL;
CREATE INDEX files_unattached_idx ON files (created_at) WHERE message_id IS NULL;

-- Objects whose row is gone (however it went: a deleted message, channel,
-- community or account), for the cleanup task to remove from storage.
CREATE TABLE file_deletions (
    id uuid PRIMARY KEY,
    queued_at timestamptz NOT NULL DEFAULT now()
);

CREATE FUNCTION muster_queue_file_deletion() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO file_deletions (id) VALUES (OLD.id) ON CONFLICT DO NOTHING;
    RETURN OLD;
END;
$$;

CREATE TRIGGER muster_queue_file_deletion AFTER DELETE ON files
    FOR EACH ROW EXECUTE FUNCTION muster_queue_file_deletion();

-- A message may be only attachments: its body may then be empty.
ALTER TABLE messages DROP CONSTRAINT messages_body_check;
ALTER TABLE messages ADD CONSTRAINT messages_body_check CHECK (char_length(body) <= 4000);
