import type { Id } from '@/types/models';
import { useCommunities, useServers } from '@/hooks/queries';
import { isUsable, useServerConnections } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';
import { services } from '@/services/container';

/** Servers this client is signed in to, in the order the server list keeps. */
export function useSignedInServers() {
  const servers = useServers().data ?? [];
  const states = useServerConnections((s) => s.states);
  // States arrive as change events; before the first one (e.g. after a reload) ask the service.
  return servers.filter((s) => isUsable(states[s.id] ?? services().servers.state(s.id)));
}

/** Where something new goes by default: the active community's server, else the first signed-in one. */
export function useDefaultServer(): Id | undefined {
  const signedIn = useSignedInServers();
  const active = useUi((s) => s.activeCommunityId);
  const home = useCommunities().data?.find((c) => c.id === active)?.instanceId;
  return signedIn.find((s) => s.id === home)?.id ?? signedIn[0]?.id;
}

/** Chooses a signed-in server. Hidden when there is only one: that one is used. */
export function ServerPicker({ value, onChange }: { value: Id | undefined; onChange: (id: Id) => void }) {
  const signedIn = useSignedInServers();
  if (signedIn.length < 2) return null;
  return (
    <label style={{ display: 'grid', gap: 3, fontSize: 12 }}>
      Server
      <select className="mu-input" value={value ?? ''} onChange={(e) => onChange(e.target.value)}>
        {signedIn.map((s) => <option key={s.id} value={s.id}>{s.host}</option>)}
      </select>
    </label>
  );
}
