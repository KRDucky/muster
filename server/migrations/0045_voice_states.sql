-- Voice channels (Backend 12, docs/backend/MEDIA.md): which voice channel
-- each account is in. One at a time: joining another channel moves you.
-- The voice server's own participant list is checked against this table,
-- so a row outlives a dropped connection by seconds at most.
CREATE TABLE voice_states (
    user_id uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    community_id uuid NOT NULL,
    channel_id uuid NOT NULL,
    joined_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (community_id, channel_id) REFERENCES channels (community_id, id)
        ON DELETE CASCADE
);
CREATE INDEX voice_states_channel_idx ON voice_states (channel_id);
CREATE INDEX voice_states_community_idx ON voice_states (community_id);
