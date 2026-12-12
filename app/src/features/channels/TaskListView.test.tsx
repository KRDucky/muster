import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { TaskItem } from '@/types/models';
import { ApiError } from '@/services/http/client';
import { useLeftOut } from '@/stores/leftOutStore';

const A = 'https://a.example';
const B = 'https://b.example';
const ME = `${A}|u1`;
const task = (extra: Partial<TaskItem> = {}): TaskItem => ({
  id: `${A}|t1`, channelId: `${A}|l1`, creatorId: `${A}|u2`, title: 'Restock fuel', assigneeId: null, due: null, priority: 'medium', done: false, ...extra,
});
const collaboration = {
  listTasks: vi.fn(async (): Promise<TaskItem[]> => [task()]),
  createTask: vi.fn(async () => task()), updateTask: vi.fn(async () => task()), deleteTask: vi.fn(async () => undefined),
};
const people = [{ id: ME, handle: 'alice', displayName: 'Alice' }, { id: `${A}|u2`, handle: 'bob', displayName: 'Bob' }];
vi.mock('@/services/container', () => ({
  services: () => ({
    collaboration,
    identity: { me: async () => people[0], getUsers: async () => people },
    communities: { listMyCommunities: async () => [{ id: `${A}|k1`, name: 'Wing', myRole: 'Member' }], listMembers: async () => people },
    servers: { list: async () => [{ id: A, host: 'a.example', name: 'A' }, { id: B, host: 'b.example', name: 'B' }], connect: async () => undefined },
  }),
}));
const { TaskListView } = await import('./ChannelViews');
const show = (props: { channelId: string | null; communityId?: string }) =>
  render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider><TaskListView {...props} /></Tooltip.Provider></QueryClientProvider>);
const list = { channelId: `${A}|l1`, communityId: `${A}|k1` };

beforeEach(() => { vi.clearAllMocks(); collaboration.listTasks.mockResolvedValue([task()]); vi.spyOn(window, 'confirm').mockReturnValue(true); useLeftOut.setState({ byList: {} }); });

describe('task lists', () => {
  it('adds a task with an assignee from the community, a due day and a priority', async () => {
    show(list);
    await screen.findByText('Restock fuel');
    fireEvent.change(screen.getByLabelText('New task'), { target: { value: 'Escort pairs' } });
    await screen.findAllByRole('option', { name: 'Bob' });
    fireEvent.change(screen.getByLabelText('Assign new task to'), { target: { value: `${A}|u2` } });
    fireEvent.change(screen.getByLabelText('New task due'), { target: { value: '2030-01-10' } });
    fireEvent.change(screen.getByLabelText('New task priority'), { target: { value: 'high' } });
    fireEvent.click(screen.getByRole('button', { name: 'Add task' }));
    await waitFor(() => expect(collaboration.createTask).toHaveBeenCalledWith(list.channelId, { title: 'Escort pairs', assigneeId: `${A}|u2`, due: '2030-01-10', priority: 'high' }, undefined));
  });

  it('completes a task and changes its assignee', async () => {
    show(list);
    fireEvent.click(await screen.findByRole('button', { name: 'Complete Restock fuel' }));
    await waitFor(() => expect(collaboration.updateTask).toHaveBeenCalledWith(`${A}|t1`, { done: true }));
    await screen.findAllByRole('option', { name: 'Bob' });
    fireEvent.change(screen.getByLabelText('Assignee for Restock fuel'), { target: { value: `${A}|u2` } });
    await waitFor(() => expect(collaboration.updateTask).toHaveBeenCalledWith(`${A}|t1`, { assigneeId: `${A}|u2` }));
  });

  it('lets only the creator delete a task', async () => {
    collaboration.listTasks.mockResolvedValue([task(), task({ id: `${A}|t2`, title: 'Mine', creatorId: ME })]);
    show(list);
    await screen.findByText('Mine');
    expect(screen.queryByRole('button', { name: 'Delete Restock fuel' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Delete Mine' }));
    await waitFor(() => expect(collaboration.deleteTask).toHaveBeenCalledWith(`${A}|t2`));
  });

  it("shows the server's refusal", async () => {
    collaboration.updateTask.mockRejectedValueOnce(new ApiError('validation_failed', 'Bob is no longer a member.', 400));
    show(list);
    fireEvent.click(await screen.findByRole('button', { name: 'Complete Restock fuel' }));
    expect((await screen.findByRole('alert')).textContent).toContain('Bob is no longer a member.');
  });
});

describe('my tasks', () => {
  it('shows tasks from several servers and names one that did not answer', async () => {
    collaboration.listTasks.mockImplementation(async () => { useLeftOut.getState().set('tasks', [B]); return [task({ channelId: null, creatorId: ME }), task({ id: `${B}|t9`, title: 'Patrol', channelId: `${B}|l4` })]; });
    show({ channelId: null });
    await screen.findByText('Patrol');
    expect(screen.getByText('Restock fuel')).toBeTruthy();
    expect((await screen.findByRole('status')).textContent).toContain("b.example didn't answer");
  });

  it('adds a personal task on the chosen server', async () => {
    show({ channelId: null });
    await screen.findByText('Restock fuel');
    fireEvent.change(screen.getByLabelText('New task'), { target: { value: 'Clean hangar' } });
    await screen.findByRole('option', { name: 'b.example' });
    fireEvent.change(screen.getByLabelText('Keep on server'), { target: { value: B } });
    fireEvent.click(screen.getByRole('button', { name: 'Add task' }));
    await waitFor(() => expect(collaboration.createTask).toHaveBeenCalledWith(null, { title: 'Clean hangar', due: null, priority: 'medium' }, B));
  });
});
