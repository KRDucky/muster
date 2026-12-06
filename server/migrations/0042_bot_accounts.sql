-- Bot accounts (Backend 10): accounts owned by a person, with no way to sign
-- in. Their token is a session that does not expire; replacing it revokes
-- the old one. Deleting the owner deletes their bots.
ALTER TABLE users
    ADD COLUMN bot_owner_id uuid REFERENCES users(id) ON DELETE CASCADE,
    ADD CONSTRAINT users_bot_not_admin CHECK (bot_owner_id IS NULL OR NOT is_instance_admin),
    ADD CONSTRAINT users_bot_owner_check CHECK (bot_owner_id <> id);
CREATE INDEX users_bot_owner_idx ON users (bot_owner_id) WHERE bot_owner_id IS NOT NULL;

-- Who acted in a community's audit log: a person, a bot, or later a webhook
-- or an automation. A later kind is one line added to this list.
ALTER TABLE community_audit
    ADD COLUMN actor_kind text NOT NULL DEFAULT 'user'
        CHECK (actor_kind IN ('user', 'bot', 'webhook', 'automation'));
