import { useState } from 'react';
import { Megaphone, CheckCircle2, Circle, CircleDot, XCircle } from 'lucide-react';
import { useRooms } from '@/hooks/queries';
import { useSession } from '@/stores/sessionStore';
import { Button, Row, Section, Segmented } from '@/components/ui/primitives';

/**
 * Operation and objectives are local, client-side state in this foundation.
 * TODO(backend): an OperationsService (op phases, objectives, readiness) is not specified yet.
 */
type ObjectiveState = 'pending' | 'active' | 'done' | 'failed';
const NEXT: Record<ObjectiveState, ObjectiveState> = { pending: 'active', active: 'done', done: 'failed', failed: 'pending' };
const ICON = { pending: Circle, active: CircleDot, done: CheckCircle2, failed: XCircle };
const PHASES = ['Briefing', 'Staging', 'Transit', 'Execute', 'Extract', 'Debrief'] as const;

export function OperationPanel() {
  const rooms = useRooms('fleet-comms').data ?? [];
  const s = useSession();
  const [phase, setPhase] = useState<(typeof PHASES)[number]>('Transit');
  return (
    <div className="mu-panel mu-panel-scroll" style={{ padding: 12, gap: 12 }}>
      <div><div className="mu-section-label" style={{ padding: 0, color: 'var(--mu-accent)' }}>Active operation</div><h2 style={{ margin: 0, fontSize: 17 }}>Op Silent Anvil</h2><div style={{ fontSize: 12, color: 'var(--mu-text-2)' }}>Stanton → Pyro II · Commander: Rook</div></div>
      <Segmented label="Phase" value={phase} onChange={setPhase} options={PHASES.map((p) => ({ value: p, label: p }))} />
      <Section label="Squads">{rooms.filter((r) => !r.temporary).map((r) => <Row key={r.id} title={r.name} sub={r.participantIds[0] ? `Lead: ${r.participantIds[0]}` : 'No lead'} meta={`${r.participantIds.length}${r.limit ? `/${r.limit}` : ''}`} />)}</Section>
      <Button icon={Megaphone} variant={s.broadcasting ? 'primary' : undefined} aria-pressed={s.broadcasting} onClick={() => s.setBroadcast(!s.broadcasting)}>{s.broadcasting ? 'Broadcasting to every room · stop' : 'Commander broadcast to all rooms'}</Button>
    </div>
  );
}

export function ObjectivesPanel() {
  const [items, setItems] = useState([
    { id: 'o1', title: 'Rendezvous at Pyro Gateway', squad: 'All', state: 'done' as ObjectiveState },
    { id: 'o2', title: 'Escort Hull C convoy to Ruin Station', squad: 'Alpha', state: 'active' as ObjectiveState },
    { id: 'o3', title: 'Secure landing pad 3', squad: 'Bravo', state: 'active' as ObjectiveState },
    { id: 'o4', title: 'Exfil to Stanton', squad: 'All', state: 'pending' as ObjectiveState },
  ]);
  const [draft, setDraft] = useState('');
  return (
    <div className="mu-panel">
      <div className="mu-panel-scroll"><Section label="Click to advance status">{items.map((o) => { const I = ICON[o.state]; return <Row key={o.id} onClick={() => setItems(items.map((x) => (x.id === o.id ? { ...x, state: NEXT[x.state] } : x)))} leading={<I size={18} aria-hidden />} title={o.title} sub={`Assigned: ${o.squad}`} meta={o.state} />; })}</Section></div>
      <form style={{ display: 'flex', gap: 6, padding: 8, borderTop: '1px solid var(--mu-line)' }} onSubmit={(e) => { e.preventDefault(); if (draft.trim()) { setItems([...items, { id: crypto.randomUUID(), title: draft.trim(), squad: 'All', state: 'pending' }]); setDraft(''); } }}>
        <input className="mu-input" style={{ flex: 1 }} aria-label="New objective" placeholder="Add objective" value={draft} onChange={(e) => setDraft(e.target.value)} /><Button variant="primary" type="submit">Add</Button>
      </form>
    </div>
  );
}
