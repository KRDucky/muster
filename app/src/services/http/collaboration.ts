import type { FormDefinition, FormField, FormResponse, FormStatus, Poll, TaskItem } from '@/types/models';
import type { CollaborationService } from '../types';
import type { ServerApi } from './serverAccess';
import { ApiError } from './client';
import { acrossServers, readAllPages } from './acrossServers';
import { sameServer } from './messages';
import { tag, tagOrNull, untag } from './scopedId';

const isRec = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null;
const str = (v: unknown): v is string => typeof v === 'string';
const num = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);
const strOrNull = (v: unknown): v is string | null => v === null || str(v);
const unexpected = () => new ApiError('invalid_response', 'The server sent an unexpected answer.');
const PRIORITIES = new Set(['high', 'medium', 'low']);
const STATUSES = new Set(['submitted', 'pending', 'approved', 'denied']);
const KINDS = new Set(['text', 'textarea', 'choice']);

function toPoll(origin: string, w: unknown): Poll {
  if (!isRec(w) || !str(w.id) || !str(w.channelId) || !strOrNull(w.authorId) || !str(w.question) || !Array.isArray(w.options)
    || !w.options.every((o) => isRec(o) && str(o.label) && num(o.votes)) || !num(w.totalVotes)
    || !(w.myVote === null || num(w.myVote)) || !strOrNull(w.closesAt) || typeof w.closed !== 'boolean') throw unexpected();
  return {
    id: tag(origin, w.id), channelId: tag(origin, w.channelId), authorId: tagOrNull(origin, w.authorId), question: w.question,
    options: (w.options as { label: string; votes: number }[]).map((o) => ({ label: o.label, votes: o.votes })),
    totalVotes: w.totalVotes, myVote: w.myVote as number | null, closesAt: w.closesAt, closed: w.closed,
  };
}

function toTask(origin: string, w: unknown): TaskItem {
  if (!isRec(w) || !str(w.id) || !strOrNull(w.channelId) || !strOrNull(w.creatorId) || !strOrNull(w.assigneeId) || !str(w.title)
    || !strOrNull(w.due) || !str(w.priority) || !PRIORITIES.has(w.priority) || typeof w.done !== 'boolean') throw unexpected();
  return {
    id: tag(origin, w.id), channelId: tagOrNull(origin, w.channelId), creatorId: tagOrNull(origin, w.creatorId),
    assigneeId: tagOrNull(origin, w.assigneeId), title: w.title, due: w.due, priority: w.priority as TaskItem['priority'], done: w.done,
  };
}

function toFields(w: unknown): FormField[] {
  if (!Array.isArray(w)) throw unexpected();
  return w.map((f) => {
    if (!isRec(f) || !str(f.id) || !str(f.label) || !str(f.kind) || !KINDS.has(f.kind)) throw unexpected();
    return {
      id: f.id, label: f.label, kind: f.kind as FormField['kind'], required: f.required === true,
      ...(str(f.help) ? { help: f.help } : {}),
      ...(Array.isArray(f.options) && f.options.every(str) ? { options: f.options as string[] } : {}),
      ...(num(f.minLength) ? { minLength: f.minLength } : {}),
    };
  });
}

const answersOf = (w: unknown): Record<string, string> | null => {
  if (w === null || w === undefined) return null;
  if (!isRec(w) || !Object.values(w).every(str)) throw unexpected();
  return { ...(w as Record<string, string>) };
};

function toForm(origin: string, w: unknown): FormDefinition {
  if (!isRec(w) || !str(w.id) || !str(w.channelId) || !str(w.title) || !str(w.description) || (w.kind !== 'application' && w.kind !== 'form')
    || !(w.myStatus === null || w.myStatus === undefined || (str(w.myStatus) && STATUSES.has(w.myStatus))) || !num(w.responseCount)) throw unexpected();
  return {
    id: tag(origin, w.id), channelId: tag(origin, w.channelId), title: w.title, description: w.description, kind: w.kind,
    fields: toFields(w.fields), myResponse: answersOf(w.myResponse), myStatus: (w.myStatus as FormStatus | null | undefined) ?? null, responseCount: w.responseCount,
  };
}

function toResponse(origin: string, w: unknown): FormResponse {
  if (!isRec(w) || !str(w.id) || !str(w.channelId) || !str(w.userId) || !str(w.status) || !STATUSES.has(w.status)
    || !strOrNull(w.reviewerId ?? null) || !str(w.createdAt)) throw unexpected();
  return {
    id: tag(origin, w.id), channelId: tag(origin, w.channelId), userId: tag(origin, w.userId), fields: toFields(w.fields),
    answers: answersOf(w.answers) ?? {}, status: w.status as FormStatus, reviewerId: tagOrNull(origin, (w.reviewerId as string | null | undefined) ?? null), createdAt: w.createdAt,
  };
}

