import type { InfiniteData, Query, QueryClient } from '@tanstack/react-query';
import type { Channel, ForumPost, ForumThread, Id, Message, User } from '@/types/models';
import type { Page } from '@/services/types';
import { services } from '@/services/container';
import { qk } from '@/hooks/queries';
import { useTyping } from '@/stores/typingStore';

type MessagePages = InfiniteData<Page<Message>, string | undefined>;

/**
 * Applies a message event to a channel's loaded pages in place: refetching every loaded page per
 * message would cost one request per page. Search results under that channel are refreshed.
 */
function patchMessages(qc: QueryClient, channelId: Id, change: (items: Message[], first: boolean) => Message[]) {
  qc.setQueryData<MessagePages>(qk.messages(channelId), (data) => data && { ...data, pages: data.pages.map((p, i) => ({ ...p, items: change(p.items, i === 0) })) });
  void qc.invalidateQueries({ queryKey: [...qk.messages(channelId), 'search'] });
}

type ThreadData = { thread: ForumThread; posts: ForumPost[] };

/** Maps server push events onto the query cache. Production: WebSocket from the Rust backend. */
export function bindRealtime(qc: QueryClient): () => void {
  // A server signing in, out or ending its session changes who "me" is on that server only.
  const offServers = services().servers.subscribe((serverId, state) => {
    // The account is gone (signed out, session ended, awaiting approval): nothing that server told it stays in
    // memory or on screen. Open panels are reset (they show the server's state, not the old data); the rest is
    // dropped. Unreachable, incompatible or disconnected servers keep theirs: the account did not change.
    if (state === 'signed-out' || state === 'pending-approval') {
      // A key part is the server or one of its tagged ids; text that only mentions one (a search) is not.
      const names = (part: unknown): boolean => (typeof part === 'string' ? part === serverId || part.startsWith(`${serverId}|`)
        : Array.isArray(part) ? part.some(names) : typeof part === 'object' && part !== null && Object.values(part).some(names));
      const fromServer = { predicate: (q: Query) => names(q.queryKey) };
      void qc.resetQueries(fromServer).catch(() => undefined);
      qc.removeQueries({ ...fromServer, type: 'inactive' });
      // Lists merged across servers (and "me" on the primary server) hold that account's part too.
      const merged = { predicate: (q: Query) => { const [head, ...rest] = q.queryKey; return (head === 'events' && rest[2] === 'all') || ['me,primary', 'tasks,mine', 'docTree,all', 'live,all'].includes(q.queryKey.join()); } };
      void qc.resetQueries(merged).catch(() => undefined);
      qc.removeQueries({ ...merged, type: 'inactive' });
      // Conversations, notifications and user lists (a key may join several servers' ids) lose that server's items
      // now; the refetch below brings the rest up to date.
      const others = (list: unknown) => (Array.isArray(list) ? list.filter((item: { id?: unknown }) => !names(item.id)) : list);
      for (const queryKey of [qk.dms, qk.notifications, ['users']]) qc.setQueriesData({ queryKey }, others);
    }
    void qc.invalidateQueries({ queryKey: qk.account(serverId) });
    void qc.invalidateQueries({ queryKey: qk.sessions(serverId) });
    void qc.invalidateQueries({ queryKey: qk.me(serverId) });
    void qc.invalidateQueries({ queryKey: qk.me() });
    // What lists come from that server changed: signed-in servers are asked, others left out.
    void qc.invalidateQueries({ queryKey: qk.communities });
    for (const key of ['groups', 'channels', 'channel', 'members', 'users']) void qc.invalidateQueries({ queryKey: [key] });
    // Conversations and notifications are merged across servers: that server's part changed too.
    void qc.invalidateQueries({ queryKey: qk.dms });
    void qc.invalidateQueries({ queryKey: qk.notifications });
  });
  /**
   * The conversation list needs a refresh for a message in a conversation it holds (unread counts), or in a
   * channel no loaded list knows: that is how a new conversation arrives (API.md "Direct messages").
   * Messages in known community channels leave it alone, so busy channels don't re-read every server's list.
   */
  const touchesConversations = (channelId: string) => {
    if ((qc.getQueryData<Channel[]>(qk.dms) ?? []).some((c) => c.id === channelId)) return true;
    return listsHolding(channelId).length === 0;
  };
  /** The loaded community channel lists that hold a channel (normally one). */
  const listsHolding = (channelId: Id) => qc.getQueriesData<Channel[]>({ queryKey: ['channels'] }).filter(([, list]) => list?.some((c) => c.id === channelId)).map(([key]) => key);
  /** A forum post changed: its thread (if open), the forum's thread list and the board's summaries. */
  const refreshForum = (channelId: Id, threadId: Id) => {
    void qc.invalidateQueries({ queryKey: qk.thread(threadId) });
    void qc.invalidateQueries({ queryKey: qk.threads(channelId) });
    void qc.invalidateQueries({ queryKey: ['forumSummaries'] });
  };
  const isForum = (channelId: Id) => qc.getQueriesData<Channel[]>({ queryKey: ['channels'] }).some(([, list]) => list?.some((c) => c.id === channelId && c.type === 'forum'));
  /** The loaded thread holding a post, if any: `message.deleted` does not say which thread it was in. */
  const threadOf = (postId: Id) => qc.getQueriesData<ThreadData>({ queryKey: ['thread'] }).find(([, d]) => d?.posts.some((p) => p.id === postId))?.[1]?.thread.id;
  /**
   * My read reached the newest message this client holds for the channel (typically my own read of the open
   * channel, right after `message.created` refreshed the lists): clear its counts in place rather than refetch.
   */
  const readToNewest = (channelId: Id, lastReadId: Id) => {
    const newest = qc.getQueryData<MessagePages>(qk.messages(channelId))?.pages[0]?.items[0]?.id;
    if (newest !== lastReadId) return false;
    const clear = (list: Channel[] | undefined) => list?.map((c) => (c.id === channelId ? { ...c, unreadCount: 0, mentionCount: 0 } : c));
    qc.setQueriesData<Channel[]>({ queryKey: ['channels'] }, clear);
    qc.setQueryData<Channel[]>(qk.dms, clear);
    // A list fetch still in flight may have read the count before my read landed.
    return !qc.isFetching({ queryKey: ['channels'] });
  };
  const offEvents = services().realtime.subscribe((e) => {
    switch (e.type) {
      case 'message.created': {
        const m = e.message;
        // Their message ends their typing indicator; other channels' unread counts may change.
        if (m.authorId) useTyping.getState().stopped(m.channelId, m.authorId);
        // Newest first: it goes at the top of the first page, once.
        patchMessages(qc, m.channelId, (items, first) => (first && !items.some((x) => x.id === m.id) ? [m, ...items] : items));
        // Only that channel's community list: a busy channel must not re-read every community's list.
        for (const key of listsHolding(m.channelId)) void qc.invalidateQueries({ queryKey: key, exact: true });
        if (touchesConversations(m.channelId)) void qc.invalidateQueries({ queryKey: qk.dms });
        // A forum post: its thread gains it, and the list's reply count and order change.
        if (m.threadId) refreshForum(m.channelId, m.threadId);
        // A gallery post: the media channel's grid gains its files.
        if (m.attachments?.length) void qc.invalidateQueries({ queryKey: ['media', m.channelId] });
        break;
      }
      case 'forum.thread.created':
      case 'forum.thread.updated':
        void qc.invalidateQueries({ queryKey: qk.threads(e.thread.channelId) });
        void qc.invalidateQueries({ queryKey: qk.thread(e.thread.id) });
        void qc.invalidateQueries({ queryKey: ['forumSummaries'] });
        break;
      case 'forum.thread.deleted':
        void qc.invalidateQueries({ queryKey: qk.threads(e.channelId) });
        void qc.invalidateQueries({ queryKey: qk.thread(e.threadId) });
        void qc.invalidateQueries({ queryKey: ['forumSummaries'] });
        break;
      case 'message.updated':
        patchMessages(qc, e.message.channelId, (items) => items.map((x) => (x.id === e.message.id ? e.message : x)));
        if (e.message.threadId) refreshForum(e.message.channelId, e.message.threadId);
        break;
      case 'channel.read':
        if (readToNewest(e.channelId, e.lastReadId)) break;
        void qc.invalidateQueries({ queryKey: ['channels'] });
        if (touchesConversations(e.channelId)) void qc.invalidateQueries({ queryKey: qk.dms });
        break;
      case 'typing.started':
        useTyping.getState().started(e.channelId, e.userId);
        break;
      case 'message.deleted':
        // Replies stay, with replyToId cleared (API.md "Messages").
        patchMessages(qc, e.channelId, (items) => items.filter((x) => x.id !== e.messageId).map((x) => (x.replyToId === e.messageId ? { ...x, replyToId: null } : x)));
        {
          const threadId = threadOf(e.messageId);
          if (threadId) refreshForum(e.channelId, threadId);
          else if (qc.getQueryData(qk.threads(e.channelId)) || isForum(e.channelId)) {
            void qc.invalidateQueries({ queryKey: qk.threads(e.channelId) });
            void qc.invalidateQueries({ queryKey: ['forumSummaries'] });
          }
        }
        if (qc.getQueriesData({ queryKey: ['media', e.channelId] }).length) void qc.invalidateQueries({ queryKey: ['media', e.channelId] });
        break;
      case 'voice.joined':
      case 'voice.updated':
      case 'voice.left':
        void qc.invalidateQueries({ queryKey: qk.rooms(e.channelId) });
        break;
      case 'notification.created':
        void qc.invalidateQueries({ queryKey: qk.notifications });
        break;
      case 'presence.changed':
        // Member lists are patched in place (refetching them costs two requests); user lookups read the directory.
        qc.setQueriesData<User[]>({ queryKey: ['members'] }, (list) => list?.map((u) => (u.id === e.userId ? { ...u, presence: e.presence } : u)));
        void qc.invalidateQueries({ queryKey: ['users'] });
        break;
      case 'connection.state':
        if (e.state === 'online') void qc.invalidateQueries();
        break;
    }
  });
  return () => { offServers(); offEvents(); };
}
