import { useRef, useState } from 'react';
import * as Tabs from '@radix-ui/react-tabs';
import { useQueryClient } from '@tanstack/react-query';
import { ArrowDown, ArrowUp, Copy, Plus, Trash2 } from 'lucide-react';
import type { Community, Role } from '@/types/models';
import { VOICE_PROFILES, type VoiceProfileId } from '@/services/media';
import { can } from '@/lib/permissions';
import { profileLabel } from '@/lib/voiceQuality';
import { services } from '@/services/container';
import { qk, useApplications, useCapabilities, useChannels, useCommunities, useModLog, useMyPermissions, usePermissionCatalogue, useRoles, useUsers } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton, Row, Section } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { offersFeature } from '@/types/capabilities';
import { originOf } from '@/services/http/scopedId';
import { problemOf } from '@/lib/problem';
import { EmotesTab } from './EmotesTab';
import { IconPicker } from '@/features/communities/IconPicker';

const TABS = [['community', 'Community'], ['members', 'Members'], ['roles', 'Roles & permissions'], ['channels', 'Channels'], ['emotes', 'Emotes'], ['applications', 'Applications'], ['log', 'Moderation log'], ['templates', 'Templates'], ['danger', 'Ownership & deletion']] as const;

/** The community's voice quality limit: the most any member may send in its voice and stream channels. */
function CommunityVoice({ community }: { community: Community }) {
  const qc = useQueryClient();
  const canManage = can(useMyPermissions(community.id).data, 'community.manage');
  const ceiling = useCapabilities(community.instanceId).data?.limits.maxAudioKbps;
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const choose = async (preset: VoiceProfileId) => {
    setSaving(true); setError(null);
    try {
      await services().communities.setVoiceQuality(community.id, preset);
      await qc.invalidateQueries({ queryKey: qk.communities });
    } catch (e) { setError(problemOf(e)); } finally { setSaving(false); }
  };
  return (
    <Section label="Voice" note="Members can pick any quality up to this. Voice and stream channels can set their own.">
      <div style={{ padding: '10px 14px', display: 'grid', gap: 6 }}>
        <label style={{ display: 'flex', alignItems: 'center', gap: 12 }}>
          <span style={{ flex: 1 }}>Voice quality limit</span>
          <select className="mu-input" aria-label="Voice quality limit" value={community.voiceQuality} disabled={!canManage || saving} onChange={(e) => void choose(e.target.value as VoiceProfileId)}>
            {VOICE_PROFILES.map((p) => { const above = ceiling !== undefined && p.kbps > ceiling; return <option key={p.id} value={p.id} disabled={above}>{profileLabel(p.id)}{above ? " (above this server's ceiling)" : ''}</option>; })}
          </select>
        </label>
        {error && <p role="alert" className="mu-error-text" style={{ fontSize: 12, margin: 0 }}>{error}</p>}
      </div>
    </Section>
  );
}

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
        <Tabs.Content value="community">{community && <>
          <Section label="Icon" note="Shown in the server list. Members see it; only those who manage the community can change it."><div style={{ padding: '10px 14px' }}><IconPicker target={{ communityId: community.id }} name={community.name} iconId={community.iconId} /></div></Section>
          <CommunityVoice community={community} />
        </>}</Tabs.Content>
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
  const catalogueQuery = usePermissionCatalogue(communityId);
  const catalogue = catalogueQuery.data ?? [];
  const qc = useQueryClient();
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [refusal, setRefusal] = useState<string | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: qk.roles(communityId) });
  /** Changes run one at a time, in the order made, so a quick second change cannot undo the first. */
  const queue = useRef<Promise<void>>(Promise.resolve());
  /** Runs one change after the ones before it; the server's refusal shows under the editor. */
  const run = (work: () => Promise<Role | void>) => {
    const next = queue.current.then(async () => {
      setRefusal(null);
      try { const role = await work(); if (role) setSelectedId(role.id); } catch (e) { setRefusal(problemOf(e)); }
      await refresh();
    });
    queue.current = next;
    return next;
  };
  type Change = Partial<Pick<Role, 'name' | 'color' | 'permissions' | 'position'>>;
  /**
   * Saving sends the whole role, so it starts from the role as the server has it now, not as this
   * screen last showed it: earlier changes, here or by another admin, are kept.
   */
  const update = (id: string, change: (now: Role) => Change) => run(async () => {
    const now = (await services().administration.listRoles(communityId)).find((x) => x.id === id);
    if (!now) throw new Error('That role was deleted.');
    const next = { ...now, ...change(now) };
    return services().administration.updateRole(communityId, id, { name: next.name, color: next.color, permissions: next.permissions, position: next.position });
  });
  return (
    <QueryState query={query}>{(list) => {
      // Highest first: higher roles outrank lower ones; the default role is last.
      const roles = [...list].sort((a, b) => b.position - a.position);
      const top = roles[0]?.position ?? 0;
      const role = roles.find((r) => r.id === selectedId) ?? roles[0];
      const offered = catalogue.filter((p) => !role?.groupId || p.channelScoped);
      return (
      <div style={{ display: 'flex' }}>
        <div style={{ width: 240, borderRight: '1px solid var(--mu-line)' }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 6, padding: '8px 12px' }}>
            <p style={{ margin: 0, flex: 1, fontSize: 11.5, color: 'var(--mu-text-3)' }}>Higher roles outrank lower ones.</p>
            <Button icon={Plus} onClick={() => void run(() => services().administration.createRole(communityId, { name: 'New role', color: '', permissions: [] }))}>New role</Button>
          </div>
          {roles.map((r) => <Row key={r.id} selected={r.id === role?.id} onClick={() => { setSelectedId(r.id); setRefusal(null); }} leading={<span style={{ width: 10, height: 10, borderRadius: '50%', background: r.color }} />} title={r.name}
            sub={r.isDefault ? 'Everyone' : r.groupId ? 'Game-specific' : undefined}
            trailing={r.isDefault ? null : <>
              {r.position < top && <IconButton icon={ArrowUp} label={`Move ${r.name} up`} onClick={() => void update(r.id, (now) => ({ position: now.position + 1 }))} />}
              {r.position > 1 && <IconButton icon={ArrowDown} label={`Move ${r.name} down`} onClick={() => void update(r.id, (now) => ({ position: now.position - 1 }))} />}
            </>} />)}
        </div>
        {role && <div style={{ flex: 1, padding: '10px 14px' }}>
          <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
            <input type="color" aria-label="Role colour" value={/^#[0-9a-f]{6}$/i.test(role.color) ? role.color : '#888888'} onChange={(e) => { const color = e.target.value; void update(role.id, () => ({ color })); }} />
            <input className="mu-input" aria-label="Role name" defaultValue={role.name} key={`${role.id}:${role.name}`} onBlur={(e) => { const name = e.target.value.trim(); if (name !== role.name) void update(role.id, () => ({ name })); }} />
            <Button icon={Copy} onClick={() => void run(() => services().administration.cloneRole(communityId, role.id))}>Clone role</Button>
            {!role.isDefault && <ConfirmDialog trigger={<Button icon={Trash2} variant="danger">Delete role</Button>} title={`Delete ${role.name}?`}
              body="Its members lose it and the permissions it gives. This is recorded in the moderation log." confirmLabel={`Delete ${role.name}`} onConfirm={() => run(async () => { await services().administration.deleteRole(communityId, role.id); setSelectedId(null); })} />}
          </div>
          {refusal && <p className="mu-error-text" role="alert">{refusal}</p>}
          {role.groupId && <p style={{ fontSize: 12, color: 'var(--mu-text-3)' }}>A game-specific role applies only inside its game group, so it holds channel permissions only.</p>}
          {catalogueQuery.isPending && <p style={{ fontSize: 12, color: 'var(--mu-text-3)' }}>Loading permissions…</p>}
          {catalogueQuery.isError && <p className="mu-error-text" role="alert">Couldn't load the permissions: {problemOf(catalogueQuery.error)} <Button onClick={() => void catalogueQuery.refetch()}>Retry</Button></p>}
          <Section label="Permissions">{offered.map((p) => { const has = role.permissions.includes('*') || role.permissions.includes(p.name); return (
            <label key={p.name} className="mu-row" style={{ cursor: 'pointer' }}>
              <span style={{ flex: 1 }}>{p.description}<span className="mu-mono" style={{ marginLeft: 6, fontSize: 11, color: 'var(--mu-text-3)' }}>{p.name}</span></span>
              <input type="checkbox" checked={has} disabled={role.permissions.includes('*')} onChange={(e) => { const on = e.target.checked; void update(role.id, (now) => ({ permissions: on ? [...new Set([...now.permissions, p.name])] : now.permissions.filter((x) => x !== p.name) })); }} />
            </label>
          ); })}</Section>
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
