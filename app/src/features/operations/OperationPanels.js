import { jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useState } from 'react';
import { Megaphone, CheckCircle2, Circle, CircleDot, XCircle } from 'lucide-react';
import { useRooms } from '@/hooks/queries';
import { useSession } from '@/stores/sessionStore';
import { Button, Row, Section, Segmented } from '@/components/ui/primitives';
const NEXT = { pending: 'active', active: 'done', done: 'failed', failed: 'pending' };
const ICON = { pending: Circle, active: CircleDot, done: CheckCircle2, failed: XCircle };
const PHASES = ['Briefing', 'Staging', 'Transit', 'Execute', 'Extract', 'Debrief'];
export function OperationPanel() {
    const rooms = useRooms('fleet-comms').data ?? [];
    const s = useSession();
    const [phase, setPhase] = useState('Transit');
    return (_jsxs("div", { className: "mu-panel mu-panel-scroll", style: { padding: 12, gap: 12 }, children: [_jsxs("div", { children: [_jsx("div", { className: "mu-section-label", style: { padding: 0, color: 'var(--mu-accent)' }, children: "Active operation" }), _jsx("h2", { style: { margin: 0, fontSize: 17 }, children: "Op Silent Anvil" }), _jsx("div", { style: { fontSize: 12, color: 'var(--mu-text-2)' }, children: "Stanton \u2192 Pyro II \u00B7 Commander: Rook" })] }), _jsx(Segmented, { label: "Phase", value: phase, onChange: setPhase, options: PHASES.map((p) => ({ value: p, label: p })) }), _jsx(Section, { label: "Squads", children: rooms.filter((r) => !r.temporary).map((r) => _jsx(Row, { title: r.name, sub: r.participantIds[0] ? `Lead: ${r.participantIds[0]}` : 'No lead', meta: `${r.participantIds.length}${r.limit ? `/${r.limit}` : ''}` }, r.id)) }), _jsx(Button, { icon: Megaphone, variant: s.broadcasting ? 'primary' : undefined, "aria-pressed": s.broadcasting, onClick: () => s.setBroadcast(!s.broadcasting), children: s.broadcasting ? 'Broadcasting to every room · stop' : 'Commander broadcast to all rooms' })] }));
}
export function ObjectivesPanel() {
    const [items, setItems] = useState([
        { id: 'o1', title: 'Rendezvous at Pyro Gateway', squad: 'All', state: 'done' },
        { id: 'o2', title: 'Escort Hull C convoy to Ruin Station', squad: 'Alpha', state: 'active' },
        { id: 'o3', title: 'Secure landing pad 3', squad: 'Bravo', state: 'active' },
        { id: 'o4', title: 'Exfil to Stanton', squad: 'All', state: 'pending' },
    ]);
    const [draft, setDraft] = useState('');
    return (_jsxs("div", { className: "mu-panel", children: [_jsx("div", { className: "mu-panel-scroll", children: _jsx(Section, { label: "Click to advance status", children: items.map((o) => { const I = ICON[o.state]; return _jsx(Row, { onClick: () => setItems(items.map((x) => (x.id === o.id ? { ...x, state: NEXT[x.state] } : x))), leading: _jsx(I, { size: 18, "aria-hidden": true }), title: o.title, sub: `Assigned: ${o.squad}`, meta: o.state }, o.id); }) }) }), _jsxs("form", { style: { display: 'flex', gap: 6, padding: 8, borderTop: '1px solid var(--mu-line)' }, onSubmit: (e) => { e.preventDefault(); if (draft.trim()) {
                    setItems([...items, { id: crypto.randomUUID(), title: draft.trim(), squad: 'All', state: 'pending' }]);
                    setDraft('');
                } }, children: [_jsx("input", { className: "mu-input", style: { flex: 1 }, "aria-label": "New objective", placeholder: "Add objective", value: draft, onChange: (e) => setDraft(e.target.value) }), _jsx(Button, { variant: "primary", type: "submit", children: "Add" })] })] }));
}
