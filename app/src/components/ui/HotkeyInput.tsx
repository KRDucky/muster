import { useId, useState } from 'react';
import { hotkeyFromEvent } from '@/lib/hotkeys';

/** Click, then press a key combination. Esc cancels, Backspace clears. Conflicts are shown by the caller. */
export function HotkeyInput({ value, onChange, label, conflict }: { value: string; onChange: (v: string) => void; label: string; conflict?: string[] }) {
  const conflictId = useId();
  const [recording, setRecording] = useState(false);
  return (
    <span style={{ display: 'inline-grid', gap: 2 }}>
      <button type="button" className="mu-input mu-mono" aria-label={`${label}: ${value || 'not set'}. Press to change.`} aria-describedby={conflict?.length ? conflictId : undefined}
        style={{ minWidth: 120, textAlign: 'left', borderColor: recording ? 'var(--mu-accent)' : conflict?.length ? 'var(--mu-err)' : undefined }}
        onClick={() => setRecording(true)} onBlur={() => setRecording(false)}
        onKeyDown={(e) => {
          if (!recording) return;
          e.preventDefault();
          if (e.key === 'Escape') { setRecording(false); return; }
          if (e.key === 'Backspace' || e.key === 'Delete') { onChange(''); setRecording(false); return; }
          const combo = hotkeyFromEvent(e);
          if (combo) { onChange(combo); setRecording(false); }
        }}>
        {recording ? 'Press keys…' : value || 'Not set'}
      </button>
      {!!conflict?.length && <span id={conflictId} role="alert" className="mu-error-text" style={{ fontSize: 11 }}>Also used by {conflict.join(', ')}</span>}
    </span>
  );
}
