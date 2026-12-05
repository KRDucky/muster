-- Blog posts (Backend 07) are documents in blog channels, listed newest
-- first by when they were first published.

ALTER TABLE documents ADD COLUMN published_at timestamptz;
UPDATE documents SET published_at = updated_at WHERE status = 'published';
CREATE INDEX documents_published_idx ON documents (channel_id, published_at DESC, id DESC)
    WHERE status = 'published';
