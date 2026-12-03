-- Two-factor authentication: TOTP (RFC 6238) and single-use recovery codes (Backend 02).

CREATE TABLE user_totp (
    user_id uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    -- 160-bit shared secret, as RFC 4226 recommends.
    secret bytea NOT NULL CHECK (octet_length(secret) = 20),
    -- NULL while enrolment awaits its first correct code.
    enabled_at timestamptz,
    -- Highest time step accepted so far; older or equal steps are replays.
    last_used_step bigint,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE user_recovery_codes (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- SHA-256 of an 80-bit random code; only the hash is stored.
    code_hash bytea NOT NULL UNIQUE CHECK (octet_length(code_hash) = 32),
    used_at timestamptz
);

CREATE INDEX user_recovery_codes_user_idx ON user_recovery_codes (user_id);
