import { useState, type ChangeEvent } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import * as Dialog from '@radix-ui/react-dialog';
import { Gamepad2, LogIn, LogOut, Plug, Star, Unplug } from 'lucide-react';
import type { Id } from '@/types/models';
import { SERVER_MODULES, SERVER_MODULE_LABEL } from '@/types/capabilities';
import { VOICE_PROFILES } from '@/services/media';
import { services } from '@/services/container';
import { qk, useAccount, useCapabilities, useCommunities, useServers, useSteamFriends, useSteamState } from '@/hooks/queries';
import { connectionAction, isUsable, useServerConnections, useServerState } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';
import { Button, IconButton, Row, Section } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { ConnectionStateBadge } from '@/components/ui/ServerGates';

function ServerRow({ id, host, name, favorite }: { id: Id; host: string; name: string; favorite: boolean }) {
  const state = useServerState(id);
  const s = useServerConnections();
  const account = useAccount(id).data;
  const action = connectionAction(state);
  return (
    <Row leading={favorite ? <Star size={15} color="var(--mu-warn)" aria-label="Favorite" /> : <span style={{ width: 15 }} />}
      title={<>{name} <ConnectionStateBadge state={state} /></>}
      sub={<><span className="mu-mono">{host}</span>{account ? ` · signed in as ${account.username}${account.twoFactor ? ' · 2FA' : ''}` : ''}</>}
      trailing={<span style={{ display: 'flex', gap: 2 }}>
        {action === 'sign-in' && <IconButton icon={LogIn} label={`Sign in to ${host}`} onClick={() => s.openSignIn(id)} />}
        {(action === 'connect' || action === 'retry') && <IconButton icon={Plug} label={`Connect to ${host}`} onClick={() => void s.connect(id)} />}
        {isUsable(state) && <IconButton icon={Unplug} label={`Disconnect from ${host}`} onClick={() => void s.disconnect(id)} />}
        {isUsable(state) && <IconButton icon={LogOut} label={`Sign out of ${host}`} onClick={() => void s.signOut(id)} />}
      </span>} />
  );
}

/** Every remembered server with its own connection and account state. */
export function ConnectionsPanel() {
  const query = useServers();
  return (
    <div className="mu-panel mu-panel-scroll">
      <QueryState query={query} isEmpty={(l) => !l.length} empty={{ title: 'No servers yet', body: 'Find one in Discover or connect by address.' }}>
        {(list) => <Section label="Servers" note="independent accounts">{list.map((i) => <ServerRow key={i.id} id={i.id} host={i.host} name={i.name} favorite={i.favorite} />)}</Section>}
      </QueryState>
    </div>
  );
}

/** What the active community's server negotiated: modules, limits and media backend. */
export function CapabilitiesPanel() {
  const active = useUi((s) => s.activeCommunityId);
  const community = useCommunities().data?.find((c) => c.id === active);
  const host = useServers().data?.find((i) => i.id === community?.instanceId)?.host ?? '';
  const query = useCapabilities(community?.instanceId);
  if (!community) return <StateMessage title="No community selected" body="Pick a community to see its server capabilities." />;
  return (
    <div className="mu-panel mu-panel-scroll">
      <QueryState query={query}>
        {(c) => (
          <>
            <Section label={host} note={`v${c.serverVersion} · ${c.profile} · ${c.mediaBackend}`}>
              {SERVER_MODULES.map((m) => <Row key={m} title={SERVER_MODULE_LABEL[m]} trailing={<span className="mu-tag" style={{ color: c.modules[m] ? 'var(--mu-ok)' : 'var(--mu-text-3)' }}>{c.modules[m] ? 'On' : 'Off'}</span>} />)}
            </Section>
            <Section label="Limits">
              <Row title="Voice quality" meta={`up to ${c.limits.maxAudioKbps} kbps · ${VOICE_PROFILES.filter((p) => p.kbps <= c.limits.maxAudioKbps).length} of ${VOICE_PROFILES.length} profiles`} />
              <Row title="Screen share" meta={`${c.limits.maxVideoHeight === 2160 ? '4K' : `${c.limits.maxVideoHeight}p`}${c.limits.maxFps}`} />
              <Row title="Voice room capacity" meta={String(c.limits.voiceRoomCapacity)} />
              <Row title="Uploads" meta={`${c.limits.uploadMb} MB`} />
              <Row title="Server streaming" meta={c.limits.streamKbps ? `${c.limits.streamKbps / 1000} Mbps${c.limits.obsIngest ? ' · OBS ingest' : ''}` : 'Not available'} />
            </Section>
          </>
        )}
      </QueryState>
    </div>
  );
}

