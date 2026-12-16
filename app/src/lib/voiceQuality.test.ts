import { describe, expect, it } from 'vitest';
import { allowedProfile, effectiveLimit, recommendProfile } from './voiceQuality';

describe('voice quality', () => {
  it('takes the channel preset, else the community one, capped by the server', () => {
    expect(effectiveLimit('broadcast', null, 256)).toEqual({ kbps: 128, stereo: false });
    expect(effectiveLimit('studio', undefined, 256)).toEqual({ kbps: 256, stereo: true });
    expect(effectiveLimit('studio', null, 160)).toEqual({ kbps: 160, stereo: false });
    expect(effectiveLimit('standard', 'studio', 256)).toEqual({ kbps: 256, stereo: true });
    expect(effectiveLimit('studio', 'low', 256)).toEqual({ kbps: 24, stereo: false });
  });

  it('recommends what a quarter of the upload carries, one lower on a slow round trip', () => {
    const open = { kbps: 256, stereo: true };
    expect(recommendProfile({ uploadKbps: 20000, rttMs: 40 }, open)).toBe('studio');
    expect(recommendProfile({ uploadKbps: 400, rttMs: 40 }, open)).toBe('high');
    expect(recommendProfile({ uploadKbps: 400, rttMs: 350 }, open)).toBe('standard');
    expect(recommendProfile({ uploadKbps: 50, rttMs: 40 }, open)).toBe('low');
    expect(recommendProfile({ uploadKbps: 50, rttMs: 900 }, open)).toBe('low');
  });

  it('never recommends above the limit, nor stereo where it is not allowed', () => {
    expect(recommendProfile({ uploadKbps: 20000, rttMs: 40 }, { kbps: 160, stereo: false })).toBe('broadcast');
    expect(recommendProfile({ uploadKbps: 20000, rttMs: 40 }, { kbps: 256, stereo: false })).toBe('broadcast');
  });

  it('keeps a chosen profile within the limit', () => {
    expect(allowedProfile('studio', { kbps: 128, stereo: false })).toBe('broadcast');
    expect(allowedProfile('standard', { kbps: 128, stereo: false })).toBe('standard');
    expect(allowedProfile('high', { kbps: 30, stereo: false })).toBe('low');
  });
});
