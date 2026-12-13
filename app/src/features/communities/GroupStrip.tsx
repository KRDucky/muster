import { useState } from 'react';
import { Plus } from 'lucide-react';
import type { Channel, Community, GameGroup, Id } from '@/types/models';
import { CommunityIcon } from '@/components/ui/CommunityIcon';
import { NewGroupDialog } from './StructureDialogs';

/** The base group (community-wide channels) is "Server home", as in Guilded. */
const label = (g: GameGroup, i: number) => (i === 0 ? 'Server home' : g.name);

/** What a group's channels hold that the member has not seen: a mention wins over unread. Muted channels count mentions only, as their rows do. */
export function groupActivity(group: GameGroup, channels: Channel[], muted: Record<Id, boolean>): 'mention' | 'unread' | null {
  const ids = new Set(group.categories.flatMap((c) => c.channelIds));
  const mine = channels.filter((c) => ids.has(c.id));
  if (mine.some((c) => c.mentionCount > 0)) return 'mention';
  return mine.some((c) => c.unreadCount > 0 && !muted[c.id]) ? 'unread' : null;
}

/** Activity in words, for names a screen reader or a dropdown shows. */
const spoken = (activity: ReturnType<typeof groupActivity>) => (activity === 'mention' ? 'mentioned' : activity ?? '');

interface StripProps {
  community: Community;
  groups: GameGroup[];
  channels: Channel[];
  muted?: Record<Id, boolean>;
  selectedId: Id | undefined;
  onSelect(id: Id): void;
  canAdd: boolean;
}

/** A column of group icons beside the channel list (wide screens). */
export function GroupStrip({ community, groups, channels, muted = {}, selectedId, onSelect, canAdd }: StripProps) {
  const [adding, setAdding] = useState(false);
  return (
    <nav className="mu-group-strip" aria-label="Game groups">
      {groups.map((g, i) => {
        const name = label(g, i);
        const activity = groupActivity(g, channels, muted);
        return (
          <button key={g.id} type="button" className="mu-group-item" aria-label={activity ? `${name}, ${spoken(activity)}` : name} title={name} aria-pressed={g.id === selectedId} onClick={() => onSelect(g.id)}>
            <CommunityIcon name={name} iconId={g.iconId} size={36} />
            {activity && <span className="mu-group-dot" data-tone={activity} aria-hidden>{activity === 'mention' ? '@' : ''}</span>}
          </button>
        );
      })}
      {canAdd && <button type="button" className="mu-group-item mu-group-add" aria-label="New game group" title="New game group" onClick={() => setAdding(true)}><Plus size={18} aria-hidden /></button>}
      {adding && <NewGroupDialog community={community} open onOpenChange={setAdding} />}
    </nav>
  );
}

/** The same choice as a dropdown, for narrow screens; options say where mentions and unread messages are. */
export function GroupPicker({ groups, channels, muted = {}, selectedId, onSelect }: { groups: GameGroup[]; channels: Channel[]; muted?: Record<Id, boolean>; selectedId: Id | undefined; onSelect(id: Id): void }) {
  return (
    <select className="mu-input" aria-label="Game group" value={selectedId ?? ''} onChange={(e) => onSelect(e.target.value)}>
      {groups.map((g, i) => { const a = groupActivity(g, channels, muted); return <option key={g.id} value={g.id}>{a ? `${label(g, i)} (${spoken(a)})` : label(g, i)}</option>; })}
    </select>
  );
}
