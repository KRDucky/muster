import { useMemo, useState } from 'react';
import { useQueries, useQuery } from '@tanstack/react-query';
import * as Popover from '@radix-ui/react-popover';
import { Smile } from 'lucide-react';
import type { Id } from '@/types/models';
import { services } from '@/services/container';
import { IconButton } from '@/components/ui/primitives';

export const emoteKeys = {
  list: (communityId: Id) => ['emotes', communityId] as const,
  image: (emoteId: Id) => ['emote-image', emoteId] as const,
};

/** A community's emotes (none outside a community, e.g. in direct messages). */
export const useEmotes = (communityId: Id | null | undefined) =>
  useQuery({ queryKey: emoteKeys.list(communityId ?? ''), queryFn: () => services().files.listEmotes(communityId ?? ''), enabled: !!communityId, staleTime: 60_000 });

const dataUrl = (blob: Blob) => new Promise<string>((resolve, reject) => {
  const reader = new FileReader();
  reader.onload = () => resolve(String(reader.result));
  reader.onerror = () => reject(reader.error ?? new Error('The picture could not be read.'));
  reader.readAsDataURL(blob);
});

/** Emote name → picture (a data URL: emotes are fetched with the session and rendered inside sanitised messages). */
export function useEmoteImages(communityId: Id | null | undefined): ReadonlyMap<string, string> {
  const emotes = useEmotes(communityId).data ?? [];
  const images = useQueries({
    queries: emotes.map((e) => ({ queryKey: emoteKeys.image(e.id), queryFn: async () => dataUrl(await services().files.emoteImage(e.id)), staleTime: Infinity })),
  });
  const ready = images.map((q) => q.data ?? '').join('\n');
  return useMemo(() => new Map(emotes.flatMap((e, i) => (images[i]?.data ? [[e.name, images[i].data] as [string, string]] : []))),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [emotes, ready]);
}

/** A composer button listing the community's emotes; picking one inserts `:name:`. */
export function EmotePicker({ communityId, onPick }: { communityId: Id | null | undefined; onPick: (text: string) => void }) {
  const [open, setOpen] = useState(false);
  const images = useEmoteImages(communityId);
  const names = [...images.keys()].sort();
  return (
    <Popover.Root open={open} onOpenChange={setOpen}>
      <Popover.Trigger asChild><IconButton icon={Smile} label="Insert emote" /></Popover.Trigger>
      <Popover.Portal>
        <Popover.Content className="mu-popover" sideOffset={6} style={{ padding: 8, maxWidth: 280, background: 'var(--mu-bg-1)', border: '1px solid var(--mu-line-2)', borderRadius: 6, zIndex: 50 }}>
          {names.length === 0 ? <p style={{ margin: 0, fontSize: 12, color: 'var(--mu-text-3)' }}>This community has no emotes yet.</p> : (
            <div style={{ display: 'grid', gridTemplateColumns: 'repeat(6, 1fr)', gap: 4 }}>
              {names.map((name) => (
                <button key={name} type="button" className="mu-icon-btn" aria-label={`:${name}:`} title={`:${name}:`} onClick={() => { onPick(`:${name}:`); setOpen(false); }}>
                  <img src={images.get(name)} alt="" style={{ width: 24, height: 24, objectFit: 'contain' }} />
                </button>
              ))}
            </div>
          )}
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
