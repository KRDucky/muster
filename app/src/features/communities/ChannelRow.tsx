import { useState } from 'react';
import * as ContextMenu from '@radix-ui/react-context-menu';
import { useQueryClient } from '@tanstack/react-query';
import { Bell, BellOff, CheckCheck, Link, Settings, Trash2 } from 'lucide-react';
import type { Channel, Id } from '@/types/models';
import { qk } from '@/hooks/queries';
import { services } from '@/services/container';
import { useSettings } from '@/stores/settingsStore';
import { useUi } from '@/stores/uiStore';
import { channelLink } from '@/lib/channelLink';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { IconButton, Row } from '@/components/ui/primitives';
import { CHANNEL_TYPE_META } from '@/features/channels/channelTypes';
import { openChannel } from '@/features/workspaces/actions';

const failed = (what: string) => (error: unknown) => useUi.getState().toast(`${what} failed: ${error instanceof Error ? error.message : 'try again'}`);

/**
 * One channel in the channel list (Guilded's rows): click opens it; mute and settings appear on
 * hover; right-click has the full set. Muting is kept on this device.
 */
export function ChannelRow({ communityId, channel: c, manage, onSettings }: { communityId: Id; channel: Channel; manage: boolean; onSettings: () => void }) {
  const qc = useQueryClient();
  const muted = useSettings((s) => !!s.mutedChannels[c.id]);
  const [deleting, setDeleting] = useState(false);
  const M = CHANNEL_TYPE_META[c.type];
  const toggleMute = () => {
    const { [c.id]: _was, ...rest } = useSettings.getState().mutedChannels;
    useSettings.getState().set({ mutedChannels: muted ? rest : { ...rest, [c.id]: true } });
  };
  const markRead = () => services().communities.markRead(c.id)
    .then(() => qc.invalidateQueries({ queryKey: qk.channels(communityId) }))
    .catch(failed('Mark as read'));
  const copyLink = () => void navigator.clipboard?.writeText(channelLink(c.id, window.location.origin))
    .then(() => useUi.getState().toast('Link copied'), failed('Copy link'));
  const remove = () => services().communities.deleteChannel(communityId, c.id)
    .then(() => qc.invalidateQueries({ queryKey: qk.channels(communityId) }))
    .then(() => qc.invalidateQueries({ queryKey: qk.groups(communityId) }))
    .catch(failed('Delete'));
  const badge = c.mentionCount ? <span className="mu-badge" data-tone="accent">@</span>
    : c.unreadCount && !muted ? <span className="mu-badge">{c.unreadCount}</span> : null;
  return (
    <>
      <ContextMenu.Root>
        <ContextMenu.Trigger asChild>
          <div data-muted={muted || undefined} className="mu-channel-row">
            <Row indent={20} onClick={() => openChannel(c.id)} leading={<M.icon size={16} aria-label={M.label} />}
              title={c.archived ? <span style={{ color: 'var(--mu-text-3)' }}>{c.name} (archived)</span> : c.name}
              trailing={<>
                <span className="mu-row-actions">
                  <IconButton icon={muted ? BellOff : Bell} label={muted ? `Unmute ${c.name}` : `Mute ${c.name}`} pressed={muted} onClick={toggleMute} />
                  {manage && <IconButton icon={Settings} label={`Channel settings for ${c.name}`} onClick={onSettings} />}
                </span>
                {badge}
              </>} />
          </div>
        </ContextMenu.Trigger>
        <ContextMenu.Portal>
          <ContextMenu.Content className="mu-menu" style={{ minWidth: 200, padding: 4 }}>
            <ContextMenu.Item className="mu-row" onSelect={() => void markRead()}><CheckCheck size={15} aria-hidden />Mark as read</ContextMenu.Item>
            <ContextMenu.Item className="mu-row" onSelect={toggleMute}>{muted ? <Bell size={15} aria-hidden /> : <BellOff size={15} aria-hidden />}{muted ? 'Unmute channel' : 'Mute channel'}</ContextMenu.Item>
            <ContextMenu.Item className="mu-row" onSelect={copyLink}><Link size={15} aria-hidden />Copy link</ContextMenu.Item>
            {manage && <>
              <ContextMenu.Separator className="mu-menu-sep" />
              <ContextMenu.Item className="mu-row" onSelect={onSettings}><Settings size={15} aria-hidden />Channel settings</ContextMenu.Item>
              <ContextMenu.Item className="mu-row" data-tone="danger" onSelect={() => setDeleting(true)}><Trash2 size={15} aria-hidden />Delete channel</ContextMenu.Item>
            </>}
          </ContextMenu.Content>
        </ContextMenu.Portal>
      </ContextMenu.Root>
      {manage && <ConfirmDialog open={deleting} onOpenChange={setDeleting} title={`Delete #${c.name}?`} body="Its messages are deleted with it. This can't be undone." confirmLabel="Delete channel" onConfirm={remove} />}
    </>
  );
}
