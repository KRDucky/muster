import { useEffect, useRef, useState, type ReactNode } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import * as Dialog from '@radix-ui/react-dialog';
import { Hourglass, KeyRound, ShieldAlert } from 'lucide-react';
import type { Id } from '@/types/models';
import type { ApiProblem, SignInResult } from '@/services/types';
import { services } from '@/services/container';
import { qk, useCapabilities, useServers } from '@/hooks/queries';
import { useServerConnections, useServerState } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';
import { Button } from '@/components/ui/primitives';
import { Field } from '@/components/ui/Field';
import {
  DISPLAY_NAME_MAX, INVITE_RULE, PASSWORD_MIN, RATE_LIMIT_COOLDOWN_MS, USERNAME_RULE,
  describeProblem, normalizeSecondFactor, passwordLength, passwordProblem, safeAccent,
} from './authForms';

type Step = 'sign-in' | 'two-factor' | 'register' | 'pending';

/** Per-server sign-in, two-factor and registration. Opened from any ServerStateNotice or the account settings. */
export function SignInDialog() {
  const serverId = useServerConnections((s) => s.signInFor);
  const close = () => useServerConnections.getState().openSignIn(null);
  const invite = useServerConnections((s) => s.signInInvite);
  const host = useServers().data?.find((i) => i.id === serverId)?.host ?? serverId ?? '';
  return (
    <Dialog.Root open={serverId !== null} onOpenChange={(o) => { if (!o) close(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" style={{ width: 'min(460px, 94vw)', padding: 16, gap: 12 }} aria-describedby={undefined}>
          {serverId && <SignInFlow key={`${serverId}|${invite?.code ?? ''}`} serverId={serverId} host={host} invite={invite} onDone={close} />}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function Note({ icon, children, tone = 'muted' }: { icon?: ReactNode; children: ReactNode; tone?: 'muted' | 'warn' }) {
  return <p style={{ margin: 0, display: 'flex', gap: 6, fontSize: 12, color: tone === 'warn' ? 'var(--mu-warn)' : 'var(--mu-text-3)' }}>{icon}<span>{children}</span></p>;
}

/** Seconds left on a cooldown, ticking once a second while it runs. */
function useCooldown(until: number) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (until <= Date.now()) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [until]);
  return Math.max(0, Math.ceil((until - now) / 1000));
}

type Invite = { code: string; communityName: string } | null;

function SignInFlow({ serverId, host, invite, onDone }: { serverId: Id; host: string; invite: Invite; onDone: () => void }) {
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  const caps = useCapabilities(serverId).data;
  const registration = caps?.registration ?? 'closed';
  // An invite link starts on sign-up with its code filled in; people with an account go Back to sign in.
  // A server that takes no sign-ups starts on sign-in: an existing account can still join.
  const closedKnown = caps?.registration === 'closed';
  const [step, setStep] = useState<Step>(invite && !closedKnown ? 'register' : 'sign-in');
  // Capabilities may arrive after the first render: move a closed server's invite back to sign-in.
  useEffect(() => { if (invite && closedKnown && step === 'register') setStep('sign-in'); }, [invite, closedKnown, step]);
  const [form, setForm] = useState({ username: '', password: '', code: '', displayName: '', email: '', invite: invite?.code ?? '', message: '' });
  const [recovery, setRecovery] = useState(false);
  const [problem, setProblem] = useState<ApiProblem | null>(null);
  const [busy, setBusy] = useState(false);
  const [cooldownUntil, setCooldownUntil] = useState(0);
  const wait = useCooldown(cooldownUntil);
  const errorRef = useRef<HTMLParagraphElement>(null);
  useEffect(() => { if (problem) errorRef.current?.focus(); }, [problem]);
  // Move focus to the code field when the second-factor step opens (instead of autoFocus).
  const codeRef = useRef<HTMLInputElement>(null);
  useEffect(() => { if (step === 'two-factor') codeRef.current?.focus(); }, [step]);

  const field = (k: keyof typeof form) => ({
    value: form[k],
    onChange: (e: { target: { value: string } }) => { setForm({ ...form, [k]: e.target.value }); setProblem(null); },
  });
  const fieldError = (name: string) => problem?.fields?.[name] ?? null;
  const go = (next: Step) => { setStep(next); setProblem(null); };

  const finish = async () => {
    await Promise.all([qk.account(serverId), qk.servers, qk.sessions(serverId)].map((queryKey) => qc.invalidateQueries({ queryKey })));
    toast(`Signed in to ${host}. This account works only on this server.`);
    if (invite) {
      // A new account is already a member (the invite made it); an existing one joins now.
      try {
        const community = await services().communities.joinByInvite(invite.code, serverId);
        await qc.invalidateQueries({ queryKey: qk.communities });
        useUi.getState().set({ activeCommunityId: community.id });
      } catch (error) {
        toast(error instanceof Error ? error.message : `Couldn't join ${invite.communityName}.`);
      }
    }
    onDone();
  };
  const handle = async (result: SignInResult) => {
    if (result.kind === 'ok') await finish();
    else if (result.kind === 'two-factor') { setForm((f) => ({ ...f, code: '' })); go('two-factor'); }
    else if (result.kind === 'pending') go('pending');
    else {
      setProblem(result.problem);
      if (result.problem.code === 'rate_limited') setCooldownUntil(Date.now() + RATE_LIMIT_COOLDOWN_MS);
      // A wrong code ends this attempt's second factor; the password step stays filled in.
    }
  };

  const code = normalizeSecondFactor(form.code, recovery);
  const usernameOk = USERNAME_RULE.test(form.username);
  const passwordIssue = passwordProblem(form.password);
  const inviteOk = !form.invite || INVITE_RULE.test(form.invite.trim());
  const needsInvite = registration === 'invite';
  const displayName = form.displayName.trim();
  const canSubmit = wait === 0 && !busy && (
    step === 'sign-in' ? !!form.username.trim() && !!form.password
      : step === 'two-factor' ? !!code
        : step === 'register' ? usernameOk && !passwordIssue && !!displayName && displayName.length <= DISPLAY_NAME_MAX && inviteOk && (!needsInvite || !!form.invite.trim())
          : false);

  const submit = async () => {
    if (!canSubmit) return;
    setBusy(true);
    setProblem(null);
    try {
      const a = services().accounts;
      const credentials = { username: form.username.trim(), password: form.password };
      if (step === 'sign-in') await handle(await a.signIn(serverId, credentials));
      else if (step === 'two-factor' && code) await handle(await a.signIn(serverId, { ...credentials, twoFactorCode: code }));
      else if (step === 'register') {
        const r = await a.register(serverId, {
          ...credentials, displayName,
          ...(form.email.trim() ? { email: form.email.trim() } : {}),
          ...(form.invite.trim() ? { inviteCode: form.invite.trim() } : {}),
          ...(registration === 'application' && form.message.trim() ? { message: form.message.trim() } : {}),
        });
        await handle(r.kind === 'pending' ? { kind: 'pending' } : r);
      }
    } finally {
      setBusy(false);
    }
  };

  const name = caps?.instance?.name || host;
  const accent = safeAccent(caps?.instance?.accentColor);
  const title = {
    'sign-in': invite ? `Sign in to join ${invite.communityName}` : `Sign in to ${name}`,
    'two-factor': 'Two-factor code',
    register: invite ? `You're invited to ${invite.communityName}` : registration === 'application' ? `Apply for an account on ${name}` : `Create an account on ${name}`,
    pending: 'Waiting for approval',
  }[step];
  const submitLabel = wait > 0 ? `Wait ${wait}s`
    : busy ? 'Working…'
      : step === 'two-factor' ? 'Verify'
        : step === 'register' ? (registration === 'application' && !form.invite.trim() ? 'Submit application' : 'Create account')
          : 'Sign in';

  return (
    <form style={{ display: 'grid', gap: 10 }} onSubmit={(e) => { e.preventDefault(); void submit(); }} noValidate>
      <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
        {accent && <span aria-hidden style={{ width: 10, height: 10, borderRadius: 3, background: accent, flex: 'none' }} />}
        <Dialog.Title style={{ margin: 0, fontSize: 15 }}>{title}</Dialog.Title>
      </div>
      {/* Name and description come from the server: plain text only. */}
      <p style={{ margin: 0, fontSize: 12, color: 'var(--mu-text-3)' }}>
        <span className="mu-mono">{host}</span>{caps?.instance?.description ? ` · ${caps.instance.description}` : ''}
      </p>

      {problem && (
        <p ref={errorRef} tabIndex={-1} role="alert" style={{ margin: 0, color: 'var(--mu-err)', display: 'flex', gap: 6 }}>
          <ShieldAlert size={15} aria-hidden style={{ flex: 'none', marginTop: 1 }} />
          <span>{describeProblem(problem, host)}</span>
        </p>
      )}

      {step === 'sign-in' && <>
        <Field label="Username" autoComplete="username" autoCapitalize="none" spellCheck={false} required {...field('username')} />
        <Field label="Password" type="password" autoComplete="current-password" required {...field('password')} />
        <Note>Forgot your password? Ask your server administrator to reset it. There is no email reset.</Note>
        {registration === 'closed' && <Note>Accounts on {host} are created by the administrator.</Note>}
      </>}

      {step === 'two-factor' && <>
        <Note icon={<KeyRound size={14} aria-hidden />}>
          {recovery ? 'Enter one of your recovery codes. Spaces, dashes and case are ignored. Each code works once.'
            : `Enter the 6-digit code from your authenticator app for ${host}.`}
        </Note>
        <Field label={recovery ? 'Recovery code' : 'Code'} className="mu-input mu-mono" ref={codeRef} autoComplete="one-time-code"
          inputMode={recovery ? 'text' : 'numeric'} placeholder={recovery ? 'xxxxx-xxxxx-xxxxx-xxxxx' : '123 456'} error={fieldError('twoFactorCode')} {...field('code')} />
        <label style={{ display: 'flex', gap: 6, alignItems: 'center', fontSize: 12 }}>
          <input type="checkbox" checked={recovery} onChange={(e) => { setRecovery(e.target.checked); setForm({ ...form, code: '' }); }} />
          Use a recovery code
        </label>
      </>}

      {step === 'register' && <>
        <Note>{invite ? `Create an account on ${name} to join. Already have one? Go back and sign in.` : `This account exists only on ${host}. When it is active, Muster signs you in.`}</Note>
        <Field label="Username" autoComplete="username" autoCapitalize="none" spellCheck={false} required
          hint="3–32 characters: lowercase letters, digits and _" error={fieldError('username') ?? (form.username && !usernameOk ? 'Use 3–32 lowercase letters, digits or _' : null)} {...field('username')} />
        <Field label="Display name" required maxLength={DISPLAY_NAME_MAX} hint="1–80 characters" error={fieldError('displayName')} {...field('displayName')} />
        <Field label="Email (optional)" type="email" autoComplete="email" hint="Muster sends no email. Administrators may use it to reach you." error={fieldError('email')} {...field('email')} />
        <Field label="Password" type="password" autoComplete="new-password" required
          hint={`${passwordLength(form.password)} characters · at least ${PASSWORD_MIN}, no other rules`} error={fieldError('password') ?? (form.password && passwordIssue ? passwordIssue : null)} {...field('password')} />
        <meter min={0} max={PASSWORD_MIN} value={Math.min(passwordLength(form.password), PASSWORD_MIN)} aria-label="Password length" style={{ width: '100%' }} />
        {/* An invite link is the approval (design 2026-12-12 invite joins): nothing to tell the administrators. */}
        {registration === 'application' && !invite && <Field label="Message to the administrators (optional)" hint="Who you are, or who invited you" error={fieldError('message')} {...field('message')} />}
        <Field label={needsInvite ? 'Invite code' : 'Invite code (optional)'} className="mu-input mu-mono" autoCapitalize="none" spellCheck={false}
          hint={needsInvite ? 'Required on this server. 32 hex characters.' : registration === 'application' ? 'An invite makes the account active at once, and a community invite joins you to it.' : '32 hex characters'}
          error={fieldError('inviteCode') ?? (inviteOk ? null : 'Must be 32 hex characters')} {...field('invite')} />
      </>}

      {step === 'pending' && (
        <Note tone="warn" icon={<Hourglass size={14} aria-hidden />}>
          Your account on {host} is waiting for administrator approval. Sign in again once it is approved; your other servers work meanwhile.
        </Note>
      )}

      <div style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap' }}>
        {step === 'sign-in' && registration !== 'closed' && (
          <Button variant="ghost" onClick={() => go('register')}>{registration === 'application' ? 'Apply for an account' : 'Create account'}</Button>
        )}
        {(step === 'register' || step === 'two-factor') && <Button variant="ghost" onClick={() => go('sign-in')}>Back</Button>}
        <span style={{ flex: 1 }} />
        {step === 'pending'
          ? <Button variant="primary" onClick={onDone}>Close</Button>
          : <Button variant="primary" type="submit" disabled={!canSubmit}>{submitLabel}</Button>}
      </div>
    </form>
  );
}

/**
 * The web build's own server is its primary connection: when the app opens signed out of it,
 * offer sign-in straight away, once per page load.
 */
export function usePrimarySignInPrompt(enabled: boolean) {
  const primary = useServers().data?.[0]?.id;
  // useServerState falls back to the service, which already knows the state if it changed before the store subscribed.
  const state = useServerState(primary ?? '');
  const prompted = useRef(false);
  useEffect(() => {
    if (!enabled || !primary || prompted.current) return;
    // An invite page already opened sign-in for its community.
    if (useServerConnections.getState().signInFor !== null) { prompted.current = true; return; }
    if (state === 'signed-out') {
      prompted.current = true;
      useServerConnections.getState().openSignIn(primary);
    } else if (state === 'authenticated' || state === 'pending-approval') prompted.current = true;
  }, [enabled, primary, state]);
}
