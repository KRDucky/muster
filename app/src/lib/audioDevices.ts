/**
 * The audio and video devices this system has, as the browser reports them.
 * Browsers list devices only on a secure page (https or localhost), and hide
 * their names until the page has been allowed a microphone once.
 */
export interface Device { id: string; label: string }
export interface DeviceList {
  /** False when the browser offers no device access here (an insecure page). */
  available: boolean;
  /** False until microphone access is allowed: the labels are numbered stand-ins. */
  named: boolean;
  /** Some browsers (Firefox) do not list outputs; only System default is offered then. */
  outputsListed: boolean;
  inputs: Device[];
  outputs: Device[];
  cameras: Device[];
}

const SYSTEM_DEFAULT: Device = { id: 'default', label: 'System default' };
/** Chromium's aliases for whichever device the system picked; "System default" covers them. */
const ALIASES = new Set(['default', 'communications']);

function devicesOf(all: MediaDeviceInfo[], kind: MediaDeviceKind, stand: string): Device[] {
  return all
    .filter((d) => d.kind === kind && !ALIASES.has(d.deviceId))
    .map((d, i) => ({ id: d.deviceId, label: d.label || `${stand} ${i + 1}` }));
}

export async function detectDevices(md: MediaDevices | undefined = globalThis.navigator?.mediaDevices): Promise<DeviceList> {
  if (!md?.enumerateDevices) return { available: false, named: false, outputsListed: false, inputs: [SYSTEM_DEFAULT], outputs: [SYSTEM_DEFAULT], cameras: [] };
  const all = await md.enumerateDevices();
  const inputs = devicesOf(all, 'audioinput', 'Microphone');
  const outputs = devicesOf(all, 'audiooutput', 'Speaker');
  return {
    available: true,
    named: all.some((d) => d.label !== ''),
    outputsListed: all.some((d) => d.kind === 'audiooutput'),
    inputs: [SYSTEM_DEFAULT, ...inputs],
    outputs: [SYSTEM_DEFAULT, ...outputs],
    cameras: devicesOf(all, 'videoinput', 'Camera'),
  };
}

/** Opens the microphone just long enough for the browser to reveal device names. */
export async function allowDeviceNames(md: MediaDevices | undefined = globalThis.navigator?.mediaDevices): Promise<void> {
  if (!md?.getUserMedia) return;
  const stream = await md.getUserMedia({ audio: true });
  stream.getTracks().forEach((t) => t.stop());
}

/** Calls `changed` when a device is plugged in or removed; returns the unsubscribe. */
export function watchDevices(changed: () => void, md: MediaDevices | undefined = globalThis.navigator?.mediaDevices): () => void {
  if (!md?.addEventListener) return () => undefined;
  md.addEventListener('devicechange', changed);
  return () => md.removeEventListener('devicechange', changed);
}
