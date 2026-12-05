-- Experience and levels (Backend 08). Off until a community turns them on.
-- Members earn XP for activity (messages, forum posts, document edits and
-- comments: at most one award a minute) and for attending events, as
-- marked by the host. Reaching a level grants the roles set for it.
ALTER TABLE communities ADD COLUMN levels_enabled boolean NOT NULL DEFAULT false;

-- One row per member who has earned XP; leaving forgets it.
CREATE TABLE member_xp (
    community_id uuid NOT NULL,
    user_id uuid NOT NULL,
    xp bigint NOT NULL DEFAULT 0 CHECK (xp >= 0),
    -- When activity last earned XP, for the one-a-minute limit.
    activity_at timestamptz,
    PRIMARY KEY (community_id, user_id),
    FOREIGN KEY (community_id, user_id)
        REFERENCES community_members (community_id, user_id) ON DELETE CASCADE
);
CREATE INDEX member_xp_rank_idx ON member_xp (community_id, xp DESC, user_id);

-- Roles granted on reaching a level.
CREATE TABLE level_rewards (
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    level integer NOT NULL CHECK (level BETWEEN 1 AND 1000),
    role_id uuid NOT NULL REFERENCES community_roles(id) ON DELETE CASCADE,
    PRIMARY KEY (community_id, level, role_id)
);
CREATE INDEX level_rewards_role_idx ON level_rewards (role_id);

-- Attendance of one occurrence, marked by the host. `xp` is what marking
-- awarded (0 while levels were off), and what unmarking takes back.
CREATE TABLE event_attendance (
    event_id uuid NOT NULL REFERENCES events(id) ON DELETE CASCADE,
    occurrence timestamptz NOT NULL,
    community_id uuid NOT NULL,
    user_id uuid NOT NULL,
    xp integer NOT NULL CHECK (xp >= 0),
    marked_by uuid REFERENCES users(id) ON DELETE SET NULL,
    marked_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (event_id, occurrence, user_id),
    FOREIGN KEY (community_id, user_id)
        REFERENCES community_members (community_id, user_id) ON DELETE CASCADE
);
CREATE INDEX event_attendance_member_idx ON event_attendance (community_id, user_id);
