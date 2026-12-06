-- Automations (Backend 10): "when this happens, do that", configured by a
-- community's managers and run on the outbox's event stream. An automation
-- acts with its creator's authority, checked on every run; when that fails
-- it pauses and says why (Weft decision "Backend 10: automations").
CREATE TABLE automations (
    id uuid PRIMARY KEY,
    community_id uuid NOT NULL REFERENCES communities(id) ON DELETE CASCADE,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    trigger text NOT NULL
        CHECK (trigger IN ('member.joined', 'rules.accepted', 'message.created')),
    -- Only events in this channel (rules and message triggers); NULL for any.
    trigger_channel_id uuid REFERENCES channels(id) ON DELETE CASCADE,
    -- Words or phrases a message must contain, for the message trigger.
    words text[] NOT NULL DEFAULT '{}' CHECK (cardinality(words) <= 20),
    action text NOT NULL CHECK (action IN ('role.assign', 'message.post', 'webhook.send')),
    -- What the action needs. Cleared when the thing is deleted, which pauses
    -- the automation at its next run.
    role_id uuid REFERENCES community_roles(id) ON DELETE SET NULL,
    post_channel_id uuid REFERENCES channels(id) ON DELETE SET NULL,
    post_body text CHECK (char_length(post_body) BETWEEN 1 AND 2000),
    webhook_id uuid REFERENCES outgoing_webhooks(id) ON DELETE SET NULL,
    created_by uuid REFERENCES users(id) ON DELETE SET NULL,
    -- Why it is not running; NULL while it is.
    paused_reason text,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX automations_trigger_idx ON automations (community_id, trigger)
    WHERE paused_reason IS NULL;

-- One run of one automation for one event.
CREATE TABLE automation_runs (
    automation_id uuid NOT NULL REFERENCES automations(id) ON DELETE CASCADE,
    event_id uuid NOT NULL REFERENCES outbox_events(id) ON DELETE CASCADE,
    status text NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'done', 'skipped', 'failed')),
    error text,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (automation_id, event_id)
);
CREATE INDEX automation_runs_pending_idx ON automation_runs (event_id) WHERE status = 'pending';

-- Messages an automation posted: no author, the automation's name.
ALTER TABLE messages
    ADD COLUMN automation_id uuid REFERENCES automations(id) ON DELETE SET NULL,
    ADD COLUMN automation_name text CHECK (char_length(automation_name) BETWEEN 1 AND 80),
    ADD CONSTRAINT messages_automation_check
        CHECK (automation_name IS NULL OR (author_id IS NULL AND webhook_name IS NULL));
