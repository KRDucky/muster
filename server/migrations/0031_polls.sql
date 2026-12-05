-- Polls (Backend 08): single-choice polls in `poll` channels. Votes are
-- secret: members see the counts and their own vote, not who voted for what.

CREATE TABLE polls (
    id uuid PRIMARY KEY,
    channel_id uuid NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    author_id uuid REFERENCES users(id) ON DELETE SET NULL,
    question text NOT NULL CHECK (char_length(question) BETWEEN 1 AND 300),
    options text[] NOT NULL CHECK (cardinality(options) BETWEEN 2 AND 10),
    -- Voting stops at `closes_at`, or when closed early.
    closes_at timestamptz,
    closed_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX polls_channel_idx ON polls (channel_id, id);

CREATE TABLE poll_votes (
    poll_id uuid NOT NULL REFERENCES polls(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- Index into `polls.options`, from 0.
    option smallint NOT NULL CHECK (option BETWEEN 0 AND 9),
    voted_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (poll_id, user_id)
);
