import { useQueryClient } from '@tanstack/react-query';
import { Gamepad2, LogIn, LogOut, Plug, Star, Unplug } from 'lucide-react';
import type { Id } from '@/types/models';
import { SERVER_MODULES, SERVER_MODULE_LABEL } from '@/types/capabilities';
import { VOICE_PROFILES } from '@/services/media';
import { services } from '@/services/container';
import { qk, useAccount, useCapabilities, useCommunities, useServers, useSteamFriends, useSteamState } from '@/hooks/queries';
import { connectionAction, isUsable, useServerConnections, useServerState } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';
import { Button, IconButton, Row, Section } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { ConnectionStateBadge } from '@/components/ui/ServerGates';

/** Favorites are local to this device and only change the order of the list. */
function FavoriteToggle({ id, host, favorite, primary }: { id: Id; host: string; favorite: boolean; primary: boolean }) {
  const qc = useQueryClient();
  if (primary) return <Star size={15} color="var(--mu-warn)" fill="currentColor" aria-label={`${host} is this web client's server`} />;
  return (
    <IconButton icon={Star} label={favorite ? `Remove ${host} from favorites` : `Add ${host} to favorites`} pressed={favorite}
      data-favorite={favorite}
      onClick={async () => { await services().servers.setFavorite(id, !favorite); await qc.invalidateQueries({ queryKey: qk.servers }); }} />
  );
}

function ServerRow({ id, host, name, favorite, primary }: { id: Id; host: string; name: string; favorite: boolean; primary: boolean }) {
  const state = useServerState(id);
  const s = useServerConnections();
  const account = useAccount(id).data;
  const action = connectionAction(state);
  return (
    <Row leading={<FavoriteToggle id={id} host={host} favorite={favorite} primary={primary} />}
      title={<>{name} <ConnectionStateBadge state={state} /></>}
      sub={<><span className="mu-mono">{host}</span>{account ? ` · signed in as ${account.username}${account.twoFactor ? ' · 2FA' : ''}` : ''}</>}
      trailing={<span style={{ display: 'flex', gap: 2 }}>
        {action === 'sign-in' && <IconButton icon={LogIn} label={`Sign in to ${host}`} onClick={() => s.openSignIn(id)} />}
        {(action === 'connect' || action === 'retry') && <IconButton icon={Plug} label={`Connect to ${host}`} onClick={() => void s.connect(id)} />}
        {isUsable(state) && <IconButton icon={Unplug} label={`Disconnect from ${host}`} onClick={() => void s.disconnect(id)} />}
        {isUsable(state) && <IconButton icon={LogOut} label={`Sign out of ${host}`} onClick={() => void s.signOut(id)} />}
      </span>} />
  );
}

/** Every remembered server with its own connection and account state. */
export function ConnectionsPanel() {
  const query = useServers();
  return (
    <div className="mu-panel mu-panel-scroll">
      <QueryState query={query} isEmpty={(l) => !l.length} empty={{ title: 'No servers yet', body: 'Find one in Discover or connect by address.' }}>
        {(list) => <Section label="Servers" note="independent accounts">{list.map((i) => <ServerRow key={i.id} id={i.id} host={i.host} name={i.name} favorite={i.favorite} primary={i.primary ?? false} />)}</Section>}
      </QueryState>
    </div>
  );
}

/** What the active community's server negotiated: modules, limits and media backend. */
export function CapabilitiesPanel() {
  const active = useUi((s) => s.activeCommunityId);
  const community = useCommunities().data?.find((c) => c.id === active);
  const host = useServers().data?.find((i) => i.id === community?.instanceId)?.host ?? '';
  const query = useCapabilities(community?.instanceId);
  if (!community) return <StateMessage title="No community selected" body="Pick a community to see its server capabilities." />;
  return (
    <div className="mu-panel mu-panel-scroll">
      <QueryState query={query}>
        {(c) => c.features ? <FeatureList host={host} version={c.serverVersion} features={c.features} /> : (
          <>
            <Section label={host} note={`v${c.serverVersion} · ${c.profile} · ${c.mediaBackend}`}>
              {SERVER_MODULES.map((m) => <Row key={m} title={SERVER_MODULE_LABEL[m]} trailing={<span className="mu-tag" style={{ color: c.modules[m] ? 'var(--mu-ok)' : 'var(--mu-text-3)' }}>{c.modules[m] ? 'On' : 'Off'}</span>} />)}
            </Section>
            <Section label="Limits">
              <Row title="Voice quality" meta={`up to ${c.limits.maxAudioKbps} kbps · ${VOICE_PROFILES.filter((p) => p.kbps <= c.limits.maxAudioKbps).length} of ${VOICE_PROFILES.length} profiles`} />
              <Row title="Screen share" meta={`${c.limits.maxVideoHeight === 2160 ? '4K' : `${c.limits.maxVideoHeight}p`}${c.limits.maxFps}`} />
              <Row title="Voice room capacity" meta={String(c.limits.voiceRoomCapacity)} />
              <Row title="Uploads" meta={`${c.limits.uploadMb} MB`} />
              <Row title="Server streaming" meta={c.limits.streamKbps ? `${c.limits.streamKbps / 1000} Mbps${c.limits.obsIngest ? ' · OBS ingest' : ''}` : 'Not available'} />
            </Section>
          </>
        )}
      </QueryState>
    </div>
  );
}

/** A real server's feature names, grouped by area (the part before the first dot). Unknown names are listed too. */
function FeatureList({ host, version, features }: { host: string; version: string; features: readonly string[] }) {
  const groups = new Map<string, string[]>();
  for (const f of features.toSorted()) {
    const area = f.split('.')[0] ?? f;
    groups.set(area, [...(groups.get(area) ?? []), f]);
  }
  return (
    <Section label={host} note={`Muster ${version} · ${features.length} features`}>
      {[...groups].map(([area, names]) => <Row key={area} title={area} sub={<span className="mu-mono">{names.join(' · ')}</span>} />)}
    </Section>
  );
}

/** Optional Steam presence. Steam data is labelled and never mixed into Muster conversations. */
export function SteamFriendsPanel() {
  const state = useSteamState();
  const connected = state.data === 'connected';
  const friends = useSteamFriends(connected);
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  if (state.data && !connected) {
    return <StateMessage icon={<Gamepad2 size={28} color="var(--mu-text-3)" aria-hidden />} title="Steam is not connected" body="Optional. Connecting shows Steam friends and lets you join games. Muster never stores your Steam conversations."
      action={state.data === 'disconnected' || state.data === 'unauthorized' ? <Button variant="primary" onClick={async () => { await services().steam.connect(); await qc.invalidateQueries({ queryKey: qk.steam }); }}>Connect Steam</Button> : null} />;
  }
  return (
    <div className="mu-panel mu-panel-scroll">
      <QueryState query={friends} isEmpty={(f) => !f.length} empty={{ title: 'No Steam friends', body: 'Friends appear here once Steam reports them.' }}>
        {(list) => <Section label="Steam" note="via Steam, not Muster">{list.map((f) => (
          <Row key={f.steamId} title={f.name} sub={f.game ? `${f.status === 'in-game' ? 'Playing' : f.status} ${f.game}` : f.status}
            trailing={f.joinable ? <Button onClick={async () => { await services().steam.joinGame(f.steamId); toast(`Joining ${f.name} through Steam.`); }}>Join game</Button> : null} />
        ))}</Section>}
      </QueryState>
    </div>
  );
}

export { SignInDialog } from './SignInDialog';
