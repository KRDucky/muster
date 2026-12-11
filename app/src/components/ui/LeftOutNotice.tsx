import { useQueryClient, type QueryKey } from '@tanstack/react-query';
import { useLeftOut } from '@/stores/leftOutStore';
import { services } from '@/services/container';
import { Button } from './primitives';

const NONE: string[] = [];

/** "opsnet.eu didn't answer." above a list merged from several servers, with a retry. */
export function LeftOutNotice({ list, queryKey }: { list: string; queryKey: QueryKey }) {
  const origins = useLeftOut((s) => s.byList[list] ?? NONE);
  const qc = useQueryClient();
  if (!origins.length) return null;
  // A server marked unreachable is only asked again once it reconnects.
  const retry = async () => {
    await Promise.allSettled(origins.map((o) => services().servers.connect(o)));
    await qc.invalidateQueries({ queryKey });
  };
  const hosts = origins.map((o) => new URL(o).host).join(', ');
  return (
    <div role="status" style={{ display: 'flex', gap: 8, alignItems: 'center', padding: '6px 14px', fontSize: 12, color: 'var(--mu-warn, var(--mu-text-2))' }}>
      <span style={{ flex: 1 }}>{hosts} didn't answer.</span>
      <Button onClick={() => void retry()}>Retry</Button>
    </div>
  );
}
