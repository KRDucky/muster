import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Channel, ChannelPage } from '@/types/models';
import { ApiError } from '@/services/http/client';

const A = 'https://a.example';
const R = `${A}|r1`;
const BOB = `${A}|u2`;
let perms: string[] = [];
const rules = (extra: Partial<ChannelPage> = {}): ChannelPage => ({ channelId: R, markdown: '# Rules\n\n1. Be kind', revision: 3, updatedAt: '2026-12-10T00:00:00Z', acceptedRevision: null, ...extra });
const pages = {
  getPage: vi.fn(async (): Promise<ChannelPage> => rules()),
  savePage: vi.fn(async (_c: string, markdown: string) => rules({ markdown, revision: 4 })),
  acceptRules: vi.fn(async () => undefined),
  listAcceptances: vi.fn(async () => [{ userId: BOB, revision: 2, acceptedAt: '2026-12-09T00:00:00Z' }]),
};
vi.mock('@/services/container', () => ({
  services: () => ({
    pages,
    communities: { getMyPermissions: async () => perms },
    identity: { getUsers: async () => [{ id: BOB, displayName: 'Bob' }] },
  }),
}));
const { PageView } = await import('./PageView');
const show = (type: 'rules' | 'welcome' = 'rules') => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider>
  <PageView channel={{ id: R, name: type, type, communityId: `${A}|k1` } as Channel} />
</Tooltip.Provider></QueryClientProvider>);

beforeEach(() => { vi.clearAllMocks(); perms = []; pages.getPage.mockResolvedValue(rules()); });

describe('welcome and rules pages', () => {
  it("shows the server's page, and says when it was never written", async () => {
    show();
    expect(await screen.findByRole('heading', { name: 'Rules' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Edit page' })).toBeNull();
    pages.getPage.mockResolvedValue({ channelId: R, markdown: '', revision: 0, updatedAt: null });
    show('welcome');
    expect(await screen.findByText('Nothing here yet')).toBeTruthy();
  });

  it('accepts the rules at the revision shown', async () => {
    pages.acceptRules.mockImplementationOnce(async () => { pages.getPage.mockResolvedValue(rules({ acceptedRevision: 3 })); });
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'I have read and accept the rules' }));
    await waitFor(() => expect(pages.acceptRules).toHaveBeenCalledWith(R, 3));
    expect(await screen.findByText(/You accepted these rules/)).toBeTruthy();
  });

  it('asks again after the rules changed', async () => {
    pages.getPage.mockResolvedValue(rules({ acceptedRevision: 2 }));
    show();
    expect(await screen.findByText('The rules changed since you accepted them.')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'I have read and accept the rules' })).toBeTruthy();
  });

  it('lets a manager edit the page on the revision they read, keeping their text on a conflict', async () => {
    perms = ['channels.manage'];
    pages.savePage.mockRejectedValueOnce(new ApiError('revision_conflict', 'Changed', 409));
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Edit page' }));
    fireEvent.change(screen.getByLabelText('Page text'), { target: { value: '# Rules\n\n1. Be kinder' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save page' }));
    expect(await screen.findByText(/Someone changed this page; your text is kept/)).toBeTruthy();
    expect((screen.getByLabelText('Page text') as HTMLTextAreaElement).value).toBe('# Rules\n\n1. Be kinder');
    expect(pages.savePage).toHaveBeenCalledWith(R, '# Rules\n\n1. Be kinder', 3);
  });

  it('shows a manager who accepted which revision', async () => {
    perms = ['*'];
    show();
    const list = await screen.findByRole('list', { name: 'Who accepted' });
    expect(await within(list).findByText(/Bob/)).toBeTruthy();
    expect(within(list).getByText(/revision 2 · before the latest/)).toBeTruthy();
  });
});
