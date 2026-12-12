import { beforeEach, describe, expect, it } from 'vitest';
import { useShell, sanitizeShell } from './shellStore';

describe('shell store', () => {
  beforeEach(() => useShell.setState({ view: 'community', lastPreset: 'community', lastText: {} }));

  it('remembers the last preset across Home', () => {
    useShell.getState().showPreset('events');
    useShell.getState().goHome();
    expect(useShell.getState().view).toBe('home');
    useShell.getState().leaveHome();
    expect(useShell.getState().view).toBe('events');
  });

  it('unknown stored preset falls back', () => {
    expect(sanitizeShell({ view: 'ops', lastPreset: 'docs' })).toMatchObject({ view: 'community', lastPreset: 'community' });
    expect(sanitizeShell({ view: 'home', lastPreset: 'streaming' })).toMatchObject({ view: 'home', lastPreset: 'streaming' });
    expect(sanitizeShell(null)).toMatchObject({ view: 'community', lastPreset: 'community', lastText: {} });
  });

  it('remembers the last text channel per community', () => {
    useShell.getState().rememberText('k1', 'c1');
    useShell.getState().rememberText('k2', 'c2');
    expect(useShell.getState().lastText).toEqual({ k1: 'c1', k2: 'c2' });
  });
});
