-- Game groups, channel categories, channels and permission overrides
-- (Backend 03, increment 2). Resolution rules: server/src/permissions.rs.

CREATE TABLE community_groups (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    -- The game this group organises, if any.
    game text CHECK (char_length(game) BETWEEN 1 AND 80),
    position integer NOT NULL DEFAULT 0 CHECK (position >= 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (community_id, id)
);

-- Group roles apply only inside their group. The default role is
-- community-wide.
ALTER TABLE community_roles ADD COLUMN group_id uuid;
ALTER TABLE community_roles ADD CONSTRAINT community_roles_group_fkey
    FOREIGN KEY (community_id, group_id) REFERENCES community_groups (community_id, id)
    ON DELETE CASCADE;
ALTER TABLE community_roles ADD CONSTRAINT community_roles_default_is_community_wide
    CHECK (NOT is_default OR group_id IS NULL);

CREATE TABLE channel_categories (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    group_id uuid,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 40),
    position integer NOT NULL DEFAULT 0 CHECK (position >= 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (community_id, id),
    FOREIGN KEY (community_id, group_id) REFERENCES community_groups (community_id, id)
        ON DELETE CASCADE
);

-- A channel's category, when it has one, is in the same group (enforced by
-- the server).
CREATE TABLE channels (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    group_id uuid,
    category_id uuid,
    type text NOT NULL CHECK (type IN (
        'text', 'announcement', 'forum', 'voice', 'stream', 'welcome', 'rules', 'calendar',
        'scheduling', 'application', 'form', 'poll', 'blog', 'media', 'list', 'documents')),
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    topic text NOT NULL DEFAULT '' CHECK (char_length(topic) <= 1024),
    position integer NOT NULL DEFAULT 0 CHECK (position >= 0),
    archived boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (community_id, id),
    FOREIGN KEY (community_id, group_id) REFERENCES community_groups (community_id, id)
        ON DELETE CASCADE,
    FOREIGN KEY (community_id, category_id) REFERENCES channel_categories (community_id, id)
        ON DELETE SET NULL (category_id)
);
CREATE INDEX channels_community_idx ON channels (community_id, position, id);

-- Allow/deny adjustments for one role or one member, in one group or one
-- channel.
CREATE TABLE permission_overrides (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    group_id uuid,
    channel_id uuid,
    role_id uuid,
    user_id uuid,
    allow text[] NOT NULL DEFAULT '{}' CHECK (cardinality(allow) <= 64),
    deny text[] NOT NULL DEFAULT '{}' CHECK (cardinality(deny) <= 64),
    CHECK ((group_id IS NULL) <> (channel_id IS NULL)),
    CHECK ((role_id IS NULL) <> (user_id IS NULL)),
    FOREIGN KEY (community_id, group_id) REFERENCES community_groups (community_id, id)
        ON DELETE CASCADE,
    FOREIGN KEY (community_id, channel_id) REFERENCES channels (community_id, id)
        ON DELETE CASCADE,
    FOREIGN KEY (community_id, role_id) REFERENCES community_roles (community_id, id)
        ON DELETE CASCADE,
    FOREIGN KEY (community_id, user_id) REFERENCES community_members (community_id, user_id)
        ON DELETE CASCADE
);
CREATE UNIQUE INDEX permission_overrides_subject_key
    ON permission_overrides (coalesce(group_id, channel_id), coalesce(role_id, user_id));
CREATE INDEX permission_overrides_member_idx ON permission_overrides (community_id, user_id);
CREATE INDEX permission_overrides_role_idx ON permission_overrides (role_id);

-- Members of existing communities keep seeing channels.
UPDATE community_roles SET permissions = array_append(permissions, 'channels.view')
WHERE is_default AND NOT ('channels.view' = ANY (permissions));
