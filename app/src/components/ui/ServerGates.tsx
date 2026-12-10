import type { ReactNode } from 'react';
import { BadgeCheck, CircleHelp, CircleCheck, CloudOff, Hourglass, Link2Off, LogOut, OctagonAlert, PlugZap, RefreshCw, ShieldCheck } from 'lucide-react';
import type { LucideIcon } from 'lucide-react';
import type { Id } from '@/types/models';
import { CONNECTION_STATE_LABEL, CONNECTION_STATE_TONE, SERVER_MODULE_LABEL, isModuleEnabled, type ServerConnectionState, type ServerModule } from '@/types/capabilities';
import { useCapabilities, useInstances } from '@/hooks/queries';
import { connectionAction, isUsable, useServerConnections, useServerState } from '@/stores/serverStore';
import { openModule } from '@/features/workspaces/actions';
import { Button } from './primitives';
import { StateMessage } from './QueryState';

/** Status always pairs an icon and a label with color, never color alone. */
const TONE = { ok: 'var(--mu-ok)', warn: 'var(--mu-warn)', err: 'var(--mu-err)', muted: 'var(--mu-text-3)' } as const;
const STATE_ICON: Record<ServerConnectionState, LucideIcon> = {
  disconnected: Link2Off, connecting: RefreshCw, authenticated: CircleCheck, reconnecting: RefreshCw,
  incompatible: OctagonAlert, unavailable: CloudOff, 'signed-out': LogOut, 'pending-approval': Hourglass,
};

export function ConnectionStateBadge({ state }: { state: ServerConnectionState }) {
  const Icon = STATE_ICON[state];
  const color = TONE[CONNECTION_STATE_TONE[state]];
  return <span className="mu-tag" style={{ color, display: 'inline-flex', alignItems: 'center', gap: 4 }}><Icon size={12} aria-hidden />{CONNECTION_STATE_LABEL[state]}</span>;
}

/** Indexer verification and the user's own trust mark are different things and are shown apart. */
export function ListingBadges({ verified, indexer, trustedByUser }: { verified: boolean; indexer: string; trustedByUser: boolean }) {
  const V = verified ? BadgeCheck : CircleHelp;
  return (
    <span style={{ display: 'inline-flex', gap: 4 }}>
      <span className="mu-tag" title={verified ? `${indexer} confirmed domain control. This is not a security review.` : 'The indexer has not verified this listing.'} style={{ color: verified ? 'var(--mu-accent)' : 'var(--mu-text-3)', display: 'inline-flex', alignItems: 'center', gap: 3 }}><V size={11} aria-hidden />{verified ? 'Verified listing' : 'Unverified listing'}</span>
      {trustedByUser && <span className="mu-tag" title="You marked this server as trusted on this device." style={{ color: 'var(--mu-ok)', display: 'inline-flex', alignItems: 'center', gap: 3 }}><ShieldCheck size={11} aria-hidden />Trusted by you</span>}
    </span>
  );
}

/** In-place explanation for a disabled module. The panel stays in the layout. */
export function CapabilityNotice({ module, host }: { module: ServerModule; host: string }) {
  return (
    <StateMessage icon={<PlugZap size={28} color="var(--mu-text-3)" aria-hidden />} title={`${SERVER_MODULE_LABEL[module]} is turned off on ${host}`}
      body="The server administrator disabled this module. The panel stays in your layout and works again when it is re-enabled."
      action={<Button onClick={() => openModule('capabilities')}>Server capabilities</Button>} />
  );
}

const STATE_COPY: Record<ServerConnectionState, string> = {
  authenticated: '', reconnecting: '',
  'signed-out': 'Each server has its own account. Sign in to this server to continue.',
  disconnected: 'You disconnected from this server. Your layout and drafts are kept.',
  connecting: 'Connecting to the server…',
  unavailable: 'The server did not respond. It may be offline or unreachable from your network.',
  incompatible: 'This server runs a version this client does not support. Ask the operator to update.',
  'pending-approval': 'Your account is waiting for an administrator to approve it. Sign in again once it is approved.',
};

export function ServerStateNotice({ serverId, host, state }: { serverId: Id; host: string; state: ServerConnectionState }) {
  const s = useServerConnections();
  const action = connectionAction(state);
  const Icon = STATE_ICON[state];
  return (
    <StateMessage icon={<Icon size={28} color={TONE[CONNECTION_STATE_TONE[state]]} aria-hidden />} title={`${host}: ${CONNECTION_STATE_LABEL[state]}`} body={STATE_COPY[state]}
      action={action === 'sign-in' ? <Button variant="primary" onClick={() => s.openSignIn(serverId)}>Sign in to {host}</Button>
        : action === 'connect' || action === 'retry' ? <Button onClick={() => void s.connect(serverId)}>{action === 'retry' ? 'Try again' : 'Connect'}</Button>
          : null} />
  );
}

/**
 * Renders children only when the server is usable and (optionally) the module is enabled.
 * `serverId` undefined (direct messages, cross-server overview) always passes.
 */
export function ServerGate({ serverId, module, children }: { serverId: Id | undefined; module?: ServerModule | null; children: ReactNode }) {
  const state = useServerState(serverId);
  const caps = useCapabilities(serverId && isUsable(state) ? serverId : undefined).data;
  const host = useInstances().data?.find((i) => i.id === serverId)?.host ?? serverId ?? '';
  if (serverId && !isUsable(state)) return <ServerStateNotice serverId={serverId} host={host} state={state} />;
  if (module && !isModuleEnabled(caps, module)) return <CapabilityNotice module={module} host={host} />;
  return <>{children}</>;
}
