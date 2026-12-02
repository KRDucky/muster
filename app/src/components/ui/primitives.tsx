import type { ButtonHTMLAttributes, ReactNode, Ref } from 'react';
import * as Tooltip from '@radix-ui/react-tooltip';
import type { LucideIcon } from 'lucide-react';
import type { Presence } from '@/types/models';

/** Small shared primitives. Styling lives in styles/global.css (mu-* classes) on top of tokens. */

type BtnProps = ButtonHTMLAttributes<HTMLButtonElement> & { variant?: 'primary' | 'danger' | 'ghost'; icon?: LucideIcon; ref?: Ref<HTMLButtonElement> };
/** React 19: `ref` is a regular prop, so no forwardRef. Radix `asChild` still receives the ref. */
export function Button({ variant, icon: Icon, children, className = '', ref, ...rest }: BtnProps) {
  return (
    <button ref={ref} type="button" className={`mu-btn ${className}`} data-variant={variant} {...rest}>
      {Icon && <Icon size={15} aria-hidden />}{children}
    </button>
  );
}

type IconBtnProps = ButtonHTMLAttributes<HTMLButtonElement> & { icon: LucideIcon; label: string; pressed?: boolean; tone?: 'danger'; shortcut?: string };
/** Icon-only button. `label` is mandatory: it is the accessible name and the tooltip. */
export function IconButton({ icon: Icon, label, pressed, tone, shortcut, ...rest }: IconBtnProps) {
  return (
    <Tooltip.Root delayDuration={400}>
      <Tooltip.Trigger asChild>
        <button type="button" className="mu-icon-btn" aria-label={label} aria-pressed={pressed} data-tone={tone} {...rest}><Icon size={18} aria-hidden /></button>
      </Tooltip.Trigger>
      <Tooltip.Portal>
        <Tooltip.Content className="mu-toast" sideOffset={6}>{label}{shortcut && <span className="mu-mono" style={{ marginLeft: 8, color: 'var(--mu-text-3)' }}>{shortcut}</span>}</Tooltip.Content>
      </Tooltip.Portal>
    </Tooltip.Root>
  );
}

const PRESENCE_COLOR: Record<Presence, string> = { online: 'var(--mu-ok)', idle: 'var(--mu-warn)', dnd: 'var(--mu-err)', offline: 'var(--mu-text-3)', invisible: 'var(--mu-text-3)' };
const hue = (s: string) => [...s].reduce((h, c) => (h * 37 + c.charCodeAt(0)) % 360, 11);
export const avatarColor = (seed: string) => `oklch(0.76 0.09 ${hue(seed)})`;

export function Avatar({ name, size = 24, presence, speaking }: { name: string; size?: number; presence?: Presence; speaking?: boolean }) {
  return (
    <span className="mu-avatar" aria-hidden style={{ width: size, height: size, fontSize: size * 0.42, background: avatarColor(name), boxShadow: speaking ? '0 0 0 2px var(--mu-ok)' : undefined }}>
      {name.slice(0, 2).toUpperCase()}
      {presence && <span className="mu-presence" style={{ background: PRESENCE_COLOR[presence] }} />}
    </span>
  );
}

export function Section({ label, note, children }: { label: string; note?: string; children: ReactNode }) {
  return (
    <section aria-label={label}>
      <div className="mu-section-label"><span style={{ flex: 1 }}>{label}</span>{note && <span className="mu-mono" style={{ textTransform: 'none', letterSpacing: 0, fontWeight: 400 }}>{note}</span>}</div>
      {children}
    </section>
  );
}

interface RowProps { title: ReactNode; sub?: ReactNode; meta?: ReactNode; leading?: ReactNode; trailing?: ReactNode; selected?: boolean; onClick?: () => void; indent?: number }
/** The list row used by every list-style panel. Actions in `trailing` must stop propagation. */
export function Row({ title, sub, meta, leading, trailing, selected, onClick, indent = 0 }: RowProps) {
  const body = (
    <>
      {leading}
      <span style={{ flex: 1, minWidth: 0 }}><span className="mu-row-title">{title}</span>{sub && <span className="mu-row-sub">{sub}</span>}</span>
      {meta && <span className="mu-row-meta">{meta}</span>}
    </>
  );
  return (
    <div className="mu-row" aria-current={selected} style={{ paddingLeft: 10 + indent }}>
      {onClick ? <button type="button" onClick={onClick} style={{ all: 'unset', display: 'flex', alignItems: 'center', gap: 9, flex: 1, minWidth: 0, cursor: 'pointer' }}>{body}</button> : body}
      {trailing}
    </div>
  );
}

export function Segmented<T extends string>({ value, options, onChange, label }: { value: T; options: { value: T; label: string }[]; onChange: (v: T) => void; label: string }) {
  return (
    <div className="mu-segmented" role="group" aria-label={label}>
      {options.map((o) => <button key={o.value} type="button" aria-pressed={o.value === value} onClick={() => onChange(o.value)}>{o.label}</button>)}
    </div>
  );
}

export function Chip({ pressed, onClick, children }: { pressed?: boolean; onClick: () => void; children: ReactNode }) {
  return <button type="button" className="mu-chip" aria-pressed={pressed} onClick={onClick}>{children}</button>;
}
