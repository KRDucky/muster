-- Recruiting communities published in instance manifests (Backend 03).
-- Replaced on every successful verification of their instance.
CREATE TABLE directory_communities (
    id uuid PRIMARY KEY,
    entry_id uuid NOT NULL REFERENCES directory_entries(id) ON DELETE CASCADE,
    -- Self-asserted by the instance, unique only within it.
    community_id uuid NOT NULL,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    tag text NOT NULL CHECK (tag ~ '^[A-Z0-9]{1,4}$'),
    description text NOT NULL CHECK (char_length(description) <= 500),
    recruitment text NOT NULL CHECK (recruitment IN ('application', 'open')),
    member_count bigint CHECK (member_count >= 0),
    games text[] NOT NULL CHECK (cardinality(games) <= 10),
    UNIQUE (entry_id, community_id)
);
CREATE INDEX directory_communities_name_idx ON directory_communities (lower(name), id);
