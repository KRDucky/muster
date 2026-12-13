import { useState } from 'react';
import * as Tabs from '@radix-ui/react-tabs';
import { useQueryClient } from '@tanstack/react-query';
import { ArrowDown, ArrowUp, Copy, Trash2 } from 'lucide-react';
import type { Role } from '@/types/models';
import { services } from '@/services/container';
import { qk, useApplications, useCapabilities, useChannels, useCommunities, useModLog, useRoles, useUsers } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton, Row, Section } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { offersFeature } from '@/types/capabilities';
import { originOf } from '@/services/http/scopedId';
import { problemOf } from '@/lib/problem';
import { EmotesTab } from './EmotesTab';
import { IconPicker } from '@/features/communities/IconPicker';

/** Permission catalogue. TODO(backend): fetch from the server so new permissions appear without a client release. */
const PERMISSIONS: [group: string, items: [id: string, label: string][]][] = [
  ['General', [['channels.view', 'View channels'], ['community.manage', 'Manage community'], ['roles.manage', 'Manage roles'], ['channels.manage', 'Manage channels'], ['emotes.manage', 'Manage emotes']]],
  ['Members', [['members.kick', 'Kick members'], ['members.ban', 'Ban members'], ['members.nick', 'Manage nicknames'], ['applications.review', 'Review applications']]],
  ['Voice', [['voice.priority', 'Priority speaker'], ['voice.broadcast', 'Commander broadcast'], ['voice.whisper', 'Whisper'], ['voice.move', 'Move members']]],
];

const TABS = [['community', 'Community'], ['members', 'Members'], ['roles', 'Roles & permissions'], ['channels', 'Channels'], ['emotes', 'Emotes'], ['applications', 'Applications'], ['log', 'Moderation log'], ['templates', 'Templates'], ['danger', 'Ownership & deletion']] as const;

/** One management workspace with a section rail, instead of scattered settings dialogs. */
export function AdministrationPanel() {
  const communityId = useUi((s) => s.activeCommunityId);
  const community = useCommunities().data?.find((c) => c.id === communityId);
  const emotesOffered = offersFeature(useCapabilities(originOf(communityId ?? undefined)).data, 'emotes');
  return (
    <Tabs.Root defaultValue="community" orientation="vertical" className="mu-panel" style={{ flexDirection: 'row' }}>
      <Tabs.List aria-label="Administration sections" style={{ width: 200, flex: 'none', borderRight: '1px solid var(--mu-line)', background: 'var(--mu-bg-0)', padding: '8px 0', display: 'flex', flexDirection: 'column' }}>
        <div style={{ padding: '4px 12px 10px' }}><strong>{community?.name}</strong></div>
        {TABS.filter(([v]) => v !== 'emotes' || emotesOffered).map(([v, l]) => <Tabs.Trigger key={v} value={v} className="mu-row">{l}</Tabs.Trigger>)}
      </Tabs.List>
      <div className="mu-panel-scroll">
        <Tabs.Content value="community">{community && <Section label="Icon" note="Shown in the server list. Members see it; only those who manage the community can change it."><div style={{ padding: '10px 14px' }}><IconPicker target={{ communityId: community.id }} name={community.name} iconId={community.iconId} /></div></Section>}</Tabs.Content>
        <Tabs.Content value="members"><Members communityId={communityId} /></Tabs.Content>
        <Tabs.Content value="roles"><Roles communityId={communityId} /></Tabs.Content>
        <Tabs.Content value="channels"><Channels communityId={communityId} /></Tabs.Content>
        {emotesOffered && communityId && <Tabs.Content value="emotes"><EmotesTab communityId={communityId} /></Tabs.Content>}
        <Tabs.Content value="applications"><Applications communityId={communityId} /></Tabs.Content>
        <Tabs.Content value="log"><Log communityId={communityId} /></Tabs.Content>
        <Tabs.Content value="templates"><Templates communityId={communityId} /></Tabs.Content>
        <Tabs.Content value="danger"><Danger name={community?.name ?? ''} /></Tabs.Content>
      </div>
    </Tabs.Root>
  );
}

