import { describe, expect, it } from 'vitest';
import { ApiError } from '@/services/http/client';
import { createMockServices } from './mockServices';

/** The mock refuses what the server refuses (server/src/tasks.rs, polls.rs, forms.rs), in the same shape. */
describe('mock collaboration matches the server', () => {
  it('refuses a task title the server refuses, and a personal task for someone else', async () => {
    const { collaboration } = createMockServices();
    await expect(collaboration.createTask(null, { title: 'a\nb' })).rejects.toMatchObject({ status: 400, fields: { title: expect.any(String) } });
    await expect(collaboration.createTask(null, { title: 'x'.repeat(201) })).rejects.toBeInstanceOf(ApiError);
    await expect(collaboration.createTask(null, { title: 'Mine', assigneeId: 'rook' })).rejects.toMatchObject({ status: 400, fields: { assigneeId: expect.any(String) } });
    await expect(collaboration.createTask(null, { title: '  Mine  ' })).resolves.toMatchObject({ title: 'Mine' });
  });

  it('refuses a vote for an option the poll lacks, and any vote on a closed poll with 409', async () => {
    const { collaboration } = createMockServices();
    await expect(collaboration.vote('p1', 7)).rejects.toMatchObject({ status: 400, fields: { option: expect.any(String) } });
    await collaboration.closePoll('p1');
    await expect(collaboration.vote('p1', 0)).rejects.toMatchObject({ status: 409, code: 'conflict' });
  });

  it('lists every response to reviewers only', async () => {
    const { collaboration } = createMockServices();
    // An officer in Vanguard Collective may not manage channels in the mock (only owners).
    await expect(collaboration.listResponses('join-application')).rejects.toMatchObject({ status: 403 });
    await collaboration.saveForm('crew-chat', { title: 'Snacks', description: '', fields: [{ id: 'snack', label: 'Snack', kind: 'text', required: true }] });
    await collaboration.submitForm('crew-chat', { snack: 'Crisps' });
    const list = await collaboration.listResponses('crew-chat');
    expect(list.map((r) => r.answers)).toEqual([{ snack: 'Crisps' }]);
  });
});
