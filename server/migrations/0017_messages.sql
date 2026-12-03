-- Channel messages (Backend 06).

CREATE TABLE messages (
    id uuid PRIMARY KEY,
    channel_id uuid NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    -- Kept when the account is deleted, shown without an author.
    author_id uuid REFERENCES users(id) ON DELETE SET NULL,
    body text NOT NULL CHECK (char_length(body) BETWEEN 1 AND 4000),
    markup text NOT NULL DEFAULT 'markdown' CHECK (markup IN ('markdown', 'bbcode')),
    reply_to_id uuid REFERENCES messages(id) ON DELETE SET NULL,
    -- The client's Idempotency-Key: a retried send returns the original.
    idempotency_key uuid,
    created_at timestamptz NOT NULL DEFAULT now(),
    edited_at timestamptz,
    pinned_at timestamptz
);
-- UUIDv7 ids are time-ordered: newest first is id DESC.
CREATE INDEX messages_channel_idx ON messages (channel_id, id DESC);
CREATE INDEX messages_reply_idx ON messages (reply_to_id) WHERE reply_to_id IS NOT NULL;
CREATE INDEX messages_pinned_idx ON messages (channel_id, pinned_at) WHERE pinned_at IS NOT NULL;
CREATE UNIQUE INDEX messages_idempotency_idx ON messages (author_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

-- Members can chat by default, as in new communities.
UPDATE community_roles SET permissions = array_append(permissions, 'messages.send')
WHERE is_default AND NOT ('messages.send' = ANY (permissions));
