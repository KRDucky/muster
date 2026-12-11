import { useState, type FormEvent, type ReactNode } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import { useQueryClient } from '@tanstack/react-query';
import type { Community, Id } from '@/types/models';
import { services } from '@/services/container';
import { toProblem } from '@/services/http/serverAccess';
import type { ApiProblem } from '@/services/types';
import { qk, useServers } from '@/hooks/queries';
import { parseInvite } from '@/lib/inviteLink';
import { useServerConnections } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';
import { Button } from '@/components/ui/primitives';
import { Field } from '@/components/ui/Field';
import { ServerPicker, useDefaultServer } from '@/components/ui/ServerPicker';

interface DialogProps { open: boolean; onOpenChange: (open: boolean) => void }

export function Shell({ title, open, onOpenChange, children }: DialogProps & { title: string; children: ReactNode }) {
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" style={{ width: 'min(440px, 94vw)', padding: 16, gap: 12 }} aria-describedby={undefined}>
          <Dialog.Title style={{ margin: 0, fontSize: 16 }}>{title}</Dialog.Title>
          {children}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

export const Problem = ({ children }: { children: ReactNode }) => <p role="alert" style={{ margin: 0, fontSize: 12, color: 'var(--mu-err)' }}>{children}</p>;

/** After a create or join: show the community at once. */
function useOpenCommunity() {
  const qc = useQueryClient();
  return async (community: Community) => {
    await qc.invalidateQueries({ queryKey: qk.communities });
    useUi.getState().set({ activeCommunityId: community.id });
  };
}

export function CreateCommunityDialog({ open, onOpenChange }: DialogProps) {
  const fallback = useDefaultServer();
  const [server, setServer] = useState<Id | undefined>();
  const [form, setForm] = useState({ name: '', tag: '', description: '' });
  const [starter, setStarter] = useState(true);
  const [problem, setProblem] = useState<ApiProblem | null>(null);
  const [busy, setBusy] = useState(false);
  const show = useOpenCommunity();
  const target = server ?? fallback;
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!target) return;
    setBusy(true);
    setProblem(null);
    try {
      const community = await services().communities.createCommunity(target, form);
      // A new community has no channels; the owner usually wants one to talk in straight away.
      if (starter) {
        try {
          await services().communities.createChannel(community.id, { name: 'general', type: 'text', groupId: null, categoryId: null });
        } catch (error) {
          await show(community);
          setProblem({ code: 'starter_failed', message: `The community was created, but #general could not be: ${toProblem(error, target).message}` });
          return;
        }
      }
      await show(community);
      onOpenChange(false);
    } catch (error) {
      setProblem(toProblem(error, target));
    } finally {
      setBusy(false);
    }
  };
  const field = (name: keyof typeof form) => problem?.fields?.[name] ?? null;
  return (
    <Shell title="Create a community" open={open} onOpenChange={onOpenChange}>
      <form onSubmit={submit} style={{ display: 'grid', gap: 10 }}>
        <ServerPicker value={target} onChange={setServer} />
        <Field label="Name" required maxLength={100} value={form.name} error={field('name')} onChange={(e) => setForm({ ...form, name: e.target.value })} />
        <Field label="Tag" required hint="1–4 letters or digits, shown as a badge." value={form.tag} error={field('tag')} onChange={(e) => setForm({ ...form, tag: e.target.value })} />
        <Field label="Description" value={form.description} error={field('description')} onChange={(e) => setForm({ ...form, description: e.target.value })} />
        <label style={{ display: 'flex', gap: 6, alignItems: 'center', fontSize: 12 }}>
          <input type="checkbox" checked={starter} onChange={(e) => setStarter(e.target.checked)} />Start with a #general channel
        </label>
        {!target && <Problem>Sign in to a server first.</Problem>}
        {problem && !problem.fields && <Problem>{problem.message}</Problem>}
        {/* The community exists now: creating again would make a second one. */}
        {problem?.code === 'starter_failed'
          ? <div style={{ display: 'flex', justifyContent: 'flex-end' }}><Button type="button" variant="primary" onClick={() => { setProblem(null); onOpenChange(false); }}>Close</Button></div>
          : <div style={{ display: 'flex', gap: 6, justifyContent: 'flex-end' }}>
            <Button type="button" onClick={() => onOpenChange(false)}>Cancel</Button>
            <Button type="submit" variant="primary" disabled={busy || !target}>{busy ? 'Creating…' : 'Create'}</Button>
          </div>}
      </form>
    </Shell>
  );
}

export function JoinCommunityDialog({ open, onOpenChange }: DialogProps) {
  const fallback = useDefaultServer();
  const [server, setServer] = useState<Id | undefined>();
  const [input, setInput] = useState('');
  const [problem, setProblem] = useState<ApiProblem | null>(null);
  const [busy, setBusy] = useState(false);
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
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setProblem(null);
    try {
      await show(await services().communities.joinByInvite(input, linkServer ? undefined : target));
      onOpenChange(false);
    } catch (error) {
      setProblem(toProblem(error, linkServer ?? target));
    } finally {
      setBusy(false);
    }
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
  const [problem, setProblem] = useState<string | null>(null);
  const make = async () => {
    setProblem(null);
    try { setInvite(await services().communities.createInvite(communityId, settings)); } catch (error) { setProblem(toProblem(error).message); }
  };
  return (
    <Shell title="Invite people" open={open} onOpenChange={(o) => { if (!o) setInvite(null); onOpenChange(o); }}>
      {invite ? (
        <div style={{ display: 'grid', gap: 8 }}>
          <Field label="Invite link" readOnly value={invite.link} onFocus={(e) => e.currentTarget.select()} />
          <Button variant="primary" onClick={() => void navigator.clipboard?.writeText(invite.link)}>Copy</Button>
        </div>
      ) : (
        <div style={{ display: 'grid', gap: 10 }}>
          <Field label="Uses" type="number" min={1} max={1000} value={settings.maxUses} onChange={(e) => setSettings({ ...settings, maxUses: Number(e.target.value) })} />
          <Field label="Expires after (hours)" type="number" min={1} max={720} value={settings.expiresInHours} onChange={(e) => setSettings({ ...settings, expiresInHours: Number(e.target.value) })} />
          {problem && <Problem>{problem}</Problem>}
          <Button variant="primary" onClick={() => void make()}>Create invite link</Button>
        </div>
      )}
    </Shell>
  );
}
