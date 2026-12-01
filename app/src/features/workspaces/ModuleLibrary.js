import { jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useMemo, useState } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import { useUi } from '@/stores/uiStore';
import { MODULES } from './registry';
import { openModule } from './actions';
/** Searchable catalogue of every registered module. Keyboard: type to filter, Tab/Enter to add. */
export function ModuleLibrary() {
    const open = useUi((s) => s.libraryOpen);
    const [q, setQ] = useState('');
    const groups = useMemo(() => {
        const out = new Map();
        MODULES.filter((m) => !q || `${m.title} ${m.description}`.toLowerCase().includes(q.toLowerCase())).forEach((m) => out.set(m.category, [...(out.get(m.category) ?? []), m]));
        return [...out];
    }, [q]);
    return (_jsx(Dialog.Root, { open: open, onOpenChange: (o) => useUi.getState().set({ libraryOpen: o }), children: _jsxs(Dialog.Portal, { children: [_jsx(Dialog.Overlay, { className: "mu-overlay" }), _jsxs(Dialog.Content, { className: "mu-dialog", style: { width: 'min(820px, 94vw)' }, children: [_jsxs("div", { style: { padding: '12px 14px', borderBottom: '1px solid var(--mu-line)', display: 'grid', gap: 8 }, children: [_jsx(Dialog.Title, { style: { margin: 0, fontSize: 15 }, children: "Module library" }), _jsx("input", { className: "mu-input", autoFocus: true, "aria-label": "Search modules", placeholder: "Search modules", value: q, onChange: (e) => setQ(e.target.value) })] }), _jsx("div", { style: { overflow: 'auto', padding: '6px 14px 14px' }, children: groups.map(([cat, mods]) => (_jsxs("section", { "aria-label": cat, children: [_jsx("div", { className: "mu-section-label", style: { paddingLeft: 0 }, children: cat }), _jsx("div", { style: { display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(210px, 1fr))', gap: 6 }, children: mods.map((m) => (_jsxs("button", { type: "button", onClick: () => { openModule(m.id); useUi.getState().set({ libraryOpen: false }); }, style: { display: 'flex', gap: 10, padding: '9px 10px', textAlign: 'left', border: '1px solid var(--mu-line)', borderRadius: 4, background: 'var(--mu-bg-2)' }, children: [_jsx(m.icon, { size: 20, color: "var(--mu-accent)", "aria-hidden": true }), _jsxs("span", { children: [_jsx("strong", { style: { fontSize: 12.5 }, children: m.title }), m.multiInstance && _jsx("span", { className: "mu-tag", style: { marginLeft: 6, color: 'var(--mu-text-3)' }, children: "multi" }), _jsx("span", { style: { display: 'block', fontSize: 11.5, color: 'var(--mu-text-2)' }, children: m.description })] })] }, m.id))) })] }, cat))) })] })] }) }));
}
