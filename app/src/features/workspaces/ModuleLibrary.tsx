import { useMemo, useState } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import type { ModuleCategory } from '@/types/workspace';
import { useUi } from '@/stores/uiStore';
import { PANEL_MODULE, isModuleEnabled } from '@/types/capabilities';
import { useCapabilities, useCommunities } from '@/hooks/queries';
import { MODULES } from './modules';
import { openModule } from './actions';

/** Searchable catalogue of every registered module. Keyboard: type to filter, Tab/Enter to add. */
export function ModuleLibrary() {
  const open = useUi((s) => s.libraryOpen);
  const [q, setQ] = useState('');
  const active = useUi((s) => s.activeCommunityId);
  const caps = useCapabilities(useCommunities().data?.find((c) => c.id === active)?.instanceId).data;
  const groups = useMemo(() => {
    const out = new Map<ModuleCategory, typeof MODULES>();
    // Modules the active server disabled are not offered (panels already open explain themselves).
    MODULES.filter((m) => isModuleEnabled(caps, PANEL_MODULE[m.id]) && (!q || `${m.title} ${m.description}`.toLowerCase().includes(q.toLowerCase()))).forEach((m) => out.set(m.category, [...(out.get(m.category) ?? []), m]));
    return [...out];
  }, [q, caps]);
  return (
    <Dialog.Root open={open} onOpenChange={(o) => useUi.getState().set({ libraryOpen: o })}>
      <Dialog.Portal>
        <Dialog.Overlay className="mu-overlay" />
        <Dialog.Content className="mu-dialog" style={{ width: 'min(820px, 94vw)' }}>
          <div style={{ padding: '12px 14px', borderBottom: '1px solid var(--mu-line)', display: 'grid', gap: 8 }}>
            <Dialog.Title style={{ margin: 0, fontSize: 15 }}>Module library</Dialog.Title>
            <input className="mu-input" autoFocus aria-label="Search modules" placeholder="Search modules" value={q} onChange={(e) => setQ(e.target.value)} />
          </div>
          <div style={{ overflow: 'auto', padding: '6px 14px 14px' }}>
            {groups.map(([cat, mods]) => (
              <section key={cat} aria-label={cat}>
                <div className="mu-section-label" style={{ paddingLeft: 0 }}>{cat}</div>
                <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(210px, 1fr))', gap: 6 }}>
                  {mods.map((m) => (
                    <button key={m.id} type="button" onClick={() => { openModule(m.id); useUi.getState().set({ libraryOpen: false }); }} style={{ display: 'flex', gap: 10, padding: '9px 10px', textAlign: 'left', border: '1px solid var(--mu-line)', borderRadius: 4, background: 'var(--mu-bg-2)' }}>
                      <m.icon size={20} color="var(--mu-accent)" aria-hidden />
                      <span><strong style={{ fontSize: 12.5 }}>{m.title}</strong>{m.multiInstance && <span className="mu-tag" style={{ marginLeft: 6, color: 'var(--mu-text-3)' }}>multi</span>}<span style={{ display: 'block', fontSize: 11.5, color: 'var(--mu-text-2)' }}>{m.description}</span></span>
                    </button>
                  ))}
                </div>
              </section>
            ))}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
