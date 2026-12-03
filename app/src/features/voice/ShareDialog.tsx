import { useEffect, useId, useState } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import type { FrameRate, Resolution, ShareSource, VideoCodec } from '@/services/media';
import { clampShare } from '@/types/capabilities';
import { useCapabilities, useCommunities } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { media } from '@/services/container';
import { useSession } from '@/stores/sessionStore';
import { Button, Segmented } from '@/components/ui/primitives';

/** Screen / window / application share picker with quality up to 4K60. */
export function ShareDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const sourceGroup = useId();
  const startShare = useSession((s) => s.startShare);
  const [sources, setSources] = useState<ShareSource[]>([]);
  const [kind, setKind] = useState<ShareSource['kind']>('screen');
  const [sourceId, setSourceId] = useState<string | null>(null);
  const [resolution, setResolution] = useState<Resolution>('1080p');
  const [frameRate, setFrameRate] = useState<FrameRate>(60);
  const [systemAudio, setSystemAudio] = useState(true);
  const [codec, setCodec] = useState<VideoCodec>('av1');
  const [ack, setAck] = useState(false);
  const active = useUi((s) => s.activeCommunityId);
  const caps = useCapabilities(useCommunities().data?.find((c) => c.id === active)?.instanceId).data;
  const clamp = caps ? clampShare({ height: Number.parseInt(resolution, 10), fps: frameRate }, caps) : null;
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
              <label key={s.id} style={{ cursor: 'pointer', padding: 6, border: `2px solid ${chosen?.id === s.id ? 'var(--mu-accent)' : 'transparent'}`, borderRadius: 5, background: 'var(--mu-bg-2)', textAlign: 'left' }}>
                <input type="radio" name={sourceGroup} checked={chosen?.id === s.id} onChange={() => setSourceId(s.id)} />
                <span aria-hidden className="mu-placeholder" style={{ aspectRatio: '16/9' }}>{s.detail}</span><span style={{ display: 'block', marginTop: 4, fontSize: 12 }}>{s.label}</span>
              </label>
            ))}
          </div>
          <div style={{ display: 'flex', gap: 16, flexWrap: 'wrap', alignItems: 'center', fontSize: 12 }}>
            <Segmented label="Resolution" value={resolution} onChange={setResolution} options={(['720p', '1080p', '1440p', '2160p'] as const).map((r) => ({ value: r, label: r === '2160p' ? '4K' : r }))} />
            <Segmented label="Frame rate" value={String(frameRate)} onChange={(v) => setFrameRate(Number(v) as FrameRate)} options={['15', '30', '60'].map((f) => ({ value: f, label: `${f} fps` }))} />
            <label style={{ display: 'flex', gap: 6, alignItems: 'center' }}><input type="checkbox" checked={systemAudio} onChange={(e) => setSystemAudio(e.target.checked)} />Share system audio</label>
          </div>
          <Segmented label="Codec" value={codec} onChange={setCodec} options={[{ value: 'av1', label: 'AV1' }, { value: 'vp9', label: 'VP9' }, { value: 'h264', label: 'H.264' }]} />
          {resolution === '2160p' && <p style={{ margin: 0, fontSize: 12, color: 'var(--mu-text-3)' }}>4K60 needs a hardware encoder and about 25 Mbps upload.</p>}
          {clamp?.reduced && <p role="note" style={{ margin: 0, fontSize: 12, color: 'var(--mu-warn)' }}>This server allows up to {clamp.height}p{clamp.fps}. Your share will be sent at that quality.</p>}
          <label style={{ display: 'flex', gap: 6, alignItems: 'center', fontSize: 12 }}><input type="checkbox" checked={ack} onChange={(e) => setAck(e.target.checked)} />I understand everyone in this call or room can see what I share, including notifications.</label>
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
            <Dialog.Close asChild><Button>Cancel</Button></Dialog.Close>
            <Button variant="primary" disabled={!chosen || !ack} onClick={async () => { if (!chosen) return; await startShare({ sourceId: chosen.id, label: chosen.label, resolution, frameRate, systemAudio, codec, hideNotifications: true }); onOpenChange(false); }}>Start sharing</Button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
