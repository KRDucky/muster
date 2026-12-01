import { useEffect, useState } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import * as Tabs from '@radix-ui/react-tabs';
import * as Switch from '@radix-ui/react-switch';
import type { ReactNode } from 'react';
import type { MediaDevices } from '@/services/media';
import { media } from '@/services/container';
import { useSettings, type Accent, type Density, type Theme } from '@/stores/settingsStore';
import { useSession } from '@/stores/sessionStore';
import { useUi } from '@/stores/uiStore';
import { Segmented } from '@/components/ui/primitives';

function Setting({ label, help, children }: { label: string; help?: string; children: ReactNode }) {
  return <div style={{ display: 'flex', alignItems: 'center', gap: 12, padding: '9px 0', borderBottom: '1px solid var(--mu-line)' }}><div style={{ flex: 1 }}><div>{label}</div>{help && <div style={{ fontSize: 11.5, color: 'var(--mu-text-3)' }}>{help}</div>}</div>{children}</div>;
}
function Toggle({ checked, onChange, label }: { checked: boolean; onChange: (v: boolean) => void; label: string }) {
  return <Switch.Root checked={checked} onCheckedChange={onChange} aria-label={label} style={{ width: 36, height: 20, borderRadius: 10, border: '1px solid var(--mu-line-2)', background: checked ? 'var(--mu-accent)' : 'var(--mu-bg-3)', position: 'relative', padding: 0 }}><Switch.Thumb style={{ display: 'block', width: 14, height: 14, borderRadius: '50%', background: checked ? 'var(--mu-accent-text)' : 'var(--mu-text-2)', transform: `translateX(${checked ? 18 : 2}px)` }} /></Switch.Root>;
}

export function PreferencesDialog() {
  const open = useUi((s) => s.preferencesOpen);
  const s = useSettings();
  const session = useSession();
  const [devices, setDevices] = useState<MediaDevices | null>(null);
  useEffect(() => { if (open) void media().listDevices().then(setDevices); }, [open]);
  return (
    <Dialog.Root open={open} onOpenChange={(o) => useUi.getState().set({ preferencesOpen: o })}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" aria-describedby={undefined}>
          <Dialog.Title style={{ margin: 0, padding: '12px 14px', borderBottom: '1px solid var(--mu-line)', fontSize: 15 }}>Preferences</Dialog.Title>
          <Tabs.Root defaultValue="appearance" orientation="vertical" style={{ display: 'flex', minHeight: 420, overflow: 'hidden' }}>
            <Tabs.List aria-label="Preference sections" style={{ width: 180, borderRight: '1px solid var(--mu-line)', padding: '8px 0', display: 'flex', flexDirection: 'column' }}>
              {[['appearance', 'Appearance'], ['access', 'Accessibility'], ['voice', 'Voice & audio'], ['shortcuts', 'Shortcuts']].map(([v, l]) => <Tabs.Trigger key={v} value={v!} className="mu-row">{l}</Tabs.Trigger>)}
            </Tabs.List>
            <div style={{ flex: 1, overflow: 'auto', padding: '6px 16px 16px' }}>
              <Tabs.Content value="appearance">
                <Setting label="Theme" help="System follows your OS setting"><Segmented label="Theme" value={s.theme} onChange={(v: Theme) => s.set({ theme: v })} options={[{ value: 'system', label: 'System' }, { value: 'dark', label: 'Dark' }, { value: 'light', label: 'Light' }, { value: 'oled', label: 'OLED' }, { value: 'contrast', label: 'High contrast' }]} /></Setting>
                <Setting label="Accent"><Segmented label="Accent" value={s.accent} onChange={(v: Accent) => s.set({ accent: v })} options={(['teal', 'amber', 'violet', 'lime', 'rose'] as const).map((a) => ({ value: a, label: a[0]!.toUpperCase() + a.slice(1) }))} /></Setting>
                <Setting label="Colorblind-safe status colors" help="Blue and orange instead of green and red"><Toggle label="Colorblind-safe" checked={s.colorblindSafe} onChange={(v) => s.set({ colorblindSafe: v })} /></Setting>
                <Setting label="Compact conversations" help="One line per message, no avatars"><Toggle label="Compact conversations" checked={s.compactConversations} onChange={(v) => s.set({ compactConversations: v })} /></Setting>
              </Tabs.Content>
              <Tabs.Content value="access">
                <Setting label="Interface scale" help="Auto: 100% at 1080p, 125% at 1440p, 150% at 4K"><Segmented label="Interface scale" value={String(s.scale)} onChange={(v) => s.set({ scale: v === 'auto' ? 'auto' : Number(v) })} options={['auto', '0.9', '1', '1.25', '1.5', '1.75'].map((v) => ({ value: v, label: v === 'auto' ? 'Auto' : `${Math.round(Number(v) * 100)}%` }))} /></Setting>
                <Setting label="Density"><Segmented label="Density" value={s.density} onChange={(v: Density) => s.set({ density: v })} options={[{ value: 'compact', label: 'Compact' }, { value: 'comfortable', label: 'Comfortable' }, { value: 'spacious', label: 'Spacious' }]} /></Setting>
                <Setting label="Reduce motion"><Toggle label="Reduce motion" checked={s.reducedMotion} onChange={(v) => s.set({ reducedMotion: v })} /></Setting>
              </Tabs.Content>
              <Tabs.Content value="voice">
                <Setting label="Input device"><select className="mu-input" aria-label="Input device">{devices?.inputs.map((d) => <option key={d.id}>{d.label}</option>)}</select></Setting>
                <Setting label="Output device"><select className="mu-input" aria-label="Output device">{devices?.outputs.map((d) => <option key={d.id}>{d.label}</option>)}</select></Setting>
                <Setting label="Input mode"><Segmented label="Input mode" value={session.mode} onChange={session.setMode} options={[{ value: 'push-to-talk', label: 'Push-to-talk' }, { value: 'voice-activation', label: 'Voice activation' }]} /></Setting>
              </Tabs.Content>
              <Tabs.Content value="shortcuts">
                {Object.entries(s.shortcuts).map(([k, v]) => <Setting key={k} label={k} help={k === 'pushToTalk' ? 'Registered as a global shortcut in the desktop app' : undefined}><input className="mu-input mu-mono" aria-label={`Shortcut for ${k}`} value={v} onChange={(e) => s.set({ shortcuts: { ...s.shortcuts, [k]: e.target.value } })} /></Setting>)}
              </Tabs.Content>
            </div>
          </Tabs.Root>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
