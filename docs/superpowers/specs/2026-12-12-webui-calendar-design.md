# Web client: calendar and availability (PR 5b) — design

Second half of PR 5 (`2026-12-12-webui-polls-tasks-forms-design.md`), in the live-wiring series:
server-tagged ids `<origin>|<id>`, unwired services reject `not_available`, lists without an id
ask every signed-in server and name the ones that did not answer.

## Why

Calendar channels, RSVPs and scheduling are core to the communities Muster is for, and the
current screens show mock data built on a simpler model than the server's (one-off events with
`weekly`/`monthly`, one RSVP per event, availability by weekday). Testers need to plan an op the
way a member would.

## The server's model (API.md "Calendar", "Availability")

- An event is a **series**: `start` (first occurrence), `durationMinutes`, an IANA `timeZone`,
  `recurrence` `{ frequency daily|weekly|monthly, interval 1–99, until | count }` or `null`.
  Repeats keep the local time in that zone.
- `GET /events?from&to[&channel]` returns **occurrences** (≤ 100-day window) with counts,
  `waitlistCount`, `myRsvp` (`going|waitlisted|maybe|declined|null`), `myWaitlistPosition`.
- RSVP, the RSVP lists and attendance are **per occurrence**. Personal events have none.
- Availability belongs to a `scheduling` channel: UTC hours, counts only, ≤ 31-day window.

## Goals

- **Calendar panel** (a calendar channel, or the workspace calendar for all of them): month, week,
  day and agenda views load the shown range from every signed-in server (or the one channel);
  filter chips per calendar (each calendar channel by name, plus Personal); a display time zone.
- **Events**: create in a calendar channel I can post in, or as a personal event on a signed-in
  server; title, start (in the chosen time zone), duration, time zone (default: mine), repeats
  (never / daily / weekly / monthly, every N, ending never / on a day / after N times), location,
  participant limit, description. The host (or owner) edits and deletes; edits apply to the
  whole series, which the dialog says.
- **Details**: the selected occurrence with its time in my zone and the event's zone, RSVP
  (Going / Maybe / Can't go / withdraw; full → "Join waitlist", waitlisted shows my place),
  who is going, waiting, maybe, declined; after it starts, the host marks attendance; export the
  event to iCalendar.
- **Upcoming events** (overview): the next 14 days of occurrences.
- **Availability** (scheduling channel): a week of hours in local time, my hours toggleable, counts
  shaded against the member count, previous/next week, the three best hours, and "Schedule"
  opening the event dialog at that hour.
- Calendars refresh every 60 s while shown (no realtime events for calendars).

## Non-goals

Editing a single occurrence (the server has none); drag to create or move; availability drag
painting; reminders; permissions beyond owner/host (roles come with PR 7).

## Approach

Replace `CalendarEvent` with an occurrence model mirroring the server, and `CalendarService` with
the server's operations; rebuild `CalendarPanels.tsx` and `EventEditorDialog.tsx` on it, reusing
the month/week/day/agenda layout. Considered: keeping the old model and translating (loses
waitlists, per-occurrence RSVP and time zones — the things testers need to exercise).

## Left to the builder

Layout, copy, the time-zone list beyond "mine, UTC, the event's".
