import type { Id } from '@/types/models';
import { services } from '@/services/container';
import { ApiError } from '@/services/http/client';
import { useUi, type UiState } from '@/stores/uiStore';
import { openChannel } from '@/features/workspaces/actions';
import { problemOf } from '@/lib/problem';

/**
 * Opens a forum post (a permalink or a notification): asks the server where it is, then opens its forum, whose
 * topic list shows that topic page scrolled to the post. A post that is gone opens the forum's topic list instead.
 */
export async function openForumPost(postId: Id, channelId?: Id) {
  let mine: UiState['forumFocus'] = null;
  try {
    const at = await services().collaboration.locatePost(postId);
    mine = { channelId: at.channelId, threadId: at.threadId, page: at.page, postNumber: at.postNumber, at: Date.now() };
    useUi.getState().set({ forumFocus: mine });
    await openChannel(at.channelId);
  } catch (e) {
    // Only this open's own focus: another post's may still be waiting for its forum.
    if (mine && useUi.getState().forumFocus === mine) useUi.getState().set({ forumFocus: null });
    if (channelId) void openChannel(channelId);
    useUi.getState().toast(e instanceof ApiError && e.status === 404 ? 'That post was removed' : problemOf(e));
  }
}
