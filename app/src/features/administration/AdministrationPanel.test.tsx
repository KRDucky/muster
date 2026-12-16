import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { services } from '@/services/container';
import { ApiError } from '@/services/http/client';
import { useUi } from '@/stores/uiStore';
import { createMockServices } from '@/mocks/mockServices';
import { AdministrationPanel } from './AdministrationPanel';

// A fresh mock server per test: role edits in one test must not leak into the next.
let fresh = createMockServices();
vi.mock('@/services/container', async (original) => ({ ...(await original<typeof import('@/services/container')>()), services: () => fresh }));

function show() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><Tooltip.Provider><AdministrationPanel /></Tooltip.Provider></QueryClientProvider>);
}
const tab = (name: string) => fireEvent.mouseDown(screen.getByRole('tab', { name }), { button: 0, ctrlKey: false });

describe('administration', () => {
  beforeEach(() => { fresh = createMockServices(); useUi.setState({ activeCommunityId: 'vgc' }); });
  afterEach(() => vi.restoreAllMocks());

  describe('community voice quality', () => {
    const limit = () => screen.findByLabelText('Voice quality limit') as Promise<HTMLSelectElement>;

    it('lets a manager set it', async () => {
      const set = vi.spyOn(services().communities, 'setVoiceQuality');
      show();
      fireEvent.change(await limit(), { target: { value: 'studio' } });
      await waitFor(() => expect(set).toHaveBeenCalledWith('vgc', 'studio'));
    });

    it('shows it read-only to members who cannot manage the community', async () => {
      vi.spyOn(services().communities, 'getMyPermissions').mockResolvedValue(['messages.send']);
      show();
      await waitFor(async () => expect((await limit()).disabled).toBe(true));
    });

    it("disables presets above the server's ceiling", async () => {
      const caps = await services().servers.capabilities('opsnet');
      vi.spyOn(services().servers, 'capabilities').mockResolvedValue({ ...caps, limits: { ...caps.limits, maxAudioKbps: 160 } });
      show();
      const select = await limit();
      await waitFor(() => expect([...select.options].find((o) => o.value === 'studio')!.disabled).toBe(true));
      expect([...select.options].find((o) => o.value === 'broadcast')!.disabled).toBe(false);
    });
  });

  it('deletes a role after confirming', async () => {
    const remove = vi.spyOn(services().administration, 'deleteRole');
    show();
    tab('Roles & permissions');
    fireEvent.click(await screen.findByText('Officer'));
    fireEvent.click(screen.getByRole('button', { name: 'Delete role' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Delete Officer' }));
    await waitFor(() => expect(remove).toHaveBeenCalledWith('vgc', 'officer'));
    await waitFor(() => expect(screen.queryByText('Officer')).toBeNull());
  });

  it("shows the server's refusal to delete a role", async () => {
    vi.spyOn(services().administration, 'deleteRole').mockRejectedValue(new ApiError('conflict', 'That role is in use', 409));
    show();
    tab('Roles & permissions');
    fireEvent.click(await screen.findByText('SC · Pilot'));
    fireEvent.click(screen.getByRole('button', { name: 'Delete role' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Delete SC · Pilot' }));
    expect(await screen.findByText('That role is in use')).toBeTruthy();
  });

  it('offers no Delete for the default role every member holds', async () => {
    show();
    tab('Roles & permissions');
    fireEvent.click(await screen.findByText('Member'));
    expect(screen.getByRole('textbox', { name: 'Role name' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Delete role' })).toBeNull();
  });

  it("shows the server's field text when a template import is refused", async () => {
    vi.spyOn(services().administration, 'importDiscordTemplate').mockRejectedValue(new ApiError('validation', 'One or more fields are invalid', 400, { url: 'Not a Discord template link' }));
    show();
    tab('Templates');
    fireEvent.change(screen.getByLabelText('Template link'), { target: { value: 'https://example.com' } });
    fireEvent.click(screen.getByRole('button', { name: 'Import' }));
    expect(await screen.findByText('Not a Discord template link')).toBeTruthy();
  });

  describe('editing roles', () => {
    const open = async (name: string) => { show(); tab('Roles & permissions'); fireEvent.click(await screen.findByText(name)); };

    it('lists roles highest first, the default role last', async () => {
      show();
      tab('Roles & permissions');
      await screen.findByText('Officer');
      const names = screen.getAllByRole('button', { name: /^Move .* (up|down)$/ }).map((b) => b.getAttribute('aria-label'));
      expect(names[0]).toBe('Move Owner down');
      expect(screen.queryByRole('button', { name: 'Move Owner up' })).toBeNull();
      expect(screen.queryByRole('button', { name: 'Move SC · Pilot down' })).toBeNull();
      expect(screen.queryByRole('button', { name: /^Move Member/ })).toBeNull();
    });

    it('makes a new role and selects it', async () => {
      const create = vi.spyOn(services().administration, 'createRole');
      show();
      tab('Roles & permissions');
      fireEvent.click(await screen.findByRole('button', { name: 'New role' }));
      await waitFor(() => expect(create).toHaveBeenCalledWith('vgc', { name: 'New role', color: '', permissions: [] }));
      await waitFor(() => expect((screen.getByRole('textbox', { name: 'Role name' }) as HTMLInputElement).value).toBe('New role'));
    });

    it('moves a role up one place', async () => {
      const update = vi.spyOn(services().administration, 'updateRole');
      await open('SC · Pilot');
      fireEvent.click(screen.getByRole('button', { name: 'Move SC · Pilot up' }));
      await waitFor(() => expect(update).toHaveBeenCalledWith('vgc', 'sc-pilot', expect.objectContaining({ position: 2 })));
    });

    it('clones on the server and selects the copy', async () => {
      const clone = vi.spyOn(services().administration, 'cloneRole');
      await open('Officer');
      fireEvent.click(screen.getByRole('button', { name: 'Clone role' }));
      await waitFor(() => expect(clone).toHaveBeenCalledWith('vgc', 'officer'));
      await waitFor(() => expect((screen.getByRole('textbox', { name: 'Role name' }) as HTMLInputElement).value).toBe('Officer copy'));
    });

    it("turns on a permission from the server's catalogue", async () => {
      const update = vi.spyOn(services().administration, 'updateRole');
      await open('Officer');
      fireEvent.click(await screen.findByRole('checkbox', { name: /Add reactions to messages/ }));
      await waitFor(() => expect(update).toHaveBeenCalledWith('vgc', 'officer', expect.objectContaining({ permissions: expect.arrayContaining(['messages.react', 'channels.manage']) })));
    });

    it('renames on leaving the field, only when the name changed', async () => {
      const update = vi.spyOn(services().administration, 'updateRole');
      await open('Officer');
      const name = screen.getByRole('textbox', { name: 'Role name' });
      fireEvent.blur(name);
      expect(update).not.toHaveBeenCalled();
      fireEvent.change(name, { target: { value: 'Sergeant' } });
      fireEvent.blur(name);
      await waitFor(() => expect(update).toHaveBeenCalledWith('vgc', 'officer', expect.objectContaining({ name: 'Sergeant' })));
    });

    it('sets a colour', async () => {
      const update = vi.spyOn(services().administration, 'updateRole');
      await open('Officer');
      fireEvent.change(screen.getByLabelText('Role colour'), { target: { value: '#3366ff' } });
      await waitFor(() => expect(update).toHaveBeenCalledWith('vgc', 'officer', expect.objectContaining({ color: '#3366ff' })));
    });

    it('a game group role offers only channel permissions', async () => {
      await open('SC · Pilot');
      expect(await screen.findByRole('checkbox', { name: /Whisper from this channel/ })).toBeTruthy();
      expect(screen.queryByRole('checkbox', { name: /Edit the community's name/ })).toBeNull();
    });

    it('keeps both of two quick permission changes', async () => {
      await open('Officer');
      fireEvent.click(await screen.findByRole('checkbox', { name: /Add reactions to messages/ }));
      fireEvent.click(screen.getByRole('checkbox', { name: /Send messages in text channels/ }));
      await waitFor(async () => {
        const officer = (await services().administration.listRoles('vgc')).find((r) => r.id === 'officer');
        expect(officer?.permissions).toEqual(expect.arrayContaining(['messages.react', 'messages.send', 'channels.manage']));
      }, { timeout: 5000 }); // two saves, one after the other, each a read and a write
    });

    it("moving a role keeps another admin's change made since the list loaded", async () => {
      await open('SC · Pilot');
      const pilot = (await services().administration.listRoles('vgc')).find((r) => r.id === 'sc-pilot')!;
      // Another admin renames it; this screen still shows the old name.
      await services().administration.updateRole('vgc', 'sc-pilot', { name: 'Wingman', color: pilot.color, permissions: pilot.permissions, position: pilot.position });
      fireEvent.click(screen.getByRole('button', { name: 'Move SC · Pilot up' }));
      await waitFor(async () => {
        const after = (await services().administration.listRoles('vgc')).find((r) => r.id === 'sc-pilot');
        expect(after).toMatchObject({ name: 'Wingman', position: 2 });
      }, { timeout: 5000 }); // read + write through the mock's latency; 1 s flakes under load
    });

    it('says the permission list is loading, and offers a retry when it fails', async () => {
      const list = vi.spyOn(services().administration, 'listPermissions').mockRejectedValueOnce(new ApiError('unavailable', 'Server unreachable', 503));
      await open('Officer');
      expect(await screen.findByText(/Couldn't load the permissions/)).toBeTruthy();
      fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
      expect(await screen.findByRole('checkbox', { name: /Add reactions to messages/ })).toBeTruthy();
      expect(list).toHaveBeenCalledTimes(2);
    });

    it("shows the server's refusal to save", async () => {
      vi.spyOn(services().administration, 'updateRole').mockRejectedValue(new ApiError('forbidden', 'You do not have permission to do that', 403));
      await open('Officer');
      fireEvent.click(await screen.findByRole('checkbox', { name: /Add reactions to messages/ }));
      expect(await screen.findByText('You do not have permission to do that')).toBeTruthy();
    });
  });
});
