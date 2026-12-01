import { Fragment as _Fragment, jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { forwardRef } from 'react';
import * as Tooltip from '@radix-ui/react-tooltip';
export const Button = forwardRef(({ variant, icon: Icon, children, className = '', ...rest }, ref) => (_jsxs("button", { ref: ref, type: "button", className: `mu-btn ${className}`, "data-variant": variant, ...rest, children: [Icon && _jsx(Icon, { size: 15, "aria-hidden": true }), children] })));
Button.displayName = 'Button';
/** Icon-only button. `label` is mandatory: it is the accessible name and the tooltip. */
export function IconButton({ icon: Icon, label, pressed, tone, shortcut, ...rest }) {
    return (_jsxs(Tooltip.Root, { delayDuration: 400, children: [_jsx(Tooltip.Trigger, { asChild: true, children: _jsx("button", { type: "button", className: "mu-icon-btn", "aria-label": label, "aria-pressed": pressed, "data-tone": tone, ...rest, children: _jsx(Icon, { size: 18, "aria-hidden": true }) }) }), _jsx(Tooltip.Portal, { children: _jsxs(Tooltip.Content, { className: "mu-toast", sideOffset: 6, children: [label, shortcut && _jsx("span", { className: "mu-mono", style: { marginLeft: 8, color: 'var(--mu-text-3)' }, children: shortcut })] }) })] }));
}
const PRESENCE_COLOR = { online: 'var(--mu-ok)', idle: 'var(--mu-warn)', dnd: 'var(--mu-err)', offline: 'var(--mu-text-3)', invisible: 'var(--mu-text-3)' };
const hue = (s) => [...s].reduce((h, c) => (h * 37 + c.charCodeAt(0)) % 360, 11);
export const avatarColor = (seed) => `oklch(0.76 0.09 ${hue(seed)})`;
export function Avatar({ name, size = 24, presence, speaking }) {
    return (_jsxs("span", { className: "mu-avatar", "aria-hidden": true, style: { width: size, height: size, fontSize: size * 0.42, background: avatarColor(name), boxShadow: speaking ? '0 0 0 2px var(--mu-ok)' : undefined }, children: [name.slice(0, 2).toUpperCase(), presence && _jsx("span", { className: "mu-presence", style: { background: PRESENCE_COLOR[presence] } })] }));
}
export function Section({ label, note, children }) {
    return (_jsxs("section", { "aria-label": label, children: [_jsxs("div", { className: "mu-section-label", children: [_jsx("span", { style: { flex: 1 }, children: label }), note && _jsx("span", { className: "mu-mono", style: { textTransform: 'none', letterSpacing: 0, fontWeight: 400 }, children: note })] }), children] }));
}
/** The list row used by every list-style panel. Actions in `trailing` must stop propagation. */
export function Row({ title, sub, meta, leading, trailing, selected, onClick, indent = 0 }) {
    const body = (_jsxs(_Fragment, { children: [leading, _jsxs("span", { style: { flex: 1, minWidth: 0 }, children: [_jsx("span", { className: "mu-row-title", children: title }), sub && _jsx("span", { className: "mu-row-sub", children: sub })] }), meta && _jsx("span", { className: "mu-row-meta", children: meta })] }));
    return (_jsxs("div", { className: "mu-row", "aria-current": selected, style: { paddingLeft: 10 + indent }, children: [onClick ? _jsx("button", { type: "button", onClick: onClick, style: { all: 'unset', display: 'flex', alignItems: 'center', gap: 9, flex: 1, minWidth: 0, cursor: 'pointer' }, children: body }) : body, trailing] }));
}
export function Segmented({ value, options, onChange, label }) {
    return (_jsx("div", { className: "mu-segmented", role: "group", "aria-label": label, children: options.map((o) => _jsx("button", { type: "button", "aria-pressed": o.value === value, onClick: () => onChange(o.value), children: o.label }, o.value)) }));
}
export function Chip({ pressed, onClick, children }) {
    return _jsx("button", { type: "button", className: "mu-chip", "aria-pressed": pressed, onClick: onClick, children: children });
}
