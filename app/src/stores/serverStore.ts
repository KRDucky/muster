import { create } from 'zustand';
import type { Id } from '@/types/models';
import type { ServerConnectionState } from '@/types/capabilities';
import { services } from '@/services/container';
import { useDocumentDrafts } from './documentDraftStore';

/**
 * Per-server connection state. Every server is a separate connection with its own account;
 * signing out of one never affects another. The service owns the truth; this store mirrors it.
 */
export interface ServerConnectionsState {
  states: Record<Id, ServerConnectionState>;
  /** Server whose sign-in dialog is open. */
  signInFor: Id | null;
  /** The invite that dialog was opened for: it starts on sign-up and joins after. */
  signInInvite: { code: string; communityName: string } | null;
  connect(id: Id): Promise<ServerConnectionState>;
  disconnect(id: Id): Promise<void>;
  signOut(id: Id): Promise<void>;
  openSignIn(id: Id | null): void;
  openInvite(id: Id, invite: { code: string; communityName: string }): void;
}

export const useServerConnections = create<ServerConnectionsState>()((set) => ({
  states: {},
  signInFor: null,
  signInInvite: null,
  connect: (id) => services().servers.connect(id),
  disconnect: (id) => services().servers.disconnect(id),
  signOut: (id) => { useDocumentDrafts.getState().dropServer(id); return services().accounts.signOut(id); },
  openSignIn: (signInFor) => set({ signInFor, signInInvite: null }),
  openInvite: (signInFor, signInInvite) => set({ signInFor, signInInvite }),
}));

/** Wire service state changes into the store once at startup. */
export function bindServerEvents(): () => void {
  return services().servers.subscribe((id, st) => useServerConnections.setState((s) => ({ states: { ...s.states, [id]: st } })));
}

/** `undefined` server (direct messages, overview widgets) counts as available. */
export function useServerState(serverId: Id | undefined): ServerConnectionState {
  return useServerConnections((s) => (serverId ? s.states[serverId] ?? services().servers.state(serverId) : 'authenticated'));
}

export type ConnectionAction = 'sign-in' | 'connect' | 'retry' | 'update-required' | 'wait' | null;

/** The one action the UI offers for a server in a given state. */
export function connectionAction(state: ServerConnectionState): ConnectionAction {
  switch (state) {
    case 'authenticated': return null;
    // Awaiting approval still offers sign-in: once approved, or with another account.
    case 'signed-out': case 'pending-approval': return 'sign-in';
    case 'disconnected': return 'connect';
    case 'unavailable': return 'retry';
    case 'incompatible': return 'update-required';
    case 'connecting': case 'reconnecting': return 'wait';
  }
}

export const isUsable = (state: ServerConnectionState) => state === 'authenticated' || state === 'reconnecting';
