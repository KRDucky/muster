import type { InfiniteData, QueryClient } from '@tanstack/react-query';
import type { Channel, Id, Message } from '@/types/models';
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

/** Maps server push events onto the query cache. Production: WebSocket from the Rust backend. */
export function bindRealtime(qc: QueryClient): () => void {
  // A server signing in, out or ending its session changes who "me" is on that server only.
  const offServers = services().servers.subscribe((serverId) => {
    void qc.invalidateQueries({ queryKey: qk.account(serverId) });
    void qc.invalidateQueries({ queryKey: qk.sessions(serverId) });
    void qc.invalidateQueries({ queryKey: qk.me(serverId) });
    void qc.invalidateQueries({ queryKey: qk.me() });
    // What lists come from that server changed: signed-in servers are asked, others left out.
    void qc.invalidateQueries({ queryKey: qk.communities });
    for (const key of ['groups', 'channels', 'channel', 'members']) void qc.invalidateQueries({ queryKey: [key] });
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
    return !qc.getQueriesData<Channel[]>({ queryKey: ['channels'] }).some(([, list]) => list?.some((c) => c.id === channelId));
  };
  const offEvents = services().realtime.subscribe((e) => {
    switch (e.type) {
      case 'message.created': {
        const m = e.message;
        // Their message ends their typing indicator; other channels' unread counts may change.
        if (m.authorId) useTyping.getState().stopped(m.channelId, m.authorId);
        // Newest first: it goes at the top of the first page, once.
        patchMessages(qc, m.channelId, (items, first) => (first && !items.some((x) => x.id === m.id) ? [m, ...items] : items));
        void qc.invalidateQueries({ queryKey: ['channels'] });
        if (touchesConversations(m.channelId)) void qc.invalidateQueries({ queryKey: qk.dms });
        // A forum post: its thread gains it, and the list's reply count and order change.
        if (m.threadId) {
          void qc.invalidateQueries({ queryKey: qk.thread(m.threadId) });
          void qc.invalidateQueries({ queryKey: qk.threads(m.channelId) });
          void qc.invalidateQueries({ queryKey: ['forumSummaries'] });
        }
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
        break;
      case 'channel.read':
        void qc.invalidateQueries({ queryKey: ['channels'] });
        if (touchesConversations(e.channelId)) void qc.invalidateQueries({ queryKey: qk.dms });
        break;
      case 'typing.started':
        useTyping.getState().started(e.channelId, e.userId);
        break;
      case 'message.deleted':
        // Replies stay, with replyToId cleared (API.md "Messages").
        patchMessages(qc, e.channelId, (items) => items.filter((x) => x.id !== e.messageId).map((x) => (x.replyToId === e.messageId ? { ...x, replyToId: null } : x)));
        break;
      case 'voice.room.updated':
        void qc.invalidateQueries({ queryKey: qk.rooms(e.room.channelId) });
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
        void qc.invalidateQueries({ queryKey: ['users'] });
        break;
      case 'connection.state':
        if (e.state === 'online') void qc.invalidateQueries();
        break;
    }
  });
  return () => { offServers(); offEvents(); };
}
