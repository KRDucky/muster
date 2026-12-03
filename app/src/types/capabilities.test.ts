import { describe, expect, it } from 'vitest';
import { CHANNEL_MODULE, PANEL_MODULE, SERVER_MODULES, clampShare, isChannelAvailable, isCompatible, isModuleEnabled, negotiatedAudioKbps, type ServerCapabilities } from './capabilities';
import { CHANNEL_TYPES } from './models';
import { MODULES } from '@/features/workspaces/modules';
import { capabilities } from '@/mocks/serverData';

const frontier = capabilities.frontier as ServerCapabilities;
const home = capabilities.home as ServerCapabilities;

describe('capability gating', () => {
  it('maps every channel type to a server module or to always-available', () => {
    CHANNEL_TYPES.forEach((t) => { const m = CHANNEL_MODULE[t]; expect(m === null || SERVER_MODULES.includes(m)).toBe(true); });
  });
  it('only gates panels that exist', () => {
    const ids = new Set(MODULES.map((m) => m.id));
    Object.keys(PANEL_MODULE).forEach((id) => expect(ids.has(id as never)).toBe(true));
  });
  it('hides channels of disabled modules and keeps direct messages', () => {
    expect(isChannelAvailable(frontier, 'documents')).toBe(false);
    expect(isChannelAvailable(frontier, 'text')).toBe(true);
    expect(isChannelAvailable(home, 'forum')).toBe(false);
    expect(isChannelAvailable(home, 'dm')).toBe(true);
  });
  it('treats unknown capabilities as enabled until negotiated', () => {
    expect(isModuleEnabled(undefined, 'documents')).toBe(true);
  });
});

describe('negotiated limits', () => {
  it('never sends more audio than the server or room allows', () => {
    expect(negotiatedAudioKbps(256, frontier)).toBe(128);
    expect(negotiatedAudioKbps(96, frontier, 64)).toBe(64);
  });
  it('clamps screen share to the server limit and reports it', () => {
    expect(clampShare({ height: 2160, fps: 60 }, frontier)).toEqual({ height: 1080, fps: 30, reduced: true });
    expect(clampShare({ height: 720, fps: 30 }, frontier).reduced).toBe(false);
  });
  it('compares server versions numerically', () => {
    expect(isCompatible('0.10.0', '0.9.0')).toBe(true);
    expect(isCompatible('0.6.3')).toBe(false);
    expect(isCompatible('0.8.0')).toBe(true);
  });
});
