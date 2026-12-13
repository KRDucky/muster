import { useState, type FormEvent, type ReactNode } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { Plus } from 'lucide-react';
import type { Category, Channel, ChannelType, Community, GameGroup, Id } from '@/types/models';
import { CHANNEL_TYPES } from '@/types/models';
import { isChannelAvailable, type ServerCapabilities } from '@/types/capabilities';
import { services } from '@/services/container';
import { toProblem } from '@/services/http/serverAccess';
import type { ApiProblem } from '@/services/types';
import { qk } from '@/hooks/queries';
import { useShell } from '@/stores/shellStore';
import { Button, IconButton } from '@/components/ui/primitives';
import { Field } from '@/components/ui/Field';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { CHANNEL_TYPE_META } from '@/features/channels/channelTypes';
import { openChannel } from '@/features/workspaces/actions';
import { Problem, Shell } from './CommunityDialogs';
import { IconPicker } from './IconPicker';

interface DialogProps { open: boolean; onOpenChange: (open: boolean) => void }

/**
 * Only the owner sees structure controls: the server has no "what may I do here" route, and roles
 * cannot be given from the web client yet (design 2026-12-11 community structure). The server decides anyway.
 */
export const canManageStructure = (community: Community | undefined) => community?.myRole === 'Owner';

/** Types the web client can open live today; the rest are offered once their screens are wired. */
const OPENABLE = new Set<ChannelType>(['text', 'announcement', 'forum', 'media', 'poll', 'list', 'form', 'application', 'calendar', 'scheduling', 'welcome', 'rules', 'documents', 'blog']);
const COMMUNITY_TYPES = CHANNEL_TYPES.filter((t) => t !== 'dm' && t !== 'group-dm');
const isPseudo = (id: Id) => id.endsWith('#uncategorized');
const realCategories = (group: GameGroup | undefined): Category[] => (group?.categories ?? []).filter((c) => !isPseudo(c.id));

/** Runs one structure change: busy state, the server's refusal, and a fresh navigator afterwards. */
function useChange(communityId: Id, shown: string[]) {
  const qc = useQueryClient();
  const [problem, setProblem] = useState<ApiProblem | null>(null);
  const [busy, setBusy] = useState(false);
  const run = async <T,>(change: () => Promise<T>): Promise<T | undefined> => {
    setBusy(true);
    setProblem(null);
    try {
      const result = await change();
      await Promise.all([qc.invalidateQueries({ queryKey: qk.groups(communityId) }), qc.invalidateQueries({ queryKey: qk.channels(communityId) })]);
      return result;
    } catch (error) {
      setProblem(toProblem(error, communityId.split('|')[0]));
      return undefined;
    } finally {
      setBusy(false);
    }
  };
  const field = (name: string) => problem?.fields?.[name] ?? null;
  // Field errors no field on this form shows (position, template, type…) still reach the user.
  const unshown = Object.entries(problem?.fields ?? {}).filter(([key]) => !shown.includes(key)).map(([, text]) => text);
  const general = problem && (!problem.fields || unshown.length)
    ? <Problem>{problem.fields ? unshown.join(' ') : problem.message}</Problem> : null;
  return { run, busy, field, general, reset: () => setProblem(null) };
}

function Actions({ busy, label, busyLabel, onCancel, children }: { busy: boolean; label: string; busyLabel: string; onCancel: () => void; children?: ReactNode }) {
  return (
    <div style={{ display: 'flex', gap: 6, justifyContent: 'flex-end', alignItems: 'center' }}>
      {children}<span style={{ flex: 1 }} />
      <Button type="button" onClick={onCancel}>Cancel</Button>
      <Button type="submit" variant="primary" disabled={busy}>{busy ? busyLabel : label}</Button>
    </div>
  );
}

function Select({ label, value, onChange, children }: { label: string; value: string; onChange: (v: string) => void; children: ReactNode }) {
  return (
    <label style={{ display: 'grid', gap: 3, fontSize: 12 }}>{label}
      <select className="mu-input" value={value} onChange={(e) => onChange(e.target.value)}>{children}</select>
    </label>
  );
}

const PlaceSelect = ({ groups, value, onChange }: { groups: GameGroup[]; value: Id; onChange: (v: Id) => void }) => (
  <Select label="Place" value={value} onChange={onChange}>
    {groups.map((g) => <option key={g.id} value={g.id}>{g.game ? `${g.name} (${g.game})` : g.name}</option>)}
  </Select>
);