const items = (w: unknown): unknown[] => {
  if (!isRec(w) || !Array.isArray(w.items)) throw unexpected();
  return w.items;
};
const pageQuery = (cursor: string | null) => {
  const q = new URLSearchParams({ limit: '100' });
  if (cursor) q.set('cursor', cursor);
  return q;
};
const nextOf = (w: unknown) => (isRec(w) && str(w.nextCursor) ? w.nextCursor : null);

type Live = Omit<CollaborationService, 'listThreads' | 'getForumSummaries' | 'getThread' | 'reply' | 'createThread' | 'updateThread' | 'deleteThread'>;

/** Polls, task lists and forms over HTTP. Every id names its server; calls go there only. */
export function createCollaboration(api: ServerApi, onLeftOut: (list: string, origins: string[]) => void = () => {}): Live {
  /** A task's fields on the wire: an assignee must be on the task's own server. */
  const taskBody = (origin: string, input: Record<string, unknown>) => {
    const body: Record<string, unknown> = { ...input };
    if (typeof input.assigneeId === 'string') body.assigneeId = sameServer(origin, input.assigneeId);
    return body;
  };
  return {
    async listPolls(channelId) {
      const { origin, id } = untag(channelId);
      return readAllPages(async (cursor) => {
        const w = await api.call(origin, `/channels/${id}/polls`, { query: pageQuery(cursor) });
        return { items: items(w).map((p) => toPoll(origin, p)), nextCursor: nextOf(w) };
      });
    },
    async createPoll(channelId, input) {
      const { origin, id } = untag(channelId);
      return toPoll(origin, await api.call(origin, `/channels/${id}/polls`, { method: 'POST', body: { question: input.question, options: input.options, ...(input.closesAt ? { closesAt: input.closesAt } : {}) } }));
    },
    async vote(pollId, option) {
      const { origin, id } = untag(pollId);
      return toPoll(origin, await api.call(origin, `/polls/${id}/vote`, { method: 'PUT', body: { option } }));
    },
    async closePoll(pollId) {
      const { origin, id } = untag(pollId);
      return toPoll(origin, await api.call(origin, `/polls/${id}/close`, { method: 'POST' }));
    },
    async deletePoll(pollId) {
      const { origin, id } = untag(pollId);
      await api.call(origin, `/polls/${id}`, { method: 'DELETE' });
    },

    async listTasks(channelId) {
      if (channelId === null) {
        const down = api.unreachable();
        return acrossServers(api.signedIn(), async (origin) => items(await api.call(origin, '/tasks')).map((t) => toTask(origin, t)),
          (failed) => onLeftOut('tasks', [...down, ...failed]));
      }
      const { origin, id } = untag(channelId);
      return items(await api.call(origin, `/channels/${id}/tasks`)).map((t) => toTask(origin, t));
    },
    async createTask(channelId, input, serverId) {
      if (channelId === null) {
        const origin = serverId ?? api.signedIn()[0];
        if (!origin) throw new ApiError('unauthorized', 'Sign in to a server to keep personal tasks.');
        return toTask(origin, await api.call(origin, '/tasks', { method: 'POST', body: taskBody(origin, { ...input }) }));
      }
      const { origin, id } = untag(channelId);
      return toTask(origin, await api.call(origin, `/channels/${id}/tasks`, { method: 'POST', body: taskBody(origin, { ...input }) }));
    },
    async updateTask(taskId, patch) {
      const { origin, id } = untag(taskId);
      return toTask(origin, await api.call(origin, `/tasks/${id}`, { method: 'PATCH', body: taskBody(origin, { ...patch }) }));
    },
    async deleteTask(taskId) {
      const { origin, id } = untag(taskId);
      await api.call(origin, `/tasks/${id}`, { method: 'DELETE' });
    },

    async getForm(channelId) {
      const { origin, id } = untag(channelId);
      try {
        return toForm(origin, await api.call(origin, `/channels/${id}/form`));
      } catch (e) {
        if (e instanceof ApiError && (e.status === 404 || e.code === 'not_found')) return null;
        throw e;
      }
    },
    async saveForm(channelId, input) {
      const { origin, id } = untag(channelId);
      return toForm(origin, await api.call(origin, `/channels/${id}/form`, { method: 'PUT', body: input }));
    },
    async submitForm(channelId, answers) {
      const { origin, id } = untag(channelId);
      return toForm(origin, await api.call(origin, `/channels/${id}/form/responses`, { method: 'POST', body: { answers } }));
    },
    async listResponses(channelId) {
      const { origin, id } = untag(channelId);
      return readAllPages(async (cursor) => {
        const w = await api.call(origin, `/channels/${id}/form/responses`, { query: pageQuery(cursor) });
        return { items: items(w).map((r) => toResponse(origin, r)), nextCursor: nextOf(w) };
      });
    },
    async decideResponse(responseId, decision) {
      const { origin, id } = untag(responseId);
      await api.call(origin, `/form-responses/${id}/${decision}`, { method: 'POST' });
    },
  };
}
