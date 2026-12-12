import { useEffect, useState, type KeyboardEvent } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import { useQuery } from '@tanstack/react-query';
import { ChevronLeft, ChevronRight, Download, FileText, Maximize2, Minimize2, X } from 'lucide-react';
import type { Attachment, Id } from '@/types/models';

/** What the viewer shows: a file, and who posted it when, where known. */
export type ViewerItem = Attachment & { authorId?: Id | null; createdAt?: string };
import { services } from '@/services/container';
import { qk, useUsers } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { IconButton } from '@/components/ui/primitives';

/** "2.1 MB", "340 KB", "12 B". */
export const formatBytes = (n: number) => (n >= 1024 ** 3 ? `${(n / 1024 ** 3).toFixed(1)} GB` : n >= 1024 ** 2 ? `${(n / 1024 ** 2).toFixed(1)} MB` : n >= 1024 ? `${Math.round(n / 1024)} KB` : `${n} B`);

/** A local URL for a Blob, freed when the component unmounts or the Blob changes. */
export function useObjectUrl(blob: Blob | undefined): string | undefined {
  const [url, setUrl] = useState<string>();
  useEffect(() => {
    if (!blob) return undefined;
    const made = URL.createObjectURL(blob);
    setUrl(made);
    return () => { URL.revokeObjectURL(made); setUrl(undefined); };
  }, [blob]);
  return url;
}

/** A file's bytes, fetched with the session (files are never plain links: API.md "Downloading"). */
export const useFile = (fileId: Id, enabled = true) =>
  useQuery({ queryKey: qk.file(fileId), queryFn: () => services().files.download(fileId), enabled, staleTime: Infinity, gcTime: 5 * 60_000 });

/** What may be shown inline: the types the server serves inline (API.md "Downloading"); anything else is only offered as a download. */
const INLINE: Record<'image' | 'video', ReadonlySet<string>> = {
  image: new Set(['image/png', 'image/jpeg', 'image/gif', 'image/webp']),
  video: new Set(['video/mp4', 'video/webm']),
};

/** True once the element has come into view (always, where the browser cannot tell). */
function useInView<T extends Element>(): [(el: T | null) => void, boolean] {
  const [el, setEl] = useState<T | null>(null);
  const [seen, setSeen] = useState(typeof IntersectionObserver === 'undefined');
  useEffect(() => {
    if (seen || !el) return undefined;
    const watcher = new IntersectionObserver((entries) => { if (entries.some((e) => e.isIntersecting)) setSeen(true); }, { rootMargin: '200px' });
    watcher.observe(el);
    return () => watcher.disconnect();
  }, [el, seen]);
  return [setEl, seen];
}

/**
 * An image or video, shown from its downloaded bytes. Images load when they scroll into view;
 * videos (up to the upload limit each) only when asked to play. Bytes that are not a picture or
 * video of an inline type are never shown or opened in the app: they are offered as a download.
 */
export function MediaPreview({ attachment, height = 220, onOpen }: { attachment: Attachment; height?: number; onOpen?: () => void }) {
  const kind = attachment.kind === 'video' ? 'video' : 'image';
  const [play, setPlay] = useState(false);
  const [spot, inView] = useInView<HTMLDivElement>();
  const file = useFile(attachment.id, kind === 'video' ? play : inView);
  const safe = file.data && INLINE[kind].has(file.data.type) ? file.data : undefined;
  const url = useObjectUrl(safe);
  const box = { maxWidth: '100%', maxHeight: height, borderRadius: 4, display: 'block' } as const;
  if (file.isError) return <span className="mu-tag" role="note">{attachment.name} could not be loaded</span>;
  if (file.data && !safe) return <FileDownload attachment={attachment} />;
  if (kind === 'video' && !play) {
    return <button type="button" className="mu-placeholder" style={{ width: 200, height: Math.min(height, 120), cursor: 'pointer' }} onClick={() => (onOpen ? onOpen() : setPlay(true))} aria-label={`Play ${attachment.name} (${formatBytes(attachment.sizeBytes)})`}>▶ {attachment.name}</button>;
  }
  if (!url) return <div ref={spot} className="mu-placeholder" style={{ width: 200, height: Math.min(height, 120) }} aria-busy="true">{attachment.name}</div>;
  return kind === 'video'
    ? <video controls autoPlay src={url} aria-label={attachment.name} style={box} />
    : onOpen
      ? <button type="button" aria-label={`View ${attachment.name}`} onClick={onOpen} style={{ all: 'unset', cursor: 'zoom-in', display: 'block' }}><img src={url} alt={attachment.name} style={box} /></button>
      : <img src={url} alt={attachment.name} style={box} />;
}

