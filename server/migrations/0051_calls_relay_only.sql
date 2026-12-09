-- Private calls (Backend 13, docs/backend/MEDIA.md §14): whether the
-- account's calls go only through the instance's TURN relay, so the other
-- participant never learns its IP address. On by default.
ALTER TABLE users ADD COLUMN calls_relay_only boolean NOT NULL DEFAULT true;
