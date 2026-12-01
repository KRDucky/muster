import { useState, type ReactNode } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import { AlertTriangle } from 'lucide-react';
import { Button } from './primitives';

/** Explicit confirmation for destructive operations. `requireText` forces typing a name. */
export function ConfirmDialog({ trigger, title, body, confirmLabel, requireText, onConfirm, destructive = true }: {
  trigger: ReactNode; title: string; body: string; confirmLabel: string; requireText?: string; onConfirm: () => void | Promise<void>; destructive?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [typed, setTyped] = useState('');
  return (
    <Dialog.Root open={open} onOpenChange={(o) => { setOpen(o); setTyped(''); }}>
      <Dialog.Trigger asChild>{trigger}</Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" style={{ width: 'min(460px, 94vw)', padding: 16, gap: 12 }}>
          <Dialog.Title style={{ margin: 0, fontSize: 15, display: 'flex', gap: 8, alignItems: 'center' }}>{destructive && <AlertTriangle size={18} color="var(--mu-err)" aria-hidden />}{title}</Dialog.Title>
          <Dialog.Description style={{ margin: 0, color: 'var(--mu-text-2)' }}>{body}</Dialog.Description>
          {requireText && <label style={{ display: 'grid', gap: 4, fontSize: 12 }}>Type <b className="mu-mono">{requireText}</b> to confirm<input className="mu-input" autoFocus value={typed} onChange={(e) => setTyped(e.target.value)} /></label>}
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
            <Dialog.Close asChild><Button>Cancel</Button></Dialog.Close>
            <Button variant={destructive ? 'danger' : 'primary'} disabled={!!requireText && typed !== requireText} onClick={async () => { await onConfirm(); setOpen(false); }}>{confirmLabel}</Button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