const CategorySelect = ({ group, value, onChange }: { group: GameGroup | undefined; value: Id | ''; onChange: (v: Id | '') => void }) => (
  <Select label="Category" value={value} onChange={onChange}>
    <option value="">No category</option>
    {realCategories(group).map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
  </Select>
);

export function NewChannelDialog({ community, groups, caps, open, onOpenChange, initial }: DialogProps & { community: Community; groups: GameGroup[]; caps: ServerCapabilities | undefined; initial?: { type?: ChannelType; groupId?: Id; categoryId?: Id } }) {
  const [name, setName] = useState('');
  const [type, setType] = useState<ChannelType>(initial?.type ?? 'text');
  const [place, setPlace] = useState<Id>(initial?.groupId ?? groups[0]?.id ?? '');
  const [category, setCategory] = useState<Id | ''>(initial?.categoryId ?? '');
  const change = useChange(community.id, ['name', 'categoryId']);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const created = await change.run(() => services().communities.createChannel(community.id, { name, type, groupId: place, categoryId: category || null }));
    if (!created) return;
    onOpenChange(false);
    setName('');
    if (OPENABLE.has(created.type ?? type)) openChannel(created.id);
  };
  return (
    <Shell title="New channel" open={open} onOpenChange={onOpenChange}>
      <form onSubmit={submit} style={{ display: 'grid', gap: 10 }}>
        <Field label="Name" required maxLength={80} value={name} error={change.field('name')} onChange={(e) => setName(e.target.value)} />
        <Select label="Type" value={type} onChange={(v) => setType(v as ChannelType)}>
          {COMMUNITY_TYPES.filter((t) => isChannelAvailable(caps, t)).map((t) => (
            <option key={t} value={t} disabled={!OPENABLE.has(t)}>{OPENABLE.has(t) ? CHANNEL_TYPE_META[t].label : `${CHANNEL_TYPE_META[t].label} — coming to the web client`}</option>
          ))}
        </Select>
        <PlaceSelect groups={groups} value={place} onChange={(v) => { setPlace(v); setCategory(''); }} />
        <CategorySelect group={groups.find((g) => g.id === place)} value={category} onChange={setCategory} />
        {change.field('categoryId') && <Problem>{change.field('categoryId')}</Problem>}
        {change.general}
        <Actions busy={change.busy} label="Create channel" busyLabel="Creating…" onCancel={() => onOpenChange(false)} />
      </form>
    </Shell>
  );
}

export function NewCategoryDialog({ community, groups, open, onOpenChange, initialGroupId }: DialogProps & { community: Community; groups: GameGroup[]; initialGroupId?: Id }) {
  const [name, setName] = useState('');
  const [place, setPlace] = useState<Id>(initialGroupId ?? groups[0]?.id ?? '');
  const change = useChange(community.id, ['name']);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (await change.run(() => services().communities.createCategory(community.id, { name, groupId: place }))) { onOpenChange(false); setName(''); }
  };
  return (
    <Shell title="New category" open={open} onOpenChange={onOpenChange}>
      <form onSubmit={submit} style={{ display: 'grid', gap: 10 }}>
        <Field label="Name" required maxLength={40} value={name} error={change.field('name')} onChange={(e) => setName(e.target.value)} />
        <PlaceSelect groups={groups} value={place} onChange={setPlace} />
        {change.general}
        <Actions busy={change.busy} label="Create category" busyLabel="Creating…" onCancel={() => onOpenChange(false)} />
      </form>
    </Shell>
  );
}

export function NewGroupDialog({ community, open, onOpenChange }: DialogProps & { community: Community }) {
  const [form, setForm] = useState({ name: '', game: '' });
  const change = useChange(community.id, ['name', 'game']);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const made = await change.run(() => services().communities.createGroup(community.id, { name: form.name, game: form.game.trim() || null }));
    if (!made) return;
    // The new group is the one shown next, as Guilded switches to it.
    useShell.getState().rememberGroup(community.id, made.id);
    onOpenChange(false);
    setForm({ name: '', game: '' });
  };
  return (
    <Shell title="New game group" open={open} onOpenChange={onOpenChange}>
      <form onSubmit={submit} style={{ display: 'grid', gap: 10 }}>
        <Field label="Name" required value={form.name} error={change.field('name')} onChange={(e) => setForm({ ...form, name: e.target.value })} />
        <Field label="Game" hint="Optional, e.g. Star Citizen." value={form.game} error={change.field('game')} onChange={(e) => setForm({ ...form, game: e.target.value })} />
        {change.general}
        <Actions busy={change.busy} label="Create group" busyLabel="Creating…" onCancel={() => onOpenChange(false)} />
      </form>
    </Shell>
  );
}

