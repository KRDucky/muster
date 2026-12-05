-- Documents (Backend 07): wiki pages in `documents` channels, with every
-- saved revision kept, and comments.

CREATE TABLE documents (
    id uuid PRIMARY KEY,
    channel_id uuid NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    -- Deleting a document deletes the documents below it.
    parent_id uuid REFERENCES documents(id) ON DELETE CASCADE,
    title text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 120),
    status text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'published')),
    -- The current text, and the number of the revision that saved it.
    markdown text NOT NULL DEFAULT '' CHECK (char_length(markdown) <= 100000),
    revision integer NOT NULL DEFAULT 1 CHECK (revision >= 1),
    author_id uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX documents_channel_idx ON documents (channel_id);
CREATE INDEX documents_parent_idx ON documents (parent_id) WHERE parent_id IS NOT NULL;

CREATE TABLE document_revisions (
    document_id uuid NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    revision integer NOT NULL CHECK (revision >= 1),
    markdown text NOT NULL CHECK (char_length(markdown) <= 100000),
    author_id uuid REFERENCES users(id) ON DELETE SET NULL,
    note text NOT NULL DEFAULT '' CHECK (char_length(note) <= 200),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (document_id, revision)
);

CREATE TABLE document_comments (
    id uuid PRIMARY KEY,
    document_id uuid NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    author_id uuid REFERENCES users(id) ON DELETE SET NULL,
    anchor text NOT NULL DEFAULT '' CHECK (char_length(anchor) <= 200),
    body text NOT NULL CHECK (char_length(body) BETWEEN 1 AND 2000),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX document_comments_document_idx ON document_comments (document_id, id);
