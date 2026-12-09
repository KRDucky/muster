-- HLS broadcast (Backend 13, docs/backend/MEDIA.md §17): stream channels
-- whose live members are handed to MediaMTX for HLS.
CREATE TABLE channel_broadcasts (
    channel_id uuid PRIMARY KEY REFERENCES channels (id) ON DELETE CASCADE,
    community_id uuid NOT NULL REFERENCES communities (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX channel_broadcasts_community_idx ON channel_broadcasts (community_id);
