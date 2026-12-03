-- Community bans (Backend 03, increment 3a). A banned account is removed and
-- cannot rejoin until the ban is lifted. Bans may target accounts that are
-- not members.
CREATE TABLE community_bans (
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    banned_by uuid REFERENCES users(id) ON DELETE SET NULL,
    reason text NOT NULL DEFAULT '' CHECK (char_length(reason) <= 200),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (community_id, user_id)
);
CREATE INDEX community_bans_list_idx ON community_bans (community_id, created_at DESC, user_id);
