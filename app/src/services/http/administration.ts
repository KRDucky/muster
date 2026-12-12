import type { Id, MemberApplication } from '@/types/models';
import type { AdministrationService, CommunityService } from '../types';
import type { ServerApi } from './serverAccess';
import { ApiError } from './client';
import { notAvailable } from './notAvailable';
import { tag, untag } from './scopedId';

const num = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);

const str = (v: unknown): v is string => typeof v === 'string';
const strs = (v: unknown): string[] => (Array.isArray(v) ? v.filter(str) : []);

/** A community application as the server sends it (API.md "Recruitment and applications"). */
function toApplication(origin: string, w: unknown): MemberApplication {
  const r = w as Record<string, unknown> | null;
  if (!r || !str(r.id) || !str(r.communityId) || !str(r.status)) throw new ApiError('invalid_response', 'The server sent an unexpected answer.');
  const questions = strs(r.questions);
  const answers = strs(r.answers);
  return {
    // The id carries its community: deciding needs both, and the list may be gone by then.
    id: tag(origin, `${r.communityId}:${r.id}`),
    communityId: tag(origin, r.communityId),
    applicantName: str(r.displayName) ? r.displayName : str(r.username) ? r.username : 'Someone',
    game: '',
    timezone: '',
    submittedAt: str(r.createdAt) ? r.createdAt : '',
    status: r.status === 'approved' || r.status === 'denied' ? r.status : 'pending',
    answers: questions.map((question, i) => ({ question, answer: answers[i] ?? '' })),
  };
}

/** What has landed of community administration: Discord import, channel archiving, and applications. */
export function createAdministration(api: ServerApi, communities: Pick<CommunityService, 'updateChannel'>) {
  const listed = new Map<Id, MemberApplication>();
  return {
    async listApplications(communityId: Id): Promise<MemberApplication[]> {
      const { origin, id } = untag(communityId);
      const result = await api.call<unknown>(origin, `/communities/${id}/applications`, { query: new URLSearchParams({ status: 'pending' }) });
      const items = Array.isArray(result) ? result : (result as { items?: unknown } | null)?.items;
      if (!Array.isArray(items)) throw new ApiError('invalid_response', 'The server sent an unexpected answer.');
      const list = items.map((w) => toApplication(origin, w));
      for (const a of list) listed.set(a.id, a);
      return list;
    },
    async decideApplication(applicationId: Id, decision: 'approved' | 'denied'): Promise<MemberApplication> {
      const { origin, id } = untag(applicationId);
      const [community, application] = id.split(':');
      if (!community || !application) throw new ApiError('invalid_id', 'That application is not from a Muster server.');
      await api.call<unknown>(origin, `/communities/${community}/applications/${application}/${decision === 'approved' ? 'approve' : 'deny'}`, { method: 'POST' });
      // The server answers 204: the decision is the listed application with its new status.
      const known = listed.get(applicationId);
      return { ...(known ?? { id: applicationId, communityId: tag(origin, community), applicantName: '', game: '', timezone: '', submittedAt: '', answers: [] }), status: decision };
    },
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
