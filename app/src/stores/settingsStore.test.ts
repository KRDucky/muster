import { describe, expect, it } from 'vitest';
import { mergeSettings, useSettings } from './settingsStore';

describe('saved settings', () => {
  it('keep their own shortcuts and gain the defaults of shortcuts added since', () => {
    const defaults = useSettings.getState();
    const saved = { theme: 'light', shortcuts: { palette: 'Ctrl+P', mute: 'Ctrl+M', deafen: 'Ctrl+Shift+D', customize: 'Ctrl+Shift+E', switcher: 'Ctrl+Shift+K', pushToTalk: '`' } };
    const merged = mergeSettings(saved, defaults);
    expect(merged.theme).toBe('light');
    expect(merged.shortcuts.palette).toBe('Ctrl+P');
    expect(merged.shortcuts.nextPanel).toBe('Ctrl+]');
    expect(merged.shortcuts.previousPanel).toBe('Ctrl+[');
    expect(mergeSettings(undefined, defaults).shortcuts).toEqual(defaults.shortcuts);
  });

  it('keep saved audio settings and treat a missing Automatic quality as on', () => {
    const defaults = useSettings.getState();
    const { auto: _, ...older } = { ...defaults.audio, profile: 'low' as const };
    const merged = mergeSettings({ audio: older }, defaults);
    expect(merged.audio).toMatchObject({ profile: 'low', auto: true });
  });

  it('drop shortcuts that no longer exist', () => {
    const merged = mergeSettings({ shortcuts: { customize: 'Ctrl+Shift+E', palette: 'Ctrl+P' } }, useSettings.getState());
    expect(Object.keys(merged.shortcuts).sort()).toEqual(Object.keys(useSettings.getState().shortcuts).sort());
    expect(merged.shortcuts.palette).toBe('Ctrl+P');
    // The quick switcher never had a handler: its key does nothing, so it is gone.
    expect(Object.keys(mergeSettings({ shortcuts: { switcher: 'Ctrl+Shift+K' } }, useSettings.getState()).shortcuts)).not.toContain('switcher');
  });
});
