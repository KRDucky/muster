import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Community, GameGroup } from '@/types/models';
import { ApiError } from '@/services/http/client';

const A = 'https://a.example';
const k1 = `${A}|k1`;
const communities = {
  createChannel: vi.fn(), updateChannel: vi.fn(), deleteChannel: vi.fn(),
  createCategory: vi.fn(), renameCategory: vi.fn(), deleteCategory: vi.fn(),
  createGroup: vi.fn(), updateGroup: vi.fn(), deleteGroup: vi.fn(),
};
const administration = { importDiscordTemplate: vi.fn() };
vi.mock('@/services/container', () => ({
  services: () => ({ communities, administration }),
  desktop: () => ({ storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }),
}));
const openChannel = vi.fn();
vi.mock('@/features/workspaces/actions', () => ({ openChannel: (id: string) => openChannel(id) }));

const { StructureMenu, GroupSettingsDialog, NewGroupDialog } = await import('./StructureDialogs');
const { useShell } = await import('@/stores/shellStore');

const community = (myRole: string): Community => ({
  id: k1, instanceId: A, name: 'Hangar', tag: 'HG', description: '', memberCount: 2, onlineCount: null, myRole,
  recruitment: 'closed', games: [], language: '', region: '', featured: false, affiliatedCommunityIds: [],
});
const groups: GameGroup[] = [
  { id: `${k1}#community`, communityId: k1, name: 'Community', game: null, categories: [{ id: `${A}|cat1`, name: 'General', channelIds: [] }] },
  { id: `${A}|g1`, communityId: k1, name: 'SC', game: 'Star Citizen', categories: [{ id: `${A}|cat2`, name: 'Ops', channelIds: [] }, { id: `${A}|g1#uncategorized`, name: 'Channels', channelIds: [] }] },
];

function show(ui: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><Tooltip.Provider>{ui}</Tooltip.Provider></QueryClientProvider>);
}
const select = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });

