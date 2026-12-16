-- Fixed post numbers in forum topics. A post keeps its number for good:
-- deleting #14 leaves a gap and #15 stays #15, so a number (and a link to
-- it) always means the same post. Messages outside topics have none.
ALTER TABLE messages ADD COLUMN post_number integer CHECK (post_number > 0);
-- The last number handed out in each topic. Replies take the next one
-- under the topic's row lock, so two replies at once never share one.
ALTER TABLE forum_threads ADD COLUMN last_post_number integer NOT NULL DEFAULT 0
    CHECK (last_post_number >= 0);

-- Existing posts, numbered in the order they were posted.
UPDATE messages m SET post_number = n.number
FROM (SELECT id, row_number() OVER (PARTITION BY thread_id ORDER BY id) AS number
      FROM messages WHERE thread_id IS NOT NULL) n
WHERE m.id = n.id;
UPDATE forum_threads t SET last_post_number = n.last
FROM (SELECT thread_id, max(post_number) AS last FROM messages
      WHERE thread_id IS NOT NULL GROUP BY thread_id) n
WHERE t.id = n.thread_id;

-- Pages and post lookups go by number; one number per topic.
CREATE UNIQUE INDEX messages_thread_number_idx ON messages (thread_id, post_number)
    WHERE thread_id IS NOT NULL;
ALTER TABLE messages ADD CONSTRAINT messages_post_number_in_topic
    CHECK ((thread_id IS NULL) = (post_number IS NULL));
