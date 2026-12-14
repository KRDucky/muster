-- Occurrence expansion starts at the window, not at the event's start.
--
-- 0029 bounded the occurrence indexes by the longest and shortest possible
-- step (a 25-hour day, a 31-day month), an error that grows with the
-- event's age: a daily event from 1900 listed in 2199 generated about 9,000
-- candidates. The bounds are now exact up to a constant:
--
-- * Daily and weekly: occurrence i is local start + i steps in `tz`, so its
--   UTC instant differs from `starts + i * step` only by the change in UTC
--   offset, never more than two days anywhere.
-- * Monthly: occurrence i falls in local month (start month + i * step), so
--   the indexes come from month numbers of the window's ends, widened by
--   two days for the same offset change.
--
-- Candidates now scale with the window. Results are unchanged: the same
-- candidates are filtered exactly as before.
CREATE OR REPLACE FUNCTION muster_event_occurrences(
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
                WHEN 'daily' THEN step * 86400
                WHEN 'weekly' THEN step * 604800
            END AS seconds,
            make_interval(mins => duration_minutes) AS length,
            interval '2 days' AS slack
    ),
    months AS (
        -- Month numbers (year * 12 + month) of local times in `tz`.
        SELECT
            extract(year FROM starts AT TIME ZONE tz)::bigint * 12
                + extract(month FROM starts AT TIME ZONE tz)::bigint AS first,
            extract(year FROM (from_ts - length - slack) AT TIME ZONE tz)::bigint * 12
                + extract(month FROM (from_ts - length - slack) AT TIME ZONE tz)::bigint AS low,
            extract(year FROM (to_ts + slack) AT TIME ZONE tz)::bigint * 12
                + extract(month FROM (to_ts + slack) AT TIME ZONE tz)::bigint AS high
        FROM rule
    ),
    bounds AS (
        SELECT
            greatest(0, CASE WHEN frequency = 'monthly'
                THEN floor((months.low - months.first)::numeric / step)::bigint
                ELSE floor(extract(epoch FROM (from_ts - length - slack - starts)) / seconds)::bigint
            END) AS lo,
            least(
                coalesce(max_count, 2147483647)::bigint - 1,
                CASE WHEN frequency = 'monthly'
                    THEN ceil((months.high - months.first)::numeric / step)::bigint
                    ELSE ceil(extract(epoch FROM (to_ts + slack - starts)) / seconds)::bigint
                END
            ) AS hi
        FROM rule, months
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
