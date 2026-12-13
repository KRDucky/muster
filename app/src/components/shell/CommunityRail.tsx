import { useState } from 'react';
import * as Popover from '@radix-ui/react-popover';
import { House, Plus, RotateCw, Users } from 'lucide-react';
import type { Id } from '@/types/models';
import { useCapabilities, useCommunities } from '@/hooks/queries';
import { useDefaultServer } from '@/components/ui/ServerPicker';
import { useShell } from '@/stores/shellStore';
import { useUi } from '@/stores/uiStore';
import { Button } from '@/components/ui/primitives';
import { CommunityIcon } from '@/components/ui/CommunityIcon';
import { CreateCommunityDialog, JoinCommunityDialog } from '@/features/communities/CommunityDialogs';
import { openModule } from '@/features/workspaces/actions';
import { useNarrow } from '@/features/workspaces/narrow';

const selectCommunity = (id: Id) => { useUi.getState().set({ activeCommunityId: id }); useShell.getState().leaveHome(); };

/** Create, join or discover: the rail's "+" (and the bottom of the narrow menu). */
function AddActions({ onPick }: { onPick: (a: 'create' | 'join') => void }) {
  // A server holds one community: once it has it, there is nothing to create there.
  const caps = useCapabilities(useDefaultServer()).data;
  const full = !!caps?.singleCommunity && !!caps.hasCommunity;
  return (
    <div style={{ display: 'grid', gap: 6, padding: 8 }}>
      {!full && <Popover.Close asChild><Button onClick={() => onPick('create')}>Create community</Button></Popover.Close>}
      <Popover.Close asChild><Button onClick={() => onPick('join')}>Join with invite</Button></Popover.Close>
      <Popover.Close asChild><Button onClick={() => openModule('discover')}>Discover servers</Button></Popover.Close>
    </div>
  );
}

/**
 * Guilded-style rail down the left: Home, then one icon per community across every signed-in
 * server, then "+". On narrow screens it folds into one Communities button with the same list.
 */
export function CommunityRail() {
  const query = useCommunities();
  const communities = query.data ?? [];
  const active = useUi((s) => s.activeCommunityId);
  const home = useShell((s) => s.view === 'home');
  const narrow = useNarrow();
  const [dialog, setDialog] = useState<'create' | 'join' | null>(null);
  const close = (open: boolean) => { if (!open) setDialog(null); };
  const failed = query.isError && !query.data;
  const retry = <button type="button" className="mu-rail-item" aria-label="Couldn't load communities. Retry" title="Couldn't load communities. Retry" onClick={() => void query.refetch()}><RotateCw size={18} aria-hidden /></button>;

  const rail = narrow ? (
    <Popover.Root>
      <Popover.Trigger className="mu-icon-btn mu-rail-narrow" aria-label="Communities"><Users size={18} aria-hidden /></Popover.Trigger>
      <Popover.Portal>
        <Popover.Content className="mu-menu" sideOffset={4} align="start" style={{ width: 260, padding: 4 }}>
          <Popover.Close asChild><button type="button" className="mu-row" aria-current={home || undefined} onClick={() => useShell.getState().goHome()}><House size={16} aria-hidden />Home</button></Popover.Close>
          {failed && retry}
          {communities.map((c) => <Popover.Close asChild key={c.id}><button type="button" className="mu-row" aria-current={(!home && c.id === active) || undefined} onClick={() => selectCommunity(c.id)}><CommunityIcon name={c.name} iconId={c.iconId} size={20} />{c.name}</button></Popover.Close>)}
          <AddActions onPick={setDialog} />
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  ) : (
    <nav className="mu-rail" aria-label="Communities">
      <button type="button" className="mu-rail-item" aria-label="Home" title="Home" aria-current={home || undefined} onClick={() => useShell.getState().goHome()}><House size={20} aria-hidden /></button>
      <span className="mu-rail-sep" aria-hidden />
      {failed && retry}
      {communities.map((c) => (
        <button key={c.id} type="button" className="mu-rail-item" aria-label={c.name} title={c.name} aria-current={(!home && c.id === active) || undefined} onClick={() => selectCommunity(c.id)}>
          <CommunityIcon name={c.name} iconId={c.iconId} size={40} />
        </button>
      ))}
      <Popover.Root>
        <Popover.Trigger className="mu-rail-item mu-rail-add" aria-label="Add a community" title="Add a community"><Plus size={20} aria-hidden /></Popover.Trigger>
        <Popover.Portal><Popover.Content className="mu-menu" side="right" sideOffset={8} align="start" style={{ width: 220 }}><AddActions onPick={setDialog} /></Popover.Content></Popover.Portal>
      </Popover.Root>
    </nav>
  );

  // The dialogs keep their place whichever form the rail takes, so crossing the narrow breakpoint
  // while one is open keeps what was typed.
  return (
    <>
      {rail}
      <CreateCommunityDialog open={dialog === 'create'} onOpenChange={close} />
      <JoinCommunityDialog open={dialog === 'join'} onOpenChange={close} />
    </>
  );
}
