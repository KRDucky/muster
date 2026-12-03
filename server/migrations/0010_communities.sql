-- Communities, roles, membership and invites (Backend 03, increment 1).
-- Authorization rules live in server/src/permissions.rs; these constraints
-- are the backstop.

CREATE TABLE communities (
    id uuid PRIMARY KEY,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    -- Short badge, e.g. "HGN".
    tag text NOT NULL CHECK (tag ~ '^[A-Z0-9]{1,4}$'),
    description text NOT NULL DEFAULT '' CHECK (char_length(description) <= 500),
    owner_id uuid NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    -- Suspended by an instance administrator: members may look, not act.
    status text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'suspended')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX communities_name_idx ON communities (lower(name), id);
CREATE INDEX communities_owner_idx ON communities (owner_id);

CREATE TABLE community_members (
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    joined_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (community_id, user_id)
);
CREATE INDEX community_members_user_idx ON community_members (user_id);

-- The owner is always a member. Deferred so a community and its owner's
-- membership can be created in one transaction.
ALTER TABLE communities ADD CONSTRAINT communities_owner_is_member
    FOREIGN KEY (id, owner_id) REFERENCES community_members (community_id, user_id)
    DEFERRABLE INITIALLY DEFERRED;

-- Position 0 is the default role every member has implicitly; higher
-- positions outrank lower ones.
CREATE TABLE community_roles (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 40),
    color text CHECK (color ~ '^#[0-9a-f]{6}$'),
    position integer NOT NULL CHECK (position >= 0),
    -- Permission names (area.action); validated by the server.
    permissions text[] NOT NULL DEFAULT '{}' CHECK (cardinality(permissions) <= 64),
    is_default boolean NOT NULL DEFAULT false CHECK (is_default = (position = 0)),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (community_id, id),
    -- Deferred so reordering can shift several roles in one transaction.
    CONSTRAINT community_roles_position_key UNIQUE (community_id, position)
        DEFERRABLE INITIALLY DEFERRED
);

-- Explicit role grants. The default role is never listed here.
CREATE TABLE community_member_roles (
    community_id uuid NOT NULL,
    user_id uuid NOT NULL,
    role_id uuid NOT NULL,
    PRIMARY KEY (community_id, user_id, role_id),
    FOREIGN KEY (community_id, user_id)
        REFERENCES community_members (community_id, user_id) ON DELETE CASCADE,
    FOREIGN KEY (community_id, role_id)
        REFERENCES community_roles (community_id, id) ON DELETE CASCADE
);
CREATE INDEX community_member_roles_role_idx ON community_member_roles (role_id);

CREATE TABLE community_invites (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    code_hash bytea NOT NULL UNIQUE CHECK (octet_length(code_hash) = 32),
    created_by uuid REFERENCES users(id) ON DELETE SET NULL,
    max_uses integer NOT NULL CHECK (max_uses BETWEEN 1 AND 1000),
    uses integer NOT NULL DEFAULT 0 CHECK (uses BETWEEN 0 AND max_uses),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL CHECK (expires_at > created_at),
    revoked_at timestamptz
);
CREATE INDEX community_invites_list_idx
    ON community_invites (community_id, created_at DESC, id DESC);

-- What happened in a community, visible to members with audit.view. Instance
-- administrator actions on a community are recorded here too.
CREATE TABLE community_audit (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    actor_id uuid REFERENCES users(id) ON DELETE SET NULL,
    action text NOT NULL CHECK (char_length(action) BETWEEN 1 AND 64),
    target_id uuid,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX community_audit_list_idx
    ON community_audit (community_id, created_at DESC, id DESC);