/** Optional Steam presence. Steam data is labelled and never mixed into Muster conversations. */
export function SteamFriendsPanel() {
  const state = useSteamState();
  const connected = state.data === 'connected';
  const friends = useSteamFriends(connected);
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  if (state.data && !connected) {
    return <StateMessage icon={<Gamepad2 size={28} color="var(--mu-text-3)" aria-hidden />} title="Steam is not connected" body="Optional. Connecting shows Steam friends and lets you join games. Muster never stores your Steam conversations."
      action={state.data === 'disconnected' || state.data === 'unauthorized' ? <Button variant="primary" onClick={async () => { await services().steam.connect(); await qc.invalidateQueries({ queryKey: qk.steam }); }}>Connect Steam</Button> : null} />;
  }
  return (
    <div className="mu-panel mu-panel-scroll">
      <QueryState query={friends} isEmpty={(f) => !f.length} empty={{ title: 'No Steam friends', body: 'Friends appear here once Steam reports them.' }}>
        {(list) => <Section label="Steam" note="via Steam, not Muster">{list.map((f) => (
          <Row key={f.steamId} title={f.name} sub={f.game ? `${f.status === 'in-game' ? 'Playing' : f.status} ${f.game}` : f.status}
            trailing={f.joinable ? <Button onClick={async () => { await services().steam.joinGame(f.steamId); toast(`Joining ${f.name} through Steam.`); }}>Join game</Button> : null} />
        ))}</Section>}
      </QueryState>
    </div>
  );
}

type Step = 'sign-in' | 'two-factor' | 'register' | 'reset' | 'reset-sent' | 'pending';

