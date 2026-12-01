import { Fragment as _Fragment, jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { Fragment, useMemo, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { ChevronLeft, ChevronRight, Download, Sparkles } from 'lucide-react';
import { services } from '@/services/container';
import { downloadText } from '@/lib/download';
import { qk, useAvailability, useEvents } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Button, Chip, IconButton, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { expandOccurrences, monthGrid } from './dates';
const CAL_COLOR = { Community: 'var(--mu-accent)', 'Star Citizen': 'oklch(0.74 0.11 250)', 'Arma Reforger': 'oklch(0.74 0.11 130)', 'Helldivers 2': 'oklch(0.8 0.12 85)', Blockhaus: 'oklch(0.74 0.1 165)', Personal: 'oklch(0.74 0.11 320)' };
const TIMEZONES = ['local', 'UTC', 'America/New_York', 'America/Los_Angeles', 'Asia/Tokyo'];
const fmtTime = (iso, tz) => new Date(iso).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', ...(tz === 'local' ? {} : { timeZone: tz }) });
/** Month / week / day / agenda over the aggregated personal + community calendars. */
export function CalendarPanel({ params, api }) {
    const query = useEvents();
    const [view, setView] = useState(params.calendarView ?? 'month');
    const [cursor, setCursor] = useState(new Date(2026, 11, 1));
    const [tz, setTz] = useState('local');
    const [hidden, setHidden] = useState(new Set());
    const selectEvent = (id) => useUi.getState().set({ selectedEventId: id });
    const changeView = (v) => { setView(v); api.updateParameters({ calendarView: v }); };
    const step = (dir) => { const d = new Date(cursor); if (view === 'month')
        d.setMonth(d.getMonth() + dir);
    else
        d.setDate(d.getDate() + dir * (view === 'day' ? 1 : 7)); setCursor(d); };
    return (_jsxs("div", { className: "mu-panel", children: [_jsxs("div", { role: "toolbar", "aria-label": "Calendar", style: { display: 'flex', flexWrap: 'wrap', gap: 6, alignItems: 'center', padding: '8px 10px', borderBottom: '1px solid var(--mu-line)' }, children: [_jsx(IconButton, { icon: ChevronLeft, label: "Previous", onClick: () => step(-1) }), _jsx(Button, { onClick: () => setCursor(new Date()), children: "Today" }), _jsx(IconButton, { icon: ChevronRight, label: "Next", onClick: () => step(1) }), _jsx("strong", { style: { margin: '0 6px' }, children: cursor.toLocaleDateString([], { month: 'long', year: 'numeric' }) }), _jsx("span", { style: { flex: 1 } }), _jsx(Segmented, { label: "View", value: view, onChange: changeView, options: [{ value: 'month', label: 'Month' }, { value: 'week', label: 'Week' }, { value: 'day', label: 'Day' }, { value: 'agenda', label: 'Agenda' }] }), _jsx("select", { className: "mu-input", "aria-label": "Time zone", value: tz, onChange: (e) => setTz(e.target.value), children: TIMEZONES.map((z) => _jsx("option", { value: z, children: z === 'local' ? 'Local time' : z }, z)) }), _jsx(IconButton, { icon: Download, label: "Export iCalendar (.ics)", onClick: async () => { const ics = await services().calendar.exportIcs((query.data ?? []).map((e) => e.id)); downloadText('muster-events.ics', ics, 'text/calendar'); } })] }), _jsx("div", { style: { display: 'flex', gap: 4, flexWrap: 'wrap', padding: '6px 10px', borderBottom: '1px solid var(--mu-line)' }, children: Object.keys(CAL_COLOR).map((c) => _jsxs(Chip, { pressed: !hidden.has(c), onClick: () => { const n = new Set(hidden); n.has(c) ? n.delete(c) : n.add(c); setHidden(n); }, children: [_jsx("span", { style: { display: 'inline-block', width: 8, height: 8, borderRadius: 2, background: CAL_COLOR[c], marginRight: 5 } }), c] }, c)) }), _jsx(QueryState, { query: query, children: (events) => {
                    const visible = events.filter((e) => !hidden.has(e.calendar));
                    if (view === 'agenda')
                        return _jsx(Agenda, { events: visible, from: cursor, tz: tz, onSelect: selectEvent });
                    if (view === 'month')
                        return _jsx(Month, { events: visible, cursor: cursor, tz: tz, onSelect: selectEvent });
                    return _jsx(Agenda, { events: visible, from: cursor, days: view === 'day' ? 1 : 7, tz: tz, onSelect: selectEvent });
                } })] }));
}
function Month({ events, cursor, tz, onSelect }) {
    const days = useMemo(() => monthGrid(cursor), [cursor]);
    return (_jsx("div", { role: "grid", "aria-label": "Month", style: { flex: 1, minHeight: 0, display: 'grid', gridTemplateColumns: 'repeat(7, minmax(0, 1fr))', gridTemplateRows: `repeat(${days.length / 7}, minmax(0, 1fr))` }, children: days.map(({ date, inMonth }) => {
            const evs = expandOccurrences(events, date);
            return (_jsxs("div", { role: "gridcell", style: { borderRight: '1px solid var(--mu-line)', borderBottom: '1px solid var(--mu-line)', padding: 4, minHeight: 0, overflow: 'hidden', background: inMonth ? undefined : 'var(--mu-bg-0)' }, children: [_jsx("span", { className: "mu-mono", style: { fontSize: 11.5, color: inMonth ? 'var(--mu-text)' : 'var(--mu-text-3)' }, children: date.getDate() }), evs.slice(0, 3).map((e) => _jsxs("button", { type: "button", onClick: () => onSelect(e.id), style: { display: 'block', width: '100%', marginTop: 2, padding: '1px 4px', border: 0, borderRadius: 3, background: 'var(--mu-bg-2)', boxShadow: `inset 2px 0 0 ${CAL_COLOR[e.calendar]}`, fontSize: 11, textAlign: 'left', whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis' }, children: [_jsx("span", { className: "mu-mono", style: { color: 'var(--mu-text-2)', fontSize: 10 }, children: fmtTime(e.start, tz) }), " ", e.title] }, e.id))] }, date.toISOString()));
        }) }));
}
function Agenda({ events, from, days = 21, tz, onSelect }) {
    const out = Array.from({ length: days }, (_, i) => { const d = new Date(from); d.setDate(from.getDate() + i); return { d, evs: expandOccurrences(events, d) }; }).filter((x) => x.evs.length);
    if (!out.length)
        return _jsx(StateMessage, { title: "Nothing scheduled", body: "No events in this range for the selected calendars." });
    return _jsx("div", { className: "mu-panel-scroll", children: out.map(({ d, evs }) => _jsx(Section, { label: d.toLocaleDateString([], { weekday: 'short', month: 'short', day: 'numeric' }), children: evs.map((e) => _jsx(Row, { onClick: () => onSelect(e.id), leading: _jsx("span", { style: { width: 3, alignSelf: 'stretch', borderRadius: 2, background: CAL_COLOR[e.calendar] } }), title: e.title, sub: `${e.calendar} · ${e.location}`, meta: fmtTime(e.start, tz) }, e.id)) }, d.toISOString())) });
}
export function EventDetailsPanel() {
    const query = useEvents();
    const qc = useQueryClient();
    const selected = useUi((s) => s.selectedEventId);
    const setRsvp = async (id, r) => { await services().calendar.setRsvp(id, r); await qc.invalidateQueries({ queryKey: qk.events }); };
    return (_jsx(QueryState, { query: query, children: (events) => {
            const e = events.find((x) => x.id === selected) ?? events[0];
            if (!e)
                return _jsx(StateMessage, { title: "No event selected", body: "Choose an event in the calendar." });
            const full = e.participantLimit !== null && e.goingCount >= e.participantLimit && e.myRsvp !== 'going';
            return (_jsxs("div", { className: "mu-panel mu-panel-scroll", style: { padding: 14, gap: 12 }, children: [_jsxs("div", { children: [_jsxs("div", { style: { fontSize: 11, fontWeight: 600, color: CAL_COLOR[e.calendar], textTransform: 'uppercase' }, children: [e.calendar, e.recurrence !== 'none' && ` · repeats ${e.recurrence}`] }), _jsx("h2", { style: { margin: '3px 0', fontSize: 18 }, children: e.title }), _jsxs("div", { style: { fontSize: 12.5, color: 'var(--mu-text-2)' }, children: [new Date(e.start).toLocaleString([], { dateStyle: 'full', timeStyle: 'short' }), " \u00B7 ", e.durationMinutes / 60, " h"] })] }), _jsx(Segmented, { label: "RSVP", value: e.myRsvp ?? 'none', onChange: (v) => void setRsvp(e.id, v === 'none' ? null : v), options: [{ value: 'going', label: full ? 'Full · waitlist' : 'Going' }, { value: 'maybe', label: 'Maybe' }, { value: 'declined', label: 'Can’t go' }] }), _jsxs("div", { style: { fontSize: 12 }, children: [e.goingCount, " going \u00B7 ", e.maybeCount, " maybe ", e.participantLimit && `· limit ${e.participantLimit}`] }), _jsx("p", { style: { margin: 0, color: 'var(--mu-text-2)' }, children: e.description }), _jsxs("dl", { style: { display: 'grid', gridTemplateColumns: 'auto 1fr', gap: '4px 12px', fontSize: 12, margin: 0 }, children: [_jsx("dt", { style: { color: 'var(--mu-text-3)' }, children: "Location" }), _jsx("dd", { style: { margin: 0 }, children: e.location }), TIMEZONES.map((z) => _jsxs(Fragment, { children: [_jsx("dt", { style: { color: 'var(--mu-text-3)' }, children: z === 'local' ? 'Your time' : z }), _jsx("dd", { className: "mu-mono", style: { margin: 0 }, children: fmtTime(e.start, z) })] }, z))] })] }));
        } }));
}
/** Scheduling: member availability heatmap with suggested slots that create calendar events. */
export function AvailabilityPanel() {
    const groupId = 'vgc-sc';
    const query = useAvailability(groupId);
    const qc = useQueryClient();
    const toast = useUi((s) => s.toast);
    return (_jsx("div", { className: "mu-panel mu-panel-scroll", style: { padding: 12 }, children: _jsx(QueryState, { query: query, children: (slots) => {
                const days = [...new Set(slots.map((s) => s.day))];
                const hours = [...new Set(slots.map((s) => s.hour))];
                const best = [...slots].sort((a, b) => b.availableCount - a.availableCount).slice(0, 3);
                return (_jsxs(_Fragment, { children: [_jsxs("div", { role: "grid", "aria-label": "Availability", style: { display: 'grid', gridTemplateColumns: `52px repeat(${days.length}, minmax(0, 1fr))`, gap: 2, fontSize: 10.5 }, children: [_jsx("span", {}), days.map((d) => _jsx("span", { style: { textAlign: 'center', color: 'var(--mu-text-3)' }, children: d }, d)), hours.map((h) => [_jsxs("span", { className: "mu-mono", style: { color: 'var(--mu-text-3)' }, children: [h, ":00"] }, `h${h}`), ...days.map((d) => {
                                        const s = slots.find((x) => x.day === d && x.hour === h);
                                        const a = 0.08 + (s.availableCount / s.memberCount) * 0.75;
                                        return _jsx("button", { type: "button", role: "gridcell", "aria-label": `${d} ${h}:00, ${s.availableCount} of ${s.memberCount} available${s.mine ? ', including you' : ''}`, "aria-pressed": s.mine, onClick: async () => { await services().calendar.toggleMyAvailability(groupId, d, h); await qc.invalidateQueries({ queryKey: qk.availability(groupId) }); }, style: { height: 24, borderRadius: 3, border: `1px solid ${s.mine ? 'var(--mu-text)' : 'transparent'}`, background: `oklch(var(--mu-accent-l) var(--mu-accent-c) var(--mu-h) / ${a.toFixed(2)})`, fontSize: 10 }, children: s.availableCount }, `${d}${h}`);
                                    })])] }), _jsx(Section, { label: "Suggested times", children: best.map((s) => _jsx(Row, { leading: _jsx(Sparkles, { size: 16, color: "var(--mu-accent)", "aria-hidden": true }), title: `${s.day} at ${s.hour}:00`, sub: `${s.availableCount} of ${s.memberCount} free`, trailing: _jsx(Button, { variant: "primary", onClick: async () => { await services().calendar.createEvent({ title: 'Fleet Week rehearsal', description: 'Scheduled from availability.', communityId: 'vgc', calendar: 'Star Citizen', start: new Date().toISOString(), durationMinutes: 120, recurrence: 'none', location: 'Fleet Comms', hostId: 'kestrel', participantLimit: 24 }); await qc.invalidateQueries({ queryKey: qk.events }); toast('Event created and invitations queued.'); }, children: "Schedule" }) }, `${s.day}${s.hour}`)) })] }));
            } }) }));
}
