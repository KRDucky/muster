-- Notifications (Backend 06). Only mentions for now; other kinds come with
-- the features that raise them.

CREATE TABLE notifications (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('mention')),
    title text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 200),
    body text NOT NULL CHECK (char_length(body) <= 200),
    channel_id uuid REFERENCES channels(id) ON DELETE CASCADE,
    message_id uuid REFERENCES messages(id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    read_at timestamptz,
    snoozed_until timestamptz
);
CREATE INDEX notifications_user_idx ON notifications (user_id, id DESC);
CREATE INDEX notifications_channel_idx ON notifications (user_id, channel_id, message_id);
CREATE INDEX notifications_message_idx ON notifications (message_id);
CREATE INDEX notifications_created_idx ON notifications (created_at);

-- Leaving a community also drops the notifications from its channels, which
-- quote their messages.
CREATE OR REPLACE FUNCTION muster_forget_reads() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM channel_reads r USING channels c
    WHERE r.user_id = OLD.user_id AND r.channel_id = c.id AND c.community_id = OLD.community_id;
    DELETE FROM notifications n USING channels c
    WHERE n.user_id = OLD.user_id AND n.channel_id = c.id AND c.community_id = OLD.community_id;
    RETURN OLD;
END
$$;
