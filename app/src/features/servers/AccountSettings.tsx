import { useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { EyeOff, LogIn, LogOut, MonitorSmartphone, ShieldCheck } from 'lucide-react';
import type { Id } from '@/types/models';
import type { ApiProblem } from '@/services/types';
import { services } from '@/services/container';
import { qk, useAccount, useAccountSessions, useCapabilities, useDirectMessagesSetting, useServers } from '@/hooks/queries';
import { isUsable, useServerConnections, useServerState } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';
import { hasFeature, offersFeature } from '@/types/capabilities';
import { Button, Row, Section } from '@/components/ui/primitives';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { ConnectionStateBadge } from '@/components/ui/ServerGates';
import { toProblem } from '@/services/http/serverAccess';
import { describeProblem } from './authForms';
import { formatDateTime } from '@/lib/dates';

const when = formatDateTime;

/** Every remembered server with its own account. Signing in to one never signs you in to another. */
export function AccountSettings() {
  const servers = useServers().data ?? [];
  return (
    <div style={{ display: 'grid', gap: 4 }}>
      <p style={{ fontSize: 12, color: 'var(--mu-text-3)', margin: '8px 0' }}>
        Each server keeps its own account, sessions and two-factor setting. Signing in to one never signs you in to another.
      </p>
      {servers.length === 0 && <p style={{ fontSize: 12 }}>No servers yet. Add one from Discover.</p>}
      {servers.map((s) => <ServerAccount key={s.id} serverId={s.id} host={s.host} />)}
    </div>
  );
}

function ServerAccount({ serverId, host }: { serverId: Id; host: string }) {
  const state = useServerState(serverId);
  const usable = isUsable(state);
  const account = useAccount(serverId).data;
  const caps = useCapabilities(usable ? serverId : undefined).data;
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  const signOut = async () => {
    await useServerConnections.getState().signOut(serverId);
    await qc.invalidateQueries({ queryKey: qk.account(serverId) });
    toast(`Signed out of ${host}.`);
  };
  return (
    <Section label={host} note={account ? `@${account.username}` : undefined}>
      <Row title={account ? account.displayName : 'Not signed in'}
        sub={account ? `Two-factor ${account.twoFactor ? 'on' : 'off'}${account.isInstanceAdmin ? ' · instance administrator' : ''}` : undefined}
        meta={<ConnectionStateBadge state={state} />}
        trailing={<span style={{ display: 'flex', gap: 6 }}>
          {account?.isInstanceAdmin && hasFeature(caps, 'admin.web') && (
            // The admin pages are served by the server itself, at its own origin.
            <a className="mu-btn" href={new URL('/admin', serverId).toString()} target="_blank" rel="noopener noreferrer">
              <ShieldCheck size={15} aria-hidden />Server admin
            </a>
          )}
          {usable && account
            ? <Button icon={LogOut} onClick={() => void signOut()}>Sign out</Button>
            : (state === 'signed-out' || state === 'pending-approval') && <Button variant="primary" icon={LogIn} onClick={() => useServerConnections.getState().openSignIn(serverId)}>Sign in</Button>}
        </span>} />
      {/* `messages.direct` in the capability document: a server without conversations has nothing to set. */}
      {usable && account && offersFeature(caps, 'messages.direct') && <DirectMessagesSetting serverId={serverId} host={host} />}
      {usable && account && <Sessions serverId={serverId} host={host} />}
    </Section>
  );
}

function Sessions({ serverId, host }: { serverId: Id; host: string }) {
  const query = useAccountSessions(serverId);
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  const [problem, setProblem] = useState<ApiProblem | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: qk.sessions(serverId) });
  const act = async (fn: () => Promise<void>, done: string) => {
    setProblem(null);
    try { await fn(); toast(done); } catch (error) { setProblem(toProblem(error, serverId)); }
    await refresh();
  };
  const sessions = query.data ?? [];
  return (
    <>
      <p style={{ display: 'flex', gap: 6, fontSize: 11.5, color: 'var(--mu-text-3)', margin: '6px 0' }}>
        <EyeOff size={13} aria-hidden style={{ flex: 'none', marginTop: 1 }} />
        Addresses are partly hidden: enough to spot a network you do not recognise, not enough to say where you are.
        Nobody else sees your address, administrators included.
      </p>
      {query.isPending && <p style={{ fontSize: 12 }}>Loading sessions…</p>}
      {query.isError && <p role="alert" className="mu-error-text" style={{ fontSize: 12, margin: '6px 0' }}>{describeProblem(toProblem(query.error, serverId), host)}</p>}
      {problem && <p role="alert" className="mu-error-text" style={{ fontSize: 12, margin: '6px 0' }}>{describeProblem(problem, host)}</p>}
      {sessions.map((s) => (
        <Row key={s.id} leading={<MonitorSmartphone size={15} aria-hidden />}
          title={<span title={s.userAgent ?? undefined}>{s.device}{s.current && <span className="mu-tag" style={{ marginLeft: 6, color: 'var(--mu-accent)' }}>This session</span>}</span>}
          sub={`${s.address ? `From ${s.address} · ` : ''}signed in ${when(s.createdAt)} · last used ${when(s.lastUsedAt)} · expires ${when(s.expiresAt)}`}
          trailing={s.current ? null : (
            <Button variant="danger" onClick={() => void act(() => services().accounts.revokeSession(serverId, s.id), `Signed out ${s.device} on ${host}.`)}>Sign out</Button>
          )} />
      ))}
      {sessions.filter((s) => !s.current).length > 0 && (
        <Row title="Sign out everywhere else" sub="Ends every session on this server except this one. Other servers are not affected."
          trailing={<ConfirmDialog trigger={<Button variant="danger">Sign out others</Button>} title="Sign out other sessions?"
            body={`Every session except this one is signed out of ${host}. Other servers are not affected.`} confirmLabel="Sign out others"
            onConfirm={() => act(() => services().accounts.revokeOtherSessions(serverId), `Signed out your other sessions on ${host}.`)} />} />
      )}
      <p style={{ fontSize: 11.5, color: 'var(--mu-text-3)', margin: '6px 0' }}>Sessions last 7 days from sign-in and do not extend. At most 50 per account; the oldest is signed out beyond that.</p>
    </>
  );
}

