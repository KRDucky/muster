import { Fragment as _Fragment, jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Server, Star } from 'lucide-react';
import { services } from '@/services/container';
import { qk, useInstances } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
const TRUST_COLOR = { trusted: 'var(--mu-ok)', unverified: 'var(--mu-warn)', limited: 'var(--mu-err)', 'self-hosted': 'var(--mu-text-2)', blocked: 'var(--mu-err)' };
/** Federated directory. Instances (servers) and communities (groups of people) are always shown separately. */
export function DiscoverPanel() {
    const [tab, setTab] = useState('communities');
    return (_jsxs("div", { className: "mu-panel", children: [_jsxs("div", { style: { display: 'flex', gap: 10, alignItems: 'center', padding: '10px 14px', borderBottom: '1px solid var(--mu-line)', flexWrap: 'wrap' }, children: [_jsx(Segmented, { label: "Discover", value: tab, onChange: setTab, options: [{ value: 'communities', label: 'Communities' }, { value: 'instances', label: 'Instances' }, { value: 'connect', label: 'Connect by hostname' }] }), _jsx("span", { style: { fontSize: 12, color: 'var(--mu-text-3)' }, children: "Communities are hosted on independent instances. No central operator." })] }), tab === 'communities' && _jsx(Directory, {}), tab === 'instances' && _jsx(Instances, {}), tab === 'connect' && _jsx(Connect, {})] }));
}
function Directory() {
    const [filters, setFilters] = useState({ text: '', game: '', language: '', region: '', recruitingOnly: false });
    const [selected, setSelected] = useState(null);
    const [favs, setFavs] = useState(new Set(['vgc']));
    const instances = useInstances().data ?? [];
    const query = useQuery({ queryKey: qk.directory(filters), queryFn: () => services().federation.searchDirectory({ ...filters, game: filters.game || undefined, language: filters.language || undefined, region: filters.region || undefined }) });
    const host = (c) => instances.find((i) => i.id === c.instanceId);
    const toast = useUi((s) => s.toast);
    return (_jsxs(_Fragment, { children: [_jsxs("div", { style: { display: 'flex', gap: 6, flexWrap: 'wrap', padding: '8px 14px', borderBottom: '1px solid var(--mu-line)' }, children: [_jsx("input", { className: "mu-input", style: { flex: 1, minWidth: 200 }, "aria-label": "Search the directory", placeholder: "Search communities across instances", value: filters.text, onChange: (e) => setFilters({ ...filters, text: e.target.value }) }), _jsxs("select", { className: "mu-input", "aria-label": "Game", value: filters.game, onChange: (e) => setFilters({ ...filters, game: e.target.value }), children: [_jsx("option", { value: "", children: "All games" }), ['Star Citizen', 'Arma Reforger', 'Minecraft', 'Helldivers 2'].map((g) => _jsx("option", { children: g }, g))] }), _jsxs("select", { className: "mu-input", "aria-label": "Language", value: filters.language, onChange: (e) => setFilters({ ...filters, language: e.target.value }), children: [_jsx("option", { value: "", children: "Any language" }), ['English', 'German', 'Spanish', 'Japanese'].map((g) => _jsx("option", { children: g }, g))] }), _jsxs("select", { className: "mu-input", "aria-label": "Region", value: filters.region, onChange: (e) => setFilters({ ...filters, region: e.target.value }), children: [_jsx("option", { value: "", children: "Any region" }), ['EU', 'NA', 'LATAM', 'APAC'].map((g) => _jsx("option", { children: g }, g))] }), _jsxs("label", { style: { display: 'flex', gap: 5, alignItems: 'center', fontSize: 12 }, children: [_jsx("input", { type: "checkbox", checked: filters.recruitingOnly, onChange: (e) => setFilters({ ...filters, recruitingOnly: e.target.checked }) }), "Recruiting"] })] }), _jsxs("div", { style: { flex: 1, minHeight: 0, display: 'flex' }, children: [_jsx("div", { className: "mu-panel-scroll", children: _jsx(QueryState, { query: query, isEmpty: (l) => !l.length, empty: { title: 'No communities match', body: 'Remove a filter, or connect directly by hostname.' }, children: (list) => _jsx(_Fragment, { children: [...list].sort((a, b) => Number(b.featured) - Number(a.featured)).map((c) => (_jsx(Row, { selected: selected?.id === c.id, onClick: () => setSelected(c), leading: _jsx(Avatar, { name: c.name, size: 36 }), title: _jsxs(_Fragment, { children: [c.name, c.featured && _jsx("span", { className: "mu-tag", style: { color: 'var(--mu-accent)', marginLeft: 6 }, children: "Featured" })] }), sub: _jsxs(_Fragment, { children: [_jsx("span", { className: "mu-mono", children: host(c)?.host }), " \u00B7 ", _jsx("span", { style: { color: host(c) ? TRUST_COLOR[host(c).trust] : undefined }, children: host(c)?.trust }), " \u00B7 ", c.games.join(', '), " \u00B7 ", c.memberCount.toLocaleString(), " members \u00B7 ", c.onlineCount, " online \u00B7 ", c.language, " \u00B7 ", c.recruitment] }), trailing: _jsx(IconButton, { icon: Star, label: favs.has(c.id) ? 'Remove favorite' : 'Add to favorites', pressed: favs.has(c.id), onClick: () => { const n = new Set(favs); n.has(c.id) ? n.delete(c.id) : n.add(c.id); setFavs(n); } }) }, c.id))) }) }) }), selected && (_jsxs("aside", { "aria-label": selected.name, style: { width: 'clamp(260px, 34%, 360px)', borderLeft: '1px solid var(--mu-line)', padding: 14, display: 'grid', gap: 10, alignContent: 'start', overflow: 'auto' }, children: [_jsx("div", { className: "mu-placeholder", style: { height: 84 }, children: "community banner" }), _jsx("h3", { style: { margin: 0 }, children: selected.name }), _jsx("p", { style: { margin: 0, color: 'var(--mu-text-2)' }, children: selected.description }), _jsxs("p", { style: { margin: 0, fontSize: 12 }, children: [_jsx(Server, { size: 13, "aria-hidden": true }), " Hosted independently on ", _jsx("span", { className: "mu-mono", children: host(selected)?.host }), ". Joining federates your home account; no new account needed."] }), _jsx(Button, { variant: "primary", disabled: selected.recruitment === 'closed' || selected.myRole !== null, onClick: async () => { await (selected.recruitment === 'application' ? services().federation.apply(selected.id, {}) : services().federation.join(selected.id)); toast(selected.recruitment === 'application' ? 'Application sent.' : `Joined ${selected.name}.`); }, children: selected.myRole ? 'Joined' : selected.recruitment === 'application' ? 'Apply to join' : selected.recruitment === 'closed' ? 'Not recruiting' : 'Join community' })] }))] })] }));
}
function Instances() {
    const query = useInstances();
    return _jsx("div", { className: "mu-panel-scroll", children: _jsx(QueryState, { query: query, children: (list) => _jsx(Section, { label: "Known instances", children: list.map((i) => _jsx(Row, { leading: _jsx(Server, { size: 18, color: TRUST_COLOR[i.trust], "aria-hidden": true }), title: _jsxs("span", { className: "mu-mono", children: [i.host, i.isHome && ' (home)'] }), sub: `${i.communityCount} communities · ${i.userCount.toLocaleString()} users · ${i.region}`, trailing: _jsxs("span", { className: "mu-tag", style: { color: TRUST_COLOR[i.trust] }, children: [i.trust, " \u00B7 ", i.federation] }) }, i.id)) }) }) });
}
function Connect() {
    const [value, setValue] = useState('');
    const [result, setResult] = useState(null);
    const lookup = async () => {
        const host = value.trim().replace(/^https?:\/\//, '').split('/')[0] ?? '';
        if (!/^[a-z0-9-]+(\.[a-z0-9-]+)+$/i.test(host)) {
            setResult({ ok: false, message: `“${host || value}” is not a valid hostname. Hostnames look like frontier.zone.` });
            return;
        }
        try {
            setResult({ ok: true, instance: await services().federation.lookupInstance(host) });
        }
        catch {
            setResult({ ok: false, message: `${host} was not found or is not running a compatible server.` });
        }
    };
    return (_jsxs("div", { style: { padding: 18, maxWidth: 620, display: 'grid', gap: 10 }, children: [_jsx("p", { style: { margin: 0, color: 'var(--mu-text-2)' }, children: "Enter an instance hostname or paste an invitation link. Your account stays on your home instance." }), _jsxs("form", { style: { display: 'flex', gap: 6 }, onSubmit: (e) => { e.preventDefault(); void lookup(); }, children: [_jsx("input", { className: "mu-input mu-mono", style: { flex: 1 }, "aria-label": "Hostname or invitation", "aria-invalid": result?.ok === false, placeholder: "hostname or https://\u2026/invite/\u2026", value: value, onChange: (e) => { setValue(e.target.value); setResult(null); } }), _jsx(Button, { variant: "primary", type: "submit", children: "Look up" })] }), result && (result.ok
                ? _jsx(StateMessage, { title: result.instance.host, body: `${result.instance.communityCount} public communities · ${result.instance.trust} · ${result.instance.federation}` })
                : _jsx("p", { role: "alert", style: { margin: 0, color: 'var(--mu-err)' }, children: result.message }))] }));
}
