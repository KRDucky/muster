import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useUi } from '@/stores/uiStore';

const A = 'https://a.example';
const locatePost = vi.fn(async () => ({ threadId: `${A}|t1`, channelId: `${A}|f1`, postNumber: 45, page: 3 }));
const openChannel = vi.fn(async () => undefined);
vi.mock('@/services/container', () => ({ services: () => ({ collaboration: { locatePost } }) }));
vi.mock('@/features/workspaces/actions', () => ({ openChannel: (...a: unknown[]) => openChannel(...(a as [])) }));
const { openForumPost } = await import('./openPost');

describe('openForumPost', () => {
  beforeEach(() => { vi.clearAllMocks(); useUi.setState({ forumFocus: null, toasts: [] }); });

  it('hands the post to its forum, stamped with when', async () => {
    await openForumPost(`${A}|p45`);
    expect(useUi.getState().forumFocus).toMatchObject({ channelId: `${A}|f1`, threadId: `${A}|t1`, page: 3, postNumber: 45 });
    expect(typeof useUi.getState().forumFocus?.at).toBe('number');
  });

  it('leaves no focus behind when the forum fails to open', async () => {
    openChannel.mockRejectedValueOnce(new Error('panel failed'));
    await openForumPost(`${A}|p45`);
    expect(useUi.getState().forumFocus).toBeNull();
  });
});
