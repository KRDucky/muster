import { useEffect } from 'react';
import { desktop } from '@/services/container';
import { useSession } from '@/stores/sessionStore';
import { useSettings } from '@/stores/settingsStore';
import { useUi } from '@/stores/uiStore';
import { useWorkspaces } from '@/stores/workspaceStore';
import { moveActivePanel } from '@/features/workspaces/actions';
const matches = (e, combo) => {
    const parts = combo.toLowerCase().split('+');
    const key = parts.pop();
    return e.key.toLowerCase() === key && parts.includes('ctrl') === (e.ctrlKey || e.metaKey) && parts.includes('shift') === e.shiftKey && parts.includes('alt') === e.altKey;
};
/** Window-level shortcuts (rebindable in Preferences) + the global push-to-talk key via the desktop bridge. */
export function useShortcuts() {
    const shortcuts = useSettings((s) => s.shortcuts);
    useEffect(() => {
        const onKey = (e) => {
            const ui = useUi.getState();
            if (matches(e, shortcuts.palette)) {
                e.preventDefault();
                ui.set({ paletteOpen: !ui.paletteOpen });
                return;
            }
            if (matches(e, shortcuts.mute)) {
                e.preventDefault();
                useSession.getState().toggleMute();
                return;
            }
            if (matches(e, shortcuts.deafen)) {
                e.preventDefault();
                useSession.getState().toggleDeafen();
                return;
            }
            if (matches(e, shortcuts.customize)) {
                e.preventDefault();
                const w = useWorkspaces.getState();
                w.setEditing(!w.editing);
                return;
            }
            if (e.altKey && /^[1-9]$/.test(e.key)) {
                const w = useWorkspaces.getState().workspaces[Number(e.key) - 1];
                if (w) {
                    e.preventDefault();
                    useWorkspaces.getState().activate(w.id);
                }
                return;
            }
            if (e.altKey && e.shiftKey && e.key.startsWith('Arrow') && useWorkspaces.getState().editing) {
                e.preventDefault();
                moveActivePanel({ ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'above', ArrowDown: 'below' }[e.key]);
            }
        };
        window.addEventListener('keydown', onKey);
        return () => window.removeEventListener('keydown', onKey);
    }, [shortcuts]);
    useEffect(() => {
        let dispose;
        void desktop().registerGlobalShortcut(shortcuts.pushToTalk, () => useSession.getState().setTransmitting(true), () => useSession.getState().setTransmitting(false)).then((d) => { dispose = d; });
        return () => dispose?.();
    }, [shortcuts.pushToTalk]);
}
