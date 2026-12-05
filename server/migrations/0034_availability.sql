-- Availability (Backend 08): the hours members of a `scheduling` channel
-- say they are free, for finding a time that suits most of them. Each hour
-- is an instant (the start of a UTC hour), so members in different time
-- zones line up; clients show it in local time.

CREATE TABLE availability (
    channel_id uuid NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    hour timestamptz NOT NULL CHECK (date_trunc('hour', hour, 'UTC') = hour),
    PRIMARY KEY (channel_id, hour, user_id)
);
CREATE INDEX availability_user_idx ON availability (user_id, channel_id);

-- Leaving a community also drops the member's availability in it.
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
    DELETE FROM availability a USING channels c
    WHERE a.user_id = OLD.user_id AND a.channel_id = c.id AND c.community_id = OLD.community_id;
    RETURN OLD;
END
$$;
