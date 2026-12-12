import { useEffect, useRef, useState } from 'react';
import { services } from '@/services/container';
import { useServers } from '@/hooks/queries';
import { channelFromLocation } from '@/lib/channelLink';
import { useServerConnections, useServerState } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';
import { openChannel } from '@/features/workspaces/actions';
import { LandingNotice } from './LandingNotice';

/**
 * `<server>/channel/<id>` opened in the browser (a copied channel link): opens that channel in its
 * community once the server is signed in, asking a signed-out visitor to sign in first.
 */
export function ChannelLanding() {
  const primary = useServers().data?.[0]?.id;
  const [pending, setPending] = useState<{ origin: string; channelId: string } | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const asked = useRef(false);
  const state = useServerState(pending?.origin ?? primary ?? '');

  useEffect(() => {
    if (!primary) return;
    const channelId = channelFromLocation(window.location.pathname, primary);
    if (!channelId) return;
    // Back to the app's root, so a reload doesn't open it again.
    window.history.replaceState(null, '', '/');
    setPending({ origin: primary, channelId });
  }, [primary]);

  useEffect(() => {
    if (!pending) return;
    if (state === 'signed-out' && !asked.current) {
      asked.current = true;
      useServerConnections.getState().openSignIn(pending.origin);
      return;
    }
    if (state !== 'authenticated') return;
    const { channelId } = pending;
    setPending(null);
    services().communities.getChannel(channelId).then((channel) => {
      if (channel.communityId) useUi.getState().set({ activeCommunityId: channel.communityId });
      openChannel(channel.id);
    }, (error: unknown) => setMessage(`This channel link can't be opened: ${error instanceof Error ? error.message : 'try again later'}`));
  }, [pending, state]);

  return <LandingNotice title="Channel link" message={message} onClose={() => setMessage(null)} />;
}
