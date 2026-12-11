import { useEffect } from 'react';
import { useCommunities } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';

/**
 * Keeps the active community one this client is actually in: the starting value (and any community
 * left or on a signed-out server) moves to the first loaded community, or to none.
 */
export function useActiveCommunityFallback() {
  const communities = useCommunities().data;
  const active = useUi((s) => s.activeCommunityId);
  useEffect(() => {
    if (!communities || communities.some((c) => c.id === active)) return;
    useUi.getState().set({ activeCommunityId: communities[0]?.id ?? '' });
  }, [communities, active]);
}
