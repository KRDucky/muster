-- OBS ingest over WHIP (Backend 13, docs/backend/MEDIA.md §12): a member's
-- stream key for one community. OBS sends it as the WHIP bearer token; the
-- stream becomes the member's screen share in their voice channel. Only the
-- key's SHA-256 is kept; a new key replaces the old one.
CREATE TABLE media_ingest_keys (
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    key_hash bytea NOT NULL UNIQUE CHECK (octet_length(key_hash) = 32),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, community_id)
);
