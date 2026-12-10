import { useRef } from 'react';
import * as Menu from '@radix-ui/react-dropdown-menu';
import { ChevronDown, Copy, Download, Link2, Lock, LockOpen, RotateCcw, Save, Trash2, Upload, Share2 } from 'lucide-react';
import { WorkspaceFormatError } from './serialization';
import { getPreset } from './presets';
import { getDockviewApi } from './actions';
import { useWorkspaces } from '@/stores/workspaceStore';
import { useUi } from '@/stores/uiStore';
import { downloadText } from '@/lib/download';

/** Workspace switcher + lifecycle actions (create, duplicate, rename, lock, assign, reset, import/export, share). */
export function WorkspaceMenu() {
  const ws = useWorkspaces();
  const active = ws.workspaces.find((w) => w.id === ws.activeId)!;
  const Icon = getPreset(active.basePresetId).icon;
  const communityId = useUi((s) => s.activeCommunityId);
  const toast = useUi((s) => s.toast);
  const fileRef = useRef<HTMLInputElement>(null);
  const isBuiltIn = active.id === active.basePresetId;

  return (
    <>
      <Menu.Root>
        <Menu.Trigger className="mu-btn" aria-label={`Workspace: ${active.name}`}>
          <Icon size={16} color="var(--mu-accent)" aria-hidden /><strong className="mu-hide-narrow">{active.name}</strong>{active.locked && <Lock size={13} aria-label="Locked" />}<ChevronDown size={14} aria-hidden />
        </Menu.Trigger>
        <Menu.Portal>
          <Menu.Content className="mu-menu" sideOffset={4} align="start">
            <div className="mu-section-label">Workspaces</div>
            {ws.workspaces.map((w, i) => { const I = getPreset(w.basePresetId).icon; return (
              <Menu.Item key={w.id} onSelect={() => ws.activate(w.id)} aria-current={w.id === active.id}><I size={16} aria-hidden /><span style={{ flex: 1 }}>{w.name}</span>{i < 9 && <span className="mu-mono" style={{ fontSize: 10.5, color: 'var(--mu-text-3)' }}>Alt+{i + 1}</span>}</Menu.Item>
            ); })}
            <Menu.Separator style={{ height: 1, background: 'var(--mu-line)', margin: '4px 0' }} />
            <Menu.Item onSelect={() => { const name = window.prompt('Workspace name', `${active.name} (custom)`); if (name) ws.create(name, active.id, getDockviewApi()?.toJSON() ?? null); }}><Save size={16} />Save as new workspace…</Menu.Item>
            <Menu.Item onSelect={() => ws.duplicate(active.id)}><Copy size={16} />Duplicate</Menu.Item>
            {!isBuiltIn && <Menu.Item onSelect={() => { const name = window.prompt('Rename workspace', active.name); if (name) ws.rename(active.id, name); }}><Save size={16} />Rename…</Menu.Item>}
            <Menu.Item onSelect={() => ws.assign(active.id, active.assignment?.communityId === communityId ? null : { communityId })}><Link2 size={16} />{active.assignment?.communityId === communityId ? 'Unassign from this community' : 'Open automatically for this community'}</Menu.Item>
            <Menu.Item onSelect={() => ws.setLocked(active.id, !active.locked)}>{active.locked ? <LockOpen size={16} /> : <Lock size={16} />}{active.locked ? 'Unlock layout' : 'Lock layout'}</Menu.Item>
            <Menu.Item onSelect={() => { if (window.confirm('Restore the default layout? Voice and calls stay connected.')) ws.reset(active.id); }}><RotateCcw size={16} />Restore default layout</Menu.Item>
            <Menu.Item onSelect={() => downloadText(`${active.name.replace(/\W+/g, '-').toLowerCase()}.muster.json`, ws.exportJson(active.id), 'application/json')}><Download size={16} />Export (JSON)</Menu.Item>
            <Menu.Item onSelect={() => fileRef.current?.click()}><Upload size={16} />Import…</Menu.Item>
            <Menu.Item onSelect={async () => { await navigator.clipboard.writeText(ws.exportJson(active.id)); toast('Template copied. Others can import it from this menu.'); }}><Share2 size={16} />Share as template</Menu.Item>
            {!isBuiltIn && <Menu.Item onSelect={() => { if (window.confirm(`Delete ${active.name}?`)) ws.remove(active.id); }}><Trash2 size={16} color="var(--mu-err)" />Delete workspace</Menu.Item>}
          </Menu.Content>
        </Menu.Portal>
      </Menu.Root>
      <input ref={fileRef} type="file" accept=".json,application/json" hidden onChange={async (e) => {
        const f = e.target.files?.[0];
        if (!f) return;
        try { ws.importJson(await f.text()); toast('Workspace imported.'); }
        catch (err) { toast(err instanceof WorkspaceFormatError ? err.message : 'Import failed.'); }
        e.target.value = '';
      }} />
    </>
  );
}
