import type { Id } from '@/types/models';
import type { AdministrationService, CommunityService } from '../types';
import type { ServerApi } from './serverAccess';
import { ApiError } from './client';
import { notAvailable } from './notAvailable';
import { untag } from './scopedId';

const num = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);

/** What has landed of community administration: Discord import and channel archiving. */
export function createAdministration(api: ServerApi, communities: Pick<CommunityService, 'updateChannel'>) {
  return {
    async importDiscordTemplate(communityId: Id, url: string) {
      const { origin, id } = untag(communityId);
      const result = await api.call<unknown>(origin, `/communities/${id}/import/discord`, { method: 'POST', body: { url } });
      const r = result as Record<string, unknown> | null;
      if (!r || !num(r.categories) || !num(r.channels) || !num(r.roles)) throw new ApiError('invalid_response', 'The server sent an unexpected answer.');
      return { categories: r.categories, channels: r.channels, roles: r.roles };
    },
    async archiveChannel(communityId: Id, channelId: Id, archived: boolean) {
      await communities.updateChannel(communityId, channelId, { archived });
    },
  };
}

/** The live administration service: what has landed, and `not_available` for the rest. */
export function liveAdministration(mock: AdministrationService, live: ReturnType<typeof createAdministration>): AdministrationService {
  return { ...notAvailable(mock), ...live };
}
