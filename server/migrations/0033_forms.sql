-- Forms (Backend 08): the one form a `form` or `application` channel holds,
-- and members' responses (Weft decision "Backend 08 forms: engineering
-- defaults"). Separate from membership applications (migration 0013), which
-- outsiders send to join a community.

CREATE TABLE forms (
    channel_id uuid PRIMARY KEY REFERENCES channels(id) ON DELETE CASCADE,
    title text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 200),
    description text NOT NULL DEFAULT '' CHECK (char_length(description) <= 2000),
    -- `FormField[]` as in the client; validated by the server before saving.
    fields jsonb NOT NULL CHECK (jsonb_typeof(fields) = 'array'),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE form_responses (
    id uuid PRIMARY KEY,
    channel_id uuid NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- The fields as they were when answered, so a later edit of the form
    -- cannot change what an answer meant.
    fields jsonb NOT NULL CHECK (jsonb_typeof(fields) = 'array'),
    -- Field id to answer.
    answers jsonb NOT NULL CHECK (jsonb_typeof(answers) = 'object'),
    -- `submitted` in form channels; `pending`, `approved` or `denied` in
    -- application channels.
    status text NOT NULL CHECK (status IN ('submitted', 'pending', 'approved', 'denied')),
    reviewer_id uuid REFERENCES users(id) ON DELETE SET NULL,
    reviewed_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (channel_id, user_id)
);
CREATE INDEX form_responses_channel_idx ON form_responses (channel_id, id);
