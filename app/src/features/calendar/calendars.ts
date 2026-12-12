import { useQueries } from '@tanstack/react-query';
import type { Channel, Community } from '@/types/models';
import { services } from '@/services/container';
import { qk, useCommunities } from '@/hooks/queries';

export interface NamedChannel { channel: Channel; community: Community }

/** Channels of a type (calendar or scheduling) in every community I am in, with their community. */
export function useChannelsOfType(type: Channel['type']): NamedChannel[] {
  const communities = useCommunities().data ?? [];
  const lists = useQueries({ queries: communities.map((c) => ({ queryKey: qk.channels(c.id), queryFn: () => services().communities.getChannels(c.id) })) });
  return communities.flatMap((community, i) => (lists[i]?.data ?? []).filter((ch) => ch.type === type && !ch.archived).map((channel) => ({ channel, community })));
}

/** A steady colour per calendar (a channel id, or `personal`). */
export function calendarColor(key: string): string {
  if (key === 'personal') return 'oklch(0.74 0.11 320)';
  let h = 0;
  for (const ch of key) h = (h * 31 + ch.charCodeAt(0)) % 360;
  return `oklch(0.74 0.11 ${h})`;
}
