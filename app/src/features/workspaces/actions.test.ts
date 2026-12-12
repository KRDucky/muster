import { describe, expect, it, vi } from 'vitest';
import type { DockviewApi } from 'dockview';
import { bindDockviewApi, openForumBoard, unbindDockviewApi } from './actions';

describe('openForumBoard', () => {
  it('points an open board at the community asked for, instead of showing the one it had', () => {
    const board = { api: { component: 'forum-board', updateParameters: vi.fn(), setActive: vi.fn() }, params: { communityScope: 'https://a.example|k1' } };
    const api = { panels: [board], activePanel: null, addPanel: vi.fn() } as unknown as DockviewApi;
    bindDockviewApi(api);
    openForumBoard('https://a.example|k2');
    expect(board.api.updateParameters).toHaveBeenCalledWith({ communityScope: 'https://a.example|k2' });
    expect(board.api.setActive).toHaveBeenCalled();
    expect(api.addPanel).not.toHaveBeenCalled();
    unbindDockviewApi(api);
  });
});