describe('community structure', () => {
  beforeEach(() => vi.clearAllMocks());

  it('hides the controls from members', () => {
    show(<StructureMenu community={community('Member')} groups={groups} caps={undefined} />);
    expect(screen.queryByRole('button', { name: 'Add to community' })).toBeNull();
  });

  it('creates a text channel in the chosen category and opens it', async () => {
    communities.createChannel.mockResolvedValue({ id: `${A}|new` });
    show(<StructureMenu community={community('Owner')} groups={groups} caps={undefined} />);
    fireEvent.click(screen.getByRole('button', { name: 'Add to community' }));
    fireEvent.click(screen.getByRole('button', { name: 'New channel' }));
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'ops' } });
    select('Place', `${A}|g1`);
    select('Category', `${A}|cat2`);
    fireEvent.click(screen.getByRole('button', { name: 'Create channel' }));
    await waitFor(() => expect(communities.createChannel).toHaveBeenCalledWith(k1, { name: 'ops', type: 'text', groupId: `${A}|g1`, categoryId: `${A}|cat2` }));
    await waitFor(() => expect(openChannel).toHaveBeenCalledWith(`${A}|new`));
  });

  it("offers only the chosen place's categories", () => {
    show(<StructureMenu community={community('Owner')} groups={groups} caps={undefined} />);
    fireEvent.click(screen.getByRole('button', { name: 'Add to community' }));
    fireEvent.click(screen.getByRole('button', { name: 'New channel' }));
    const options = () => Array.from((screen.getByLabelText('Category') as HTMLSelectElement).options).map((o) => o.textContent);
    expect(options()).toEqual(['No category', 'General']);
    select('Place', `${A}|g1`);
    expect(options()).toEqual(['No category', 'Ops']);
  });

  it('lists types the web client cannot open as disabled', () => {
    show(<StructureMenu community={community('Owner')} groups={groups} caps={undefined} />);
    fireEvent.click(screen.getByRole('button', { name: 'Add to community' }));
    fireEvent.click(screen.getByRole('button', { name: 'New channel' }));
    const type = screen.getByLabelText('Type') as HTMLSelectElement;
    const byValue = Object.fromEntries(Array.from(type.options).map((o) => [o.value, o]));
    expect(byValue.text?.disabled).toBe(false);
    expect(byValue.announcement?.disabled).toBe(false);
    expect(byValue.forum?.disabled).toBe(false);
    expect(byValue.media?.disabled).toBe(false);
    for (const t of ['poll', 'list', 'form', 'application', 'calendar', 'scheduling', 'welcome', 'rules', 'documents', 'blog']) expect(byValue[t]?.disabled).toBe(false);
    expect(byValue.voice?.disabled).toBe(true);
    expect(byValue.voice?.textContent).toMatch(/coming to the web client/);
    expect(byValue.dm).toBeUndefined();
  });

  it("shows the server's field error under the name", async () => {
    communities.createChannel.mockRejectedValue(new ApiError('validation', 'Invalid', 400, { name: 'Must be 1 to 80 characters without control characters' }));
    show(<StructureMenu community={community('Owner')} groups={groups} caps={undefined} />);
    fireEvent.click(screen.getByRole('button', { name: 'Add to community' }));
    fireEvent.click(screen.getByRole('button', { name: 'New channel' }));
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: ' ' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create channel' }));
    expect(await screen.findByText('Must be 1 to 80 characters without control characters')).toBeTruthy();
  });

  it('keeps the group dialog open and shows the refusal when the group still has roles', async () => {
    communities.deleteGroup.mockRejectedValue(new ApiError('conflict', 'This group still has roles', 409));
    const onOpenChange = vi.fn();
    show(<GroupSettingsDialog communityId={k1} group={groups[1]!} open onOpenChange={onOpenChange} />);
    fireEvent.click(screen.getByRole('button', { name: 'Delete group' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Delete game group' }));
    expect(await screen.findByText('This group still has roles')).toBeTruthy();
    expect(onOpenChange).not.toHaveBeenCalledWith(false);
  });

  it('shows a server field error that no field on the form shows', async () => {
    administration.importDiscordTemplate.mockRejectedValue(new ApiError('validation', 'One or more fields are invalid', 400, { template: 'Not a Discord template' }));
    show(<StructureMenu community={community('Owner')} groups={groups} caps={undefined} />);
    fireEvent.click(screen.getByRole('button', { name: 'Add to community' }));
    fireEvent.click(screen.getByRole('button', { name: 'Import Discord template' }));
    fireEvent.change(screen.getByLabelText('Template link'), { target: { value: 'https://discord.new/x' } });
    fireEvent.click(screen.getByRole('button', { name: 'Import' }));
    expect(await screen.findByText('Not a Discord template')).toBeTruthy();
  });

  it('offers only Close after a successful import, so it cannot run twice', async () => {
    administration.importDiscordTemplate.mockResolvedValue({ categories: 2, channels: 5, roles: 0 });
    show(<StructureMenu community={community('Owner')} groups={groups} caps={undefined} />);
    fireEvent.click(screen.getByRole('button', { name: 'Add to community' }));
    fireEvent.click(screen.getByRole('button', { name: 'Import Discord template' }));
    fireEvent.change(screen.getByLabelText('Template link'), { target: { value: 'https://discord.new/x' } });
    fireEvent.click(screen.getByRole('button', { name: 'Import' }));
    expect(await screen.findByText('Imported 2 categories, 5 channels and 0 roles.')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Import' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Close' })).toBeTruthy();
  });

  it('selects a new game group once it is made', async () => {
    communities.createGroup.mockResolvedValue({ id: `${A}|g9`, communityId: k1, name: 'Arma', game: null, categories: [] });
    const onOpenChange = vi.fn();
    show(<NewGroupDialog community={community('Owner')} open onOpenChange={onOpenChange} />);
    fireEvent.change(screen.getByLabelText(/^Name/), { target: { value: 'Arma' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create group' }));
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(useShell.getState().lastGroup[k1]).toBe(`${A}|g9`);
  });
});
