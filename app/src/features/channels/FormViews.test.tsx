import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Channel, FormDefinition, FormResponse } from '@/types/models';
import { ApiError } from '@/services/http/client';

const A = 'https://a.example';
const form = (extra: Partial<FormDefinition> = {}): FormDefinition => ({
  id: `${A}|f1`, channelId: `${A}|f1`, title: 'Join us', description: 'Tell us about you.', kind: 'application',
  fields: [{ id: 'name', label: 'Name', kind: 'text', required: true }, { id: 'game', label: 'Main game', kind: 'choice', required: false, options: ['Arma', 'Star Citizen'] }],
  myResponse: null, myStatus: null, responseCount: 0, ...extra,
});
const response: FormResponse = { id: `${A}|r1`, channelId: `${A}|f1`, userId: `${A}|u2`, fields: form().fields, answers: { name: 'Bob', game: 'Arma' }, status: 'pending', reviewerId: null, createdAt: '2026-12-12T10:00:00Z' };
let role = 'Member';
const collaboration = {
  getForm: vi.fn(async (): Promise<FormDefinition | null> => form()),
  saveForm: vi.fn(async () => form()), submitForm: vi.fn(async () => form({ myStatus: 'pending' })),
  listResponses: vi.fn(async () => [response]), decideResponse: vi.fn(async () => undefined),
};
vi.mock('@/services/container', () => ({
  services: () => ({
    collaboration,
    identity: { me: async () => ({ id: `${A}|u1`, handle: 'alice', displayName: 'Alice' }), getUsers: async () => [{ id: `${A}|u2`, handle: 'bob', displayName: 'Bob' }] },
    communities: { listMyCommunities: async () => [{ id: `${A}|k1`, name: 'Wing', myRole: role }] },
  }),
}));
const { FormView } = await import('./FormViews');
const channel = { id: `${A}|f1`, name: 'join', type: 'application', communityId: `${A}|k1` } as Channel;
const show = () => render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Tooltip.Provider><FormView channel={channel} /></Tooltip.Provider></QueryClientProvider>);

beforeEach(() => { vi.clearAllMocks(); role = 'Member'; collaboration.getForm.mockResolvedValue(form()); });