export function ImportTemplateDialog({ community, open, onOpenChange }: DialogProps & { community: Community }) {
  const [url, setUrl] = useState('');
  const [result, setResult] = useState<string | null>(null);
  const change = useChange(community.id, ['url']);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const r = await change.run(() => services().administration.importDiscordTemplate(community.id, url));
    if (r) setResult(`Imported ${r.categories} categories, ${r.channels} channels and ${r.roles} roles.`);
  };
  return (
    <Shell title="Import a Discord template" open={open} onOpenChange={(o) => { onOpenChange(o); if (!o) setResult(null); }}>
      <form onSubmit={submit} style={{ display: 'grid', gap: 10 }}>
        <p style={{ margin: 0, fontSize: 12, color: 'var(--mu-text-2)' }}>Categories, channels and roles are added to {community.name}. Messages and members are not imported.</p>
        <Field label="Template link" required className="mu-input mu-mono" placeholder="https://discord.new/…" value={url} error={change.field('url')} onChange={(e) => setUrl(e.target.value)} />
        {change.general}
        {result && <output>{result}</output>}
        {/* Importing again would add everything a second time. */}
        {result
          ? <div style={{ display: 'flex', justifyContent: 'flex-end' }}><Button type="button" variant="primary" onClick={() => onOpenChange(false)}>Close</Button></div>
          : <Actions busy={change.busy} label="Import" busyLabel="Importing…" onCancel={() => onOpenChange(false)} />}
      </form>
    </Shell>
  );
}

export function ChannelSettingsDialog({ communityId, channel, groups, open, onOpenChange }: DialogProps & { communityId: Id; channel: Channel; groups: GameGroup[] }) {
  const group = groups.find((g) => g.id === (channel.groupId ?? `${communityId}#community`));
  const [form, setForm] = useState({ name: channel.name, topic: channel.topic, category: channel.categoryId ?? '' });
  const change = useChange(communityId, ['name', 'topic', 'categoryId']);
  const qc = useQueryClient();
  const done = async () => { await qc.invalidateQueries({ queryKey: qk.channel(channel.id) }); onOpenChange(false); };
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const updated = await change.run(() => services().communities.updateChannel(communityId, channel.id, { name: form.name, topic: form.topic, categoryId: form.category || null }));
    if (updated) await done();
  };
  const archive = async () => { if (await change.run(() => services().communities.updateChannel(communityId, channel.id, { archived: !channel.archived }))) await done(); };
  const remove = async () => { if ((await change.run(async () => { await services().communities.deleteChannel(communityId, channel.id); return true; }))) onOpenChange(false); };
  return (
    <Shell title={`#${channel.name} settings`} open={open} onOpenChange={onOpenChange}>
      <form onSubmit={submit} style={{ display: 'grid', gap: 10 }}>
        <Field label="Name" required maxLength={80} value={form.name} error={change.field('name')} onChange={(e) => setForm({ ...form, name: e.target.value })} />
        <Field label="Topic" maxLength={1024} value={form.topic} error={change.field('topic')} onChange={(e) => setForm({ ...form, topic: e.target.value })} />
        <CategorySelect group={group} value={form.category} onChange={(v) => setForm({ ...form, category: v })} />
        {change.field('categoryId') && <Problem>{change.field('categoryId')}</Problem>}
        {change.general}
        <Actions busy={change.busy} label="Save" busyLabel="Saving…" onCancel={() => onOpenChange(false)}>
          <Button type="button" onClick={() => void archive()}>{channel.archived ? 'Restore' : 'Archive'}</Button>
          <ConfirmDialog trigger={<Button type="button" variant="danger">Delete channel</Button>} title={`Delete #${channel.name}?`}
            body="Its messages are deleted with it. This cannot be undone." confirmLabel="Delete channel" onConfirm={remove} />
        </Actions>
      </form>
    </Shell>
  );
}

