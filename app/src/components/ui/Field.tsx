import { useId, type InputHTMLAttributes, type Ref } from 'react';

/** A labelled input with an optional hint, replaced by the error when there is one. */
export function Field({ label, hint, error, ...input }: { label: string; hint?: string; error?: string | null; ref?: Ref<HTMLInputElement> } & InputHTMLAttributes<HTMLInputElement>) {
  const id = useId();
  const note = error ?? hint;
  // The label names the field; the hint or error is its description, not part of its name.
  return (
    <div style={{ display: 'grid', gap: 3, fontSize: 12 }}>
      <label htmlFor={id}>{label}</label>
      <input id={id} className="mu-input" aria-invalid={error ? true : undefined} aria-describedby={note ? `${id}-note` : undefined} {...input} />
      {note && <span id={`${id}-note`} style={{ fontSize: 11.5, color: error ? 'var(--mu-err)' : 'var(--mu-text-3)' }}>{note}</span>}
    </div>
  );
}