function Members({ communityId }: { communityId: string }) {
  const [q, setQ] = useState('');
  const users = useUsers(['rook', 'vesper', 'halcyon', 'mako', 'juno', 'tarn', 'ash', 'dagny']);
  const toast = useUi((s) => s.toast);
  return (
    <>
      <div style={{ padding: '10px 14px' }}><input className="mu-input" aria-label="Search members" placeholder="Search by name or nickname" value={q} onChange={(e) => setQ(e.target.value)} /></div>
      <QueryState query={users}>{(list) => <>{list.filter((u) => u.displayName.toLowerCase().includes(q.toLowerCase())).map((u) => (
        <Row key={u.id} leading={<Avatar name={u.displayName} presence={u.presence} />} title={u.displayName} sub={u.activity ?? u.presence} trailing={<>
          <ConfirmDialog trigger={<Button variant="danger">Kick</Button>} title={`Kick ${u.displayName}?`} body="They can rejoin with a new invite. This is recorded in the moderation log." confirmLabel="Kick member" onConfirm={async () => { await services().administration.kick(communityId, u.id, ''); toast(`${u.displayName} was kicked.`); }} />
          <ConfirmDialog trigger={<Button variant="danger">Ban</Button>} title={`Ban ${u.displayName}?`} body="They cannot rejoin from any account on this instance." confirmLabel="Ban member" requireText={u.displayName} onConfirm={async () => { await services().administration.ban(communityId, u.id, ''); toast(`${u.displayName} was banned.`); }} />
        </>} />
      ))}</>}</QueryState>
    </>
  );
}

function Roles({ communityId }: { communityId: string }) {
  const query = useRoles(communityId);
  const qc = useQueryClient();
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [refusal, setRefusal] = useState<string | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: qk.roles(communityId) });
  const save = async (r: Role) => { await services().administration.saveRole(r); await refresh(); };
  const move = async (roles: Role[], i: number, d: number) => { const a = roles.map((r) => r.id); const j = i + d; if (j < 0 || j >= a.length) return; [a[i], a[j]] = [a[j]!, a[i]!]; await services().administration.reorderRoles(communityId, a); await refresh(); };
  const remove = async (r: Role) => {
    setRefusal(null);
    try { await services().administration.deleteRole(communityId, r.id); setSelectedId(null); } catch (e) { setRefusal(problemOf(e)); }
    await refresh();
  };
  return (
    <QueryState query={query}>{(roles) => { const role = roles.find((r) => r.id === selectedId) ?? roles[0]; return (
      <div style={{ display: 'flex' }}>
        <div style={{ width: 240, borderRight: '1px solid var(--mu-line)' }}>
          <p style={{ margin: 0, padding: '8px 12px', fontSize: 11.5, color: 'var(--mu-text-3)' }}>Higher roles override lower ones.</p>
          {roles.map((r, i) => <Row key={r.id} selected={r.id === role?.id} onClick={() => { setSelectedId(r.id); setRefusal(null); }} leading={<span style={{ width: 10, height: 10, borderRadius: '50%', background: r.color }} />} title={r.name} sub={r.groupId ? 'Game-specific' : undefined} trailing={<><IconButton icon={ArrowUp} label={`Move ${r.name} up`} onClick={() => void move(roles, i, -1)} /><IconButton icon={ArrowDown} label={`Move ${r.name} down`} onClick={() => void move(roles, i, 1)} /></>} />)}
        </div>
        {role && <div style={{ flex: 1, padding: '10px 14px' }}>
          <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
            <input className="mu-input" aria-label="Role name" defaultValue={role.name} key={role.id} onBlur={(e) => void save({ ...role, name: e.target.value })} />
            <Button icon={Copy} onClick={() => void save({ ...role, id: crypto.randomUUID(), name: `${role.name} (copy)`, memberCount: 0, position: roles.length })}>Clone role</Button>
            {!role.isDefault && <ConfirmDialog trigger={<Button icon={Trash2} variant="danger">Delete role</Button>} title={`Delete ${role.name}?`}
              body="Its members lose it and the permissions it gives. This is recorded in the moderation log." confirmLabel={`Delete ${role.name}`} onConfirm={() => remove(role)} />}
          </div>
          {refusal && <p className="mu-error-text" role="alert">{refusal}</p>}
          {PERMISSIONS.map(([g, items]) => <Section key={g} label={g}>{items.map(([id, label]) => { const has = role.permissions.includes('*') || role.permissions.includes(id); return (
            <label key={id} className="mu-row" style={{ cursor: 'pointer' }}><span style={{ flex: 1 }}>{label}</span><input type="checkbox" checked={has} disabled={role.permissions.includes('*')} onChange={() => void save({ ...role, permissions: has ? role.permissions.filter((p) => p !== id) : [...role.permissions, id] })} /></label>
          ); })}</Section>)}
        </div>}
      </div>
    ); }}</QueryState>
  );
}

