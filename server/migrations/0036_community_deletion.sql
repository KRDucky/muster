-- Deleting a community starts a grace period (Weft decision "Backend 09:
-- Discord import, deletion grace period, nicknames"): from `deleting_at` it
-- is read-only and closed to new members, the owner can restore it, and
-- seven days later it is purged.
ALTER TABLE communities ADD COLUMN deleting_at timestamptz;
CREATE INDEX communities_deleting_idx ON communities (deleting_at) WHERE deleting_at IS NOT NULL;
