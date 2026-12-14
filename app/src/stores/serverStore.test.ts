import { describe, expect, it } from 'vitest';
import { services } from '@/services/container';
import { connectionAction, isUsable, useServerConnections } from './serverStore';
import { useDocumentDrafts } from './documentDraftStore';

describe('per-server connection and authentication states', () => {
  it('starts each server in its own state', () => {
    expect(services().servers.state('opsnet')).toBe('authenticated');
    expect(services().servers.state('milsim')).toBe('signed-out');
    expect(services().servers.state('vega')).toBe('incompatible');
  });

  it('refuses to connect to an incompatible server', async () => {
    expect(await services().servers.connect('vega')).toBe('incompatible');
    expect(connectionAction('incompatible')).toBe('update-required');
  });

  it('signs in with two-factor without touching other servers', async () => {
    const s = services();
    const input = { username: 'kestrel', password: 'correct horse battery' };
    expect((await s.accounts.signIn('milsim', input)).kind).toBe('two-factor');
    expect((await s.accounts.signIn('milsim', { ...input, twoFactorCode: '000000' })).kind).toBe('error');
    expect((await s.accounts.signIn('milsim', { ...input, twoFactorCode: '123456' })).kind).toBe('ok');
    expect(s.servers.state('milsim')).toBe('authenticated');
    expect(s.servers.state('opsnet')).toBe('authenticated');
  });

  it('reports wrong credentials as an error, not a state change', async () => {
    const r = await services().accounts.signIn('frontier', { username: 'kestrel', password: 'wrong' });
    expect(r).toEqual({ kind: 'error', problem: expect.objectContaining({ code: 'invalid_credentials' }) });
    expect(services().servers.state('frontier')).toBe('authenticated');
  });

  it('signing out of one server leaves the others connected', async () => {
    const events: [string, string][] = [];
    const off = services().servers.subscribe((id, st) => events.push([id, st]));
    await services().accounts.signOut('home');
    off();
    expect(services().servers.state('home')).toBe('signed-out');
    expect(services().servers.state('opsnet')).toBe('authenticated');
    expect(events).toContainEqual(['home', 'signed-out']);
    expect(connectionAction('signed-out')).toBe('sign-in');
  });

  it('application servers put new accounts in pending approval', async () => {
    const r = await services().accounts.register('opsnet', { displayName: 'New', username: 'new', password: 'a long enough password' });
    expect(r.kind).toBe('pending');
    expect(services().servers.state('opsnet')).toBe('pending-approval');
    expect(isUsable('pending-approval')).toBe(false);
    expect(isUsable('reconnecting')).toBe(true);
  });
  it("signing out drops that server's unsaved drafts, so the next account never sees them", async () => {
    useDocumentDrafts.setState({ drafts: {} });
    useDocumentDrafts.getState().setDraft('opsnet|d1', 'mine', 1);
    useDocumentDrafts.getState().setDraft('milsim|d1', 'other', 1);
    await useServerConnections.getState().signOut('opsnet');
    expect(Object.keys(useDocumentDrafts.getState().drafts)).toEqual(['milsim|d1']);
  });
});
