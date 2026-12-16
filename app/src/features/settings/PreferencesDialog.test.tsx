import { act, fireEvent, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as Tooltip from '@radix-ui/react-tooltip';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createMockServices } from '@/mocks/mockServices';
import { ApiError } from '@/services/http/client';
import { useSettings } from '@/stores/settingsStore';
import { useUi } from '@/stores/uiStore';

let fresh = createMockServices();
const media = { applyAudioSettings: vi.fn(async () => undefined) };
vi.mock('@/services/container', async (original) => ({
  ...(await original<typeof import('@/services/container')>()),
  services: () => fresh,
  media: () => media,
}));
vi.mock('@/lib/audioDevices', () => ({
  detectDevices: vi.fn(async () => ({ available: false, named: false, outputsListed: false, inputs: [], outputs: [], cameras: [] })),
  allowDeviceNames: vi.fn(async () => undefined),
  watchDevices: vi.fn(() => () => undefined),
}));
const { PreferencesDialog } = await import('./PreferencesDialog');

function openVoice() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><Tooltip.Provider><PreferencesDialog /></Tooltip.Provider></QueryClientProvider>);
  fireEvent.mouseDown(screen.getByRole('tab', { name: 'Voice & audio' }), { button: 0, ctrlKey: false });
}
const quality = () => screen.getByLabelText('Voice quality') as HTMLSelectElement;

describe('preferences: voice quality', () => {
  beforeEach(async () => {
    fresh = createMockServices();
    await fresh.communities.setVoiceQuality('vgc', 'studio');
    useUi.setState({ activeCommunityId: 'vgc', preferencesOpen: true });
    useSettings.setState({ connectionTests: {}, audio: { ...useSettings.getState().audio, auto: true, profile: 'high' } });
  });
  afterEach(() => vi.restoreAllMocks());

  it('tests the connection once on first opening and recommends from it', async () => {
    const test = vi.spyOn(fresh.servers, 'testConnection');
    openVoice();
    expect(await screen.findByText(/^Upload .* recommended: Studio stereo$/)).toBeTruthy();
    expect(test).toHaveBeenCalledTimes(1);
    expect(test).toHaveBeenCalledWith('opsnet');
    expect(quality().value).toBe('auto');
    expect(quality().options[0]!.text).toBe('Automatic (recommended: Studio stereo)');
    expect(screen.getByText('This community allows up to 256 kbps stereo. Every quality is free.')).toBeTruthy();
  });

  it('switches between a chosen quality and Automatic', async () => {
    openVoice();
    await screen.findByText(/^Upload .* recommended: Studio stereo$/);
    fireEvent.change(quality(), { target: { value: 'standard' } });
    expect(useSettings.getState().audio).toMatchObject({ auto: false, profile: 'standard' });
    fireEvent.change(quality(), { target: { value: 'auto' } });
    expect(useSettings.getState().audio.auto).toBe(true);
  });

  it('uses a stored test without testing again', async () => {
    useSettings.setState({ connectionTests: { opsnet: { uploadKbps: 400, rttMs: 40, testedAt: '2026-12-16T00:00:00Z' } } });
    const test = vi.spyOn(fresh.servers, 'testConnection');
    openVoice();
    expect(await screen.findByText('Upload 0.4 Mbps · 40 ms · recommended: High quality')).toBeTruthy();
    expect(test).not.toHaveBeenCalled();
  });

  it('shows a failed test and keeps the previous result', async () => {
    useSettings.setState({ connectionTests: { opsnet: { uploadKbps: 400, rttMs: 40, testedAt: '2026-12-16T00:00:00Z' } } });
    vi.spyOn(fresh.servers, 'testConnection').mockRejectedValue(new ApiError('rate_limited', 'Too many requests', 429));
    openVoice();
    fireEvent.click(await screen.findByRole('button', { name: 'Test connection' }));
    expect(await screen.findByText("Couldn't test the connection: Too many requests")).toBeTruthy();
    expect(await screen.findByText('Upload 0.4 Mbps · 40 ms · recommended: High quality')).toBeTruthy();
  });

  it("keeps each server's test state apart when switching community mid-test", async () => {
    // Opsnet's test hangs until released; frontier's (Blockhaus) fails.
    let release: () => void = () => undefined;
    const ok = { uploadKbps: 20000, rttMs: 40, testedAt: '2026-12-16T00:00:00Z' };
    vi.spyOn(fresh.servers, 'testConnection').mockImplementation((server) => server === 'opsnet'
      ? new Promise((resolve) => { release = () => resolve(ok); })
      : Promise.reject(new ApiError('rate_limited', 'Too many requests', 429)));
    openVoice();
    expect((await screen.findByRole('button', { name: 'Testing…' })).hasAttribute('disabled')).toBe(true);
    act(() => useUi.setState({ activeCommunityId: 'blk' }));
    expect(await screen.findByText("Couldn't test the connection: Too many requests")).toBeTruthy();
    // Back on Vanguard: Blockhaus's failure isn't shown, and opsnet is still testing.
    act(() => useUi.setState({ activeCommunityId: 'vgc' }));
    expect(screen.queryByText(/Couldn't test the connection/)).toBeNull();
    expect(screen.getByRole('button', { name: 'Testing…' })).toBeTruthy();
    await act(async () => release());
    expect(await screen.findByRole('button', { name: 'Test connection' })).toBeTruthy();
  });

  it('disables qualities above the community limit', async () => {
    await fresh.communities.setVoiceQuality('vgc', 'standard');
    openVoice();
    await screen.findByText(/^Upload .* recommended: Standard$/);
    const high = [...quality().options].find((o) => o.value === 'high')!;
    expect(high.disabled).toBe(true);
    expect(high.text).toContain('(above limit)');
  });
});
