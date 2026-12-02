import type { ReactNode } from 'react';
import { CONNECTION_STATE_META, MODULE_LABEL, isModuleEnabled, type ConnectionState, type ModuleKey, type ServerCapabilities } from './capabilities';

/**
 * Reusable v2 primitives. Styling uses the existing tokens in src/styles/tokens.css
 * (--ok, --warn, --err, --tx3, --line2, --ac). Every status pairs an icon and a label with color.
 */

const TONE: Record<string, string> = { ok: 'var(--ok)', warn: 'var(--warn)', err: 'var(--err)', muted: 'var(--tx3)' };
const Icon = ({ name, size = 13 }: { name: string; size?: number }) => (
  <i aria-hidden="true" style={{ font: `${size}px/1 'Material Symbols Outlined'` }}>{name}</i>
);

export function ConnectionStateBadge({ state }: { state: ConnectionState }) {
  const m = CONNECTION_STATE_META[state];
  const c = TONE[m.tone];
  return (
    <span role="status" style={{ display: 'inline-flex', alignItems: 'center', gap: 3, fontSize: 11, color: c, border: `1px solid ${c}`, borderRadius: 3, padding: '0 5px', whiteSpace: 'nowrap' }}>
      <Icon name={m.icon} />{m.label}
    </span>
  );
}

/** Marks where a conversation or item comes from. Steam is never presented as Muster. */
export function ProviderBadge({ provider, host }: { provider: 'muster' | 'steam'; host?: string }) {
  const steam = provider === 'steam';
  const c = steam ? 'oklch(0.74 0.09 250)' : 'var(--tx3)';
  return (
    <span title={steam ? 'Steam conversation. Not stored on a Muster server.' : `Muster conversation on ${host}`} style={{ fontSize: 10, color: c, border: `1px solid ${c}`, borderRadius: 3, padding: '0 4px', fontFamily: steam ? 'inherit' : "'Geist Mono', monospace" }}>
      {steam ? 'Steam' : host}
    </span>
  );
}

export function ListingBadges({ verified, indexer, trustedByUser }: { verified: boolean; indexer: string; trustedByUser: boolean }) {
  return (
    <span style={{ display: 'inline-flex', gap: 4 }}>
      <span title={verified ? `${indexer} confirmed domain control. This is not a security review.` : 'The indexer has not verified this listing.'} style={{ fontSize: 10, color: verified ? 'var(--ac)' : 'var(--tx3)', border: '1px solid currentColor', borderRadius: 3, padding: '0 4px' }}>
        <Icon name={verified ? 'verified' : 'help'} size={11} /> {verified ? 'Verified listing' : 'Unverified listing'}
      </span>
      {trustedByUser && (
        <span title="You marked this server as trusted on this device." style={{ fontSize: 10, color: 'var(--ok)', border: '1px solid currentColor', borderRadius: 3, padding: '0 4px' }}>
          <Icon name="shield" size={11} /> Trusted by you
        </span>
      )}
    </span>
  );
}

/**
 * Renders children only when the server module is enabled. Otherwise shows an
 * explanation in place, keeping the panel (and layout) intact.
 */
export function CapabilityGate({ caps, module, host, onDetails, children }: { caps?: ServerCapabilities; module?: ModuleKey; host: string; onDetails?: () => void; children: ReactNode }) {
  if (isModuleEnabled(caps, module)) return <>{children}</>;
  return (
    <div role="status" style={{ height: '100%', display: 'grid', placeItems: 'center', padding: 20, textAlign: 'center' }}>
      <div style={{ maxWidth: 320, display: 'flex', flexDirection: 'column', alignItems: 'center', gap: 8 }}>
        <Icon name="extension_off" size={30} />
        <div style={{ fontWeight: 600 }}>{MODULE_LABEL[module!]} is turned off on {host}</div>
        <div style={{ fontSize: 12, color: 'var(--tx2)' }}>The server administrator disabled this module. The panel stays in your layout and works again if it is re-enabled.</div>
        {onDetails && <button onClick={onDetails}>Server capabilities</button>}
      </div>
    </div>
  );
}

/** Write-only secret display: masked value, replace and rotate. Never reveals. */
export function SecretField({ label, masked, onReplace, onRotate }: { label: string; masked: string; onReplace: () => void; onRotate?: () => void }) {
  return (
    <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
      <span style={{ flex: 1 }}>{label}</span>
      <input aria-label={label} readOnly value={masked} style={{ fontFamily: "'Geist Mono', monospace", width: 220 }} />
      <button onClick={onReplace}>Replace…</button>
      {onRotate && <button onClick={onRotate}>Rotate</button>}
    </div>
  );
}

/** Voice-bar indicator for the current transmission target and incoming whisper/broadcast. */
export function TransmitIndicator({ target, receiving }: { target?: { label: string; kind: string } | null; receiving?: { kind: 'whisper' | 'broadcast'; from: string } | null }) {
  return (
    <span style={{ display: 'inline-flex', gap: 6 }}>
      {target && (
        <span title="Current transmission target" style={{ fontSize: 11, color: 'var(--ac)', border: '1px solid var(--ac)', borderRadius: 3, padding: '0 6px' }}>
          <Icon name={target.kind === 'role' ? 'shield_person' : target.kind === 'group' ? 'groups' : 'record_voice_over'} /> TX → {target.label}
        </span>
      )}
      {receiving && (
        <span role="status" style={{ fontSize: 11, fontWeight: 600, borderRadius: 3, padding: '0 6px', background: receiving.kind === 'broadcast' ? 'var(--warn)' : 'var(--acSoft)', color: receiving.kind === 'broadcast' ? '#1a1300' : 'var(--ac)' }}>
          <Icon name={receiving.kind === 'broadcast' ? 'campaign' : 'hearing'} /> {receiving.kind === 'broadcast' ? 'Broadcast' : 'Whisper'} from {receiving.from}
        </span>
      )}
    </span>
  );
}

/** Label for media path. Never includes addresses. */
export const CALL_MODE_LABEL = { p2p: 'Direct P2P', turn: 'TURN relayed', sfu: 'Server-forwarded', external: 'External stream' } as const;
