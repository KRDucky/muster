import { useMemo, useState } from 'react';
import { Megaphone, Plus, RadioTower, Trash2, Users } from 'lucide-react';
import type { TransmitTarget, WhisperTarget } from '@/services/media';
import { findHotkeyConflicts } from '@/lib/hotkeys';
import { useRoles, useRooms } from '@/hooks/queries';
import { useSession } from '@/stores/sessionStore';
import { useSettings } from '@/stores/settingsStore';
import { useUi } from '@/stores/uiStore';
import { Button, IconButton, Row, Section } from '@/components/ui/primitives';
import { StateMessage } from '@/components/ui/QueryState';
import { HotkeyInput } from '@/components/ui/HotkeyInput';

type Kind = Exclude<WhisperTarget['kind'], 'current' | 'user'>;
const KIND_LABEL: Record<WhisperTarget['kind'], string> = { current: 'Current room', user: 'Person', room: 'Room', group: 'Room group', role: 'Role', broadcast: 'Commander broadcast' };

const describe = (t: WhisperTarget, names: Map<string, string>) =>
  t.kind === 'room' ? names.get(t.roomId) ?? t.roomId
    : t.kind === 'group' ? t.roomIds.map((r) => names.get(r) ?? r).join(' + ')
      : t.kind === 'role' ? names.get(t.roleId) ?? t.roleId
        : t.kind === 'broadcast' ? 'every room in the channel'
          : t.kind === 'user' ? names.get(t.userId) ?? t.userId : 'the room you are in';

/**
 * Tactical voice: saved transmission targets with hold-to-talk hotkeys.
 * Hold the button (or the hotkey, registered globally by useShortcuts) to talk to that target.
 * Native global hotkeys and live audio are simulated in the prototype.
 */
export function TransmitTargetsPanel() {
  const targets = useSettings((s) => s.transmitTargets);
  const setSettings = useSettings((s) => s.set);
  const session = useSession();
  const channelId = session.voice?.channelId ?? session.lastVoice?.channelId ?? 'fleet-comms';
  const rooms = useRooms(channelId).data ?? [];
  const roles = useRoles(useUi((s) => s.activeCommunityId)).data ?? [];
  const names = useMemo(() => new Map([...rooms.map((r) => [r.id, r.name] as const), ...roles.map((r) => [r.id, r.name] as const)]), [rooms, roles]);
  const conflicts = useMemo(() => findHotkeyConflicts([...targets, { label: 'Push-to-talk', hotkey: useSettings.getState().shortcuts.pushToTalk }]), [targets]);
  const [adding, setAdding] = useState<{ kind: Kind; value: string[] } | null>(null);
  const update = (next: TransmitTarget[]) => setSettings({ transmitTargets: next });

  const add = () => {
    if (!adding) return;
    const [first = ''] = adding.value;
    const target: WhisperTarget = adding.kind === 'room' ? { kind: 'room', roomId: first }
      : adding.kind === 'role' ? { kind: 'role', roleId: first }
        : adding.kind === 'broadcast' ? { kind: 'broadcast', channelId }
          : { kind: 'group', label: adding.value.map((v) => names.get(v) ?? v).join(' + '), roomIds: adding.value };
    update([...targets, { id: `tt-${crypto.randomUUID()}`, label: describe(target, names), target, hotkey: '' }]);
    setAdding(null);
  };

  return (
    <div className="mu-panel">
      {!session.voice && <p role="note" style={{ margin: 0, padding: '8px 12px', fontSize: 12, color: 'var(--mu-text-2)', borderBottom: '1px solid var(--mu-line)' }}>Join a voice room to transmit. Targets and hotkeys can be edited any time.</p>}
      {session.receiving && <p role="status" style={{ margin: 0, padding: '6px 12px', fontSize: 12, fontWeight: 600, background: session.receiving.kind === 'broadcast' ? 'oklch(0.8 0.12 80 / 0.18)' : 'var(--mu-accent-soft)' }}>{session.receiving.kind === 'broadcast' ? 'Broadcast' : 'Whisper'} from {session.receiving.fromUserId}</p>}
      <div className="mu-panel-scroll">
        {targets.length === 0 && <StateMessage title="No transmit targets" body="Add a room, role, room group or commander broadcast and bind a key to it." />}
        <Section label="Hold to talk">
          {targets.map((t) => {
            const active = session.activeTarget?.id === t.id;
            const Icon = t.target.kind === 'broadcast' ? Megaphone : t.target.kind === 'group' || t.target.kind === 'role' ? Users : RadioTower;
            return (
              <Row key={t.id} leading={<Icon size={16} aria-hidden color={active ? 'var(--mu-accent)' : undefined} />} title={t.label} sub={`${KIND_LABEL[t.target.kind]} · ${describe(t.target, names)}`}
                trailing={<span style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                  <HotkeyInput label={`Hotkey for ${t.label}`} value={t.hotkey} conflict={(conflicts.get(t.hotkey) ?? []).filter((l) => l !== t.label)} onChange={(hotkey) => update(targets.map((x) => (x.id === t.id ? { ...x, hotkey } : x)))} />
                  <Button variant={active ? 'primary' : undefined} disabled={!session.voice || session.muted} aria-pressed={active}
                    onPointerDown={(e) => { if (e.isPrimary && e.button === 0) session.beginTransmit(t); }} onPointerUp={() => session.endTransmit(t.id)} onPointerLeave={() => session.endTransmit(t.id)}
                    onPointerCancel={() => session.endTransmit(t.id)} onBlur={() => session.endTransmit(t.id)}
                    onKeyDown={(e) => { if (e.key === ' ' && !e.repeat) { e.preventDefault(); session.beginTransmit(t); } }} onKeyUp={(e) => { if (e.key === ' ') session.endTransmit(t.id); }}>
                    {active ? 'Transmitting' : 'Hold to talk'}
                  </Button>
                  <IconButton icon={Trash2} label={`Remove ${t.label}`} onClick={() => update(targets.filter((x) => x.id !== t.id))} />
                </span>} />
            );
          })}
        </Section>
      </div>
      <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center', padding: 8, borderTop: '1px solid var(--mu-line)' }}>
        {adding ? (
          <>
            <select className="mu-input" aria-label="Target type" value={adding.kind} onChange={(e) => setAdding({ kind: e.target.value as Kind, value: [] })}>
              {(['room', 'group', 'role', 'broadcast'] as const).map((k) => <option key={k} value={k}>{KIND_LABEL[k]}</option>)}
            </select>
            {adding.kind !== 'broadcast' && (
              <select className="mu-input" aria-label="Target" multiple={adding.kind === 'group'} value={adding.kind === 'group' ? adding.value : adding.value[0] ?? ''} onChange={(e) => setAdding({ ...adding, value: [...e.target.selectedOptions].map((o) => o.value) })}>
                {adding.kind !== 'group' && <option value="" disabled>Choose…</option>}
                {(adding.kind === 'role' ? roles : rooms).map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}
              </select>
            )}
            <Button variant="primary" disabled={adding.kind !== 'broadcast' && adding.value.length === 0} onClick={add}>Add</Button>
            <Button variant="ghost" onClick={() => setAdding(null)}>Cancel</Button>
          </>
        ) : <Button icon={Plus} onClick={() => setAdding({ kind: 'room', value: [] })}>Add target</Button>}
      </div>
    </div>
  );
}
