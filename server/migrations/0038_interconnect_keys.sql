-- Interconnect 1.1: the instance's signing key (docs/backend/INTERCONNECT.md §5).
-- Nothing here is used until an administrator turns Interconnect on.

-- 'disabled' (the default) or 'approved' (approved peers only). Interconnect 1.3
-- adds 'restricted' and 'public'.
ALTER TABLE instance_settings
    ADD COLUMN interconnect_policy text NOT NULL DEFAULT 'disabled'
        CHECK (interconnect_policy IN ('disabled', 'approved'));

-- Ed25519 keys that prove this instance's identity to peers. The private key
-- is stored like the TOTP secrets: in plain form, so database dumps are
-- secrets (see DEPLOYMENT.md, Backups).
CREATE TABLE instance_keys (
    id uuid PRIMARY KEY,
    public_key bytea NOT NULL UNIQUE CHECK (octet_length(public_key) = 32),
    private_key bytea NOT NULL CHECK (octet_length(private_key) = 32),
    status text NOT NULL CHECK (status IN ('active', 'retiring', 'revoked')),
    created_at timestamptz NOT NULL DEFAULT now(),
    -- A retiring key is still published, and so still valid, until then.
    retires_at timestamptz,
    revoked_at timestamptz,
    -- A key made by a scheduled rotation names its predecessor, which signed
    -- the continuity statement. Keys made fresh or after a compromise do not.
    previous_key_id uuid REFERENCES instance_keys (id),
    continuity_signature bytea CHECK (octet_length(continuity_signature) = 64),
    CHECK ((previous_key_id IS NULL) = (continuity_signature IS NULL)),
    CHECK ((status = 'retiring') = (retires_at IS NOT NULL)),
    CHECK ((status = 'revoked') = (revoked_at IS NOT NULL))
);

CREATE UNIQUE INDEX instance_keys_one_active ON instance_keys ((true)) WHERE status = 'active';
