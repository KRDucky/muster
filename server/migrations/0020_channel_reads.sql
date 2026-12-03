-- Read positions for unread counts (Backend 06).

CREATE TABLE channel_reads (
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    channel_id uuid NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    -- The newest message read. Not a foreign key: the position stays when
    -- that message is deleted. Message ids are UUIDv7, ordered by time.
    last_read_id uuid NOT NULL,
    PRIMARY KEY (user_id, channel_id)
);
CREATE INDEX channel_reads_channel_idx ON channel_reads (channel_id);
