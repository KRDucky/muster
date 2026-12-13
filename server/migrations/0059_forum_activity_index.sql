-- The forum summary orders each forum's threads by last activity alone
-- (the board's index leads with pinned first, so it cannot serve that).
CREATE INDEX forum_threads_by_activity ON forum_threads (channel_id, last_activity_at DESC, id DESC);
