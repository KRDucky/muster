import { jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useState } from 'react';
import * as Dialog from '@radix-ui/react-dialog';
import { AlertTriangle } from 'lucide-react';
import { Button } from './primitives';
/** Explicit confirmation for destructive operations. `requireText` forces typing a name. */
export function ConfirmDialog({ trigger, title, body, confirmLabel, requireText, onConfirm, destructive = true }) {
    const [open, setOpen] = useState(false);
    const [typed, setTyped] = useState('');
    return (_jsxs(Dialog.Root, { open: open, onOpenChange: (o) => { setOpen(o); setTyped(''); }, children: [_jsx(Dialog.Trigger, { asChild: true, children: trigger }), _jsxs(Dialog.Portal, { children: [_jsx(Dialog.Overlay, { className: "mu-overlay" }), _jsxs(Dialog.Content, { className: "mu-dialog", style: { width: 'min(460px, 94vw)', padding: 16, gap: 12 }, children: [_jsxs(Dialog.Title, { style: { margin: 0, fontSize: 15, display: 'flex', gap: 8, alignItems: 'center' }, children: [destructive && _jsx(AlertTriangle, { size: 18, color: "var(--mu-err)", "aria-hidden": true }), title] }), _jsx(Dialog.Description, { style: { margin: 0, color: 'var(--mu-text-2)' }, children: body }), requireText && _jsxs("label", { style: { display: 'grid', gap: 4, fontSize: 12 }, children: ["Type ", _jsx("b", { className: "mu-mono", children: requireText }), " to confirm", _jsx("input", { className: "mu-input", autoFocus: true, value: typed, onChange: (e) => setTyped(e.target.value) })] }), _jsxs("div", { style: { display: 'flex', justifyContent: 'flex-end', gap: 8 }, children: [_jsx(Dialog.Close, { asChild: true, children: _jsx(Button, { children: "Cancel" }) }), _jsx(Button, { variant: destructive ? 'danger' : 'primary', disabled: !!requireText && typed !== requireText, onClick: async () => { await onConfirm(); setOpen(false); }, children: confirmLabel })] })] })] })] }));
}
