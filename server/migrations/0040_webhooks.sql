-- Incoming webhooks (Backend 10): a secret address that posts messages into
-- one chat channel, for game servers, alerts and scripts. The token is shown
-- once and stored only as its SHA-256 hash.
CREATE TABLE webhooks (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    channel_id uuid NOT NULL,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    token_hash bytea NOT NULL,
    created_by uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (community_id, channel_id) REFERENCES channels (community_id, id)
        ON DELETE CASCADE
);
CREATE INDEX webhooks_channel_idx ON webhooks (channel_id, id);

-- A webhook's messages have no author. They keep the name they were posted
-- under, so they still read sensibly after the webhook is deleted.
ALTER TABLE messages
    ADD COLUMN webhook_id uuid REFERENCES webhooks(id) ON DELETE SET NULL,
    ADD COLUMN webhook_name text CHECK (char_length(webhook_name) BETWEEN 1 AND 80),
    ADD CONSTRAINT messages_webhook_check CHECK (webhook_name IS NULL OR author_id IS NULL);
