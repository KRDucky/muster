-- Client-held identity keys (Backend 02): the desktop client keeps an Ed25519
-- key pair per profile and signs a one-time challenge to sign in. The server
-- stores only public keys, so it holds no secret it could lose or leak.

CREATE TABLE user_keys (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- A raw 32-byte Ed25519 public key; one account per key.
    public_key bytea NOT NULL UNIQUE CHECK (octet_length(public_key) = 32),
    label text NOT NULL DEFAULT '' CHECK (char_length(label) <= 64),
    created_at timestamptz NOT NULL DEFAULT now(),
    last_used_at timestamptz
);
CREATE INDEX user_keys_user_idx ON user_keys (user_id, created_at);

-- Challenges the server issued, by hash; each is signed and spent once.
CREATE TABLE key_challenges (
    challenge_hash bytea PRIMARY KEY CHECK (octet_length(challenge_hash) = 32),
    expires_at timestamptz NOT NULL,
    used_at timestamptz
);
CREATE INDEX key_challenges_expires_idx ON key_challenges (expires_at);
