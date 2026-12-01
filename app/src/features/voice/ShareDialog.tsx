import { useEffect, useState } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import type { FrameRate, Resolution, ShareSource } from '@/services/media';
import { media } from '@/services/container';
import { useSession } from '@/stores/sessionStore';
import { Button, Segmented } from '@/components/ui/primitives';

/** Screen / window / application share picker with quality up to 4K60. */
export function ShareDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const startShare = useSession((s) => s.startShare);
  const [sources, setSources] = useState<ShareSource[]>([]);
  const [kind, setKind] = useState<ShareSource['kind']>('screen');
  const [sourceId, setSourceId] = useState<string | null>(null);
  const [resolution, setResolution] = useState<Resolution>('1080p');
  const [frameRate, setFrameRate] = useState<FrameRate>(60);
  const [systemAudio, setSystemAudio] = useState(true);
  useEffect(() => { if (open) void media().listShareSources().then(setSources); }, [open]);
  const visible = sources.filter((s) => s.kind === kind);
  const chosen = visible.find((s) => s.id === sourceId) ?? visible[0];

  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" style={{ width: 'min(640px, 94vw)', padding: 16, gap: 12 }}>
          <Dialog.Title style={{ margin: 0, fontSize: 15 }}>Share your screen</Dialog.Title>
          <Segmented label="Source type" value={kind} onChange={(k) => { setKind(k); setSourceId(null); }} options={[{ value: 'screen', label: 'Entire screen' }, { value: 'window', label: 'Window' }, { value: 'application', label: 'Application' }]} />
          <div role="radiogroup" aria-label="Source" style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(170px, 1fr))', gap: 8 }}>
            {visible.map((s) => (
              <button key={s.id} type="button" role="radio" aria-checked={chosen?.id === s.id} onClick={() => setSourceId(s.id)} style={{ padding: 6, border: `2px solid ${chosen?.id === s.id ? 'var(--mu-accent)' : 'transparent'}`, borderRadius: 5, background: 'var(--mu-bg-2)', textAlign: 'left' }}>
                <span className="mu-placeholder" style={{ aspectRatio: '16/9' }}>{s.detail}</span><span style={{ display: 'block', marginTop: 4, fontSize: 12 }}>{s.label}</span>
              </button>
            ))}
          </div>
          <div style={{ display: 'flex', gap: 16, flexWrap: 'wrap', alignItems: 'center', fontSize: 12 }}>
            <Segmented label="Resolution" value={resolution} onChange={setResolution} options={(['720p', '1080p', '1440p', '2160p'] as const).map((r) => ({ value: r, label: r === '2160p' ? '4K' : r }))} />
            <Segmented label="Frame rate" value={String(frameRate)} onChange={(v) => setFrameRate(Number(v) as FrameRate)} options={['15', '30', '60'].map((f) => ({ value: f, label: `${f} fps` }))} />
            <label style={{ display: 'flex', gap: 6, alignItems: 'center' }}><input type="checkbox" checked={systemAudio} onChange={(e) => setSystemAudio(e.target.checked)} />Share system audio</label>
          </div>
          {resolution === '2160p' && <p style={{ margin: 0, fontSize: 12, color: 'var(--mu-text-3)' }}>4K60 needs a hardware encoder and about 25 Mbps upload.</p>}
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
            <Dialog.Close asChild><Button>Cancel</Button></Dialog.Close>
            <Button variant="primary" disabled={!chosen} onClick={async () => { if (!chosen) return; await startShare({ sourceId: chosen.id, label: chosen.label, resolution, frameRate, systemAudio }); onOpenChange(false); }}>Start sharing</Button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