describe('forms', () => {
  it('says there is no form yet, and only the owner may create one', async () => {
    collaboration.getForm.mockResolvedValue(null);
    show();
    expect(await screen.findByText('No form yet')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Create form' })).toBeNull();
  });

  it('lets the owner build a form with text, long text and choice fields', async () => {
    collaboration.getForm.mockResolvedValue(null);
    role = 'Owner';
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Create form' }));
    fireEvent.change(screen.getByLabelText('Form title'), { target: { value: 'Join us' } });
    fireEvent.click(screen.getByRole('button', { name: 'Add field' }));
    fireEvent.change(screen.getByLabelText('Field 1 label'), { target: { value: 'In-game handle' } });
    fireEvent.click(screen.getByLabelText('Field 1 required'));
    fireEvent.click(screen.getByRole('button', { name: 'Add field' }));
    fireEvent.change(screen.getByLabelText('Field 2 label'), { target: { value: 'Main game' } });
    fireEvent.change(screen.getByLabelText('Field 2 kind'), { target: { value: 'choice' } });
    fireEvent.change(screen.getByLabelText('Field 2 choices, one per line'), { target: { value: 'Arma\nStar Citizen\n' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save form' }));
    await waitFor(() => expect(collaboration.saveForm).toHaveBeenCalledWith(channel.id, {
      title: 'Join us', description: '',
      fields: [{ id: 'in-game-handle', label: 'In-game handle', kind: 'text', required: true }, { id: 'main-game', label: 'Main game', kind: 'choice', required: false, options: ['Arma', 'Star Citizen'] }],
    }));
  });

  it("shows the server's refusal under each field and keeps the answers", async () => {
    collaboration.submitForm.mockRejectedValueOnce(new ApiError('validation_failed', 'Some answers need another look.', 400, { 'answers.name': 'Required' }));
    show();
    fireEvent.change(await screen.findByLabelText(/Name/), { target: { value: ' ' } });
    fireEvent.click(screen.getByRole('radio', { name: 'Arma' }));
    fireEvent.click(screen.getByRole('button', { name: 'Submit application' }));
    await waitFor(() => expect(collaboration.submitForm).toHaveBeenCalledWith(channel.id, { name: ' ', game: 'Arma' }));
    const name = screen.getByLabelText(/Name/);
    expect(name.getAttribute('aria-invalid')).toBe('true');
    expect(within(name.closest('label')!).getByText('Required')).toBeTruthy();
    expect((screen.getByRole('radio', { name: 'Arma' }) as HTMLInputElement).checked).toBe(true);
  });

  it('shows a decided application as read-only', async () => {
    collaboration.getForm.mockResolvedValue(form({ myResponse: { name: 'Alice' }, myStatus: 'approved' }));
    show();
    expect(await screen.findByText(/application was approved/)).toBeTruthy();
    expect((screen.getByLabelText(/Name/) as HTMLInputElement).value).toBe('Alice');
    expect(screen.getByLabelText(/Name/).hasAttribute('disabled')).toBe(true);
    expect(screen.queryByRole('button', { name: /Submit/ })).toBeNull();
  });

  it('lets the owner review responses and approve a pending application', async () => {
    role = 'Owner';
    show();
    fireEvent.click(await screen.findByRole('tab', { name: /Responses/ }));
    const row = await screen.findByRole('article', { name: /Bob/ });
    expect(within(row).getByText('Arma')).toBeTruthy();
    fireEvent.click(within(row).getByRole('button', { name: 'Approve' }));
    await waitFor(() => expect(collaboration.decideResponse).toHaveBeenCalledWith(`${A}|r1`, 'approve'));
  });

  it('sends only answers to the fields the form has now', async () => {
    collaboration.getForm.mockResolvedValue(form({ myResponse: { name: 'Alice', tz: 'CET' }, myStatus: 'pending' }));
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Update response' }));
    await waitFor(() => expect(collaboration.submitForm).toHaveBeenCalledWith(channel.id, { name: 'Alice' }));
  });
});

describe('form builder', () => {
  const edit = async () => {
    role = 'Owner';
    show();
    fireEvent.click(await screen.findByRole('tab', { name: 'Edit form' }));
  };

  it('never gives a new field the id of a field the form had', async () => {
    await edit();
    fireEvent.click(screen.getByRole('button', { name: 'Remove field 1' }));
    fireEvent.click(screen.getByRole('button', { name: 'Add field' }));
    fireEvent.change(screen.getByLabelText('Field 2 label'), { target: { value: 'Name' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save form' }));
    await waitFor(() => expect(collaboration.saveForm).toHaveBeenCalled());
    const saved = (collaboration.saveForm.mock.calls[0] as unknown as [string, { fields: { id: string }[] }])[1];
    expect(saved.fields.map((f) => f.id)).toEqual(['game', 'name-2']);
  });

  it("keeps a field's minimum length when the form is edited", async () => {
    collaboration.getForm.mockResolvedValue(form({ fields: [{ id: 'why', label: 'Why us?', kind: 'textarea', required: true, minLength: 20 }] }));
    await edit();
    fireEvent.click(screen.getByRole('button', { name: 'Save form' }));
    await waitFor(() => expect(collaboration.saveForm).toHaveBeenCalledWith(channel.id, expect.objectContaining({
      fields: [{ id: 'why', label: 'Why us?', kind: 'textarea', required: true, minLength: 20 }],
    })));
  });

  it('names refused fields by their number', async () => {
    collaboration.saveForm.mockRejectedValueOnce(new ApiError('validation_failed', 'The form needs another look.', 400, { 'fields[1].options': 'Give at least two choices' }));
    await edit();
    fireEvent.click(screen.getByRole('button', { name: 'Save form' }));
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('Field 2: Give at least two choices');
    expect(alert.textContent).not.toContain('fields[');
  });

  it('keeps each field row when another is removed', async () => {
    await edit();
    const second = screen.getByLabelText('Field 2 label');
    fireEvent.click(screen.getByRole('button', { name: 'Remove field 1' }));
    expect(second.isConnected).toBe(true);
    expect(screen.getByLabelText('Field 1 label')).toBe(second);
  });

  it('refreshes the response count when responses load or one is decided', async () => {
    role = 'Owner';
    show();
    fireEvent.click(await screen.findByRole('tab', { name: /Responses/ }));
    const row = await screen.findByRole('article', { name: /Bob/ });
    await waitFor(() => expect(collaboration.getForm.mock.calls.length).toBeGreaterThanOrEqual(2));
    const before = collaboration.getForm.mock.calls.length;
    fireEvent.click(within(row).getByRole('button', { name: 'Approve' }));
    await waitFor(() => expect(collaboration.getForm.mock.calls.length).toBeGreaterThan(before));
  });
});
