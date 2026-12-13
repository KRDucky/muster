import type { Channel, GameGroup, Id } from '@/types/models';

/** The game group a channel is listed under: community-wide channels (no group) belong to the base group. */
export const groupOfChannel = (c: Pick<Channel, 'groupId' | 'communityId'>): Id => c.groupId ?? `${c.communityId}#community`;

/** What the member sees a group called: the base group (the first) is "Server home", as in Guilded. */
export const groupLabel = (g: GameGroup, index: number): string => (index === 0 ? 'Server home' : g.name);

/** The group the navigator shows: the remembered one while it still exists, else the base group (the first). */
export const selectedGroup = (groups: GameGroup[], remembered: Id | undefined): GameGroup | undefined =>
  groups.find((g) => g.id === remembered) ?? groups[0];