function Channels({ communityId }: { communityId: string }) {
  const query = useChannels(communityId);
  const qc = useQueryClient();
  const toggle = async (id: string, archived: boolean) => { await services().administration.archiveChannel(communityId, id, archived); await qc.invalidateQueries({ queryKey: qk.channels(communityId) }); await qc.invalidateQueries({ queryKey: qk.channel(id) }); };
  return <QueryState query={query}>{(list) => <>{list.map((c) => <Row key={c.id} title={`#${c.name}`} sub={c.archived ? 'Archived' : c.type} trailing={c.archived
    ? <Button variant="primary" onClick={() => void toggle(c.id, false)}>Restore</Button>
    : <ConfirmDialog destructive={false} trigger={<Button>Archive</Button>} title={`Archive #${c.name}?`} body="It becomes read-only and hidden from navigation. You can restore it any time." confirmLabel="Archive channel" onConfirm={() => toggle(c.id, true)} />} />)}</>}</QueryState>;
}

function Applications({ communityId }: { communityId: string }) {
  const query = useApplications(communityId);
  const qc = useQueryClient();
  const decide = async (id: string, d: 'approved' | 'denied') => { await services().administration.decideApplication(id, d); await qc.invalidateQueries({ queryKey: qk.applications(communityId) }); };
  return <QueryState query={query} isEmpty={(l) => !l.length} empty={{ title: 'No applications', body: 'New applications from the questionnaire appear here.' }}>{(list) => <div style={{ padding: 12, display: 'grid', gap: 10, gridTemplateColumns: 'repeat(auto-fill, minmax(300px, 1fr))' }}>{list.map((a) => (
    <article key={a.id} style={{ border: '1px solid var(--mu-line-2)', borderRadius: 5, padding: 12, display: 'grid', gap: 8 }}>
      <header style={{ display: 'flex', gap: 8, alignItems: 'center' }}><Avatar name={a.applicantName} size={28} /><strong style={{ flex: 1 }}>{a.applicantName}</strong><span className="mu-tag">{a.status}</span></header>
      {a.answers.map((x) => <div key={x.question} style={{ fontSize: 12 }}><div style={{ color: 'var(--mu-text-3)' }}>{x.question}</div>{x.answer}</div>)}
      {a.status === 'pending' && <div style={{ display: 'flex', gap: 6 }}><Button variant="primary" onClick={() => void decide(a.id, 'approved')}>Approve</Button><ConfirmDialog trigger={<Button variant="danger">Deny</Button>} title={`Deny ${a.applicantName}?`} body="They are notified and can reapply after 30 days." confirmLabel="Deny application" onConfirm={() => decide(a.id, 'denied')} /></div>}
    </article>
  ))}</div>}</QueryState>;
}

function Log({ communityId }: { communityId: string }) {
  const query = useModLog(communityId);
  return <QueryState query={query}>{(list) => <>{list.map((e) => <Row key={e.id} title={`${e.action} · ${e.target}`} sub={`${e.moderatorId} · ${e.reason}`} meta={new Date(e.at).toLocaleString()} />)}</>}</QueryState>;
}

function Templates({ communityId }: { communityId: string }) {
  const [url, setUrl] = useState('');
  const [result, setResult] = useState<string | null>(null);
  const qc = useQueryClient();
  return (
    <div style={{ padding: 14, display: 'grid', gap: 10, maxWidth: 640 }}>
      <h3 style={{ margin: 0 }}>Import a Discord server template</h3>
      <p style={{ margin: 0, color: 'var(--mu-text-2)' }}>Categories, channels and roles are converted. Messages and members are not imported.</p>
      <div style={{ display: 'flex', gap: 6 }}><input className="mu-input mu-mono" style={{ flex: 1 }} aria-label="Template link" placeholder="https://discord.new/…" value={url} onChange={(e) => setUrl(e.target.value)} /><Button variant="primary" onClick={async () => { try { const r = await services().administration.importDiscordTemplate(communityId, url); await qc.invalidateQueries({ queryKey: qk.groups(communityId) }); await qc.invalidateQueries({ queryKey: qk.channels(communityId) }); setResult(`Imported ${r.categories} categories, ${r.channels} channels and ${r.roles} roles.`); } catch (e) { setResult(problemOf(e)); } }}>Import</Button></div>
      {result && <output style={{ margin: 0 }}>{result}</output>}
    </div>
  );
}

function Danger({ name }: { name: string }) {
  const toast = useUi((s) => s.toast);
  return (
    <div style={{ padding: 14, display: 'grid', gap: 12, maxWidth: 640 }}>
      <ConfirmDialog trigger={<Button variant="danger">Transfer ownership…</Button>} title="Transfer ownership?" body="The new owner gets full control. Only they can transfer it back." confirmLabel="Transfer ownership" requireText={name} onConfirm={() => toast('Ownership transfer requested (mock).')} />
      <ConfirmDialog trigger={<Button variant="danger">Delete community…</Button>} title={`Delete ${name}?`} body="Deletes all groups, channels, documents and history on this server after 7 days." confirmLabel="Delete permanently" requireText={name} onConfirm={() => toast('Deletion scheduled in 7 days (mock).')} />
    </div>
  );
}
