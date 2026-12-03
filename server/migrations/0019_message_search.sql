-- Message search (Backend 06): whole-word search with the language-neutral
-- `simple` configuration, so it works the same for every language.

ALTER TABLE messages ADD COLUMN search tsvector
    GENERATED ALWAYS AS (to_tsvector('simple', body)) STORED;
CREATE INDEX messages_search_idx ON messages USING gin (search);
