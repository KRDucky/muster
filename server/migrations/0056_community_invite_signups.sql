-- A community invite can create an account (registration with a community
-- invite code): which one did, for administrators and audit.
ALTER TABLE users
    ADD COLUMN community_invite_id uuid REFERENCES community_invites(id) ON DELETE SET NULL;
