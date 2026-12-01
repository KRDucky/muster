import { useEffect, useState } from 'react';
import { desktop } from '@/services/container';

/** Per-channel message drafts, persisted through the desktop bridge so they survive restarts. */
export function useDraft(channelId: string): [string, (v: string) => void] {
  const key = `muster.draft.${channelId}`;
  const [value, setValue] = useState('');
  useEffect(() => { let live = true; void desktop().storage.get<string>(key).then((v) => { if (live) setValue(v ?? ''); }); return () => { live = false; }; }, [key]);
  const set = (v: string) => { setValue(v); void (v ? desktop().storage.set(key, v) : desktop().storage.remove(key)); };
  return [value, set];
}
