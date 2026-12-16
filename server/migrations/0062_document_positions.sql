-- Manual order of pages among their siblings (same channel, same parent).
-- Existing pages start in the order they were shown: by title.
ALTER TABLE documents ADD COLUMN position integer NOT NULL DEFAULT 0 CHECK (position >= 0);

UPDATE documents d SET position = o.position
FROM (
    SELECT id, (row_number() OVER (PARTITION BY channel_id, parent_id ORDER BY lower(title), id) - 1)::integer AS position
    FROM documents
) o
WHERE d.id = o.id;

CREATE INDEX documents_siblings_idx ON documents (channel_id, parent_id, position);