/** One gallery item at full size: images fit the view (click to see actual size), videos play. */
function ViewerMedia({ item, zoomed, onZoom }: { item: ViewerItem; zoomed: boolean; onZoom: () => void }) {
  const kind = item.kind === 'video' ? 'video' : 'image';
  const file = useFile(item.id);
  const safe = file.data && INLINE[kind].has(file.data.type) ? file.data : undefined;
  const url = useObjectUrl(safe);
  if (file.isError) return <span className="mu-tag" role="note">{item.name} could not be loaded</span>;
  if (file.data && !safe) return <FileDownload attachment={item} />;
  if (!url) return <div className="mu-placeholder" style={{ width: 240, height: 160 }} aria-busy="true">{item.name}</div>;
  if (kind === 'video') return <video key={url} controls autoPlay src={url} aria-label={item.name} style={{ maxWidth: '100%', maxHeight: '100%' }} />;
  return <img src={url} alt={item.name} onClick={onZoom} style={zoomed ? { cursor: 'zoom-out' } : { width: '100%', height: '100%', objectFit: 'contain', cursor: 'zoom-in' }} />;
}

/**
 * A media channel's expanded view, in the app (as Guilded's media viewer): the item large, previous and next
 * with the arrows or the ← → keys, Escape to close, who posted it and when, and a download.
 */
