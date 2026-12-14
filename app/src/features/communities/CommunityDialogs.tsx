import { useState, type FormEvent, type ReactNode } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import { useQueryClient } from '@tanstack/react-query';
import { Crosshair, Gamepad2, Megaphone, Square, Users, type LucideIcon } from 'lucide-react';
import type { Community, CommunityKind, Id } from '@/types/models';
import { services } from '@/services/container';
import { toProblem } from '@/services/http/serverAccess';
import type { ApiProblem } from '@/services/types';
import { qk, useCommunityKinds, useServers } from '@/hooks/queries';
import { useBusy } from '@/hooks/useBusy';
import { CHANNEL_TYPE_META } from '@/features/channels/channelTypes';
import { parseInvite } from '@/lib/inviteLink';
import { useServerConnections } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';
import { Button } from '@/components/ui/primitives';
import { Field } from '@/components/ui/Field';
import { ServerPicker, useDefaultServer } from '@/components/ui/ServerPicker';

interface DialogProps { open: boolean; onOpenChange: (open: boolean) => void }

export function Shell({ title, open, onOpenChange, children, width = 440 }: DialogProps & { title: string; children: ReactNode; width?: number }) {
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" style={{ width: `min(${width}px, 94vw)`, padding: 16, gap: 12 }} aria-describedby={undefined}>
          <Dialog.Title style={{ margin: 0, fontSize: 16 }}>{title}</Dialog.Title>
          {children}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

export const Problem = ({ children }: { children: ReactNode }) => <p role="alert" className="mu-error-text" style={{ fontSize: 12 }}>{children}</p>;

/** After a create or join: show the community at once. */
function useOpenCommunity() {
  const qc = useQueryClient();
  return async (community: Community) => {
    await qc.invalidateQueries({ queryKey: qk.communities });
    useUi.getState().set({ activeCommunityId: community.id });
  };
}

const KIND_ICON: Record<string, LucideIcon> = { milsim: Crosshair, clan: Gamepad2, friends: Users, creator: Megaphone, blank: Square };
const BLANK: CommunityKind = { id: 'blank', name: 'Blank', summary: 'Start empty', categories: [] };

/** Kind cards beside a preview of exactly what the picked kind makes (mockup C, 2026-12-12). */
function KindPicker({ kinds, value, onChange }: { kinds: CommunityKind[]; value: string; onChange: (id: string) => void }) {
  const picked = kinds.find((k) => k.id === value) ?? BLANK;
  return (
    <div className="mu-kind-pick">
      <div className="mu-kind-grid" role="group" aria-label="Kind of community">
        {kinds.map((k) => {
          const Icon = KIND_ICON[k.id] ?? Square;
          return (
            <button key={k.id} type="button" className="mu-kind" aria-pressed={k.id === value} onClick={() => onChange(k.id)}>
              <span className="mu-kind-icon"><Icon size={16} aria-hidden /></span>
              <b>{k.name}</b>
              <span className="mu-kind-summary">{k.summary}</span>
            </button>
          );
        })}
      </div>
      <div className="mu-kind-preview">
        <div className="mu-kind-summary">You'll start with</div>
        <ul aria-label="You'll start with">
          {picked.categories.length === 0 && <li className="mu-kind-summary">No channels: add them yourself.</li>}
          {picked.categories.flatMap((c) => [
            <li key={`c:${c.name}`} className="mu-kind-cat">{c.name}</li>,
            ...c.channels.map((ch) => {
              const Icon = CHANNEL_TYPE_META[ch.type].icon;
              return <li key={`${c.name}:${ch.name}`} className="mu-kind-ch"><Icon size={13} aria-hidden /> {ch.name}</li>;
            }),
          ])}
        </ul>
      </div>
    </div>
  );
}

export function CreateCommunityDialog({ open, onOpenChange }: DialogProps) {
  const fallback = useDefaultServer();
  const [server, setServer] = useState<Id | undefined>();
  const [form, setForm] = useState({ name: '', tag: '', description: '' });
  const [picked, setPicked] = useState<string | null>(null);
  const [problem, setProblem] = useState<ApiProblem | null>(null);
  const { busy, run } = useBusy();
  const show = useOpenCommunity();
  const target = server ?? fallback;
  const kindsQuery = useCommunityKinds(target);
  const kinds = kindsQuery.isError ? [BLANK] : (kindsQuery.data ?? []);
  const kind = picked && kinds.some((k) => k.id === picked) ? picked : (kinds.find((k) => k.id === 'milsim') ?? kinds[0] ?? BLANK).id;
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!target) return;
    void run(async () => {
      setProblem(null);
      try {
        const community = await services().communities.createCommunity(target, { ...form, kind });
        await show(community);
        onOpenChange(false);
      } catch (error) {
        setProblem(toProblem(error, target));
      }
    });
  };
  const field = (name: keyof typeof form) => problem?.fields?.[name] ?? null;
  // The dialog stays mounted between uses: each opening starts blank.
  const [wasOpen, setWasOpen] = useState(open);
  if (open !== wasOpen) {
    setWasOpen(open);
    if (!open) { setForm({ name: '', tag: '', description: '' }); setPicked(null); setProblem(null); setServer(undefined); }
  }
  return (
    <Shell title="Create a community" open={open} onOpenChange={onOpenChange} width={640}>
      <form onSubmit={submit} style={{ display: 'grid', gap: 10 }}>
        <ServerPicker value={target} onChange={setServer} />
        <div className="mu-kind-fields">
          <Field label="Name" required maxLength={100} value={form.name} error={field('name')} onChange={(e) => setForm({ ...form, name: e.target.value })} />
          <Field label="Tag" required hint="1–4 letters or digits, shown as a badge." value={form.tag} error={field('tag')} onChange={(e) => setForm({ ...form, tag: e.target.value })} />
        </div>
        <Field label="Description" value={form.description} error={field('description')} onChange={(e) => setForm({ ...form, description: e.target.value })} />
        {kindsQuery.isError && <p className="mu-kind-summary" style={{ margin: 0 }}>Starter layouts aren't available from this server.</p>}
        {kinds.length > 0 && <KindPicker kinds={kinds} value={kind} onChange={setPicked} />}
        {problem?.fields?.kind && <Problem>{problem.fields.kind}</Problem>}
        {!target && <Problem>Sign in to a server first.</Problem>}
        {problem && !problem.fields && <Problem>{problem.message}</Problem>}
        <div style={{ display: 'flex', gap: 6, justifyContent: 'flex-end' }}>
          <Button type="button" onClick={() => onOpenChange(false)}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={busy || !target || kindsQuery.isLoading}>{busy ? 'Creating…' : 'Create'}</Button>
        </div>
      </form>
    </Shell>
  );
}

