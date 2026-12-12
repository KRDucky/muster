import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render } from '@testing-library/react';
import { useShell } from '@/stores/shellStore';
import { useShortcuts } from './useShortcuts';

vi.mock('@/services/container', () => ({ desktop: () => ({ registerGlobalShortcut: async () => () => undefined, storage: { get: async () => null, set: async () => undefined, remove: async () => undefined } }) }));

function Host() { useShortcuts(); return null; }

describe('useShortcuts', () => {
  it('Alt+2 shows Operations', () => {
    useShell.setState({ view: 'community', lastPreset: 'community' });
    render(<Host />);
    fireEvent.keyDown(window, { key: '2', altKey: true });
    expect(useShell.getState().view).toBe('operations');
    fireEvent.keyDown(window, { key: '4', altKey: true });
    expect(useShell.getState().view).toBe('streaming');
  });
});
