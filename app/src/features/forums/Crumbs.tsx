import type { Channel } from '@/types/models';
import { useGroups } from '@/hooks/queries';
import { openForumBoard } from '@/features/workspaces/actions';
import { groupOfChannel } from '@/features/communities/groups';

/**
 * "Forum › section › forum › topic": Forum opens the board of the forum's area; the forum's name goes back to its
 * topic list when `onForum` is given (on a topic page), else it is the current page.
 */
export function ForumCrumbs({ channel, onForum, topic }: { channel: Channel; onForum?: () => void; topic?: string }) {
  const groups = useGroups(channel.communityId).data;
  const groupId = channel.communityId ? groupOfChannel({ groupId: channel.groupId, communityId: channel.communityId }) : null;
  const category = groups?.find((g) => g.id === groupId)?.categories.find((c) => c.channelIds.includes(channel.id) && !c.id.endsWith('#uncategorized'));
  return (
    <nav aria-label="Breadcrumb" className="mu-crumbs">
      {channel.communityId && groupId
        ? <button type="button" className="mu-link-button" onClick={() => openForumBoard(channel.communityId!, groupId)}>Forum</button>
        : <span>Forum</span>}
      {category && <><span aria-hidden>›</span><span>{category.name}</span></>}
      <span aria-hidden>›</span>
      {onForum ? <button type="button" className="mu-link-button" onClick={onForum}>{channel.name}</button> : <span aria-current="page">{channel.name}</span>}
      {topic && <><span aria-hidden>›</span><span aria-current="page" style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{topic}</span></>}
    </nav>
  );
}