/** Per-server sign-in, two-factor, registration and password reset. Opened from any ServerStateNotice. */
export function SignInDialog() {
  const serverId = useServerConnections((s) => s.signInFor);
  const close = () => useServerConnections.getState().openSignIn(null);
  const host = useServers().data?.find((i) => i.id === serverId)?.host ?? serverId ?? '';
  return (
    <Dialog.Root open={serverId !== null} onOpenChange={(o) => { if (!o) close(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" style={{ width: 'min(420px, 94vw)', padding: 16, gap: 12 }} aria-describedby={undefined}>
          {serverId && <SignInFlow key={serverId} serverId={serverId} host={host} onDone={close} />}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function SignInFlow({ serverId, host, onDone }: { serverId: Id; host: string; onDone: () => void }) {
  const qc = useQueryClient();
  const [step, setStep] = useState<Step>('sign-in');
  const [form, setForm] = useState({ user: '', password: '', code: '', displayName: '', email: '' });
  const [challenge, setChallenge] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const field = (k: keyof typeof form) => ({ value: form[k], onChange: (e: ChangeEvent<HTMLInputElement>) => setForm({ ...form, [k]: e.target.value }) });
  const run = async (fn: () => Promise<void>) => { setBusy(true); setError(null); try { await fn(); } catch { setError('The mock account service is unavailable. Try again.'); } finally { setBusy(false); } };
  const finish = async () => { await qc.invalidateQueries({ queryKey: qk.account(serverId) }); onDone(); };

  const submit = () => run(async () => {
    const a = services().accounts;
    if (step === 'sign-in') {
      const r = await a.signIn(serverId, form.user, form.password);
      if (r.kind === 'ok') await finish(); else if (r.kind === 'two-factor') { setChallenge(r.challenge); setStep('two-factor'); } else setError(r.message);
    } else if (step === 'two-factor') {
      const r = await a.verifyTwoFactor(serverId, challenge, form.code);
      if (r.kind === 'ok') await finish(); else if (r.kind === 'error') setError(r.message);
    } else if (step === 'register') {
      const r = await a.register(serverId, { displayName: form.displayName || form.user, username: form.user, password: form.password, ...(form.email ? { email: form.email } : {}) });
      if (r.kind === 'ok') await finish(); else if (r.kind === 'pending') setStep('pending'); else setError(r.message);
    } else if (step === 'reset') {
      await a.requestPasswordReset(serverId, form.user);
      setStep('reset-sent');
    }
  });

  const title = { 'sign-in': `Sign in to ${host}`, 'two-factor': 'Two-factor code', register: `Create an account on ${host}`, reset: 'Reset password', 'reset-sent': 'Reset request simulated', pending: 'Application sent' }[step];
  return (
    <form style={{ display: 'grid', gap: 10 }} onSubmit={(e) => { e.preventDefault(); void submit(); }}>
      <Dialog.Title style={{ margin: 0, fontSize: 15 }}>{title}</Dialog.Title>
      <Dialog.Description style={{ margin: 0, fontSize: 12, color: 'var(--mu-text-3)' }}>Mock account for {host}. Use sample credentials.</Dialog.Description>
      {(step === 'sign-in' || step === 'register' || step === 'reset') && <input className="mu-input" autoComplete="username" aria-label={step === 'reset' ? 'Username or email' : 'Username'} placeholder={step === 'reset' ? 'Username or email' : 'Username'} required {...field('user')} />}
      {step === 'register' && <input className="mu-input" aria-label="Display name" placeholder="Display name" {...field('displayName')} />}
      {step === 'register' && <input className="mu-input" type="email" autoComplete="email" aria-label="Email (optional)" placeholder="Email (optional)" {...field('email')} />}
      {(step === 'sign-in' || step === 'register') && <input className="mu-input" type="password" autoComplete={step === 'register' ? 'new-password' : 'current-password'} aria-label="Password" placeholder="Password" required {...field('password')} />}
      {step === 'two-factor' && <input className="mu-input mu-mono" inputMode="numeric" autoComplete="one-time-code" aria-label="6-digit code" placeholder="123456" maxLength={6} required {...field('code')} />}
      {step === 'reset-sent' && <p role="status" style={{ margin: 0 }}>Reset request simulated. No email was sent.</p>}
      {step === 'pending' && <p role="status" style={{ margin: 0 }}>Moderators on {host} review new accounts. You can use your other servers meanwhile; this one shows “Awaiting approval”.</p>}
      {error && <p role="alert" style={{ margin: 0, color: 'var(--mu-err)' }}>{error}</p>}
      <div style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap' }}>
        {step === 'sign-in' && <Button variant="ghost" onClick={() => setStep('register')}>Create account</Button>}
        {step === 'sign-in' && <Button variant="ghost" onClick={() => setStep('reset')}>Forgot password</Button>}
        {(step === 'register' || step === 'reset' || step === 'two-factor') && <Button variant="ghost" onClick={() => { setStep('sign-in'); setError(null); }}>Back</Button>}
        <span style={{ flex: 1 }} />
        {step === 'reset-sent' || step === 'pending'
          ? <Button variant="primary" onClick={onDone}>Close</Button>
          : <Button variant="primary" type="submit" disabled={busy}>{busy ? 'Working…' : step === 'register' ? 'Create account' : step === 'reset' ? 'Send reset link' : step === 'two-factor' ? 'Verify' : 'Sign in'}</Button>}
      </div>
    </form>
  );
}