export function CategorySettingsDialog({ communityId, category, open, onOpenChange }: DialogProps & { communityId: Id; category: Category }) {
  const [name, setName] = useState(category.name);
  const change = useChange(communityId, ['name']);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (await change.run(async () => { await services().communities.renameCategory(communityId, category.id, name); return true; })) onOpenChange(false);
  };
  const remove = async () => { if (await change.run(async () => { await services().communities.deleteCategory(communityId, category.id); return true; })) onOpenChange(false); };
  return (
    <Shell title={`${category.name} settings`} open={open} onOpenChange={onOpenChange}>
      <form onSubmit={submit} style={{ display: 'grid', gap: 10 }}>
        <Field label="Name" required maxLength={40} value={name} error={change.field('name')} onChange={(e) => setName(e.target.value)} />
        {change.general}
        <Actions busy={change.busy} label="Save" busyLabel="Saving…" onCancel={() => onOpenChange(false)}>
          <ConfirmDialog trigger={<Button type="button" variant="danger">Delete category</Button>} title={`Delete ${category.name}?`}
            body="Its channels are kept and move to the top of their place." confirmLabel="Delete category" onConfirm={remove} />
        </Actions>
      </form>
    </Shell>
  );
}

export function GroupSettingsDialog({ communityId, group, open, onOpenChange }: DialogProps & { communityId: Id; group: GameGroup }) {
  const [form, setForm] = useState({ name: group.name, game: group.game ?? '' });
  const change = useChange(communityId, ['name', 'game']);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (await change.run(async () => { await services().communities.updateGroup(communityId, group.id, { name: form.name, game: form.game.trim() || null }); return true; })) onOpenChange(false);
  };
  const remove = async () => { if (await change.run(async () => { await services().communities.deleteGroup(communityId, group.id); return true; })) onOpenChange(false); };
  return (
    <Shell title={`${group.name} settings`} open={open} onOpenChange={onOpenChange}>
      <IconPicker target={{ communityId, groupId: group.id }} name={group.name} iconId={group.iconId} />
      <form onSubmit={submit} style={{ display: 'grid', gap: 10 }}>
        <Field label="Name" required value={form.name} error={change.field('name')} onChange={(e) => setForm({ ...form, name: e.target.value })} />
        <Field label="Game" value={form.game} error={change.field('game')} onChange={(e) => setForm({ ...form, game: e.target.value })} />
        {change.general}
        <Actions busy={change.busy} label="Save" busyLabel="Saving…" onCancel={() => onOpenChange(false)}>
          <ConfirmDialog trigger={<Button type="button" variant="danger">Delete group</Button>} title={`Delete ${group.name}?`}
            body="Its categories and channels are deleted with it. A group that still has roles cannot be deleted." confirmLabel="Delete game group" onConfirm={remove} />
        </Actions>
      </form>
    </Shell>
  );
}

type Adding = 'channel' | 'category' | 'group' | 'import' | null;

/** The navigator's "+": add channels, categories and game groups, or import a Discord template. Owner only. */
export function StructureMenu({ community, groups, caps }: { community: Community | undefined; groups: GameGroup[]; caps: ServerCapabilities | undefined }) {
  const [expanded, setExpanded] = useState(false);
  const [adding, setAdding] = useState<Adding>(null);
  if (!community || !canManageStructure(community)) return null;
  const pick = (what: Adding) => { setAdding(what); setExpanded(false); };
  const close = (open: boolean) => { if (!open) setAdding(null); };
  return (
    <>
      <IconButton icon={Plus} label="Add to community" aria-expanded={expanded} onClick={() => setExpanded(!expanded)} />
      {expanded && (
        <div role="group" aria-label="Add to community" style={{ display: 'flex', flexWrap: 'wrap', gap: 4 }}>
          <Button onClick={() => pick('channel')}>New channel</Button>
          <Button onClick={() => pick('category')}>New category</Button>
          <Button onClick={() => pick('group')}>New game group</Button>
          <Button onClick={() => pick('import')}>Import Discord template</Button>
        </div>
      )}
      {adding === 'channel' && <NewChannelDialog community={community} groups={groups} caps={caps} open onOpenChange={close} />}
      {adding === 'category' && <NewCategoryDialog community={community} groups={groups} open onOpenChange={close} />}
      {adding === 'group' && <NewGroupDialog community={community} open onOpenChange={close} />}
      {adding === 'import' && <ImportTemplateDialog community={community} open onOpenChange={close} />}
    </>
  );
}
