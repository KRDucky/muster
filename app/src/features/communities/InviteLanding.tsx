import { useEffect, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import * as Dialog from '@radix-ui/react-dialog';
import { services } from '@/services/container';
import { qk, useServers } from '@/hooks/queries';
import { inviteFromLocation } from '@/lib/inviteLink';
import { useServerConnections } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';
import { Button } from '@/components/ui/primitives';

/**
 * `<server>/invite/<code>` opened in the browser: the web build's own server serves the app at that
 * path. Says what the invite is for, then joins at once (signed in) or opens sign-up with the code
 * filled in (signed out). A code that can't be used is only explained, never offered a sign-up.
 */
export function InviteLanding() {
  const primary = useServers().data?.[0]?.id;
  const qc = useQueryClient();
  const handled = useRef(false);
  const [message, setMessage] = useState<string | null>(null);

  useEffect(() => {
    if (!primary || handled.current) return;
    const invite = inviteFromLocation(window.location.pathname, primary);
    if (!invite) return;
    handled.current = true;
    // The address goes back to the app's root, so a reload doesn't use the invite again.
    window.history.replaceState(null, '', '/');
    void (async () => {
      try {
        const preview = await services().communities.previewInvite(invite.origin, invite.code);
        if (!preview.usable) {
          setMessage(`This invite to ${preview.communityName} can't be used any more.`);
          return;
        }
        if (services().servers.state(invite.origin) === 'authenticated') {
          const community = await services().communities.joinByInvite(invite.code, invite.origin);
          await qc.invalidateQueries({ queryKey: qk.communities });
          useUi.getState().set({ activeCommunityId: community.id });
          return;
        }
        useServerConnections.getState().openInvite(invite.origin, { code: invite.code, communityName: preview.communityName });
      } catch (error) {
        setMessage(error instanceof Error ? error.message : "This invite can't be used.");
      }
    })();
  }, [primary, qc]);

  return (
    <Dialog.Root open={message !== null} onOpenChange={(o) => { if (!o) setMessage(null); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" style={{ width: 'min(420px, 94vw)', padding: 16, gap: 12 }} aria-describedby={undefined}>
          <Dialog.Title style={{ margin: 0, fontSize: 15 }}>Invite</Dialog.Title>
          <p style={{ margin: 0 }}>{message}</p>
          <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
            <Button variant="primary" onClick={() => setMessage(null)}>Close</Button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
