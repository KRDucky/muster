import type { ReactNode } from 'react';

/** One row of the Preferences dialog: a label (and help) with its control on the right. */
export function Setting({ label, help, children }: { label: string; help?: ReactNode; children: ReactNode }) {
  return <div style={{ display: 'flex', alignItems: 'center', gap: 12, padding: '9px 0', borderBottom: '1px solid var(--mu-line)' }}><div style={{ flex: 1 }}><div>{label}</div>{help && <div style={{ fontSize: 11.5, color: 'var(--mu-text-3)' }}>{help}</div>}</div>{children}</div>;
}
