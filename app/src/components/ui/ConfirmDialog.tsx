import { useRef, useState, type ReactNode } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import { AlertTriangle } from 'lucide-react';
import { Button } from './primitives';

/** Explicit confirmation for destructive operations. `requireText` forces typing a name. */
export function ConfirmDialog({ trigger, title, body, confirmLabel, requireText, onConfirm, destructive = true, open: shown, onOpenChange }: {
  /** Opens the dialog; leave it out and pass `open` to open it from elsewhere (a menu item). */
  trigger?: ReactNode; title: string; body: string; confirmLabel: string; requireText?: string; onConfirm: () => void | Promise<void>; destructive?: boolean;
  open?: boolean; onOpenChange?: (open: boolean) => void;
}) {
  const [own, setOwn] = useState(false);
  const open = shown ?? own;
  const setOpen = (o: boolean) => { setOwn(o); onOpenChange?.(o); };
  const [typed, setTyped] = useState('');
  // The action runs once at a time: a ref, since a second click can land before the busy render.
  const running = useRef(false);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const confirm = async () => {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setFailed(null);
    try {
      await onConfirm();
      setOpen(false);
    } catch (error) {
      // Said here, and the dialog stays open to try again.
      setFailed(error instanceof Error ? error.message : 'That did not work. Try again.');
    } finally {
      running.current = false;
      setBusy(false);
    }
  };
  return (
    <Dialog.Root open={open} onOpenChange={(o) => { setOpen(o); setTyped(''); setFailed(null); }}>
      {trigger && <Dialog.Trigger asChild>{trigger}</Dialog.Trigger>}
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" role="alertdialog" style={{ width: 'min(460px, 94vw)', padding: 16, gap: 12 }}>
          <Dialog.Title style={{ margin: 0, fontSize: 15, display: 'flex', gap: 8, alignItems: 'center' }}>{destructive && <AlertTriangle size={18} color="var(--mu-err)" aria-hidden />}{title}</Dialog.Title>
          <Dialog.Description style={{ margin: 0, color: 'var(--mu-text-2)' }}>{body}</Dialog.Description>
          {requireText && <label style={{ display: 'grid', gap: 4, fontSize: 12 }}>Type <b className="mu-mono">{requireText}</b> to confirm<input className="mu-input" value={typed} onChange={(e) => setTyped(e.target.value)} /></label>}
          {failed && <p role="alert" className="mu-error-text" style={{ margin: 0, fontSize: 12 }}>{failed}</p>}
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
            <Dialog.Close asChild><Button>Cancel</Button></Dialog.Close>
            <Button variant={destructive ? 'danger' : 'primary'} disabled={busy || (!!requireText && typed !== requireText)} aria-busy={busy || undefined} onClick={() => void confirm()}>{confirmLabel}</Button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
