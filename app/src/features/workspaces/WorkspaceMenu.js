import { Fragment as _Fragment, jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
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
    const active = ws.workspaces.find((w) => w.id === ws.activeId);
    const Icon = getPreset(active.basePresetId).icon;
    const communityId = useUi((s) => s.activeCommunityId);
    const toast = useUi((s) => s.toast);
    const fileRef = useRef(null);
    const isBuiltIn = active.id === active.basePresetId;
    return (_jsxs(_Fragment, { children: [_jsxs(Menu.Root, { children: [_jsxs(Menu.Trigger, { className: "mu-btn", "aria-label": `Workspace: ${active.name}`, children: [_jsx(Icon, { size: 16, color: "var(--mu-accent)", "aria-hidden": true }), _jsx("strong", { children: active.name }), active.locked && _jsx(Lock, { size: 13, "aria-label": "Locked" }), _jsx(ChevronDown, { size: 14, "aria-hidden": true })] }), _jsx(Menu.Portal, { children: _jsxs(Menu.Content, { className: "mu-menu", sideOffset: 4, align: "start", children: [_jsx("div", { className: "mu-section-label", children: "Workspaces" }), ws.workspaces.map((w, i) => {
                                    const I = getPreset(w.basePresetId).icon;
                                    return (_jsxs(Menu.Item, { onSelect: () => ws.activate(w.id), "aria-current": w.id === active.id, children: [_jsx(I, { size: 16, "aria-hidden": true }), _jsx("span", { style: { flex: 1 }, children: w.name }), i < 9 && _jsxs("span", { className: "mu-mono", style: { fontSize: 10.5, color: 'var(--mu-text-3)' }, children: ["Alt+", i + 1] })] }, w.id));
                                }), _jsx(Menu.Separator, { style: { height: 1, background: 'var(--mu-line)', margin: '4px 0' } }), _jsxs(Menu.Item, { onSelect: () => { const name = window.prompt('Workspace name', `${active.name} (custom)`); if (name)
                                        ws.create(name, active.id, getDockviewApi()?.toJSON() ?? null); }, children: [_jsx(Save, { size: 16 }), "Save as new workspace\u2026"] }), _jsxs(Menu.Item, { onSelect: () => ws.duplicate(active.id), children: [_jsx(Copy, { size: 16 }), "Duplicate"] }), !isBuiltIn && _jsxs(Menu.Item, { onSelect: () => { const name = window.prompt('Rename workspace', active.name); if (name)
                                        ws.rename(active.id, name); }, children: [_jsx(Save, { size: 16 }), "Rename\u2026"] }), _jsxs(Menu.Item, { onSelect: () => ws.assign(active.id, active.assignment?.communityId === communityId ? null : { communityId }), children: [_jsx(Link2, { size: 16 }), active.assignment?.communityId === communityId ? 'Unassign from this community' : 'Open automatically for this community'] }), _jsxs(Menu.Item, { onSelect: () => ws.setLocked(active.id, !active.locked), children: [active.locked ? _jsx(LockOpen, { size: 16 }) : _jsx(Lock, { size: 16 }), active.locked ? 'Unlock layout' : 'Lock layout'] }), _jsxs(Menu.Item, { onSelect: () => { if (window.confirm('Restore the default layout? Voice and calls stay connected.'))
                                        ws.reset(active.id); }, children: [_jsx(RotateCcw, { size: 16 }), "Restore default layout"] }), _jsxs(Menu.Item, { onSelect: () => downloadText(`${active.name.replace(/\W+/g, '-').toLowerCase()}.muster.json`, ws.exportJson(active.id), 'application/json'), children: [_jsx(Download, { size: 16 }), "Export (JSON)"] }), _jsxs(Menu.Item, { onSelect: () => fileRef.current?.click(), children: [_jsx(Upload, { size: 16 }), "Import\u2026"] }), _jsxs(Menu.Item, { onSelect: async () => { await navigator.clipboard.writeText(ws.exportJson(active.id)); toast('Template copied. Others can import it from this menu.'); }, children: [_jsx(Share2, { size: 16 }), "Share as template"] }), !isBuiltIn && _jsxs(Menu.Item, { onSelect: () => { if (window.confirm(`Delete ${active.name}?`))
                                        ws.remove(active.id); }, children: [_jsx(Trash2, { size: 16, color: "var(--mu-err)" }), "Delete workspace"] })] }) })] }), _jsx("input", { ref: fileRef, type: "file", accept: ".json,application/json", hidden: true, onChange: async (e) => {
                    const f = e.target.files?.[0];
                    if (!f)
                        return;
                    try {
                        ws.importJson(await f.text());
                        toast('Workspace imported.');
                    }
                    catch (err) {
                        toast(err instanceof WorkspaceFormatError ? err.message : 'Import failed.');
                    }
                    e.target.value = '';
                } })] }));
}
