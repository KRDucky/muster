-- Task lists (Backend 08): tasks in `list` channels, and personal to-dos.

CREATE TABLE tasks (
    id uuid PRIMARY KEY,
    -- Channel tasks belong to a list channel; personal tasks have none and
    -- belong to `owner_id` alone.
    channel_id uuid REFERENCES channels(id) ON DELETE CASCADE,
    owner_id uuid REFERENCES users(id) ON DELETE CASCADE,
    creator_id uuid REFERENCES users(id) ON DELETE SET NULL,
    assignee_id uuid REFERENCES users(id) ON DELETE SET NULL,
    title text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 200),
    due date,
    priority text NOT NULL DEFAULT 'medium' CHECK (priority IN ('high', 'medium', 'low')),
    done_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CHECK ((channel_id IS NULL) = (owner_id IS NOT NULL)),
    -- A personal task is assigned to its owner or nobody.
    CHECK (owner_id IS NULL OR assignee_id IS NULL OR assignee_id = owner_id)
);
CREATE INDEX tasks_channel_idx ON tasks (channel_id) WHERE channel_id IS NOT NULL;
CREATE INDEX tasks_owner_idx ON tasks (owner_id) WHERE owner_id IS NOT NULL;
CREATE INDEX tasks_assignee_idx ON tasks (assignee_id) WHERE assignee_id IS NOT NULL;

-- Task notifications: someone assigned you a task.
ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check;
ALTER TABLE notifications ADD CONSTRAINT notifications_kind_check
    CHECK (kind IN ('mention', 'event', 'task'));
ALTER TABLE notifications ADD COLUMN task_id uuid REFERENCES tasks(id) ON DELETE CASCADE;
CREATE INDEX notifications_task_idx ON notifications (task_id) WHERE task_id IS NOT NULL;

-- Leaving a community also unassigns the member from its tasks.
CREATE OR REPLACE FUNCTION muster_forget_reads() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM channel_reads r USING channels c
    WHERE r.user_id = OLD.user_id AND r.channel_id = c.id AND c.community_id = OLD.community_id;
    DELETE FROM notifications n USING channels c
    WHERE n.user_id = OLD.user_id AND n.channel_id = c.id AND c.community_id = OLD.community_id;
    DELETE FROM event_rsvps r USING events e, channels c
    WHERE r.user_id = OLD.user_id AND r.event_id = e.id AND e.channel_id = c.id
      AND c.community_id = OLD.community_id;
    UPDATE tasks t SET assignee_id = NULL, updated_at = now() FROM channels c
    WHERE t.assignee_id = OLD.user_id AND t.channel_id = c.id
      AND c.community_id = OLD.community_id;
    RETURN OLD;
END
$$;
