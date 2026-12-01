import { jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useEffect, useState } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import { media } from '@/services/container';
import { useSession } from '@/stores/sessionStore';
import { Button, Segmented } from '@/components/ui/primitives';
/** Screen / window / application share picker with quality up to 4K60. */
export function ShareDialog({ open, onOpenChange }) {
    const startShare = useSession((s) => s.startShare);
    const [sources, setSources] = useState([]);
    const [kind, setKind] = useState('screen');
    const [sourceId, setSourceId] = useState(null);
    const [resolution, setResolution] = useState('1080p');
    const [frameRate, setFrameRate] = useState(60);
    const [systemAudio, setSystemAudio] = useState(true);
    useEffect(() => { if (open)
        void media().listShareSources().then(setSources); }, [open]);
    const visible = sources.filter((s) => s.kind === kind);
    const chosen = visible.find((s) => s.id === sourceId) ?? visible[0];
    return (_jsx(Dialog.Root, { open: open, onOpenChange: onOpenChange, children: _jsxs(Dialog.Portal, { children: [_jsx(Dialog.Overlay, { className: "mu-overlay" }), _jsxs(Dialog.Content, { className: "mu-dialog", style: { width: 'min(640px, 94vw)', padding: 16, gap: 12 }, children: [_jsx(Dialog.Title, { style: { margin: 0, fontSize: 15 }, children: "Share your screen" }), _jsx(Segmented, { label: "Source type", value: kind, onChange: (k) => { setKind(k); setSourceId(null); }, options: [{ value: 'screen', label: 'Entire screen' }, { value: 'window', label: 'Window' }, { value: 'application', label: 'Application' }] }), _jsx("div", { role: "radiogroup", "aria-label": "Source", style: { display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(170px, 1fr))', gap: 8 }, children: visible.map((s) => (_jsxs("button", { type: "button", role: "radio", "aria-checked": chosen?.id === s.id, onClick: () => setSourceId(s.id), style: { padding: 6, border: `2px solid ${chosen?.id === s.id ? 'var(--mu-accent)' : 'transparent'}`, borderRadius: 5, background: 'var(--mu-bg-2)', textAlign: 'left' }, children: [_jsx("span", { className: "mu-placeholder", style: { aspectRatio: '16/9' }, children: s.detail }), _jsx("span", { style: { display: 'block', marginTop: 4, fontSize: 12 }, children: s.label })] }, s.id))) }), _jsxs("div", { style: { display: 'flex', gap: 16, flexWrap: 'wrap', alignItems: 'center', fontSize: 12 }, children: [_jsx(Segmented, { label: "Resolution", value: resolution, onChange: setResolution, options: ['720p', '1080p', '1440p', '2160p'].map((r) => ({ value: r, label: r === '2160p' ? '4K' : r })) }), _jsx(Segmented, { label: "Frame rate", value: String(frameRate), onChange: (v) => setFrameRate(Number(v)), options: ['15', '30', '60'].map((f) => ({ value: f, label: `${f} fps` })) }), _jsxs("label", { style: { display: 'flex', gap: 6, alignItems: 'center' }, children: [_jsx("input", { type: "checkbox", checked: systemAudio, onChange: (e) => setSystemAudio(e.target.checked) }), "Share system audio"] })] }), resolution === '2160p' && _jsx("p", { style: { margin: 0, fontSize: 12, color: 'var(--mu-text-3)' }, children: "4K60 needs a hardware encoder and about 25 Mbps upload." }), _jsxs("div", { style: { display: 'flex', justifyContent: 'flex-end', gap: 8 }, children: [_jsx(Dialog.Close, { asChild: true, children: _jsx(Button, { children: "Cancel" }) }), _jsx(Button, { variant: "primary", disabled: !chosen, onClick: async () => { if (!chosen)
                                        return; await startShare({ sourceId: chosen.id, label: chosen.label, resolution, frameRate, systemAudio }); onOpenChange(false); }, children: "Start sharing" })] })] })] }) }));
}
