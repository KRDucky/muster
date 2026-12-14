import { Button } from '@/components/ui/primitives';

/**
 * A draft from before drafts had owners, waiting for this page while I have none of my own. It is never shown
 * as mine (or as a revision conflict) and never overwritten: only Open it or Discard it moves it.
 */
export function OldDraftNotice({ onOpen, onDiscard }: { onOpen: () => void; onDiscard: () => void }) {
  return (
    <div role="status" style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap', padding: '6px 10px', borderBottom: '1px solid var(--mu-line)', background: 'oklch(0.8 0.12 80 / 0.12)', fontSize: 12 }}>
      <span style={{ flex: 1 }}>There's an unsaved draft of this page from before the update.</span>
      <Button onClick={onOpen}>Open it</Button>
      <Button variant="danger" onClick={onDiscard}>Discard it</Button>
    </div>
  );
}
