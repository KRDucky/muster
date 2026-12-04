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

-- Unread counts without a read position start at the member's join time.
CREATE INDEX messages_channel_created_idx ON messages (channel_id, created_at);

-- Leaving a community forgets its read positions, so rejoining starts
-- counting at the new join (whichever way the membership ends).
CREATE FUNCTION muster_forget_reads() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM channel_reads r USING channels c
    WHERE r.user_id = OLD.user_id AND r.channel_id = c.id AND c.community_id = OLD.community_id;
    RETURN OLD;
END
$$;
CREATE TRIGGER muster_forget_reads AFTER DELETE ON community_members
    FOR EACH ROW EXECUTE FUNCTION muster_forget_reads();
