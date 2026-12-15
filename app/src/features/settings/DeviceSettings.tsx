import { useCallback, useEffect, useRef, useState } from 'react';
import { allowDeviceNames, detectDevices, watchDevices, type Device, type DeviceList } from '@/lib/audioDevices';
import type { AudioSettings } from '@/services/media';
import { Button } from '@/components/ui/primitives';
import { Setting } from './Setting';

/** A saved choice that is not plugged in stays chosen, so plugging it back in needs no visit here. */
const withSaved = (list: Device[], saved: string): Device[] =>
  list.some((d) => d.id === saved) ? list : [...list, { id: saved, label: 'Saved device (not connected)' }];

/** Input and output pickers fed by the devices this system actually has. */
export function DeviceSettings({ inputId, outputId, onChange }: {
  inputId: string;
  outputId: string;
  onChange: (patch: Partial<Pick<AudioSettings, 'inputDeviceId' | 'outputDeviceId'>>) => void;
}) {
  const [found, setFound] = useState<DeviceList | null>(null);
  const [asking, setAsking] = useState(false);
  const look = useCallback(() => { void detectDevices().then(setFound, () => setFound(null)); }, []);
  useEffect(() => { look(); return watchDevices(look); }, [look]);
  const showNames = useCallback(async () => {
    setAsking(true);
    try { await allowDeviceNames(); } catch { /* Refused: keep the numbered names. */ }
    setAsking(false);
    look();
  }, [look]);
  // Opening this page is asking to see the devices: ask for the names once by ourselves. If that is
  // refused, the button stays, so a later click (not a device being plugged in) asks again.
  const askedOnce = useRef(false);
  useEffect(() => {
    if (!found?.available || found.named || askedOnce.current) return;
    askedOnce.current = true;
    void showNames();
  }, [found, showNames]);
  const inputs = withSaved(found?.inputs ?? [], inputId);
  const outputs = withSaved(found?.outputs ?? [], outputId);
  const note = !found ? null
    : !found.available ? 'Device detection needs a secure connection (https, or localhost). System default is used.'
      : !found.named ? 'Device names show once Muster may use a microphone.' : null;
  return (
    <>
      {note && (
        <div role="note" style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12, padding: '8px 0' }}>
          {/* Only the hint is muted: the button inside must not look disabled. */}
          <span style={{ flex: 1, color: 'var(--mu-text-3)' }}>{note}</span>
          {found?.available && !found.named && <Button onClick={() => void showNames()} disabled={asking}>Show device names</Button>}
        </div>
      )}
      <Setting label="Input device">
        <select className="mu-input" aria-label="Input device" value={inputId} onChange={(e) => onChange({ inputDeviceId: e.target.value })}>
          {inputs.map((d) => <option key={d.id} value={d.id}>{d.label}</option>)}
        </select>
      </Setting>
      <Setting label="Output device" help={found?.available && !found.outputsListed ? 'This browser does not list speakers; sound plays on the system default.' : undefined}>
        <select className="mu-input" aria-label="Output device" value={outputId} onChange={(e) => onChange({ outputDeviceId: e.target.value })}>
          {outputs.map((d) => <option key={d.id} value={d.id}>{d.label}</option>)}
        </select>
      </Setting>
    </>
  );
}