/** Who may start a conversation with me on this server; conversations that exist always open. Changes show at once. */
export function DirectMessagesSetting({ serverId, host }: { serverId: Id; host: string }) {
  const query = useDirectMessagesSetting(serverId);
  const qc = useQueryClient();
  const [problem, setProblem] = useState<string | null>(null);
  const change = async (acceptNew: boolean) => {
    setProblem(null);
    const key = qk.directMessages(serverId);
    const before = qc.getQueryData<{ acceptNew: boolean }>(key);
    await qc.cancelQueries({ queryKey: key });
    qc.setQueryData(key, { acceptNew });
    try {
      await services().accounts.setDirectMessages(serverId, acceptNew);
    } catch (error) {
      if (before) qc.setQueryData(key, before);
      setProblem(toProblem(error, serverId).message);
    }
    await qc.invalidateQueries({ queryKey: key });
  };
  const unread = query.isError && !query.data;
  return (
    <div style={{ padding: '4px 10px', fontSize: 12, display: 'grid', gap: 2 }}>
      <label style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
        <input type="checkbox" aria-label={`Accept new direct messages on ${host}`} checked={query.data?.acceptNew ?? true} disabled={!query.data}
          onChange={(e) => void change(e.target.checked)} />
        Accept new direct messages
      </label>
      <span style={{ color: 'var(--mu-text-3)' }}>Off: only people you already have a conversation with can message you here.</span>
      {unread && (
        <span role="alert" className="mu-error-text" style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
          Couldn't read this setting: {query.error.message}
          <Button onClick={() => void query.refetch()}>Try again</Button>
        </span>
      )}
      {problem && <span role="alert" className="mu-error-text">{problem}</span>}
    </div>
  );
}
