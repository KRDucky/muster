import * as Dialog from '@radix-ui/react-dialog';
import * as Tabs from '@radix-ui/react-tabs';
import * as Switch from '@radix-ui/react-switch';
import { VOICE_PROFILES, type AudioProcessing, type AudioSettings, type VoiceProfileId } from '@/services/media';
import { media, services } from '@/services/container';
import { useSettings, type Accent, type Density, type ShortcutId, type Theme } from '@/stores/settingsStore';
import { useCapabilities, useCommunities } from '@/hooks/queries';
import { findHotkeyConflicts } from '@/lib/hotkeys';
import { HotkeyInput } from '@/components/ui/HotkeyInput';
import { useSession } from '@/stores/sessionStore';
import { useUi } from '@/stores/uiStore';
import { Button, Segmented } from '@/components/ui/primitives';
import { problemOf } from '@/lib/problem';
import { allowedProfile, effectiveLimit, profileLabel, profileName, recommendProfile } from '@/lib/voiceQuality';
import { useCallback, useEffect, useRef, useState } from 'react';
import { AccountSettings } from '@/features/servers/AccountSettings';
import { DeviceSettings } from './DeviceSettings';
import { Setting } from './Setting';

function Toggle({ checked, onChange, label }: { checked: boolean; onChange: (v: boolean) => void; label: string }) {
  return <Switch.Root checked={checked} onCheckedChange={onChange} aria-label={label} style={{ width: 36, height: 20, borderRadius: 10, border: '1px solid var(--mu-line-2)', background: checked ? 'var(--mu-accent)' : 'var(--mu-bg-3)', position: 'relative', padding: 0 }}><Switch.Thumb style={{ display: 'block', width: 14, height: 14, borderRadius: '50%', background: checked ? 'var(--mu-accent-text)' : 'var(--mu-text-2)', transform: `translateX(${checked ? 18 : 2}px)` }} /></Switch.Root>;
}

const SHORTCUT_LABEL: Record<ShortcutId, string> = { palette: 'Command palette', mute: 'Mute', deafen: 'Deafen', pushToTalk: 'Push-to-talk', nextPanel: 'Next panel', previousPanel: 'Previous panel' };
const PROCESSING: [Exclude<keyof AudioProcessing, 'noiseGateDb'>, string, string][] = [
  ['noiseSuppression', 'Noise suppression', 'Removes steady background noise'], ['echoCancellation', 'Echo cancellation', 'Needed with speakers'],
  ['autoGain', 'Automatic gain', 'Evens out your level'], ['noiseGate', 'Noise gate', 'Silence below the threshold'],
  ['equalizer', 'Equalizer', 'Voice presence curve'], ['compressor', 'Compressor', 'Reduces level swings'], ['limiter', 'Limiter', 'Prevents clipping'],
];

/**
 * The voice quality: Automatic (from this device's connection test to the active community's
 * server) or a chosen preset, within the active community's limit.
 */
