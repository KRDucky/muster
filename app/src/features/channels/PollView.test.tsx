import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Channel, Poll } from '@/types/models';
import { ApiError } from '@/services/http/client';

const A = 'https://a.example';
const ME = `${A}|u1`;
const poll = (extra: Partial<Poll> = {}): Poll => ({
  id: `${A}|x1`, channelId: `${A}|p1`, authorId: `${A}|u2`, question: 'Next op map?',
  options: [{ label: 'Everon', votes: 3 }, { label: 'Arland', votes: 1 }], totalVotes: 4, myVote: 0, closesAt: null, closed: false, ...extra,
});
const collaboration = {
  listPolls: vi.fn(async () => [poll()]),
  createPoll: vi.fn(async () => poll()), vote: vi.fn(async () => poll()), closePoll: vi.fn(async () => poll({ closed: true })), deletePoll: vi.fn(async () => undefined),
};
vi.mock('@/services/container', () => ({
  services: () => ({
    collaboration,
    identity: { me: async () => ({ id: ME, handle: 'alice', displayName: 'Alice' }), getUsers: async () => [] },
    communities: { listMyCommunities: async () => [{ id: `${A}|k1`, name: 'Wing', myRole: 'Member' }] },
  }),
}));
const { PollView } = await import('./ChannelViews');
const { ChannelBody } = await import('./ChannelPanel');
const channel = { id: `${A}|p1`, name: 'polls', type: 'poll', communityId: `${A}|k1` } as Channel;
const show = () => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider><PollView channel={channel} /></Tooltip.Provider></QueryClientProvider>);

beforeEach(() => { vi.clearAllMocks(); collaboration.listPolls.mockResolvedValue([poll()]); vi.spyOn(window, 'confirm').mockReturnValue(true); });

describe('polls', () => {
  it("shows the server's counts and my vote; clicking my vote withdraws it", async () => {
    show();
    const mine = await screen.findByRole('button', { name: /Everon, 3 votes, 75%/ });
    expect(mine.getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByText(/4 votes/)).toBeTruthy();
    fireEvent.click(mine);
    await waitFor(() => expect(collaboration.vote).toHaveBeenCalledWith(`${A}|x1`, null));
    fireEvent.click(screen.getByRole('button', { name: /Arland/ }));
    await waitFor(() => expect(collaboration.vote).toHaveBeenCalledWith(`${A}|x1`, 1));
  });

  it('creates a poll from the non-empty options, with no closing time when left blank', async () => {
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'New poll' }));
    fireEvent.change(screen.getByLabelText('Question'), { target: { value: 'Which night?' } });
    fireEvent.change(screen.getByLabelText('Options, one per line'), { target: { value: 'Friday\n\n Saturday \n' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create poll' }));
    await waitFor(() => expect(collaboration.createPoll).toHaveBeenCalledWith(channel.id, { question: 'Which night?', options: ['Friday', 'Saturday'], closesAt: null }));
  });

  it("offers close and delete only on my own polls", async () => {
    collaboration.listPolls.mockResolvedValue([poll(), poll({ id: `${A}|x2`, question: 'Mine?', authorId: ME })]);
    show();
    await screen.findByText('Mine?');
    expect(screen.getAllByRole('button', { name: 'Close poll' })).toHaveLength(1);
    fireEvent.click(screen.getByRole('button', { name: 'Close poll' }));
    await waitFor(() => expect(collaboration.closePoll).toHaveBeenCalledWith(`${A}|x2`));
    fireEvent.click(screen.getByRole('button', { name: 'Delete poll' }));
    await waitFor(() => expect(collaboration.deletePoll).toHaveBeenCalledWith(`${A}|x2`));
  });

  it('shows a closed poll as results only', async () => {
    collaboration.listPolls.mockResolvedValueOnce([poll({ closed: true })]);
    show();
    expect((await screen.findByRole('button', { name: /Arland/ })).hasAttribute('disabled')).toBe(true);
    expect(screen.getByText(/Closed/)).toBeTruthy();
  });

  it("shows the server's reason when a vote is refused", async () => {
    collaboration.vote.mockRejectedValueOnce(new ApiError('validation_failed', 'One or more fields are invalid', 400, { option: 'Not one of the options' }));
    show();
    fireEvent.click(await screen.findByRole('button', { name: /Arland/ }));
    expect((await screen.findByRole('alert')).textContent).toContain('Not one of the options');
  });

  it('does not carry a half-written poll into another poll channel', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const tree = (c: Channel) => <QueryClientProvider client={client}><Tooltip.Provider><ChannelBody channel={c} panel={{} as never} /></Tooltip.Provider></QueryClientProvider>;
    const view = render(tree(channel));
    fireEvent.click(await screen.findByRole('button', { name: 'New poll' }));
    fireEvent.change(screen.getByLabelText('Question'), { target: { value: 'For channel one' } });
    view.rerender(tree({ ...channel, id: `${A}|p2`, name: 'other' } as Channel));
    await screen.findByRole('button', { name: 'New poll' });
    expect(screen.queryByLabelText('Question')).toBeNull();
  });
});
