import type { Id, MemberApplication, Role } from '@/types/models';
import type { AdministrationService, CommunityService, PermissionInfo, RoleInput } from '../types';
import type { ServerApi } from './serverAccess';
import { ApiError } from './client';
import { notAvailable } from './notAvailable';
import { tag, untag } from './scopedId';
import { num, str } from './guards';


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

/** The raw id of `tagged`, refused unless it is on `origin`. */
function sameServer(origin: string, tagged: Id): string {
  const { origin: o, id } = untag(tagged);
  if (o !== origin) throw new ApiError('invalid_id', 'That is not from this community.');
  return id;
}

/** A role's editable fields as the server takes them; only `#rrggbb` is a colour. */
const wireRole = (r: RoleInput) => ({ name: r.name.trim(), color: /^#[0-9a-f]{6}$/i.test(r.color) ? r.color : null, permissions: r.permissions });

/** A role as the server sends it (API.md "Roles"). */
function toRole(origin: string, communityId: Id, w: unknown): Role {
  const r = w as Record<string, unknown> | null;
  if (!r || !str(r.id) || !str(r.name) || !num(r.position)) throw new ApiError('invalid_response', 'The server sent an unexpected answer.');
  return {
    id: tag(origin, r.id),
    communityId,
    groupId: str(r.groupId) ? tag(origin, r.groupId) : null,
    name: r.name,
    // A role without a colour shows in the muted text colour.
    color: str(r.color) ? r.color : 'var(--mu-text-2)',
    position: r.position,
    permissions: strs(r.permissions),
    memberCount: num(r.memberCount) ? r.memberCount : 0,
    isDefault: r.isDefault === true,
  };
}

/** What has landed of community administration: Discord import, channel archiving, applications, and roles. */
export function createAdministration(api: ServerApi, communities: Pick<CommunityService, 'updateChannel'>) {
  return {
    async listApplications(communityId: Id): Promise<MemberApplication[]> {
      const { origin, id } = untag(communityId);
      const result = await api.call<unknown>(origin, `/communities/${id}/applications`, { query: new URLSearchParams({ status: 'pending' }) });
      const items = Array.isArray(result) ? result : (result as { items?: unknown } | null)?.items;
      if (!Array.isArray(items)) throw new ApiError('invalid_response', 'The server sent an unexpected answer.');
      return items.map((w) => toApplication(origin, w));
    },
    async decideApplication(applicationId: Id, decision: 'approved' | 'denied') {
      const { origin, id } = untag(applicationId);
      const [community, application] = id.split(':');
      if (!community || !application) throw new ApiError('invalid_id', 'That application is not from a Muster server.');
      await api.call<unknown>(origin, `/communities/${community}/applications/${application}/${decision === 'approved' ? 'approve' : 'deny'}`, { method: 'POST' });
    },
    async importDiscordTemplate(communityId: Id, url: string) {
      const { origin, id } = untag(communityId);
      const result = await api.call<unknown>(origin, `/communities/${id}/import/discord`, { method: 'POST', body: { url } });
      const r = result as Record<string, unknown> | null;
      if (!r || !num(r.categories) || !num(r.channels) || !num(r.roles)) throw new ApiError('invalid_response', 'The server sent an unexpected answer.');
      return { categories: r.categories, channels: r.channels, roles: r.roles };
    },
    async listRoles(communityId: Id): Promise<Role[]> {
      const { origin, id } = untag(communityId);
      const result = await api.call<unknown>(origin, `/communities/${id}/roles`);
      const items = (result as { items?: unknown } | null)?.items;
      if (!Array.isArray(items)) throw new ApiError('invalid_response', 'The server sent an unexpected answer.');
      return items.map((w) => toRole(origin, communityId, w));
    },
    async listPermissions(communityId: Id): Promise<PermissionInfo[]> {
      const result = await api.call<unknown>(untag(communityId).origin, '/permissions');
      if (!Array.isArray(result)) throw new ApiError('invalid_response', 'The server sent an unexpected answer.');
      return result.filter((p): p is PermissionInfo => !!p && str(p.name) && str(p.description)).map((p) => ({ name: p.name, description: p.description, channelScoped: p.channelScoped === true }));
    },
    async createRole(communityId: Id, input: RoleInput & { groupId?: Id | null }): Promise<Role> {
      const { origin, id } = untag(communityId);
      const groupId = input.groupId ? sameServer(origin, input.groupId) : undefined;
      const created = await api.call<unknown>(origin, `/communities/${id}/roles`, { method: 'POST', body: { ...wireRole(input), ...(groupId ? { groupId } : {}) } });
      return toRole(origin, communityId, created);
    },
    async updateRole(communityId: Id, roleId: Id, input: RoleInput & { position: number }): Promise<Role> {
      const { origin, id } = untag(communityId);
      const updated = await api.call<unknown>(origin, `/communities/${id}/roles/${sameServer(origin, roleId)}`, { method: 'PUT', body: { ...wireRole(input), position: input.position } });
      return toRole(origin, communityId, updated);
    },
    async cloneRole(communityId: Id, roleId: Id): Promise<Role> {
      const { origin, id } = untag(communityId);
      const copy = await api.call<unknown>(origin, `/communities/${id}/roles/${sameServer(origin, roleId)}/clone`, { method: 'POST', body: {} });
      return toRole(origin, communityId, copy);
    },
    async deleteRole(communityId: Id, roleId: Id) {
      const { origin, id } = untag(communityId);
      const role = untag(roleId);
      if (role.origin !== origin) throw new ApiError('invalid_id', 'That role is not from this community.');
      await api.call<unknown>(origin, `/communities/${id}/roles/${role.id}`, { method: 'DELETE' });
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
