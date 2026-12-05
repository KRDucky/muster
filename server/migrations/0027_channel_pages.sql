-- Channel pages (Backend 07): the one Markdown page of a welcome or rules
-- channel, and who accepted which revision of the rules.

CREATE TABLE channel_pages (
    channel_id uuid PRIMARY KEY REFERENCES channels(id) ON DELETE CASCADE,
    markdown text NOT NULL CHECK (char_length(markdown) <= 100000),
    revision integer NOT NULL CHECK (revision >= 1),
    editor_id uuid REFERENCES users(id) ON DELETE SET NULL,
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- Recorded only; nothing is blocked on it.
CREATE TABLE rule_acceptances (
    channel_id uuid NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    revision integer NOT NULL CHECK (revision >= 1),
    accepted_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (channel_id, user_id)
);
