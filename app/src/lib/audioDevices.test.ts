import { describe, expect, it, vi } from 'vitest';
import { allowDeviceNames, detectDevices, watchDevices } from './audioDevices';

const info = (kind: MediaDeviceKind, deviceId: string, label = ''): MediaDeviceInfo =>
  ({ kind, deviceId, label, groupId: 'g', toJSON: () => ({}) }) as MediaDeviceInfo;
const fake = (list: MediaDeviceInfo[]) => {
  const listeners = new Set<() => void>();
  const track = { stop: vi.fn() };
  return {
    md: {
      enumerateDevices: vi.fn(async () => list),
      getUserMedia: vi.fn(async () => ({ getTracks: () => [track] })),
      addEventListener: (_: string, cb: () => void) => listeners.add(cb),
      removeEventListener: (_: string, cb: () => void) => listeners.delete(cb),
    } as unknown as MediaDevices,
    fire: () => listeners.forEach((cb) => cb()),
    track,
  };
};

describe('audio devices on this system', () => {
  it('lists what the system has, after a System default entry, skipping the browser\'s own aliases', async () => {
    const { md } = fake([
      info('audioinput', 'default', 'Default - USB Mic'), info('audioinput', 'communications', 'Communications - USB Mic'),
      info('audioinput', 'mic1', 'USB Mic'), info('audiooutput', 'default', 'Default - Speakers'),
      info('audiooutput', 'spk1', 'Speakers'), info('audiooutput', 'hp1', 'Headphones'), info('videoinput', 'cam1', 'Webcam'),
    ]);
    expect(await detectDevices(md)).toEqual({
      available: true, named: true, outputsListed: true,
      inputs: [{ id: 'default', label: 'System default' }, { id: 'mic1', label: 'USB Mic' }],
      outputs: [{ id: 'default', label: 'System default' }, { id: 'spk1', label: 'Speakers' }, { id: 'hp1', label: 'Headphones' }],
      cameras: [{ id: 'cam1', label: 'Webcam' }],
    });
  });

  it('numbers devices whose names the browser hides until access is allowed', async () => {
    const { md } = fake([info('audioinput', 'a'), info('audioinput', 'b')]);
    const found = await detectDevices(md);
    expect(found.named).toBe(false);
    expect(found.inputs.map((d) => d.label)).toEqual(['System default', 'Microphone 1', 'Microphone 2']);
    expect(found.outputsListed).toBe(false);
  });

  it('says detection is unavailable without media devices (insecure page)', async () => {
    expect(await detectDevices(undefined)).toMatchObject({ available: false, inputs: [{ id: 'default', label: 'System default' }] });
  });

  it('asks for the microphone only to learn names, and releases it at once', async () => {
    const { md, track } = fake([]);
    await allowDeviceNames(md);
    expect(md.getUserMedia).toHaveBeenCalledWith({ audio: true });
    expect(track.stop).toHaveBeenCalled();
  });

  it('tells the caller when devices are plugged in or removed', () => {
    const { md, fire } = fake([]);
    const changed = vi.fn();
    const stop = watchDevices(changed, md);
    fire();
    expect(changed).toHaveBeenCalledTimes(1);
    stop();
    fire();
    expect(changed).toHaveBeenCalledTimes(1);
  });
});
