-- Direct messages (Backend 06): one-to-one channels without a community.

ALTER TABLE channels ALTER COLUMN community_id DROP NOT NULL;
ALTER TABLE channels DROP CONSTRAINT channels_type_check;
ALTER TABLE channels ADD CONSTRAINT channels_type_check CHECK (type IN (
    'text', 'announcement', 'forum', 'voice', 'stream', 'welcome', 'rules', 'calendar',
    'scheduling', 'application', 'form', 'poll', 'blog', 'media', 'list', 'documents', 'dm'));
-- Direct channels, and only they, have no community.
ALTER TABLE channels ADD CONSTRAINT channels_dm_without_community
    CHECK ((type = 'dm') = (community_id IS NULL));

-- The two participants, ordered so each pair has one channel.
CREATE TABLE direct_channels (
    channel_id uuid PRIMARY KEY REFERENCES channels(id) ON DELETE CASCADE,
    user_low uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    user_high uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    CHECK (user_low < user_high),
    UNIQUE (user_low, user_high)
);
CREATE INDEX direct_channels_high_idx ON direct_channels (user_high);

-- Deleting a participant's account deletes the channel and its messages.
CREATE FUNCTION muster_drop_direct_channel() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM channels WHERE id = OLD.channel_id;
    RETURN OLD;
END
$$;
CREATE TRIGGER muster_drop_direct_channel AFTER DELETE ON direct_channels
    FOR EACH ROW EXECUTE FUNCTION muster_drop_direct_channel();

-- Whether people who share a community may start a new conversation.
ALTER TABLE users ADD COLUMN accepts_new_dms boolean NOT NULL DEFAULT true;
