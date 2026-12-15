import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { DeviceList } from '@/lib/audioDevices';

const named: DeviceList = {
  available: true, named: true, outputsListed: true,
  inputs: [{ id: 'default', label: 'System default' }, { id: 'mic1', label: 'USB Mic' }],
  outputs: [{ id: 'default', label: 'System default' }, { id: 'hp1', label: 'Headphones' }],
  cameras: [],
};
let changed: () => void = () => undefined;
const devices = {
  detectDevices: vi.fn(async (): Promise<DeviceList> => named),
  allowDeviceNames: vi.fn(async () => undefined),
  watchDevices: vi.fn((cb: () => void) => { changed = cb; return () => undefined; }),
};
vi.mock('@/lib/audioDevices', () => devices);
const { DeviceSettings } = await import('./DeviceSettings');

const options = (label: string) => [...(screen.getByLabelText(label) as HTMLSelectElement).options].map((o) => o.text);

describe('device settings', () => {
  beforeEach(() => { vi.clearAllMocks(); devices.detectDevices.mockResolvedValue(named); });

  it('offers the devices this system has', async () => {
    const onChange = vi.fn();
    render(<DeviceSettings inputId="default" outputId="default" onChange={onChange} />);
    await waitFor(() => expect(options('Input device')).toEqual(['System default', 'USB Mic']));
    expect(options('Output device')).toEqual(['System default', 'Headphones']);
    fireEvent.change(screen.getByLabelText('Input device'), { target: { value: 'mic1' } });
    expect(onChange).toHaveBeenCalledWith({ inputDeviceId: 'mic1' });
  });

  it('keeps a saved device that is unplugged, marked as not connected', async () => {
    render(<DeviceSettings inputId="gone" outputId="default" onChange={() => undefined} />);
    await waitFor(() => expect(options('Input device')).toEqual(['System default', 'USB Mic', 'Saved device (not connected)']));
    expect((screen.getByLabelText('Input device') as HTMLSelectElement).value).toBe('gone');
  });

  it('asks for device names on its own when the browser hides them', async () => {
    devices.detectDevices.mockResolvedValueOnce({ ...named, named: false, inputs: [{ id: 'default', label: 'System default' }, { id: 'mic1', label: 'Microphone 1' }] });
    render(<DeviceSettings inputId="default" outputId="default" onChange={() => undefined} />);
    await waitFor(() => expect(options('Input device')).toContain('USB Mic'));
    expect(devices.allowDeviceNames).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('button', { name: 'Show device names' })).toBeNull();
  });

  it('offers the button when microphone access was refused, and asks only once by itself', async () => {
    const hidden = { ...named, named: false, inputs: [{ id: 'default', label: 'System default' }, { id: 'mic1', label: 'Microphone 1' }] };
    devices.detectDevices.mockResolvedValueOnce(hidden).mockResolvedValueOnce(hidden);
    devices.allowDeviceNames.mockRejectedValueOnce(new Error('NotAllowedError'));
    render(<DeviceSettings inputId="default" outputId="default" onChange={() => undefined} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Show device names' }));
    await waitFor(() => expect(options('Input device')).toContain('USB Mic'));
    expect(devices.allowDeviceNames).toHaveBeenCalledTimes(2);
  });

  it('looks again when a device is plugged in or removed', async () => {
    render(<DeviceSettings inputId="default" outputId="default" onChange={() => undefined} />);
    await waitFor(() => expect(devices.detectDevices).toHaveBeenCalledTimes(1));
    devices.detectDevices.mockResolvedValueOnce({ ...named, inputs: [...named.inputs, { id: 'mic2', label: 'Headset' }] });
    await act(async () => { changed(); });
    await waitFor(() => expect(options('Input device')).toContain('Headset'));
  });

  it('explains when this page cannot see devices', async () => {
    devices.detectDevices.mockResolvedValueOnce({ ...named, available: false, inputs: [{ id: 'default', label: 'System default' }], outputs: [{ id: 'default', label: 'System default' }] });
    render(<DeviceSettings inputId="default" outputId="default" onChange={() => undefined} />);
    expect(await screen.findByText(/needs a secure connection/)).toBeTruthy();
  });

  it('says when the browser does not list outputs', async () => {
    devices.detectDevices.mockResolvedValueOnce({ ...named, outputsListed: false, outputs: [{ id: 'default', label: 'System default' }] });
    render(<DeviceSettings inputId="default" outputId="default" onChange={() => undefined} />);
    expect(await screen.findByText(/does not list speakers/)).toBeTruthy();
  });
});
