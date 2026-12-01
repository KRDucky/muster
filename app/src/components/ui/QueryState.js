import { Fragment as _Fragment, jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { Component } from 'react';
import { AlertCircle, Inbox, RotateCw } from 'lucide-react';
import { Button } from './primitives';
/** Loading / error / empty handling for any TanStack query. Keeps panels free of boilerplate. */
export function QueryState({ query, empty, isEmpty, children }) {
    if (query.isPending)
        return _jsx(Skeleton, {});
    if (query.isError)
        return _jsx(StateMessage, { icon: _jsx(AlertCircle, { size: 28, color: "var(--mu-err)" }), title: "Could not load this", body: query.error.message, action: _jsx(Button, { icon: RotateCw, onClick: () => query.refetch(), children: "Try again" }) });
    if (empty && isEmpty?.(query.data))
        return _jsx(StateMessage, { icon: _jsx(Inbox, { size: 28, color: "var(--mu-text-3)" }), ...empty });
    return _jsx(_Fragment, { children: children(query.data) });
}
export function StateMessage({ icon, title, body, action }) {
    return _jsx("div", { className: "mu-state", role: "status", children: _jsxs("div", { children: [icon, _jsx("strong", { style: { color: 'var(--mu-text)' }, children: title }), _jsx("span", { style: { fontSize: 12 }, children: body }), action] }) });
}
export function Skeleton({ rows = 4 }) {
    return (_jsx("div", { "aria-busy": "true", "aria-label": "Loading", style: { padding: 14, display: 'flex', flexDirection: 'column', gap: 12 }, children: Array.from({ length: rows }, (_, i) => (_jsxs("div", { style: { display: 'flex', gap: 10 }, children: [_jsx("span", { className: "mu-skeleton", style: { width: 28, height: 28, borderRadius: 4 } }), _jsxs("span", { style: { flex: 1, display: 'flex', flexDirection: 'column', gap: 6, paddingTop: 3 }, children: [_jsx("span", { className: "mu-skeleton", style: { width: `${25 + i * 7}%` } }), _jsx("span", { className: "mu-skeleton", style: { width: `${55 + i * 6}%` } })] })] }, i))) }));
}
/** Contains a crashing panel so the rest of the workspace (and any voice session) keeps running. */
export class PanelErrorBoundary extends Component {
    state = { error: null };
    static getDerivedStateFromError(error) { return { error }; }
    componentDidCatch(error, info) { console.error('Panel crashed', error, info.componentStack); }
    render() {
        if (this.state.error)
            return _jsx(StateMessage, { icon: _jsx(AlertCircle, { size: 28, color: "var(--mu-err)" }), title: "This panel hit an error", body: `${this.state.error.message}. Other panels are unaffected.`, action: _jsx(Button, { icon: RotateCw, onClick: () => this.setState({ error: null }), children: "Reload panel" }) });
        return this.props.children;
    }
}
