-- Steam sign-in (Backend 02): accounts linked to a Steam identity, and the
-- short-lived sign-in attempts that prove one.

ALTER TABLE instance_settings
    ADD COLUMN steam_sign_in boolean NOT NULL DEFAULT false;

-- At most one Steam identity per account and one account per Steam identity.
CREATE TABLE user_steam_identities (
    user_id uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    -- The 64-bit SteamID from Steam's OpenID claimed identifier.
    steam_id bigint NOT NULL UNIQUE CHECK (steam_id > 0),
    linked_at timestamptz NOT NULL DEFAULT now()
);

-- One attempt per trip through Steam. The state token travels in the return
-- address Steam signs; once Steam's assertion is verified, the attempt holds
-- a ticket that signs in, registers, links or sets a password exactly once.
-- Only hashes of the state and the ticket are stored.
CREATE TABLE steam_sign_ins (
    id uuid PRIMARY KEY,
    state_hash bytea NOT NULL UNIQUE CHECK (octet_length(state_hash) = 32),
    -- The loopback address the client listens on, without the state.
    return_to text NOT NULL CHECK (char_length(return_to) <= 200),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    -- Set when an assertion is presented; an attempt is checked only once.
    checked_at timestamptz,
    steam_id bigint CHECK (steam_id > 0),
    ticket_hash bytea UNIQUE CHECK (octet_length(ticket_hash) = 32),
    used_at timestamptz,
    CHECK ((steam_id IS NULL) = (ticket_hash IS NULL)),
    CHECK (steam_id IS NULL OR checked_at IS NOT NULL),
    CHECK (used_at IS NULL OR ticket_hash IS NOT NULL)
);
CREATE INDEX steam_sign_ins_expires_idx ON steam_sign_ins (expires_at);
