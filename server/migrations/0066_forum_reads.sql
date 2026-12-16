-- Read markers per member and forum topic: the highest post number read.
-- Topics with later posts by others (sent since the member joined) are
-- unread. Forum channels no longer count toward the chat unread badges;
-- these markers replace them.
CREATE TABLE forum_thread_reads (
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    thread_id uuid NOT NULL REFERENCES forum_threads(id) ON DELETE CASCADE,
    last_read_number integer NOT NULL CHECK (last_read_number > 0),
    PRIMARY KEY (user_id, thread_id)
);
-- Deleting a topic cascades by thread.
CREATE INDEX forum_thread_reads_thread_idx ON forum_thread_reads (thread_id);

-- Leaving a community forgets its topic markers, as it forgets channel
-- read positions (migration 0020).
CREATE FUNCTION muster_forget_forum_reads() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM forum_thread_reads r USING forum_threads t, channels c
    WHERE r.user_id = OLD.user_id AND r.thread_id = t.id AND t.channel_id = c.id
      AND c.community_id = OLD.community_id;
    RETURN OLD;
END
$$;
CREATE TRIGGER muster_forget_forum_reads AFTER DELETE ON community_members
    FOR EACH ROW EXECUTE FUNCTION muster_forget_forum_reads();

-- Markers start where members had read each forum channel, so long-time
-- members don't see every old topic as new. Message ids are UUIDv7, so a
-- topic's posts up to the channel position are the ones read.
CREATE FUNCTION muster_seed_forum_reads() RETURNS void LANGUAGE sql AS $$
    INSERT INTO forum_thread_reads (user_id, thread_id, last_read_number)
    SELECT r.user_id, t.id, max(m.post_number)
    FROM channel_reads r
    JOIN channels c ON c.id = r.channel_id AND c.type = 'forum'
    JOIN forum_threads t ON t.channel_id = c.id
    JOIN messages m ON m.thread_id = t.id AND m.id <= r.last_read_id
    GROUP BY r.user_id, t.id
    ON CONFLICT (user_id, thread_id) DO UPDATE
        SET last_read_number = greatest(forum_thread_reads.last_read_number,
                                        excluded.last_read_number);
$$;
SELECT muster_seed_forum_reads();
