import type { QueryClient } from '@tanstack/react-query';
import { services } from '@/services/container';
import { qk } from '@/hooks/queries';

/** Maps server push events onto the query cache. Production: WebSocket from the Rust backend. */
export function bindRealtime(qc: QueryClient): () => void {
  // A server signing in, out or ending its session changes who "me" is on that server only.
  const offServers = services().servers.subscribe((serverId) => {
    void qc.invalidateQueries({ queryKey: qk.account(serverId) });
    void qc.invalidateQueries({ queryKey: qk.sessions(serverId) });
    void qc.invalidateQueries({ queryKey: ['me'] });
  });
  const offEvents = services().realtime.subscribe((e) => {
    switch (e.type) {
      case 'message.created':
      case 'message.updated':
        void qc.invalidateQueries({ queryKey: qk.messages(e.message.channelId) });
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
