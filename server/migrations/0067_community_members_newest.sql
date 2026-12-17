-- The forum board's footer names a community's newest member on every load
-- (boards refresh each minute): read it from the end of this index instead
-- of sorting all of the community's members.
CREATE INDEX community_members_newest_idx
    ON community_members (community_id, joined_at DESC, user_id DESC);
