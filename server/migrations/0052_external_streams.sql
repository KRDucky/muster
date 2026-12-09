-- External streams (Backend 13, docs/backend/MEDIA.md §15): a member live on
-- another platform, shown in a stream channel through its player. One per
-- member per channel; gone with the channel or the membership.
CREATE TABLE external_streams (
    id uuid PRIMARY KEY,
    channel_id uuid NOT NULL REFERENCES channels (id) ON DELETE CASCADE,
    community_id uuid NOT NULL,
    user_id uuid NOT NULL,
    embed_url text NOT NULL CHECK (octet_length(embed_url) <= 2048),
    title text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 100),
    started_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (channel_id, user_id),
    FOREIGN KEY (community_id, user_id) REFERENCES community_members (community_id, user_id)
        ON DELETE CASCADE
);
