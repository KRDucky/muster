import type { QueryClient } from '@tanstack/react-query';
import { services } from '@/services/container';
import { qk } from '@/hooks/queries';
import { useTyping } from '@/stores/typingStore';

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
    for (const key of ['groups', 'channels', 'channel']) void qc.invalidateQueries({ queryKey: [key] });
  });
  const offEvents = services().realtime.subscribe((e) => {
    switch (e.type) {
      case 'message.created':
        // Their message ends their typing indicator; other channels' unread counts may change.
        if (e.message.authorId) useTyping.getState().stopped(e.message.channelId, e.message.authorId);
        void qc.invalidateQueries({ queryKey: qk.messages(e.message.channelId) });
        void qc.invalidateQueries({ queryKey: ['channels'] });
        break;
      case 'message.updated':
        void qc.invalidateQueries({ queryKey: qk.messages(e.message.channelId) });
        break;
      case 'channel.read':
        void qc.invalidateQueries({ queryKey: ['channels'] });
        break;
      case 'typing.started':
        useTyping.getState().started(e.channelId, e.userId);
        break;
      case 'message.deleted':
        void qc.invalidateQueries({ queryKey: qk.messages(e.channelId) });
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