function VoiceQuality({ setAudio }: { setAudio: (patch: Partial<AudioSettings>) => void }) {
  const audio = useSettings((x) => x.audio);
  const tests = useSettings((x) => x.connectionTests);
  const active = useUi((x) => x.activeCommunityId);
  const community = useCommunities().data?.find((c) => c.id === active);
  const serverId = community?.instanceId;
  const caps = useCapabilities(serverId).data;
  const limit = community && caps ? effectiveLimit(community.voiceQuality, null, caps.limits.maxAudioKbps) : undefined;
  const test = serverId ? tests[serverId] : undefined;
  // Only once the limit is known: before that a recommendation could be above it.
  const recommended = test && limit ? recommendProfile(test, limit) : undefined;
  const auto = audio.auto !== false;
  // Per server: a test for one community's server can still be running after switching to another.
  const [running, setRunning] = useState<ReadonlySet<string>>(new Set());
  const [problems, setProblems] = useState<Readonly<Record<string, string>>>({});
  const testing = !!serverId && running.has(serverId);
  const problem = serverId ? problems[serverId] : undefined;
  const tried = useRef(new Set<string>());

  const run = useCallback(async (server: string) => {
    const without = <T,>(record: Readonly<Record<string, T>>) => Object.fromEntries(Object.entries(record).filter(([k]) => k !== server));
    setRunning((r) => new Set(r).add(server));
    setProblems(without);
    try {
      const result = await services().servers.testConnection(server);
      useSettings.getState().set({ connectionTests: { ...useSettings.getState().connectionTests, [server]: result } });
    } catch (e) {
      setProblems((p) => ({ ...p, [server]: problemOf(e) }));
    } finally {
      setRunning((r) => { const next = new Set(r); next.delete(server); return next; });
    }
  }, []);
  // The first time this tab opens for a server never tested: test once on its own.
  useEffect(() => {
    if (!serverId || useSettings.getState().connectionTests[serverId] || tried.current.has(serverId)) return;
    tried.current.add(serverId);
    void run(serverId);
  }, [serverId, run]);
  // Automatic follows the recommendation as it changes (a new test, another community).
  useEffect(() => {
    if (auto && recommended && audio.profile !== recommended) setAudio({ profile: recommended });
  }, [auto, recommended, audio.profile, setAudio]);

  const choose = (value: string) => setAudio(value === 'auto' ? { auto: true, ...(recommended ? { profile: recommended } : {}) } : { auto: false, profile: value as VoiceProfileId });
  const help = limit ? `This community allows up to ${limit.kbps} kbps${limit.stereo ? ' stereo' : ''}. Every quality is free.` : 'Every quality is free.';
  const result = test
    ? `Upload ${(test.uploadKbps / 1000).toFixed(1)} Mbps · ${Math.round(test.rttMs)} ms${recommended ? ` · recommended: ${profileName(recommended)}` : ''}`
    : 'Not tested yet';
  return <>
    <Setting label="Voice quality" help={help}>
      <select className="mu-input" aria-label="Voice quality" value={auto ? 'auto' : audio.profile} onChange={(e) => choose(e.target.value)}>
        <option value="auto">Automatic{recommended ? ` (recommended: ${profileName(recommended)})` : ''}</option>
        {VOICE_PROFILES.map((v) => { const above = !!limit && allowedProfile(v.id, limit) !== v.id; return <option key={v.id} value={v.id} disabled={above}>{profileLabel(v.id)}{above ? ' (above limit)' : ''}</option>; })}
      </select>
    </Setting>
    {serverId && <Setting label="Connection" help={<><span>{result}</span>{problem && <span role="alert" className="mu-error-text" style={{ display: 'block' }}>{`Couldn't test the connection: ${problem}`}</span>}</>}>
      <Button disabled={testing} onClick={() => void run(serverId)}>{testing ? 'Testing…' : 'Test connection'}</Button>
    </Setting>}
  </>;
}

