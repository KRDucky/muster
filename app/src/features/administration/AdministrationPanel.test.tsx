import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { services } from '@/services/container';
import { ApiError } from '@/services/http/client';
import { useUi } from '@/stores/uiStore';
import { AdministrationPanel } from './AdministrationPanel';

function show() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><Tooltip.Provider><AdministrationPanel /></Tooltip.Provider></QueryClientProvider>);
}
const tab = (name: string) => fireEvent.mouseDown(screen.getByRole('tab', { name }), { button: 0, ctrlKey: false });

describe('administration', () => {
  beforeEach(() => useUi.setState({ activeCommunityId: 'vgc' }));
  afterEach(() => vi.restoreAllMocks());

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
});
