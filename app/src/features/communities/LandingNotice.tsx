import * as Dialog from '@radix-ui/react-dialog';
import { Button } from '@/components/ui/primitives';

/** Why a link opened in the browser (an invite, a channel) did nothing. */
export function LandingNotice({ title, message, onClose }: { title: string; message: string | null; onClose: () => void }) {
  return (
    <Dialog.Root open={message !== null} onOpenChange={(o) => { if (!o) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" style={{ width: 'min(420px, 94vw)', padding: 16, gap: 12 }} aria-describedby={undefined}>
          <Dialog.Title style={{ margin: 0, fontSize: 15 }}>{title}</Dialog.Title>
          <p style={{ margin: 0 }}>{message}</p>
          <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
            <Button variant="primary" onClick={onClose}>Close</Button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
