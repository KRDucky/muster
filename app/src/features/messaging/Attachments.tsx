import { useEffect, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Download, FileText, X } from 'lucide-react';
import type { Attachment, Id } from '@/types/models';
import { services } from '@/services/container';
import { qk } from '@/hooks/queries';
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
export function MediaPreview({ attachment, height = 220 }: { attachment: Attachment; height?: number }) {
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
    return <button type="button" className="mu-placeholder" style={{ width: 200, height: Math.min(height, 120), cursor: 'pointer' }} onClick={() => setPlay(true)} aria-label={`Play ${attachment.name} (${formatBytes(attachment.sizeBytes)})`}>▶ {attachment.name}</button>;
  }
  if (!url) return <div ref={spot} className="mu-placeholder" style={{ width: 200, height: Math.min(height, 120) }} aria-busy="true">{attachment.name}</div>;
  return kind === 'video'
    ? <video controls autoPlay src={url} aria-label={attachment.name} style={box} />
    : <a href={url} target="_blank" rel="noreferrer"><img src={url} alt={attachment.name} style={box} /></a>;
}

/** Saves a file to disk: fetched when asked, never before. */
function FileDownload({ attachment }: { attachment: Attachment }) {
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
  return (
    <button type="button" className="mu-btn" disabled={busy} onClick={() => void save()} aria-label={`Download ${attachment.name}`} style={{ display: 'inline-flex', gap: 6, alignItems: 'center' }}>
      <FileText size={15} aria-hidden /><span>{attachment.name}</span><span style={{ color: 'var(--mu-text-3)', fontSize: 11 }}>{formatBytes(attachment.sizeBytes)}</span><Download size={14} aria-hidden />
    </button>
  );
}

/** A message's files: images and videos inline, anything else as a download. */
export function AttachmentList({ attachments }: { attachments: Attachment[] }) {
  if (!attachments.length) return null;
  return (
    <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6, marginTop: 4 }}>
      {attachments.map((a) => (a.kind === 'file' ? <FileDownload key={a.id} attachment={a} /> : <MediaPreview key={a.id} attachment={a} />))}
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
