import type { Channel, Id } from '@/types/models';
import { ThreadView } from '@/features/channels/ChannelViews';

export interface TopicPageProps {
  threadId: Id;
  channel: Channel;
  /** The page to open (from 1). */
  page: number;
  /** The post number to scroll to, if any. */
  focusPost?: number;
  onBack: () => void;
}

/** One topic, a page at a time. For now the whole thread (the classic topic page replaces it). */
export function TopicPage({ threadId, channel, onBack }: TopicPageProps) {
  return <ThreadView threadId={threadId} channel={channel} onBack={onBack} />;
}
