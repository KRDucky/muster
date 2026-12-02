-- Self-service registration: instance policy, invites, applications (Backend 02).

-- Instance-wide settings, one row. Backend 04 adds further settings here.
CREATE TABLE instance_settings (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    registration_policy text NOT NULL DEFAULT 'closed'
        CHECK (registration_policy IN ('open', 'invite', 'application', 'closed')),
    updated_at timestamptz NOT NULL DEFAULT now()
);
INSERT INTO instance_settings DEFAULT VALUES;

CREATE TABLE instance_invites (
    id uuid PRIMARY KEY,
    code_hash bytea NOT NULL UNIQUE CHECK (octet_length(code_hash) = 32),
    created_by uuid REFERENCES users(id) ON DELETE SET NULL,
    note text NOT NULL DEFAULT '' CHECK (char_length(note) <= 200),
    max_uses integer NOT NULL CHECK (max_uses BETWEEN 1 AND 1000),
    uses integer NOT NULL DEFAULT 0 CHECK (uses BETWEEN 0 AND max_uses),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL CHECK (expires_at > created_at),
    revoked_at timestamptz
);
CREATE INDEX instance_invites_created_idx ON instance_invites (created_at DESC, id DESC);

-- Accounts awaiting administrator approval are 'pending' and cannot sign in.
ALTER TABLE users DROP CONSTRAINT users_status_check;
ALTER TABLE users ADD CONSTRAINT users_status_check
    CHECK (status IN ('pending', 'active', 'suspended', 'disabled'));

-- Which invite an account registered with, for tracing invite abuse.
ALTER TABLE users ADD COLUMN invite_id uuid REFERENCES instance_invites(id) ON DELETE SET NULL;

CREATE TABLE registration_applications (
    user_id uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    message text NOT NULL DEFAULT '' CHECK (char_length(message) <= 2000),
    created_at timestamptz NOT NULL DEFAULT now()
);
