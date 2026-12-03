-- Message reactions (Backend 06).

CREATE TABLE message_reactions (
    message_id uuid NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- One emoji, checked by the server; at most 16 code points.
    emoji text NOT NULL CHECK (char_length(emoji) BETWEEN 1 AND 16),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (message_id, emoji, user_id)
);
CREATE INDEX message_reactions_user_idx ON message_reactions (user_id);

-- Members can react by default, as in new communities.
UPDATE community_roles SET permissions = array_append(permissions, 'messages.react')
WHERE is_default AND NOT ('messages.react' = ANY (permissions));
