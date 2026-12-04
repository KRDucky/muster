-- Forum threads (Backend 06). A thread's posts are messages in its forum
-- channel; the opening post shares the thread's id.

CREATE TABLE forum_threads (
    id uuid PRIMARY KEY,
    channel_id uuid NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    -- Kept when the account is deleted, shown without an author.
    author_id uuid REFERENCES users(id) ON DELETE SET NULL,
    title text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 120),
    tags text[] NOT NULL DEFAULT '{}' CHECK (cardinality(tags) <= 5),
    created_at timestamptz NOT NULL DEFAULT now(),
    last_activity_at timestamptz NOT NULL DEFAULT now(),
    pinned_at timestamptz,
    locked_at timestamptz
);
-- The thread list's order: pinned first, then most recently active.
CREATE INDEX forum_threads_channel_idx
    ON forum_threads (channel_id, (pinned_at IS NOT NULL) DESC, last_activity_at DESC, id DESC);

ALTER TABLE messages ADD COLUMN thread_id uuid REFERENCES forum_threads(id) ON DELETE CASCADE;
CREATE INDEX messages_thread_idx ON messages (thread_id, id) WHERE thread_id IS NOT NULL;
