import { useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { Id } from '@/types/models';
import type { IconTarget } from '@/services/types';
import { services } from '@/services/container';
import { qk } from '@/hooks/queries';
import { useBusy } from '@/hooks/useBusy';
import { Button } from '@/components/ui/primitives';
import { CommunityIcon } from '@/components/ui/CommunityIcon';
import { Problem } from './CommunityDialogs';

const ACCEPT = 'image/png,image/jpeg,image/gif,image/webp';

/** Upload or remove the icon of a community or game group (API.md "Icons"). */
export function IconPicker({ target, name, iconId, onChanged }: { target: IconTarget; name: string; iconId?: Id | null; onChanged?: () => void }) {
  const client = useQueryClient();
  const input = useRef<HTMLInputElement>(null);
  const { busy, run: once } = useBusy();
  const [problem, setProblem] = useState<string | null>(null);
  /** The icon now: callers may hold a snapshot taken before this picker changed it. */
  const [current, setCurrent] = useState(iconId ?? null);
  // …and follows the caller when its icon changes (another device, a refetch).
  const [given, setGiven] = useState(iconId ?? null);
  if ((iconId ?? null) !== given) { setGiven(iconId ?? null); setCurrent(iconId ?? null); }
  const run = (work: () => Promise<Id | null>) => once(async () => {
    setProblem(null);
    try {
      setCurrent(await work());
      await Promise.all([client.invalidateQueries({ queryKey: qk.communities }), client.invalidateQueries({ queryKey: qk.groups(target.communityId) })]);
      onChanged?.();
    } catch (e) { setProblem((e as Error).message); }
  });
  const chosen = (file: File | undefined) => { if (file) void run(() => services().files.setIcon(target, file)); };
  const remove = () => void run(async () => { await services().files.removeIcon(target); return null; });
  return (
    <div style={{ display: 'grid', gap: 6 }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 12 }}>
        <CommunityIcon name={name} iconId={current} size={48} />
        <Button onClick={() => input.current?.click()} disabled={busy}>Upload icon</Button>
        {current && <Button variant="ghost" onClick={remove} disabled={busy}>Remove icon</Button>}
        <input ref={input} type="file" accept={ACCEPT} aria-label="Upload icon" hidden onChange={(e) => { chosen(e.target.files?.[0]); e.target.value = ''; }} />
      </div>
      <span style={{ fontSize: 11.5, color: 'var(--mu-text-3)' }}>PNG, JPEG, GIF or WebP, up to 256 KB (less if the server's upload limit is lower). Square images look best.</span>
      {problem && <Problem>{problem}</Problem>}
    </div>
  );
}
