import { VOICE_PROFILES, type VoiceProfileId } from '@/services/media';

/** What a member may send in a channel: the server's `{ maxKbps, stereo }`. */
export interface VoiceLimit { kbps: number; stereo: boolean }

const profile = (id: VoiceProfileId) => VOICE_PROFILES.find((p) => p.id === id) ?? VOICE_PROFILES[1];

export const isVoiceProfileId = (value: unknown): value is VoiceProfileId =>
  typeof value === 'string' && VOICE_PROFILES.some((p) => p.id === value);

/**
 * The channel's preset, or the community's when the channel has none, capped by the server's
 * ceiling. Stereo only at studio, and only when the ceiling leaves it its full bitrate.
 * The same rule as the server's `voice::quality::effective`.
 */
export function effectiveLimit(community: VoiceProfileId, channel: VoiceProfileId | null | undefined, ceilingKbps: number): VoiceLimit {
  const preset = profile(channel ?? community);
  return { kbps: Math.min(preset.kbps, ceilingKbps), stereo: preset.channels === 2 && ceilingKbps >= preset.kbps };
}

/** Presets a limit allows, lowest first. Low is always allowed: it is the floor. */
function allowed(limit: VoiceLimit) {
  return VOICE_PROFILES.filter((p, i) => i === 0 || (p.kbps <= limit.kbps && (p.channels === 1 || limit.stereo)));
}

/**
 * The preset a measured connection carries: the highest one using at most a quarter of the
 * upload, one lower when the round trip is over 300 ms, never below low nor above the limit.
 */
export function recommendProfile(test: { uploadKbps: number; rttMs: number }, limit: VoiceLimit): VoiceProfileId {
  const options = allowed(limit);
  const budget = test.uploadKbps / 4;
  let index = 0;
  options.forEach((p, i) => { if (p.kbps <= budget) index = i; });
  if (test.rttMs > 300) index = Math.max(0, index - 1);
  return options[index]!.id;
}

/** The chosen preset, or the highest the limit allows when it is above it. */
export function allowedProfile(chosen: VoiceProfileId, limit: VoiceLimit): VoiceProfileId {
  const options = allowed(limit);
  return options.some((p) => p.id === chosen) ? chosen : options[options.length - 1]!.id;
}
