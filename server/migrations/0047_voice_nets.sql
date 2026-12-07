-- Radio nets (Backend 13, docs/backend/MEDIA.md, decision M3): a channel
-- type of its own. Nobody joins a net; members monitor it (hear it) and
-- transmit on it from whatever voice channel they are in.
ALTER TABLE channels DROP CONSTRAINT channels_type_check;
ALTER TABLE channels ADD CONSTRAINT channels_type_check CHECK (type IN (
    'text', 'announcement', 'forum', 'voice', 'stream', 'welcome', 'rules', 'calendar',
    'scheduling', 'application', 'form', 'poll', 'blog', 'media', 'list', 'documents', 'dm',
    'net'));

-- The nets each account monitors. Kept while they are out of voice, as a
-- radio keeps its frequencies; heard only while they are in a voice channel.
CREATE TABLE net_monitors (
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    community_id uuid NOT NULL,
    channel_id uuid NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, channel_id),
    FOREIGN KEY (community_id, channel_id) REFERENCES channels (community_id, id)
        ON DELETE CASCADE
);
CREATE INDEX net_monitors_channel_idx ON net_monitors (channel_id);

-- Members may monitor and transmit on nets by default, as in new
-- communities; overrides on a net restrict who may.
UPDATE community_roles SET permissions = array_append(permissions, 'net.monitor')
WHERE is_default AND NOT ('net.monitor' = ANY (permissions));
UPDATE community_roles SET permissions = array_append(permissions, 'net.transmit')
WHERE is_default AND NOT ('net.transmit' = ANY (permissions));
