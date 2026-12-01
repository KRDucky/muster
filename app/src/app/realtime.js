import { services } from '@/services/container';
import { qk } from '@/hooks/queries';
/** Maps server push events onto the query cache. Production: WebSocket from the Rust backend. */
export function bindRealtime(qc) {
    return services().realtime.subscribe((e) => {
        switch (e.type) {
            case 'message.created':
            case 'message.updated':
                void qc.invalidateQueries({ queryKey: qk.messages(e.message.channelId) });
                break;
            case 'voice.room.updated':
                void qc.invalidateQueries({ queryKey: qk.rooms(e.room.channelId) });
                break;
            case 'notification.created':
                void qc.invalidateQueries({ queryKey: qk.notifications });
                break;
            case 'presence.changed':
                void qc.invalidateQueries({ queryKey: ['users'] });
                break;
            case 'connection.state':
                if (e.state === 'online')
                    void qc.invalidateQueries();
                break;
        }
    });
}
