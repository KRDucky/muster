-- A post's author strip shows their forum post count in the community:
-- forum posts by author, without scanning their chat messages.
CREATE INDEX messages_forum_author_idx ON messages (author_id, channel_id)
    WHERE thread_id IS NOT NULL;