export function PreferencesDialog() {
  const open = useUi((s) => s.preferencesOpen);
  const s = useSettings();
  const session = useSession();
  const setAudio = (patch: Partial<AudioSettings>) => { const audio = { ...s.audio, ...patch }; s.set({ audio }); void media().applyAudioSettings(audio); };
  const conflicts = findHotkeyConflicts([...Object.entries(s.shortcuts).map(([k, v]) => ({ label: SHORTCUT_LABEL[k as ShortcutId], hotkey: v })), ...s.transmitTargets]);
  return (
    <Dialog.Root open={open} onOpenChange={(o) => useUi.getState().set({ preferencesOpen: o })}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" aria-describedby={undefined}>
          <Dialog.Title style={{ margin: 0, padding: '12px 14px', borderBottom: '1px solid var(--mu-line)', fontSize: 15 }}>Preferences</Dialog.Title>
          <Tabs.Root defaultValue="appearance" orientation="vertical" style={{ display: 'flex', minHeight: 420, overflow: 'hidden' }}>
            <Tabs.List aria-label="Preference sections" style={{ width: 180, borderRight: '1px solid var(--mu-line)', padding: '8px 0', display: 'flex', flexDirection: 'column' }}>
              {[['appearance', 'Appearance'], ['access', 'Accessibility'], ['voice', 'Voice & audio'], ['shortcuts', 'Shortcuts'], ['accounts', 'Accounts & sessions']].map(([v, l]) => <Tabs.Trigger key={v} value={v!} className="mu-row">{l}</Tabs.Trigger>)}
            </Tabs.List>
            <div style={{ flex: 1, overflow: 'auto', padding: '6px 16px 16px' }}>
              <Tabs.Content value="appearance">
                <Setting label="Theme" help="System follows your OS setting"><Segmented label="Theme" value={s.theme} onChange={(v: Theme) => s.set({ theme: v })} options={[{ value: 'system', label: 'System' }, { value: 'dark', label: 'Dark' }, { value: 'light', label: 'Light' }, { value: 'oled', label: 'OLED' }, { value: 'contrast', label: 'High contrast' }]} /></Setting>
                <Setting label="Accent"><Segmented label="Accent" value={s.accent} onChange={(v: Accent) => s.set({ accent: v })} options={(['teal', 'amber', 'violet', 'lime', 'rose'] as const).map((a) => ({ value: a, label: a[0]!.toUpperCase() + a.slice(1) }))} /></Setting>
                <Setting label="Colorblind-safe status colors" help="Blue and orange instead of green and red"><Toggle label="Colorblind-safe" checked={s.colorblindSafe} onChange={(v) => s.set({ colorblindSafe: v })} /></Setting>
                <Setting label="Compact conversations" help="Name and first message on one line, with a small avatar"><Toggle label="Compact conversations" checked={s.compactConversations} onChange={(v) => s.set({ compactConversations: v })} /></Setting>
              </Tabs.Content>
              <Tabs.Content value="access">
                <Setting label="Interface scale" help="Auto: 100% at 1080p, 125% at 1440p, 150% at 4K"><Segmented label="Interface scale" value={String(s.scale)} onChange={(v) => s.set({ scale: v === 'auto' ? 'auto' : Number(v) })} options={['auto', '0.9', '1', '1.25', '1.5', '1.75'].map((v) => ({ value: v, label: v === 'auto' ? 'Auto' : `${Math.round(Number(v) * 100)}%` }))} /></Setting>
                <Setting label="Density"><Segmented label="Density" value={s.density} onChange={(v: Density) => s.set({ density: v })} options={[{ value: 'compact', label: 'Compact' }, { value: 'comfortable', label: 'Comfortable' }, { value: 'spacious', label: 'Spacious' }]} /></Setting>
                <Setting label="Reduce motion"><Toggle label="Reduce motion" checked={s.reducedMotion} onChange={(v) => s.set({ reducedMotion: v })} /></Setting>
              </Tabs.Content>
              <Tabs.Content value="voice">
                <DeviceSettings inputId={s.audio.inputDeviceId} outputId={s.audio.outputDeviceId} onChange={setAudio} />
                <VoiceQuality setAudio={setAudio} />
                {PROCESSING.map(([k, label, help]) => <Setting key={k} label={label} help={help}><Toggle label={label} checked={s.audio.processing[k]} onChange={(v) => setAudio({ processing: { ...s.audio.processing, [k]: v } })} /></Setting>)}
                {s.audio.processing.noiseGate && <Setting label="Noise gate threshold" help={`${s.audio.processing.noiseGateDb} dB`}><input type="range" min={-80} max={-20} value={s.audio.processing.noiseGateDb} aria-label="Noise gate threshold" onChange={(e) => setAudio({ processing: { ...s.audio.processing, noiseGateDb: Number(e.target.value) } })} /></Setting>}
                <p style={{ fontSize: 11.5, color: 'var(--mu-text-3)' }}>Processing is simulated in the prototype; the media adapter applies it in production.</p>
                <Setting label="Input mode"><Segmented label="Input mode" value={session.mode} onChange={session.setMode} options={[{ value: 'push-to-talk', label: 'Push-to-talk' }, { value: 'voice-activation', label: 'Voice activation' }]} /></Setting>
              </Tabs.Content>
              <Tabs.Content value="shortcuts">
                {(Object.entries(s.shortcuts) as [ShortcutId, string][]).map(([k, v]) => <Setting key={k} label={SHORTCUT_LABEL[k]} help={k === 'pushToTalk' ? 'Global: works while a game has focus (desktop app)' : undefined}><HotkeyInput label={SHORTCUT_LABEL[k]} value={v} conflict={(conflicts.get(v) ?? []).filter((l) => l !== SHORTCUT_LABEL[k])} onChange={(hotkey) => s.set({ shortcuts: { ...s.shortcuts, [k]: hotkey } })} /></Setting>)}
                <div className="mu-section-label" style={{ paddingLeft: 0 }}>Transmit targets</div>
                {s.transmitTargets.map((t) => <Setting key={t.id} label={t.label} help="Hold to talk to this target (global)"><HotkeyInput label={t.label} value={t.hotkey} conflict={(conflicts.get(t.hotkey) ?? []).filter((l) => l !== t.label)} onChange={(hotkey) => s.set({ transmitTargets: s.transmitTargets.map((x) => (x.id === t.id ? { ...x, hotkey } : x)) })} /></Setting>)}
                <p style={{ fontSize: 11.5, color: 'var(--mu-text-3)' }}>Native global registration is simulated in the browser prototype. Add or remove targets in the Transmit targets panel.</p>
              </Tabs.Content>
              <Tabs.Content value="accounts"><AccountSettings /></Tabs.Content>
            </div>
          </Tabs.Root>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
