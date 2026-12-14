import { useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { Pencil, Trash2 } from 'lucide-react';
import type { Emote, Id } from '@/types/models';
import { services } from '@/services/container';
import { useBusy } from '@/hooks/useBusy';
import { emoteKeys, useEmoteImages, useEmotes } from '@/features/messaging/emotes';
import { formatBytes } from '@/features/messaging/Attachments';
import { Button, IconButton, Row, Section } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';

/** The community's custom emotes (API.md "Emotes"): add, rename and delete, with its storage use. */
export function EmotesTab({ communityId }: { communityId: Id }) {
  const qc = useQueryClient();
  const query = useEmotes(communityId);
  const images = useEmoteImages(communityId);
  const storage = useQuery({ queryKey: ['storage', communityId], queryFn: () => services().files.storage(communityId) });
  const [name, setName] = useState('');
  const [image, setImage] = useState<File | null>(null);
  const [renaming, setRenaming] = useState<{ emote: Emote; name: string } | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const { busy, run: once } = useBusy();
  const [picker, setPicker] = useState(0);

  /** Runs a change; a refusal (taken name, too big, storage full, not allowed) shows in the server's words. */
  const run = async (change: () => Promise<unknown>) => (await once(async () => {
    try {
      await change();
      setProblem(null);
      await Promise.all([qc.invalidateQueries({ queryKey: emoteKeys.list(communityId) }), qc.invalidateQueries({ queryKey: ['storage', communityId] })]);
      return true;
    } catch (e) { setProblem((e as Error).message); return false; }
  })) ?? false;
  const add = async () => {
    if (!image) return;
    if (await run(() => services().files.addEmote(communityId, name.trim(), image))) { setName(''); setImage(null); setPicker((n) => n + 1); }
  };

  return (
    <div style={{ padding: 16, display: 'grid', gap: 14, maxWidth: 640 }}>
      <p style={{ margin: 0, color: 'var(--mu-text-2)' }}>Members write emotes as <code>:name:</code> in messages. PNG, JPEG, GIF or WebP, up to 256 KB each (less if the server's upload limit is lower).</p>
      {storage.data && <p style={{ margin: 0, fontSize: 12, color: 'var(--mu-text-3)' }}>{formatBytes(storage.data.usedBytes)} of {formatBytes(storage.data.quotaBytes)} used by files and emotes</p>}
      <form style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }} onSubmit={(e) => { e.preventDefault(); void add(); }}>
        <input className="mu-input" aria-label="Emote name" placeholder="name" required pattern="\w{2,32}" title="2 to 32 letters, digits or underscores" value={name} onChange={(e) => setName(e.target.value)} style={{ width: 160 }} />
        <input key={picker} type="file" aria-label="Emote picture" accept="image/png,image/jpeg,image/gif,image/webp" onChange={(e) => setImage(e.target.files?.[0] ?? null)} />
        <Button variant="primary" type="submit" disabled={busy || !image}>Add emote</Button>
      </form>
      {problem && <p role="alert" className="mu-error-text">{problem}</p>}
      <QueryState query={query} isEmpty={(list) => !list.length} empty={{ title: 'No emotes yet', body: 'Add the first one above.' }}>
        {(list) => (
          <Section label={`Emotes · ${list.length}`}>
            {[...list].sort((a, b) => a.name.localeCompare(b.name)).map((e) => (
              renaming?.emote.id === e.id ? (
                <form key={e.id} style={{ display: 'flex', gap: 6, padding: '4px 12px' }} onSubmit={(ev) => { ev.preventDefault(); void run(() => services().files.renameEmote(e.id, renaming.name.trim())).then((ok) => ok && setRenaming(null)); }}>
                  <input className="mu-input" aria-label={`New name for :${e.name}:`} required pattern="\w{2,32}" value={renaming.name} onChange={(ev) => setRenaming({ emote: e, name: ev.target.value })} />
                  <Button variant="primary" type="submit" disabled={busy}>Save</Button><Button variant="ghost" onClick={() => setRenaming(null)}>Cancel</Button>
                </form>
              ) : (
                <Row key={e.id}
                  leading={images.get(e.name) ? <img src={images.get(e.name)} alt="" style={{ width: 28, height: 28, objectFit: 'contain' }} /> : <span className="mu-placeholder" style={{ width: 28, height: 28 }} />}
                  title={`:${e.name}:`} sub={e.animated ? 'Animated' : undefined}
                  trailing={<>
                    <IconButton icon={Pencil} label={`Rename :${e.name}:`} onClick={() => setRenaming({ emote: e, name: e.name })} />
                    <IconButton icon={Trash2} label={`Delete :${e.name}:`} onClick={() => { if (window.confirm(`Delete :${e.name}:? Messages that use it show the name instead.`)) void run(() => services().files.deleteEmote(e.id)); }} />
                  </>} />
              )
            ))}
          </Section>
        )}
      </QueryState>
    </div>
  );
}
