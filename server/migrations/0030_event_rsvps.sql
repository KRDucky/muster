-- RSVPs (Backend 08): who is going to, maybe going to, or not going to each
-- occurrence of an event (Weft decision "Backend 08: recurrence, RSVP limits
-- and XP/levels").
--
-- Only the member's answer is stored. Whether a `going` answer is in or on
-- the waitlist is decided when read: the first `participant_limit` members to
-- answer `going` (by `going_since`) are in, the rest wait in that order. So a
-- member who drops out, or leaves the community (which deletes their RSVPs),
-- frees their place for the next in line without anything to update.

CREATE TABLE event_rsvps (
    event_id uuid NOT NULL REFERENCES events(id) ON DELETE CASCADE,
    occurrence timestamptz NOT NULL,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    status text NOT NULL CHECK (status IN ('going', 'maybe', 'declined')),
    -- When they last chose `going`: their place in line.
    going_since timestamptz,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (event_id, occurrence, user_id),
    CHECK ((status = 'going') = (going_since IS NOT NULL))
);
CREATE INDEX event_rsvps_line_idx ON event_rsvps (event_id, occurrence, going_since)
    WHERE status = 'going';
CREATE INDEX event_rsvps_user_idx ON event_rsvps (user_id);

-- Event notifications: a waitlisted member got a place.
ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check;
ALTER TABLE notifications ADD CONSTRAINT notifications_kind_check
    CHECK (kind IN ('mention', 'event'));
ALTER TABLE notifications
    ADD COLUMN event_id uuid REFERENCES events(id) ON DELETE CASCADE,
    ADD COLUMN event_occurrence timestamptz;
CREATE INDEX notifications_event_idx ON notifications (event_id) WHERE event_id IS NOT NULL;

-- Leaving a community also drops the member's RSVPs to its events.
CREATE OR REPLACE FUNCTION muster_forget_reads() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM channel_reads r USING channels c
    WHERE r.user_id = OLD.user_id AND r.channel_id = c.id AND c.community_id = OLD.community_id;
    DELETE FROM notifications n USING channels c
    WHERE n.user_id = OLD.user_id AND n.channel_id = c.id AND c.community_id = OLD.community_id;
    DELETE FROM event_rsvps r USING events e, channels c
    WHERE r.user_id = OLD.user_id AND r.event_id = e.id AND e.channel_id = c.id
      AND c.community_id = OLD.community_id;
    RETURN OLD;
END
$$;
