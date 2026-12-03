import { useState } from 'react';
import type { IDockviewPanelProps } from 'dockview-react';
import type { ModuleParams } from '@/types/workspace';
import { useDirectChannels } from '@/hooks/queries';
import { Avatar, Row } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';
import { ChatView } from './ChatView';

/** Conversation list + the shared ChatView. Collapses to the list only when narrow. */
export function DirectMessagesPanel(props: IDockviewPanelProps<ModuleParams>) {
  const query = useDirectChannels();
  const [selected, setSelected] = useState(props.params.channelId ?? 'dm-rook');
  return (
    <QueryState query={query}>
      {(dms) => {
        const current = dms.find((c) => c.id === selected) ?? dms[0];
        return (
          <div className="mu-panel" style={{ flexDirection: 'row' }}>
            <nav aria-label="Conversations" style={{ width: 'clamp(160px, 34%, 240px)', borderRight: '1px solid var(--mu-line)', overflow: 'auto' }}>
              {dms.map((c) => (
                <Row key={c.id} selected={c.id === current?.id} onClick={() => { setSelected(c.id); props.api.updateParameters({ channelId: c.id }); }}
                  leading={<Avatar name={c.name} />} title={c.name} trailing={c.unreadCount ? <span className="mu-badge">{c.unreadCount}</span> : null} />
              ))}
            </nav>
            <div style={{ flex: 1, minWidth: 0 }}>{current && <ChatView key={current.id} channel={current} />}</div>
          </div>
        );
      }}
    </QueryState>
  );
}
