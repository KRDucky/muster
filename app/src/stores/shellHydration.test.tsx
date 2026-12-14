import { describe, expect, it, vi } from 'vitest';
import { act, renderHook } from '@testing-library/react';

// Storage that answers only when the test says so, like a slow desktop store on startup.
let answer: (v: string | null) => void = () => {};
const read = new Promise<string | null>((resolve) => { answer = resolve; });
vi.mock('@/services/container', () => ({ desktop: () => ({ storage: { get: () => read, set: async () => undefined, remove: async () => undefined } }) }));

const { useShell, useShellHydrated } = await import('./shellStore');

describe('shell hydration', () => {
  it('reports the saved shell only once it has loaded', async () => {
    const { result } = renderHook(() => useShellHydrated());
    expect(result.current).toBe(false);
    await act(async () => { answer(JSON.stringify({ state: { view: 'events', lastPreset: 'events' }, version: 1 })); await read; });
    expect(result.current).toBe(true);
    expect(useShell.getState().view).toBe('events');
  });
});
