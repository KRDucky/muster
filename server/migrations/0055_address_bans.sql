-- Bans on an address or network tag (see 0054). Only the tag is stored, so a
-- ban list never shows an address.
CREATE TABLE address_bans (
    id uuid PRIMARY KEY,
    tag bytea NOT NULL CHECK (octet_length(tag) = 8),
    scope text NOT NULL CHECK (scope IN ('address', 'network')),
    family integer NOT NULL CHECK (family IN (4, 6)),
    reason text NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500),
    created_by uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    -- NULL: until lifted.
    expires_at timestamptz,
    lifted_at timestamptz,
    lifted_by uuid REFERENCES users (id) ON DELETE SET NULL,
    -- Sign-ins and registrations refused.
    hits bigint NOT NULL DEFAULT 0,
    last_hit_at timestamptz
);

CREATE INDEX address_bans_tag_idx ON address_bans (tag) WHERE lifted_at IS NULL;
