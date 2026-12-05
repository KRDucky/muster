-- Calendar events (Backend 08): community events in `calendar` channels and
-- personal events, with optional repetition (Weft decision "Backend 08:
-- recurrence, RSVP limits and XP/levels").
--
-- An event is a series: its first occurrence (`starts_at`), its length, and
-- optionally a rule repeating it every `repeat_interval` days, weeks or
-- months, until a time or for a number of occurrences. Occurrences are
-- computed in the event's IANA time zone, so a 19:00 event stays at 19:00
-- local time across daylight-saving changes.

CREATE TABLE events (
    id uuid PRIMARY KEY,
    -- Community events belong to a calendar channel; personal events have
    -- none and belong to `owner_id` alone.
    channel_id uuid REFERENCES channels(id) ON DELETE CASCADE,
    owner_id uuid REFERENCES users(id) ON DELETE CASCADE,
    host_id uuid REFERENCES users(id) ON DELETE SET NULL,
    title text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 200),
    description text NOT NULL DEFAULT '' CHECK (char_length(description) <= 4000),
    location text NOT NULL DEFAULT '' CHECK (char_length(location) <= 200),
    starts_at timestamptz NOT NULL,
    duration_minutes integer NOT NULL CHECK (duration_minutes BETWEEN 1 AND 10080),
    time_zone text NOT NULL CHECK (char_length(time_zone) BETWEEN 1 AND 64),
    repeat_frequency text CHECK (repeat_frequency IN ('daily', 'weekly', 'monthly')),
    repeat_interval integer NOT NULL DEFAULT 1 CHECK (repeat_interval BETWEEN 1 AND 99),
    repeat_until timestamptz,
    repeat_count integer CHECK (repeat_count BETWEEN 1 AND 1000),
    participant_limit integer CHECK (participant_limit BETWEEN 1 AND 10000),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CHECK ((channel_id IS NULL) = (owner_id IS NOT NULL)),
    -- An end needs a rule, and a rule ends at most one way.
    CHECK (repeat_frequency IS NOT NULL OR (repeat_until IS NULL AND repeat_count IS NULL)),
    CHECK (repeat_until IS NULL OR repeat_count IS NULL),
    CHECK (repeat_until IS NULL OR repeat_until >= starts_at)
);
CREATE INDEX events_channel_idx ON events (channel_id, starts_at) WHERE channel_id IS NOT NULL;
CREATE INDEX events_owner_idx ON events (owner_id, starts_at) WHERE owner_id IS NOT NULL;

-- Starts of the occurrences of a series that overlap [from_ts, to_ts).
--
-- Occurrence i starts at (local start + i * step) in `tz`, computed from the
-- first occurrence each time, so monthly events on the 31st fall on the last
-- day of shorter months without drifting. Only indexes that can reach the
-- window are generated: `lo` uses the longest possible step (31-day months,
-- a 25-hour day) so it never skips an occurrence, `hi` the shortest.
CREATE FUNCTION muster_event_occurrences(
    starts timestamptz,
    tz text,
    frequency text,
    step integer,
    until timestamptz,
    max_count integer,
    duration_minutes integer,
    from_ts timestamptz,
    to_ts timestamptz
) RETURNS SETOF timestamptz
LANGUAGE sql STABLE AS $$
    WITH rule AS (
        SELECT
            CASE frequency
                WHEN 'daily' THEN make_interval(days => step)
                WHEN 'weekly' THEN make_interval(weeks => step)
                WHEN 'monthly' THEN make_interval(months => step)
            END AS every,
            CASE frequency
                WHEN 'daily' THEN step * 86400 + 3600
                WHEN 'weekly' THEN step * 604800 + 3600
                WHEN 'monthly' THEN step * 31 * 86400 + 3600
            END AS longest,
            CASE frequency
                WHEN 'daily' THEN step * 86400 - 3600
                WHEN 'weekly' THEN step * 604800 - 3600
                WHEN 'monthly' THEN step * 28 * 86400 - 3600
            END AS shortest,
            make_interval(mins => duration_minutes) AS length
    ),
    bounds AS (
        SELECT
            greatest(0, floor(extract(epoch FROM (from_ts - length - starts)) / longest)::bigint - 1) AS lo,
            least(
                coalesce(max_count, 2147483647)::bigint - 1,
                ceil(extract(epoch FROM (to_ts - starts)) / shortest)::bigint + 1
            ) AS hi
        FROM rule
        WHERE frequency IS NOT NULL
    ),
    candidates AS (
        SELECT starts AS at FROM rule WHERE frequency IS NULL
        UNION ALL
        -- The first occurrence is `starts` itself, even in an hour that
        -- daylight saving makes ambiguous.
        SELECT CASE WHEN i = 0 THEN starts
                    ELSE ((starts AT TIME ZONE tz) + i * rule.every) AT TIME ZONE tz END
        FROM rule, bounds, generate_series(bounds.lo, bounds.hi) AS i
    )
    SELECT at FROM candidates, rule
    WHERE at < to_ts
      AND at + rule.length > from_ts
      AND (until IS NULL OR at <= until)
    ORDER BY at
$$;
