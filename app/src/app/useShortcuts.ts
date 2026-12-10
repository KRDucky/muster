import { useEffect } from 'react';
import { desktop } from '@/services/container';
import { useSession } from '@/stores/sessionStore';
import { useSettings } from '@/stores/settingsStore';
import { useUi } from '@/stores/uiStore';
import { useWorkspaces } from '@/stores/workspaceStore';
import { focusPanelGroup, moveActivePanel } from '@/features/workspaces/actions';
import { matchesHotkey as matches } from '@/lib/hotkeys';

/** Window-level shortcuts (rebindable in Preferences) + the global push-to-talk key via the desktop bridge. */
export function useShortcuts() {
  const shortcuts = useSettings((s) => s.shortcuts);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const ui = useUi.getState();
      if (matches(e, shortcuts.palette)) { e.preventDefault(); ui.set({ paletteOpen: !ui.paletteOpen }); return; }
      if (matches(e, shortcuts.mute)) { e.preventDefault(); useSession.getState().toggleMute(); return; }
      if (matches(e, shortcuts.deafen)) { e.preventDefault(); useSession.getState().toggleDeafen(); return; }
      if (matches(e, shortcuts.nextPanel)) { e.preventDefault(); focusPanelGroup(1); return; }
      if (matches(e, shortcuts.previousPanel)) { e.preventDefault(); focusPanelGroup(-1); return; }
      if (matches(e, shortcuts.customize)) { e.preventDefault(); const w = useWorkspaces.getState(); w.setEditing(!w.editing); return; }
      if (e.altKey && /^[1-9]$/.test(e.key)) { const w = useWorkspaces.getState().workspaces[Number(e.key) - 1]; if (w) { e.preventDefault(); useWorkspaces.getState().activate(w.id); } return; }
      if (e.altKey && e.shiftKey && e.key.startsWith('Arrow') && useWorkspaces.getState().editing) {
        e.preventDefault();
        moveActivePanel(({ ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'above', ArrowDown: 'below' } as const)[e.key as 'ArrowLeft']);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [shortcuts]);

  useEffect(() => {
    let dispose: (() => void) | undefined;
    let cancelled = false;
    // Registration is async: if StrictMode cleans up before it resolves, release it immediately.
    void desktop().registerGlobalShortcut(shortcuts.pushToTalk, () => useSession.getState().setTransmitting(true), () => useSession.getState().setTransmitting(false)).then((d) => { if (cancelled) d(); else dispose = d; });
    return () => { cancelled = true; dispose?.(); };
  }, [shortcuts.pushToTalk]);

  // Tactical voice: one hold-to-talk global hotkey per saved transmission target.
  const targets = useSettings((s) => s.transmitTargets);
  useEffect(() => {
    let cancelled = false;
    const disposers: (() => void)[] = [];
    for (const t of targets) {
      if (!t.hotkey) continue;
      void desktop().registerGlobalShortcut(t.hotkey, () => useSession.getState().beginTransmit(t), () => useSession.getState().endTransmit(t.id))
        .then((d) => { if (cancelled) d(); else disposers.push(d); });
    }
    return () => { cancelled = true; disposers.forEach((d) => d()); };
  }, [targets]);
}
