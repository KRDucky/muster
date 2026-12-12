# Web client: calendar and availability — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Calendar channels, personal events, per-occurrence RSVPs with waitlists, attendance, export and scheduling availability work against the real server in the web client.

**Architecture:** A live `calendar` adapter (`services/http/calendar.ts`) mirrors the server's series/occurrence model; `features/calendar/*` is rebuilt on it.

**Tech Stack:** React 19, TanStack Query, vitest + Testing Library.

**Spec:** `docs/superpowers/specs/2026-12-12-webui-calendar-design.md`

## Global Constraints

- Ids tagged `<origin>|<id>`; calls go to the id's server; foreign ids `invalid_id` before any request.
- Event limits: title 1–200 one line; description ≤ 4000; location ≤ 200; `durationMinutes` 1–10080; `participantLimit` 1–10000 or null; recurrence `interval` 1–99, `count` 1–1000, not both `until` and `count`.
- `GET /events` window ≤ 100 days; availability window ≤ 31 days; availability `PUT` 1–168 hours, each a UTC hour start.
- Times sent with `Z`. Calendars refetch every 60 s while mounted.
- Commits `--no-gpg-sign`, ending `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Test command: `cd app && npm run -s typecheck && npx vitest run`.

## Review Focus

1. An event at 19:00 America/Chicago repeating weekly shows at the same local Chicago time after daylight saving ends (positions come from `occurrenceStart`, never computed locally).
2. RSVP to the second occurrence of a series changes that occurrence only.
3. A full event: choosing Going shows "waitlisted, place N" from the server's answer.
4. Creating an event from a time slot in "UTC" display zone starts at that UTC time.
5. One server down: the calendar shows the other server's events and names the missing one.

---

### Task 1: Live calendar service

**Files:** Create `services/http/calendar.ts` (+ test). Modify `types/models.ts`, `services/types.ts`, `createHttpServices.ts`, mocks (`mocks/data.ts`, `mockServices.ts`), `hooks/queries.ts`, `stores/uiStore.ts`.

**Interfaces — Produces:**
- `Recurrence = { frequency: 'daily'|'weekly'|'monthly'; interval: number; until: IsoDateTime|null; count: number|null } | null`
- `MyRsvp = 'going'|'waitlisted'|'maybe'|'declined'|null`; `RsvpChoice = 'going'|'maybe'|'declined'|null`
- `CalendarEvent` (an occurrence): `{ id; channelId: Id|null; communityId: Id|null; hostId: Id|null; title; description; location; start; durationMinutes; timeZone; recurrence: Recurrence; participantLimit: number|null; occurrenceStart; occurrenceEnd; goingCount; maybeCount; waitlistCount; myRsvp: MyRsvp; myWaitlistPosition: number|null }`
- `EventInput = { title; description; location; start; durationMinutes; timeZone; recurrence: Recurrence; participantLimit: number|null }`
- `CalendarService`: `listEvents(range: { from; to }, channelId?: Id): CalendarEvent[]` (no channel: every signed-in server, left-out `events`; truncated → onLeftOut not used, ignore); `createEvent(target: { channelId: Id } | { serverId: string }, input): void`; `updateEvent(id, patch: Partial<EventInput>): void`; `deleteEvent(id): void`; `setRsvp(id, occurrence, status: RsvpChoice): { myRsvp: MyRsvp; myWaitlistPosition: number|null }`; `listRsvps(id, occurrence): { going: Id[]; waitlist: Id[]; maybe: Id[]; declined: Id[] }`; `listAttendance(id, occurrence): Id[]`; `setAttendance(id, occurrence, userId, attended: boolean): void`; `exportIcs(ids: Id[]): string` (one server's ids only, else `invalid_id`); `getAvailability(channelId, from, to): { memberCount: number; slots: { hour: IsoDateTime; availableCount: number; mine: boolean }[] }`; `setAvailability(channelId, hours: IsoDateTime[], available: boolean): void`
- uiStore `selectedOccurrence: { eventId: Id; occurrence: IsoDateTime } | null` (replaces `selectedEventId`).
- queries: `useEvents(range, channelId?)` key `['events', from, to, channelId ?? 'all']`, refetch 60 s; `useAvailability(channelId, from, to)`; invalidate prefix `['events']`.

- [ ] Tests: occurrence parsing (ids tagged incl. channel, community, host; null for personal); `listEvents` sends `from`/`to` as given and `channel` untagged; merges servers and names the failed one; `createEvent` to `/channels/{id}/events` or `/events` on the server; recurrence and limit sent as given; RSVP body `{ occurrence, status }` and returned position; rsvps ids tagged; attendance `userId` untagged and refused from another server; export of ids from two servers refused; availability query and `{ hours, available }` body.
- [ ] RED, implement, GREEN. Commit `feat(web): calendar and availability from the server`.

### Task 2: Calendar views

**Files:** `features/calendar/CalendarPanels.tsx` (CalendarPanel), `dates.ts` (+ tests), `ChannelPanel.tsx` (pass channel).

- [ ] Tests: the month view asks the server for the grid's range; an occurrence appears on its `occurrenceStart` day in the display time zone (an event at 00:30Z shows on the previous day in America/Chicago); calendar chips per calendar channel name and Personal filter occurrences; a calendar channel panel asks for that channel only; left-out notice for a server that did not answer.
- [ ] RED, implement, GREEN. Commit `feat(web): calendar views over server occurrences`.

### Task 3: Event dialog

**Files:** `EventEditorDialog.tsx` (+ test).

- [ ] Tests: create in a chosen calendar channel with time zone, weekly every 2 until a day → `createEvent({ channelId }, { …, recurrence: { frequency: 'weekly', interval: 2, until, count: null } })`; personal on the chosen server; start typed in a non-local zone converts to the right UTC instant; edit sends only changed fields and says it changes every occurrence; delete asks then deletes; server field errors shown.
- [ ] RED, implement, GREEN. Commit `feat(web): create and edit events with time zones and repeats`.

### Task 4: Details, RSVP, attendance, export, upcoming

**Files:** `CalendarPanels.tsx` (EventDetailsPanel), `OverviewPanels.tsx` (UpcomingEventsPanel) (+ test).

- [ ] Tests: RSVP sends the occurrence; full event shows "Join waitlist" and after answering "Waitlisted — place 2"; withdraw sends null; who's going lists names; host after start marks a going member attended; personal event shows no RSVP; export downloads the server's file; upcoming lists the next 14 days.
- [ ] RED, implement, GREEN. Commit `feat(web): RSVPs, waitlists, attendance and export`.

### Task 5: Availability

**Files:** `CalendarPanels.tsx` (AvailabilityPanel → channel-based) (+ test).

- [ ] Tests: asks a 7-day window from the week start; a slot's UTC hour shows in local time; clicking my free hour sends `available: false` for that hour; counts out of `memberCount`; best hours listed; Schedule opens the dialog at that hour; workspace panel without a channel offers scheduling channels to pick.
- [ ] RED, implement, GREEN. Commit `feat(web): scheduling availability by the hour`.

### Task 6: Walkthrough

- [ ] Live: alice creates a weekly event with limit 1 in a calendar channel; bob takes the place; alice chooses Going → waitlisted place 1; bob declines → alice going; RSVP on the second occurrence independent; edit time zone; export .ics; personal event; scheduling channel: alice and bob mark hours, counts show 2, Schedule creates an event. Screenshots to `/mnt/tank/claude-vms/artifacts/muster-webui-calendar/`.