export function MediaViewer({ items, index, onIndex, onClose }: { items: ViewerItem[]; index: number; onIndex: (i: number) => void; onClose: () => void }) {
  const item = items[index];
  const [zoomed, setZoomed] = useState(false);
  const author = useUsers(item?.authorId ? [item.authorId] : []).data?.[0];
  if (!item) return null;
  const go = (i: number) => { if (i >= 0 && i < items.length) { setZoomed(false); onIndex(i); } };
  const keys = (e: KeyboardEvent) => {
    if (e.key === 'ArrowLeft') { e.preventDefault(); go(index - 1); }
    if (e.key === 'ArrowRight') { e.preventDefault(); go(index + 1); }
  };
  const nav = { position: 'absolute', top: '50%', transform: 'translateY(-50%)', zIndex: 1 } as const;
  return (
    <Dialog.Root open onOpenChange={(o) => { if (!o) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" style={{ background: 'rgb(0 0 0 / 0.9)' }} />
        <Dialog.Content aria-describedby={undefined} onKeyDown={keys}
          style={{ position: 'fixed', inset: 'min(3vh, 24px) min(3vw, 32px)', display: 'grid', gridTemplateRows: 'auto minmax(0, 1fr) auto', gap: 8, color: '#f2f2f2', zIndex: 101, outline: 'none' }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <Dialog.Title style={{ margin: 0, fontSize: 14, flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{item.name}</Dialog.Title>
            <span className="mu-mono" style={{ fontSize: 12 }}>{index + 1} of {items.length}</span>
            {item.kind === 'image' && <IconButton icon={zoomed ? Minimize2 : Maximize2} label={zoomed ? 'Fit to view' : 'Actual size'} onClick={() => setZoomed(!zoomed)} />}
            <SaveFile attachment={item} />
            <Dialog.Close asChild><IconButton icon={X} label="Close" /></Dialog.Close>
          </div>
          <div style={{ position: 'relative', minHeight: 0, display: 'grid', placeItems: zoomed ? 'start' : 'center', overflow: zoomed ? 'auto' : 'hidden' }}>
            {index > 0 && <span style={{ ...nav, left: 4 }}><IconButton icon={ChevronLeft} label="Previous" onClick={() => go(index - 1)} /></span>}
            <ViewerMedia key={item.id} item={item} zoomed={zoomed} onZoom={() => setZoomed(!zoomed)} />
            {index < items.length - 1 && <span style={{ ...nav, right: 4 }}><IconButton icon={ChevronRight} label="Next" onClick={() => go(index + 1)} /></span>}
          </div>
          <div style={{ fontSize: 12, color: '#c8c8c8' }}>
            {item.createdAt && <>Posted by {item.authorId ? author?.displayName ?? 'someone' : 'a deleted account'} · {new Date(item.createdAt).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })} · </>}
            {formatBytes(item.sizeBytes)}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/** Saves a file to disk: fetched when asked, never before. */
function useSaveFile(attachment: Attachment) {
  const toast = useUi((s) => s.toast);
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setBusy(true);
    try {
      const blob = await services().files.download(attachment.id);
      const url = URL.createObjectURL(blob);
      const a = Object.assign(document.createElement('a'), { href: url, download: attachment.name });
      a.click();
      setTimeout(() => URL.revokeObjectURL(url), 60_000);
    } catch (e) { toast((e as Error).message); } finally { setBusy(false); }
  };
  return { busy, save };
}

/** The viewer's download button. */
function SaveFile({ attachment }: { attachment: Attachment }) {
  const { busy, save } = useSaveFile(attachment);
  return <IconButton icon={Download} label={`Download ${attachment.name}`} disabled={busy} onClick={() => void save()} />;
}

function FileDownload({ attachment }: { attachment: Attachment }) {
  const { busy, save } = useSaveFile(attachment);
  return (
    <button type="button" className="mu-btn" disabled={busy} onClick={() => void save()} aria-label={`Download ${attachment.name}`} style={{ display: 'inline-flex', gap: 6, alignItems: 'center' }}>
      <FileText size={15} aria-hidden /><span>{attachment.name}</span><span style={{ color: 'var(--mu-text-3)', fontSize: 11 }}>{formatBytes(attachment.sizeBytes)}</span><Download size={14} aria-hidden />
    </button>
  );
}

/** A message's files: images and videos inline, anything else as a download. */
export function AttachmentList({ attachments, from }: { attachments: Attachment[]; from?: { authorId: Id | null; createdAt: string } }) {
  const [viewing, setViewing] = useState<number | null>(null);
  if (!attachments.length) return null;
  // Images open in the in-app viewer, stepping through this message's images; videos play in place.
  const images: ViewerItem[] = attachments.filter((a) => a.kind === 'image').map((a) => ({ ...a, ...from }));
  return (
    <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6, marginTop: 4 }}>
      {attachments.map((a) => (a.kind === 'file' ? <FileDownload key={a.id} attachment={a} />
        : <MediaPreview key={a.id} attachment={a} onOpen={a.kind === 'image' ? () => setViewing(images.findIndex((i) => i.id === a.id)) : undefined} />))}
      {viewing !== null && <MediaViewer items={images} index={viewing} onIndex={setViewing} onClose={() => setViewing(null)} />}
    </div>
  );
}

/** Uploaded, not yet sent files in a composer, each removable. */
export function PendingFiles({ files, onRemove }: { files: Attachment[]; onRemove: (id: Id) => void }) {
  if (!files.length) return null;
  return (
    <ul aria-label="Files to send" style={{ display: 'flex', flexWrap: 'wrap', gap: 4, listStyle: 'none', margin: 0, padding: '4px 8px' }}>
      {files.map((f) => (
        <li key={f.id} className="mu-tag" style={{ display: 'inline-flex', gap: 4, alignItems: 'center' }}>
          <span>{f.name}</span><span style={{ color: 'var(--mu-text-3)' }}>{formatBytes(f.sizeBytes)}</span>
          <IconButton icon={X} label={`Remove ${f.name}`} onClick={() => onRemove(f.id)} />
        </li>
      ))}
    </ul>
  );
}