export function JoinCommunityDialog({ open, onOpenChange }: DialogProps) {
  const fallback = useDefaultServer();
  const [server, setServer] = useState<Id | undefined>();
  const [input, setInput] = useState('');
  const [problem, setProblem] = useState<ApiProblem | null>(null);
  const { busy, run } = useBusy();
  const show = useOpenCommunity();
  const parsed = parseInvite(input);
  const linkServer = parsed && 'origin' in parsed ? parsed.origin : undefined;
  const target = server ?? fallback;
  const known = useServers().data?.some((s) => s.id === linkServer) ?? false;
  const qc = useQueryClient();
  /** A server new to this client: add it like direct connect does, then its sign-in dialog. */
  const addAndSignIn = async (origin: string) => {
    const added = await services().servers.remember(origin);
    await qc.invalidateQueries({ queryKey: qk.servers });
    useServerConnections.getState().openSignIn(added.id);
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    void run(async () => {
      setProblem(null);
      try {
        await show(await services().communities.joinByInvite(input, linkServer ? undefined : target));
        onOpenChange(false);
      } catch (error) {
        setProblem(toProblem(error, linkServer ?? target));
      }
    });
  };
  return (
    <Shell title="Join with an invite" open={open} onOpenChange={onOpenChange}>
      <form onSubmit={submit} style={{ display: 'grid', gap: 10 }}>
        <Field label="Invite link or code" required value={input} placeholder="https://server/invite/…" onChange={(e) => { setInput(e.target.value); setProblem(null); }} />
        {/* A link names its own server; only a bare code needs one chosen. */}
        {!linkServer && <ServerPicker value={target} onChange={setServer} />}
        {problem && <Problem>{problem.message}</Problem>}
        {problem?.code === 'not_signed_in' && linkServer && (known
          ? <Button type="button" onClick={() => useServerConnections.getState().openSignIn(linkServer)}>Sign in to {new URL(linkServer).host}</Button>
          : <Button type="button" onClick={() => void addAndSignIn(linkServer)}>Add {new URL(linkServer).host} and sign in</Button>)}
        <div style={{ display: 'flex', gap: 6, justifyContent: 'flex-end' }}>
          <Button type="button" onClick={() => onOpenChange(false)}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={busy || !input.trim()}>{busy ? 'Joining…' : 'Join'}</Button>
        </div>
      </form>
    </Shell>
  );
}

export function InviteDialog({ communityId, open, onOpenChange }: DialogProps & { communityId: Id }) {
  const [settings, setSettings] = useState({ maxUses: 10, expiresInHours: 168 });
  const [invite, setInvite] = useState<{ link: string } | null>(null);
  const [problem, setProblem] = useState<ApiProblem | null>(null);
  const { busy, run } = useBusy();
  const make = () => run(async () => {
    setProblem(null);
    try { setInvite(await services().communities.createInvite(communityId, settings)); } catch (error) { setProblem(toProblem(error, communityId.split('|')[0])); }
  });
  const field = (name: 'maxUses' | 'expiresInHours') => problem?.fields?.[name] ?? null;
  // Reasons for fields this form doesn't have still reach the user.
  const other = Object.entries(problem?.fields ?? {}).filter(([k]) => k !== 'maxUses' && k !== 'expiresInHours').map(([, t]) => t);
  const general = problem && (!problem.fields ? problem.message : other.join(' '));
  return (
    <Shell title="Invite people" open={open} onOpenChange={(o) => { if (!o) setInvite(null); onOpenChange(o); }}>
      {invite ? (
        <div style={{ display: 'grid', gap: 8 }}>
          <Field label="Invite link" readOnly value={invite.link} onFocus={(e) => e.currentTarget.select()} />
          <Button variant="primary" onClick={() => void navigator.clipboard?.writeText(invite.link)}>Copy</Button>
        </div>
      ) : (
        <div style={{ display: 'grid', gap: 10 }}>
          <Field label="Uses" type="number" min={1} max={1000} value={settings.maxUses} error={field('maxUses')} onChange={(e) => setSettings({ ...settings, maxUses: Number(e.target.value) })} />
          <Field label="Expires after (hours)" type="number" min={1} max={720} value={settings.expiresInHours} error={field('expiresInHours')} onChange={(e) => setSettings({ ...settings, expiresInHours: Number(e.target.value) })} />
          {general && <Problem>{general}</Problem>}
          <Button variant="primary" disabled={busy} onClick={() => void make()}>{busy ? 'Creating…' : 'Create invite link'}</Button>
        </div>
      )}
    </Shell>
  );
}
