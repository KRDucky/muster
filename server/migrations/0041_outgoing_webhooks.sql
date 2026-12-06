-- Outgoing webhooks (Backend 10): community events delivered to addresses
-- the community's managers chose, signed as Standard Webhooks specify.
CREATE TABLE outgoing_webhooks (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    url text NOT NULL CHECK (char_length(url) BETWEEN 1 AND 500),
    -- The signing key. The server needs it to sign, so it is stored as it
    -- is, like TOTP secrets; it is shown to managers only when set.
    secret bytea NOT NULL CHECK (octet_length(secret) BETWEEN 24 AND 64),
    events text[] NOT NULL CHECK (cardinality(events) BETWEEN 1 AND 20),
    created_by uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX outgoing_webhooks_community_idx ON outgoing_webhooks (community_id);

-- The transactional outbox: each event is written in the transaction that
-- made the change, as the envelope receivers get. `id` is the envelope's id,
-- which stays the same on every retry so receivers can deduplicate on it.
CREATE TABLE outbox_events (
    id uuid PRIMARY KEY,
    community_id uuid REFERENCES communities(id) ON DELETE CASCADE,
    type text NOT NULL CHECK (char_length(type) BETWEEN 1 AND 64),
    envelope jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX outbox_events_created_idx ON outbox_events (created_at);

-- One delivery of one event to one webhook.
CREATE TABLE webhook_deliveries (
    webhook_id uuid NOT NULL REFERENCES outgoing_webhooks(id) ON DELETE CASCADE,
    event_id uuid NOT NULL REFERENCES outbox_events(id) ON DELETE CASCADE,
    status text NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'delivered', 'failed')),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_attempt_at timestamptz NOT NULL DEFAULT now(),
    -- The HTTP status of the last attempt; NULL if it got no response.
    last_status integer,
    last_error text,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (webhook_id, event_id)
);
CREATE INDEX webhook_deliveries_due_idx
    ON webhook_deliveries (next_attempt_at) WHERE status = 'pending';
CREATE INDEX webhook_deliveries_event_idx ON webhook_deliveries (event_id);
