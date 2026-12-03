import { describe, expect, it } from 'vitest';
import { findHotkeyConflicts, hotkeyFromEvent, matchesHotkey, normalizeHotkey } from './hotkeys';

const key = (k: string, m: Partial<{ ctrlKey: boolean; metaKey: boolean; shiftKey: boolean; altKey: boolean }> = {}) => ({ key: k, ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, ...m });

describe('hotkeys', () => {
  it('formats key events and ignores bare modifiers', () => {
    expect(hotkeyFromEvent(key('k', { ctrlKey: true, shiftKey: true }))).toBe('Ctrl+Shift+K');
    expect(hotkeyFromEvent(key('F13'))).toBe('F13');
    expect(hotkeyFromEvent(key('Shift', { shiftKey: true }))).toBeNull();
  });
  it('matches regardless of modifier order and case', () => {
    expect(normalizeHotkey('shift+ctrl+m')).toBe('Ctrl+Shift+M');
    expect(matchesHotkey(key('M', { metaKey: true, shiftKey: true }), 'Ctrl+Shift+M')).toBe(true);
    expect(matchesHotkey(key('m', { ctrlKey: true }), 'Ctrl+Shift+M')).toBe(false);
    expect(matchesHotkey(key('`'), '`')).toBe(true);
  });
  it('reports bindings that share a hotkey', () => {
    const c = findHotkeyConflicts([{ label: 'Mute', hotkey: 'Ctrl+Shift+M' }, { label: 'Command', hotkey: 'shift+ctrl+m' }, { label: 'Air', hotkey: 'F15' }, { label: 'Unset', hotkey: '' }]);
    expect([...c]).toEqual([['Ctrl+Shift+M', ['Mute', 'Command']]]);
  });
});
