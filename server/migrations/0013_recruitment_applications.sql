-- Recruitment and membership applications (Backend 03, increment 3b).

-- closed: invite only and invisible to non-members (the default).
-- application: discoverable; accounts apply and reviewers decide.
-- open: discoverable; any account may join.
ALTER TABLE communities
    ADD COLUMN recruitment text NOT NULL DEFAULT 'closed'
        CHECK (recruitment IN ('closed', 'application', 'open')),
    ADD COLUMN application_questions text[] NOT NULL DEFAULT '{}'
        CHECK (cardinality(application_questions) <= 10);
CREATE INDEX communities_recruiting_idx ON communities (lower(name), id)
    WHERE recruitment <> 'closed' AND status = 'active';

CREATE TABLE community_applications (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- The questions as they were when the account applied, and its answers.
    questions text[] NOT NULL CHECK (cardinality(questions) <= 10),
    answers text[] NOT NULL CHECK (cardinality(answers) = cardinality(questions)),
    status text NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'approved', 'denied', 'withdrawn')),
    created_at timestamptz NOT NULL DEFAULT now(),
    decided_at timestamptz,
    decided_by uuid REFERENCES users(id) ON DELETE SET NULL,
    CHECK ((status = 'pending') = (decided_at IS NULL))
);
-- At most one pending application per account and community.
CREATE UNIQUE INDEX community_applications_pending_key
    ON community_applications (community_id, user_id) WHERE status = 'pending';
CREATE INDEX community_applications_list_idx
    ON community_applications (community_id, status, created_at DESC, id DESC);
CREATE INDEX community_applications_user_idx
    ON community_applications (user_id, created_at DESC, id DESC);
